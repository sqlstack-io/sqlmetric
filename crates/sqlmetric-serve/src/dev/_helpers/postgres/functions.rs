//! The `pg_catalog` Postgres clients read, with the functions drivers call that DataFusion and its `pg_catalog` lack.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, BooleanArray, Int32Array, Int64Array, StringArray, StringBuilder,
};
use datafusion::arrow::compute::{can_cast_types, cast};
use datafusion::arrow::datatypes::DataType;
use datafusion::arrow::error::ArrowError;
use datafusion::common::{DataFusionError, ScalarValue};
use datafusion::execution::FunctionRegistry;
use datafusion::execution::session_state::{SessionState, SessionStateBuilder};
use datafusion::logical_expr::{
    AggregateUDF, ColumnarValue, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature,
    TypeSignature, Volatility, create_udf,
};
use datafusion::prelude::SessionContext;

use crate::dev::_helpers::postgres::bounded_series::BoundedSeries;
use crate::dev::_helpers::postgres::catalog_arrays::{GenerateSubscripts, VectorPosition};
use crate::dev::_helpers::postgres::catalog_functions::register_catalog_functions;
use crate::dev::_helpers::postgres::date_functions::{
    MakeTimestamp, PostgresAge, register_clock_functions,
};
use crate::dev::_helpers::postgres::expandarray_rule::ExpandArray;
use crate::dev::_helpers::postgres::float_operations::float_function;
use crate::dev::_helpers::postgres::format_function::{Format, FormatRegArgument};
use crate::dev::_helpers::postgres::information_schema::{
    PostgresInformationSchema, WithInformationSchema,
};
use crate::dev::_helpers::postgres::letter_case::SimpleCase;
use crate::dev::_helpers::postgres::numeric::{
    NumericDivision, PostgresAvg, PostgresRound, refused,
};
use crate::dev::_helpers::postgres::numeric_cast::NumericCast;
use crate::dev::_helpers::postgres::pg_catalog::PgCatalog;
use crate::dev::_helpers::postgres::planners::PostgresTypePlanner;
use crate::dev::_helpers::postgres::recorded_catalog::{function_oids, recorded_catalog};
use crate::dev::_helpers::postgres::sign::PostgresSign;
use crate::dev::_helpers::postgres::signatures::register_signatures;
use crate::dev::_helpers::postgres::to_char::PostgresToChar;
use crate::dev::constants::{
    AMBIGUOUS_FUNCTION, DATABASE, DESCRIBED_CATALOGS, DOUBLE_FLOAT_PRECISION, ENCODINGS,
    FEATURE_NOT_SUPPORTED, FLOAT, FLOAT_FUNCTIONS, FLOAT4, FLOAT8, GENERATE_SERIES, INVALID_NAME,
    NO_FUNCTION, PG_CATALOG, REGPROC_LOOKUP, REGTYPE_LOOKUP, SHOW_SETTINGS, SINGLE_FLOAT_PRECISION,
    SIZE_UNITS, SQL_TYPE_ALIASES, SYNTAX_ERROR, UNDEFINED_FUNCTION, UNDEFINED_OBJECT,
    VECTOR_POSITIONS, VERSION_TEXT, VISIBLE_IN_PG_CATALOG,
};
use crate::dev::errors::PostgresError;
use crate::dev::models::RecordedRelation;

/// Sets up `pg_catalog`, whose vectors and arrays read as PostgreSQL's, with PostgreSQL's `name` type, and `information_schema`, whose `columns` and constraint views are PostgreSQL's, for the database `DATABASE` on `session`, with the functions drivers call that DataFusion lacks, each answering as PostgreSQL does: `version()`, which SQLAlchemy parses, `current_setting`, which Grafana reads the server version with, `to_regtype(name)`, which psycopg calls before it adapts a type, `pg_get_serial_sequence`, `pg_collation_is_visible` and `json_build_object`, which SQLAlchemy calls when it reflects columns, and `pg_type_is_visible`, `pg_table_size`, `pg_size_pretty`, `obj_description`, `pg_get_function_result` and `pg_get_function_arguments`, which psql calls, and `generate_subscripts`, which SQLAlchemy and Superset read index columns with; and `to_char`, `upper` and `lower`, which BI tools wrap around a dimension, with PostgreSQL's patterns and case mapping. Every type, function and collation is in `pg_catalog`, so each is visible; a semantic view stores no rows, so its size is 0; and `obj_description` reads `pg_description`, PostgreSQL's comments on its own objects, so a view has none.
pub(crate) fn postgres_catalog(session: &SessionContext) -> Result<(), DataFusionError> {
    let recorded: Arc<BTreeMap<String, RecordedRelation>> = recorded_catalog()?;
    let pg_catalog: PgCatalog = PgCatalog {
        recorded: Arc::clone(&recorded),
        catalogs: Arc::clone(session.state().catalog_list()),
    };
    session
        .catalog(DATABASE)
        .ok_or_else(|| DataFusionError::Internal(format!("no catalog {DATABASE}")))?
        .register_schema(PG_CATALOG, Arc::new(pg_catalog.clone()))?;
    register_catalog_functions(session, &recorded)?;
    let state = session.state_ref();
    let planned: SessionState = SessionStateBuilder::new_from_existing(state.read().clone())
        .with_type_planner(Arc::new(PostgresTypePlanner))
        .build();
    *state.write() = planned;
    for position in VECTOR_POSITIONS {
        let position: Arc<ScalarUDF> = session.udf(position)?;
        session.register_udf(ScalarUDF::new_from_impl(VectorPosition { position }));
    }
    let series: Arc<ScalarUDF> = session.udf(GENERATE_SERIES)?;
    session.register_udf(ScalarUDF::new_from_impl(BoundedSeries { series }));
    session.register_udf(ScalarUDF::new_from_impl(GenerateSubscripts {
        signature: Signature::one_of(
            vec![TypeSignature::Any(2), TypeSignature::Any(3)],
            Volatility::Immutable,
        ),
    }));
    let information_schema: PostgresInformationSchema =
        PostgresInformationSchema::new(session, pg_catalog);
    let catalog = session
        .catalog(DATABASE)
        .ok_or_else(|| DataFusionError::Internal(format!("no catalog {DATABASE}")))?;
    session.register_catalog(
        DATABASE,
        Arc::new(WithInformationSchema {
            catalog,
            information_schema: Arc::new(information_schema),
        }),
    );
    session.register_udf(create_udf(
        "version",
        Vec::new(),
        DataType::Utf8,
        Volatility::Immutable,
        Arc::new(|_| Ok(ColumnarValue::Scalar(ScalarValue::from(VERSION_TEXT)))),
    ));
    session.register_udf(create_udf(
        REGPROC_LOOKUP,
        vec![DataType::Utf8],
        DataType::Int32,
        Volatility::Immutable,
        Arc::new(|args: &[ColumnarValue]| {
            let names: ArrayRef =
                cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Utf8)?;
            let names: &StringArray =
                names
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .ok_or_else(|| {
                        DataFusionError::Internal(format!("{REGPROC_LOOKUP} expects text"))
                    })?;
            let oids: Int32Array = names
                .iter()
                .map(|name: Option<&str>| name.map(regproc_oid).transpose())
                .collect::<Result<Int32Array, DataFusionError>>()?;
            Ok(ColumnarValue::Array(Arc::new(oids)))
        }),
    ));
    let types: Arc<HashMap<String, i32>> = Arc::new(type_oids(&recorded)?);
    for (function, strict) in [("to_regtype", false), (REGTYPE_LOOKUP, true)] {
        let types: Arc<HashMap<String, i32>> = Arc::clone(&types);
        session.register_udf(create_udf(
            function,
            vec![DataType::Utf8],
            DataType::Int32,
            Volatility::Immutable,
            Arc::new(move |args: &[ColumnarValue]| {
                let names: ArrayRef =
                    cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Utf8)?;
                let names: &StringArray =
                    names
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .ok_or_else(|| {
                            DataFusionError::Internal("to_regtype expects text".to_string())
                        })?;
                let oids: Int32Array = names
                    .iter()
                    .map(|name: Option<&str>| match name {
                        None => Ok(None),
                        Some(name) => match (types.get(&type_name(name)), strict) {
                            (Some(oid), _) => Ok(Some(*oid)),
                            (None, false) => Ok(None),
                            (None, true) => {
                                Err(DataFusionError::External(Box::new(PostgresError {
                                    code: UNDEFINED_OBJECT,
                                    message: format!(
                                        "type \"{}\" does not exist",
                                        shown_type_name(name)
                                    ),
                                })))
                            }
                        },
                    })
                    .collect::<Result<Int32Array, DataFusionError>>()?;
                Ok(ColumnarValue::Array(Arc::new(oids)))
            }),
        ));
    }
    session.register_udf(create_udf(
        "pg_get_serial_sequence",
        vec![DataType::Utf8, DataType::Utf8],
        DataType::Utf8,
        Volatility::Immutable,
        Arc::new(|_| Ok(ColumnarValue::Scalar(ScalarValue::Utf8(None)))),
    ));
    for function in VISIBLE_IN_PG_CATALOG {
        session.register_udf(create_udf(
            function,
            vec![DataType::Int64],
            DataType::Boolean,
            Volatility::Immutable,
            Arc::new(|args: &[ColumnarValue]| {
                let oids: &ArrayRef = &ColumnarValue::values_to_arrays(args)?[0];
                let visible: BooleanArray = (0..oids.len())
                    .map(|row| oids.is_valid(row).then_some(true))
                    .collect();
                Ok(ColumnarValue::Array(Arc::new(visible)))
            }),
        ));
    }
    let descriptions: Arc<HashMap<(i64, i64), String>> = Arc::new(descriptions(&recorded)?);
    session.register_udf(create_udf(
        "obj_description",
        vec![DataType::Int64, DataType::Utf8],
        DataType::Utf8,
        Volatility::Immutable,
        Arc::new(move |args: &[ColumnarValue]| {
            let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(args)?;
            let oids: ArrayRef = cast(&columns[0], &DataType::Int64)?;
            let catalogs: ArrayRef = cast(&columns[1], &DataType::Utf8)?;
            let (oids, catalogs) = (
                oids.as_any().downcast_ref::<Int64Array>(),
                catalogs.as_any().downcast_ref::<StringArray>(),
            );
            let (Some(oids), Some(catalogs)) = (oids, catalogs) else {
                return Err(DataFusionError::Internal(
                    "obj_description expects an oid and a catalog name".to_string(),
                ));
            };
            let described: StringArray = oids
                .iter()
                .zip(catalogs.iter())
                .map(|(oid, catalog)| description(&descriptions, oid?, catalog?))
                .collect();
            Ok(ColumnarValue::Array(Arc::new(described)))
        }),
    ));
    session.register_udf(create_udf(
        "pg_table_size",
        vec![DataType::Int64],
        DataType::Int64,
        Volatility::Immutable,
        Arc::new(|args: &[ColumnarValue]| {
            let oids: &ArrayRef = &ColumnarValue::values_to_arrays(args)?[0];
            let sizes: Int64Array = (0..oids.len())
                .map(|row| oids.is_valid(row).then_some(0))
                .collect();
            Ok(ColumnarValue::Array(Arc::new(sizes)))
        }),
    ));
    session.register_udf(create_udf(
        "pg_size_pretty",
        vec![DataType::Int64],
        DataType::Utf8,
        Volatility::Immutable,
        Arc::new(|args: &[ColumnarValue]| {
            let sizes: ArrayRef =
                cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Int64)?;
            let sizes: &Int64Array =
                sizes.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
                    DataFusionError::Internal("pg_size_pretty expects bigint".to_string())
                })?;
            let pretty: StringArray = sizes.iter().map(|size| size.map(size_pretty)).collect();
            Ok(ColumnarValue::Array(Arc::new(pretty)))
        }),
    ));
    session.register_udf(ScalarUDF::new_from_impl(JsonBuildObject {
        signature: Signature::variadic_any(Volatility::Immutable),
    }));
    session.register_udf(ScalarUDF::new_from_impl(CurrentSetting {
        signature: Signature::one_of(
            vec![
                TypeSignature::Exact(vec![DataType::Utf8]),
                TypeSignature::Exact(vec![DataType::Utf8, DataType::Boolean]),
            ],
            Volatility::Immutable,
        ),
    }));
    let original: Arc<ScalarUDF> = session.udf("to_char")?;
    session.register_udf(ScalarUDF::new_from_impl(PostgresToChar {
        signature: Signature::any(2, Volatility::Immutable),
        original,
    }));
    for upper in [true, false] {
        session.register_udf(ScalarUDF::new_from_impl(SimpleCase {
            upper,
            signature: Signature::string(1, Volatility::Immutable),
        }));
    }
    register_clock_functions(session);
    session.register_udf(ScalarUDF::new_from_impl(PostgresAge {
        signature: Signature::user_defined(Volatility::Stable),
    }));
    session.register_udf(ScalarUDF::new_from_impl(MakeTimestamp {
        signature: Signature::exact(
            [vec![DataType::Int64; 5], vec![DataType::Float64]].concat(),
            Volatility::Immutable,
        ),
    }));
    session.register_udf(ScalarUDF::new_from_impl(PostgresSign {
        signature: Signature::user_defined(Volatility::Immutable),
    }));
    session.register_udf(ScalarUDF::new_from_impl(Format {
        signature: Signature::variadic_any(Volatility::Stable),
    }));
    session.register_udf(ScalarUDF::new_from_impl(FormatRegArgument {
        signature: Signature::exact(vec![DataType::Utf8], Volatility::Immutable),
    }));
    session.register_udf(ScalarUDF::new_from_impl(ExpandArray {
        rows: false,
        signature: Signature::any(1, Volatility::Immutable),
    }));
    session.register_udf(ScalarUDF::new_from_impl(NumericDivision {
        signature: Signature::user_defined(Volatility::Immutable),
    }));
    for literal in [false, true] {
        session.register_udf(ScalarUDF::new_from_impl(NumericCast {
            signature: Signature::any(1, Volatility::Immutable),
            literal,
        }));
    }
    for truncates in [false, true] {
        session.register_udf(ScalarUDF::new_from_impl(PostgresRound {
            signature: Signature::user_defined(Volatility::Immutable),
            truncates,
        }));
    }
    for name in FLOAT_FUNCTIONS {
        session.register_udf(ScalarUDF::clone(&float_function(name, name)));
    }
    session.register_udaf(AggregateUDF::new_from_impl(PostgresAvg {
        signature: Signature::user_defined(Volatility::Immutable),
        scale: false,
    }));
    session.register_udf(create_udf(
        "pg_encoding_to_char",
        vec![DataType::Int64],
        DataType::Utf8,
        Volatility::Immutable,
        Arc::new(|args: &[ColumnarValue]| {
            let scalar: bool = matches!(args[0], ColumnarValue::Scalar(_));
            let codes: ArrayRef =
                cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Int64)?;
            let codes: &Int64Array =
                codes.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
                    DataFusionError::Internal("pg_encoding_to_char expects an integer".to_string())
                })?;
            let names: ArrayRef = Arc::new(
                codes
                    .iter()
                    .map(|code: Option<i64>| code.map(encoding))
                    .collect::<StringArray>(),
            );
            Ok(if scalar {
                ColumnarValue::Scalar(ScalarValue::try_from_array(&names, 0)?)
            } else {
                ColumnarValue::Array(names)
            })
        }),
    ));
    register_signatures(session, &recorded)
}

/// The name of PostgreSQL's encoding numbered `code`, empty for a number it does not use, as PostgreSQL names it.
pub(crate) fn encoding(code: i64) -> &'static str {
    usize::try_from(code)
        .map_or(None, |code: usize| ENCODINGS.get(code))
        .copied()
        .unwrap_or_default()
}

/// `current_setting(name [, missing_ok])`: a setting's value, as `SHOW` answers it, for the settings in `SHOW_SETTINGS`, Grafana's `server_version_num` among them; a call naming a setting the connection keeps, such as the `search_path` Grafana reads, is answered with the connection's value as the statement runs (`with_session_settings`), since a function cannot read what the connection set. Any other name fails with PostgreSQL's message, or answers NULL when `missing_ok` is true; a NULL argument answers NULL, as PostgreSQL's strict function does. The time zone is not answered, since a function cannot read the zone the connection set.
#[derive(Debug, Hash, PartialEq, Eq)]
struct CurrentSetting {
    signature: Signature,
}

impl ScalarUDFImpl for CurrentSetting {
    fn name(&self) -> &str {
        "current_setting"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let names: ArrayRef = cast(&columns[0], &DataType::Utf8)?;
        let names: &StringArray =
            names
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| {
                    DataFusionError::Internal("current_setting expects a setting name".to_string())
                })?;
        let missing_ok: Option<&BooleanArray> = columns
            .get(1)
            .and_then(|flags: &ArrayRef| flags.as_any().downcast_ref::<BooleanArray>());
        let mut values: StringBuilder = StringBuilder::new();
        for row in 0..names.len() {
            let unknown_flag: bool =
                missing_ok.is_some_and(|flags: &BooleanArray| flags.is_null(row));
            let Some(name) = (names.is_valid(row) && !unknown_flag).then(|| names.value(row))
            else {
                values.append_null();
                continue;
            };
            let found: Option<&str> = SHOW_SETTINGS
                .iter()
                .find(|(_, setting, _)| setting.eq_ignore_ascii_case(name))
                .map(|(_, _, value)| *value);
            let tolerated: bool = missing_ok
                .is_some_and(|flags: &BooleanArray| flags.is_valid(row) && flags.value(row));
            match found {
                Some(value) => values.append_value(value),
                None if tolerated => values.append_null(),
                None => {
                    return Err(DataFusionError::Execution(format!(
                        "unrecognized configuration parameter \"{name}\""
                    )));
                }
            }
        }
        Ok(ColumnarValue::Array(Arc::new(values.finish())))
    }
}

/// `json_build_object(key, value, ...)`: a JSON object of each key, as text, with its value, written as PostgreSQL writes it, `{"key" : value, ...}`. It answers text, since DataFusion has no `json` type.
#[derive(Debug, Hash, PartialEq, Eq)]
struct JsonBuildObject {
    signature: Signature,
}

impl ScalarUDFImpl for JsonBuildObject {
    fn name(&self) -> &str {
        "json_build_object"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        if !args.args.len().is_multiple_of(2) {
            return Err(DataFusionError::Execution(
                "json_build_object takes an even number of arguments, a key then its value"
                    .to_string(),
            ));
        }
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let texts: Vec<Option<ArrayRef>> = columns
            .iter()
            .map(|column: &ArrayRef| {
                can_cast_types(column.data_type(), &DataType::Utf8)
                    .then(|| cast(column, &DataType::Utf8))
                    .transpose()
            })
            .collect::<Result<Vec<Option<ArrayRef>>, ArrowError>>()?;
        let mut objects: StringBuilder = StringBuilder::new();
        for row in 0..args.number_rows {
            let mut members: Vec<String> = Vec::new();
            for pair in (0..columns.len()).step_by(2) {
                let key: ScalarValue = ScalarValue::try_from_array(&columns[pair], row)?;
                if key.is_null() {
                    return Err(DataFusionError::Execution(
                        "json_build_object keys cannot be NULL".to_string(),
                    ));
                }
                let key: String = text_of(key, texts[pair].as_ref(), row);
                let value: ScalarValue = ScalarValue::try_from_array(&columns[pair + 1], row)?;
                members.push(format!(
                    "{} : {}",
                    serde_json::Value::String(key),
                    json_text(value, texts[pair + 1].as_ref(), row)
                ));
            }
            objects.append_value(format!("{{{}}}", members.join(", ")));
        }
        Ok(ColumnarValue::Array(Arc::new(objects.finish())))
    }
}

/// `value` written as PostgreSQL writes it in JSON: NULL as null, booleans and numbers bare, with a float's shortest form and NaN or infinity quoted, and anything else as its text, quoted. `text` holds the value's column cast to text, for types without a form of their own.
fn json_text(value: ScalarValue, text: Option<&ArrayRef>, row: usize) -> String {
    let float = |number: f64, shown: String| -> String {
        match number {
            number if number.is_nan() => "\"NaN\"".to_string(),
            number if number == f64::INFINITY => "\"Infinity\"".to_string(),
            number if number == f64::NEG_INFINITY => "\"-Infinity\"".to_string(),
            _ => shown,
        }
    };
    match value {
        value if value.is_null() => "null".to_string(),
        ScalarValue::Boolean(Some(flag)) => flag.to_string(),
        ScalarValue::Int8(_)
        | ScalarValue::Int16(_)
        | ScalarValue::Int32(_)
        | ScalarValue::Int64(_)
        | ScalarValue::UInt8(_)
        | ScalarValue::UInt16(_)
        | ScalarValue::UInt32(_)
        | ScalarValue::UInt64(_)
        | ScalarValue::Decimal128(..)
        | ScalarValue::Decimal256(..) => value.to_string(),
        ScalarValue::Float32(Some(number)) => float(f64::from(number), number.to_string()),
        ScalarValue::Float64(Some(number)) => float(number, number.to_string()),
        other => serde_json::Value::String(text_of(other, text, row)).to_string(),
    }
}

/// `value` as text: a string as itself, anything else as its column cast to text, `text`, reads it.
fn text_of(value: ScalarValue, text: Option<&ArrayRef>, row: usize) -> String {
    match value {
        ScalarValue::Utf8(Some(text))
        | ScalarValue::Utf8View(Some(text))
        | ScalarValue::LargeUtf8(Some(text)) => text,
        other => text
            .and_then(|text: &ArrayRef| text.as_any().downcast_ref::<StringArray>())
            .filter(|text: &&StringArray| text.is_valid(row))
            .map_or_else(
                || other.to_string(),
                |text: &StringArray| text.value(row).to_string(),
            ),
    }
}

/// `name` as PostgreSQL's "does not exist" message writes it: unquoted when double-quoted, lowercased otherwise.
fn shown_type_name(name: &str) -> String {
    let name: &str = name.trim();
    name.strip_prefix('"')
        .and_then(|quoted: &str| quoted.strip_suffix('"'))
        .map_or_else(
            || name.to_lowercase(),
            |quoted: &str| quoted.replace("\"\"", "\""),
        )
}

/// The `typname` PostgreSQL resolves `name` to: without a `pg_catalog.` prefix in any case, lowercased unless double-quoted, without a type modifier such as `(10, 2)`, keeping the words after it, as in `time(3) with time zone`, `float(p)` read as `float4` for 1 to 24 bits of precision, `float8` up to 53 and no type otherwise, with a `[]` suffix as the array type's `_` name, and an unqualified, unquoted SQL spelling such as `integer`, `double precision` or `char` as the type PostgreSQL's grammar reads it as, as `SQL_TYPE_ALIASES` lists them.
fn type_name(name: &str) -> String {
    let name: &str = name.trim();
    let unqualified: Option<&str> = name
        .get(..11)
        .filter(|prefix: &&str| prefix.eq_ignore_ascii_case("pg_catalog."))
        .map(|_| &name[11..]);
    let name: &str = unqualified.unwrap_or(name);
    if let Some(quoted) = name
        .strip_prefix('"')
        .and_then(|quoted: &str| quoted.strip_suffix('"'))
    {
        return quoted.replace("\"\"", "\"");
    }
    let lowered: String = name.to_lowercase();
    let (base, array): (&str, bool) = match lowered.trim_end().strip_suffix("[]") {
        Some(element) => (element, true),
        None => (lowered.as_str(), false),
    };
    let (base, modifier): (String, Option<&str>) = match (base.find('('), base.find(')')) {
        (Some(open), Some(close)) if open < close => (
            format!("{} {}", &base[..open], &base[close + 1..]),
            Some(base[open + 1..close].trim()),
        ),
        _ => (base.to_owned(), None),
    };
    let words: String = base.split_whitespace().collect::<Vec<&str>>().join(" ");
    let resolved: &str = match (unqualified, words.as_str(), modifier) {
        (Some(_), _, _) => &words,
        (None, FLOAT, Some(precision)) => match precision.parse::<u8>() {
            Ok(1..=SINGLE_FLOAT_PRECISION) => FLOAT4,
            Ok(1..=DOUBLE_FLOAT_PRECISION) => FLOAT8,
            _ => "",
        },
        (None, _, _) => SQL_TYPE_ALIASES
            .iter()
            .find(|(alias, _)| *alias == words)
            .map_or(words.as_str(), |(_, typname)| typname),
    };
    if array {
        format!("_{resolved}")
    } else {
        resolved.to_string()
    }
}

/// The description of the object `oid` in the catalog named `catalog`, bare or qualified with `pg_catalog.`, among `descriptions`.
fn description(
    descriptions: &HashMap<(i64, i64), String>,
    oid: i64,
    catalog: &str,
) -> Option<String> {
    let catalog: &str = catalog.strip_prefix("pg_catalog.").unwrap_or(catalog);
    let (_, class) = DESCRIBED_CATALOGS
        .iter()
        .find(|(name, _)| *name == catalog)?;
    descriptions.get(&(oid, *class)).cloned()
}

/// Each row of the `recorded` `pg_description` describing a whole object, by its `objoid` and `classoid`, with its `description`.
fn descriptions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<HashMap<(i64, i64), String>, DataFusionError> {
    let mut described: HashMap<(i64, i64), String> = HashMap::new();
    if let Some(batch) = recorded
        .get("pg_description")
        .map(|relation| &relation.batch)
    {
        let column = |name: &str, data_type: &DataType| -> Result<ArrayRef, DataFusionError> {
            let column: &ArrayRef = batch.column_by_name(name).ok_or_else(|| {
                DataFusionError::Internal(format!("pg_catalog.pg_description lacks {name}"))
            })?;
            Ok(cast(column, data_type)?)
        };
        let (objects, classes, parts, texts) = (
            column("objoid", &DataType::Int64)?,
            column("classoid", &DataType::Int64)?,
            column("objsubid", &DataType::Int64)?,
            column("description", &DataType::Utf8)?,
        );
        let (Some(objects), Some(classes), Some(parts), Some(texts)) = (
            objects.as_any().downcast_ref::<Int64Array>(),
            classes.as_any().downcast_ref::<Int64Array>(),
            parts.as_any().downcast_ref::<Int64Array>(),
            texts.as_any().downcast_ref::<StringArray>(),
        ) else {
            return Err(missing());
        };
        for row in 0..batch.num_rows() {
            if objects.is_valid(row)
                && classes.is_valid(row)
                && texts.is_valid(row)
                && parts.value(row) == 0
            {
                described.insert(
                    (objects.value(row), classes.value(row)),
                    texts.value(row).to_owned(),
                );
            }
        }
    }
    Ok(described)
}

/// The oid of the one recorded function `name` names, as PostgreSQL's `regprocin` reads it: `-` is 0, no function; otherwise identifiers split on dots, each unquoted one folded to lower case and each quoted one kept as written, a function's name alone or in `pg_catalog`. A name several functions have is refused with `AMBIGUOUS_FUNCTION`, one none has with `UNDEFINED_FUNCTION`, one that does not split with `INVALID_NAME`, one naming a database with `FEATURE_NOT_SUPPORTED` and one of more parts with `SYNTAX_ERROR`.
fn regproc_oid(name: &str) -> Result<i32, DataFusionError> {
    if name == NO_FUNCTION {
        return Ok(0);
    }
    let parts: Vec<String> =
        identifiers(name).ok_or_else(|| refused(INVALID_NAME, "invalid name syntax".to_owned()))?;
    let oids: Vec<i32> = match parts.as_slice() {
        [function] => function_oids(function),
        [schema, function] if schema == PG_CATALOG => function_oids(function),
        [_, _] => Vec::new(),
        [_, _, _] => {
            return Err(refused(
                FEATURE_NOT_SUPPORTED,
                format!("cross-database references are not implemented: {name}"),
            ));
        }
        _ => {
            return Err(refused(
                SYNTAX_ERROR,
                format!("improper qualified name (too many dotted names): {name}"),
            ));
        }
    };
    match oids.as_slice() {
        [oid] => Ok(*oid),
        [] => Err(refused(
            UNDEFINED_FUNCTION,
            format!("function \"{name}\" does not exist"),
        )),
        _ => Err(refused(
            AMBIGUOUS_FUNCTION,
            format!("more than one function named \"{name}\""),
        )),
    }
}

/// The identifiers of `text` separated by dots, as PostgreSQL's `SplitIdentifierString` reads them: whitespace around each skipped, an unquoted one folded to lower case and a quoted one kept as written, `""` reading as a quote; none when `text` does not split so.
fn identifiers(text: &str) -> Option<Vec<String>> {
    let characters: Vec<char> = text.chars().collect();
    let mut parts: Vec<String> = Vec::new();
    let mut at: usize = 0;
    let skip_space = |mut at: usize| {
        while characters
            .get(at)
            .is_some_and(|character| character.is_whitespace())
        {
            at += 1;
        }
        at
    };
    loop {
        at = skip_space(at);
        let mut part: String = String::new();
        if characters.get(at) == Some(&'"') {
            at += 1;
            loop {
                match (characters.get(at), characters.get(at + 1)) {
                    (Some('"'), Some('"')) => {
                        part.push('"');
                        at += 2;
                    }
                    (Some('"'), _) => {
                        at += 1;
                        break;
                    }
                    (Some(character), _) => {
                        part.push(*character);
                        at += 1;
                    }
                    (None, _) => return None,
                }
            }
        } else {
            while let Some(character) = characters
                .get(at)
                .filter(|character| **character != '.' && !character.is_whitespace())
            {
                part.push(character.to_ascii_lowercase());
                at += 1;
            }
        }
        if part.is_empty() {
            return None;
        }
        parts.push(part);
        at = skip_space(at);
        match characters.get(at) {
            None => return Some(parts),
            Some('.') => at += 1,
            Some(_) => return None,
        }
    }
}

/// Each row of the `recorded` `pg_type`'s `typname` with its `oid`.
fn type_oids(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<HashMap<String, i32>, DataFusionError> {
    let mut oids: HashMap<String, i32> = HashMap::new();
    if let Some(batch) = recorded.get("pg_type").map(|relation| &relation.batch) {
        let names: ArrayRef = cast(
            batch.column_by_name("typname").ok_or_else(missing)?,
            &DataType::Utf8,
        )?;
        let values: ArrayRef = cast(
            batch.column_by_name("oid").ok_or_else(missing)?,
            &DataType::Int32,
        )?;
        let names: &StringArray = names
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or_else(missing)?;
        let values: &Int32Array = values
            .as_any()
            .downcast_ref::<Int32Array>()
            .ok_or_else(missing)?;
        for row in 0..batch.num_rows() {
            if names.is_valid(row) && values.is_valid(row) {
                oids.insert(names.value(row).to_string(), values.value(row));
            }
        }
    }
    Ok(oids)
}

fn missing() -> DataFusionError {
    DataFusionError::Internal(
        "pg_catalog.pg_type lacks a text typname or an integer oid".to_string(),
    )
}

/// `size` bytes as PostgreSQL's `pg_size_pretty` writes them: in bytes below 10 kB, then in the largest unit that keeps the number below 20,480, rounded half away from zero.
fn size_pretty(size: i64) -> String {
    let mut size: i64 = size;
    let mut unit: usize = 0;
    while unit + 1 < SIZE_UNITS.len() && size.unsigned_abs() >= SIZE_UNITS[unit].1 {
        size /= if unit == 0 { 1 << 9 } else { 1 << 10 };
        unit += 1;
    }
    let shown: i64 = if unit == 0 {
        size
    } else {
        (size + size.signum()) / 2
    };
    format!("{shown} {}", SIZE_UNITS[unit].0)
}
