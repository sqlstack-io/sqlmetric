//! `register_catalog_functions`: the functions clients call over `pg_catalog`, answered from the recorded catalog where PostgreSQL's answer depends on it: who owns an object, a constraint's definition, the keywords PostgreSQL knows, and which identifiers need quoting. A client is signed in with every privilege and sees every object, and no relation stores rows, so each has size 0 and no scans.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, BooleanArray, Int32Array, Int64Array, ListBuilder, StringArray,
    StringBuilder,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, Int64Type};
use datafusion::catalog::{MemTable, TableFunctionArgs, TableFunctionImpl, TableProvider};
use datafusion::common::{DataFusionError, ScalarValue};
use datafusion::execution::FunctionRegistry;
use datafusion::logical_expr::{
    ColumnarValue, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature, TypeSignature,
    Volatility, create_udf,
};
use datafusion::prelude::{Expr, SessionContext};

use crate::dev::_helpers::postgres::numeric::refused;
use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::_helpers::postgres::signatures::{array_elements, quote_identifier};
use crate::dev::constants::{
    ARRAY_LENGTH, ARRAY_TO_STRING, BACKEND_PID, BOOTSTRAP_SUPERUSER, DATABASE, DATE_TYPE_OID,
    DATETIME_PRECISION_FUNCTION, DEFAULT_SECOND_PLACES, DEV_HOST, FEATURE_NOT_SUPPORTED,
    FIRST_DIMENSION, INTEGER_TYPE_OIDS, INTERVAL_PRECISION_MASK, INTERVAL_TYPE_OID,
    NO_TYPE_MODIFIER, NUMBER_TYPE_BITS, NUMERIC_OID, NUMERIC_PRECISION_FUNCTION,
    NUMERIC_PRECISION_MASK, NUMERIC_PRECISION_SHIFT, NUMERIC_SCALE_FUNCTION, PG_CATALOG,
    PG_CLASS_OID, PRIVILEGE_FUNCTIONS, RECORDED_TRUE, SCHEMA, SERIES_FUNCTIONS, TIME_TYPE_OIDS,
    UNREAD_EXPRESSION, VARHDRSZ, WHOLE_OBJECT, ZERO_SIZE_FUNCTIONS,
};
use crate::dev::models::IndexColumns;
use crate::dev::models::RecordedRelation;

/// The name `pg_get_userbyid(oid)` answers over the recorded catalog's roles, read once, as the one registered on DataFusion answers it: `unknown (OID=…)` for an oid that is no recorded role.
pub(crate) fn role_name(oid: i64) -> String {
    static ROLES: std::sync::OnceLock<BTreeMap<i64, String>> = std::sync::OnceLock::new();
    ROLES
        .get_or_init(|| match recorded_catalog() {
            Ok(recorded) => by_oid(&recorded, "pg_authid", "rolname").unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        })
        .get(&oid)
        .cloned()
        .unwrap_or_else(|| format!("unknown (OID={oid})"))
}

/// Registers on `session` the catalog functions answered from `recorded`.
pub(crate) fn register_catalog_functions(
    session: &SessionContext,
    recorded: &Arc<BTreeMap<String, RecordedRelation>>,
) -> Result<(), DataFusionError> {
    session.register_udf(constant("current_database", DATABASE));
    session.register_udf(constant("current_schema", SCHEMA));
    session.register_udf(constant("session_user", BOOTSTRAP_SUPERUSER));
    session.register_udf(create_udf(
        "current_schemas",
        vec![DataType::Boolean],
        DataType::List(Arc::new(Field::new_list_field(DataType::Utf8, true))),
        Volatility::Stable,
        Arc::new(|args: &[ColumnarValue]| {
            let implicit: ArrayRef = ColumnarValue::values_to_arrays(args)?[0].clone();
            let implicit: &BooleanArray = implicit
                .as_any()
                .downcast_ref::<BooleanArray>()
                .ok_or_else(|| expects("current_schemas", "a boolean"))?;
            let mut schemas = ListBuilder::new(StringBuilder::new());
            for implicit in implicit {
                match implicit {
                    None => schemas.append_null(),
                    Some(implicit) => {
                        if implicit {
                            schemas.values().append_value(PG_CATALOG);
                        }
                        schemas.values().append_value(SCHEMA);
                        schemas.append(true);
                    }
                }
            }
            Ok(ColumnarValue::Array(Arc::new(schemas.finish())))
        }),
    ));
    let roles: Arc<BTreeMap<i64, String>> = Arc::new(by_oid(recorded, "pg_authid", "rolname")?);
    session.register_udf(create_udf(
        "pg_get_userbyid",
        vec![DataType::Int64],
        DataType::Utf8,
        Volatility::Stable,
        Arc::new(move |args: &[ColumnarValue]| {
            mapped(args, |oid: i64| {
                Some(
                    roles
                        .get(&oid)
                        .cloned()
                        .unwrap_or_else(|| format!("unknown (OID={oid})")),
                )
            })
        }),
    ));
    let definitions: Arc<BTreeMap<i64, String>> = Arc::new(constraint_definitions(recorded)?);
    session.register_udf(ScalarUDF::new_from_impl(ByOid {
        name: "pg_get_constraintdef",
        signature: Signature::one_of(
            vec![TypeSignature::Any(1), TypeSignature::Any(2)],
            Volatility::Stable,
        ),
        answers: definitions,
    }));
    for function in PRIVILEGE_FUNCTIONS {
        session.register_udf(ScalarUDF::new_from_impl(Answering {
            name: function,
            signature: Signature::one_of(
                vec![TypeSignature::Any(2), TypeSignature::Any(3)],
                Volatility::Stable,
            ),
            answer: ScalarValue::Boolean(Some(true)),
        }));
    }
    for (function, answer) in [
        (
            "pg_relation_is_publishable",
            ScalarValue::Boolean(Some(true)),
        ),
        ("pg_is_other_temp_schema", ScalarValue::Boolean(Some(false))),
        ("pg_get_partkeydef", ScalarValue::Utf8(None)),
        ("pg_get_statisticsobjdef_columns", ScalarValue::Utf8(None)),
    ] {
        session.register_udf(ScalarUDF::new_from_impl(Answering {
            name: function,
            signature: Signature::any(1, Volatility::Stable),
            answer,
        }));
    }
    for function in ZERO_SIZE_FUNCTIONS {
        session.register_udf(ScalarUDF::new_from_impl(Answering {
            name: function,
            signature: Signature::any(1, Volatility::Stable),
            answer: ScalarValue::Int64(Some(0)),
        }));
    }
    session.register_udf(ScalarUDF::new_from_impl(UnreadExpressions {
        signature: Signature::one_of(
            vec![TypeSignature::Any(2), TypeSignature::Any(3)],
            Volatility::Stable,
        ),
    }));
    session.register_udf(ScalarUDF::new_from_impl(IndexDefinition {
        indexes: Arc::new(index_definitions(recorded)?),
        signature: Signature::one_of(
            vec![TypeSignature::Any(1), TypeSignature::Any(3)],
            Volatility::Stable,
        ),
    }));
    let columns: Arc<BTreeMap<(i64, i64), String>> = Arc::new(column_descriptions(recorded)?);
    session.register_udf(create_udf(
        "col_description",
        vec![DataType::Int64, DataType::Int64],
        DataType::Utf8,
        Volatility::Stable,
        Arc::new(move |args: &[ColumnarValue]| {
            let columns_of: Vec<ArrayRef> = ColumnarValue::values_to_arrays(args)?;
            let integers = |column: &ArrayRef| -> Result<Int64Array, DataFusionError> {
                cast(column, &DataType::Int64)?
                    .as_any()
                    .downcast_ref::<Int64Array>()
                    .cloned()
                    .ok_or_else(|| expects("col_description", "an oid and a column number"))
            };
            let (tables, numbers) = (integers(&columns_of[0])?, integers(&columns_of[1])?);
            let described: StringArray = tables
                .iter()
                .zip(numbers.iter())
                .map(|pair: (Option<i64>, Option<i64>)| match pair {
                    (Some(table), Some(number)) => columns.get(&(table, number)).cloned(),
                    _ => None,
                })
                .collect();
            Ok(ColumnarValue::Array(Arc::new(described)))
        }),
    ));
    session.register_udf(constant("inet_server_addr", DEV_HOST));
    for (name, answer) in [
        (
            NUMERIC_PRECISION_FUNCTION,
            numeric_precision as TypeAttribute,
        ),
        (NUMERIC_SCALE_FUNCTION, numeric_scale),
        (DATETIME_PRECISION_FUNCTION, datetime_precision),
    ] {
        session.register_udf(type_attribute(name, answer));
    }
    session.register_udf(create_udf(
        "pg_my_temp_schema",
        Vec::new(),
        DataType::Int32,
        Volatility::Stable,
        Arc::new(|_| Ok(ColumnarValue::Scalar(ScalarValue::Int32(Some(0))))),
    ));
    session.register_udf(create_udf(
        "pg_backend_pid",
        Vec::new(),
        DataType::Int32,
        Volatility::Stable,
        Arc::new(|_| Ok(ColumnarValue::Scalar(ScalarValue::Int32(Some(BACKEND_PID))))),
    ));
    session.register_udf(create_udf(
        "pg_partition_ancestors",
        vec![DataType::Utf8],
        DataType::Utf8,
        Volatility::Stable,
        Arc::new(|args: &[ColumnarValue]| Ok(args[0].clone())),
    ));
    session.register_udf(create_udf(
        "quote_ident",
        vec![DataType::Utf8],
        DataType::Utf8,
        Volatility::Immutable,
        Arc::new(|args: &[ColumnarValue]| {
            texts_mapped(args, "quote_ident", |text: &str| {
                Some(quote_identifier(text))
            })
        }),
    ));
    session.register_udf(ScalarUDF::new_from_impl(ParseIdent {
        signature: Signature::one_of(
            vec![TypeSignature::Any(1), TypeSignature::Any(2)],
            Volatility::Immutable,
        ),
    }));
    for (function, length) in [(ARRAY_TO_STRING, false), (ARRAY_LENGTH, true)] {
        let original: Arc<ScalarUDF> = session.udf(function)?;
        session.register_udf(ScalarUDF::new_from_impl(ArrayText {
            original,
            length,
            signature: Signature::one_of(
                vec![TypeSignature::Any(2), TypeSignature::Any(3)],
                Volatility::Immutable,
            ),
        }));
    }
    for (function, upper) in [("array_lower", false), ("array_upper", true)] {
        session.register_udf(ScalarUDF::new_from_impl(ArrayBound {
            name: function,
            upper,
            signature: Signature::any(2, Volatility::Immutable),
        }));
    }
    if let Some(keywords) = recorded.get("pg_get_keywords") {
        session.register_udtf(
            "pg_get_keywords",
            Arc::new(Recorded {
                relation: keywords.clone(),
            }),
        );
    }
    for function in SERIES_FUNCTIONS {
        if let Some(series) = session.state().table_functions().get(function) {
            session.register_udtf(
                function,
                Arc::new(WiderIntegers {
                    series: Arc::clone(series.function()),
                }),
            );
        }
    }
    Ok(())
}

/// What one of `information_schema`'s type functions answers for a type's oid and modifier.
type TypeAttribute = fn(i64, i64) -> Option<i64>;

/// The `information_schema` function `name(type, modifier)`, which answers `answer` for each row, and NULL when either argument is NULL, as PostgreSQL's strict functions do.
fn type_attribute(name: &'static str, answer: TypeAttribute) -> ScalarUDF {
    create_udf(
        name,
        vec![DataType::Int64, DataType::Int64],
        DataType::Int32,
        Volatility::Immutable,
        Arc::new(move |args: &[ColumnarValue]| {
            let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(args)?;
            let types: ArrayRef = cast(&arrays[0], &DataType::Int64)?;
            let modifiers: ArrayRef = cast(&arrays[1], &DataType::Int64)?;
            let mut answers: Vec<Option<i64>> = Vec::with_capacity(types.len());
            for (type_oid, modifier) in types
                .as_primitive::<Int64Type>()
                .iter()
                .zip(modifiers.as_primitive::<Int64Type>())
            {
                answers.push(match (type_oid, modifier) {
                    (Some(type_oid), Some(modifier)) => answer(type_oid, modifier),
                    _ => None,
                });
            }
            let answers: ArrayRef = Arc::new(Int64Array::from(answers));
            Ok(ColumnarValue::Array(cast(&answers, &DataType::Int32)?))
        }),
    )
}

/// `_pg_numeric_precision(type, modifier)`, as PostgreSQL 17 defines it: the bits of a `smallint`, `integer`, `bigint`, `real` or `double precision`, and a `numeric`'s precision from its modifier, none when it has none.
pub(crate) fn numeric_precision(type_oid: i64, modifier: i64) -> Option<i64> {
    match type_oid {
        NUMERIC_OID if modifier == NO_TYPE_MODIFIER => None,
        NUMERIC_OID => {
            Some(((modifier - VARHDRSZ) >> NUMERIC_PRECISION_SHIFT) & NUMERIC_PRECISION_MASK)
        }
        _ => NUMBER_TYPE_BITS
            .iter()
            .find(|(oid, _)| *oid == type_oid)
            .map(|(_, bits)| *bits),
    }
}

/// `_pg_numeric_scale(type, modifier)`, as PostgreSQL 17 defines it: 0 for an integer type, and a `numeric`'s scale from its modifier, none when it has none.
pub(crate) fn numeric_scale(type_oid: i64, modifier: i64) -> Option<i64> {
    match type_oid {
        NUMERIC_OID if modifier == NO_TYPE_MODIFIER => None,
        NUMERIC_OID => Some((modifier - VARHDRSZ) & NUMERIC_PRECISION_MASK),
        _ => INTEGER_TYPE_OIDS.contains(&type_oid).then_some(0),
    }
}

/// `_pg_datetime_precision(type, modifier)`, as PostgreSQL 17 defines it: 0 for a `date`, the places of a time or timestamp's seconds, 6 when it declares none, and of an interval's, from the low bits of its modifier.
pub(crate) fn datetime_precision(type_oid: i64, modifier: i64) -> Option<i64> {
    let declared: i64 = match type_oid {
        DATE_TYPE_OID => return Some(0),
        INTERVAL_TYPE_OID => match modifier & INTERVAL_PRECISION_MASK {
            _ if modifier < 0 => DEFAULT_SECOND_PLACES,
            INTERVAL_PRECISION_MASK => DEFAULT_SECOND_PLACES,
            places => places,
        },
        _ if TIME_TYPE_OIDS.contains(&type_oid) => match modifier < 0 {
            true => DEFAULT_SECOND_PLACES,
            false => modifier,
        },
        _ => return None,
    };
    Some(declared)
}

/// A function of no arguments answering `answer`.
fn constant(name: &str, answer: &'static str) -> ScalarUDF {
    create_udf(
        name,
        Vec::new(),
        DataType::Utf8,
        Volatility::Stable,
        Arc::new(move |_| Ok(ColumnarValue::Scalar(ScalarValue::from(answer)))),
    )
}

/// Each value of `relation`'s column `column`, by the row's `oid`.
fn by_oid(
    recorded: &BTreeMap<String, RecordedRelation>,
    relation: &str,
    column: &str,
) -> Result<BTreeMap<i64, String>, DataFusionError> {
    let relation: &RecordedRelation = recorded
        .get(relation)
        .ok_or_else(|| DataFusionError::Internal(format!("no recorded {relation}")))?;
    let (oid, column) = (place(relation, "oid")?, place(relation, column)?);
    Ok(relation
        .rows
        .iter()
        .filter_map(
            |row: &Vec<Option<String>>| match row.get(oid)?.as_deref()?.parse::<i64>() {
                Ok(oid) => Some((oid, row.get(column)?.clone()?)),
                Err(_) => None,
            },
        )
        .collect())
}

/// The position of `relation`'s column `name`.
fn place(relation: &RecordedRelation, name: &str) -> Result<usize, DataFusionError> {
    relation
        .columns
        .iter()
        .position(|(column, _): &(String, String)| column == name)
        .ok_or_else(|| DataFusionError::Internal(format!("the recorded catalog lacks {name}")))
}

/// Each recorded primary key's and unique constraint's definition, by the constraint's oid, as `pg_get_constraintdef` writes it, such as `PRIMARY KEY (oid)`; the system catalogs have no other kind.
pub(crate) fn constraint_definitions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<i64, String>, DataFusionError> {
    let (Some(constraints), Some(attributes)) =
        (recorded.get("pg_constraint"), recorded.get("pg_attribute"))
    else {
        return Ok(BTreeMap::new());
    };
    let (relation, number, name) = (
        place(attributes, "attrelid")?,
        place(attributes, "attnum")?,
        place(attributes, "attname")?,
    );
    let names: HashMap<(String, String), String> = attributes
        .rows
        .iter()
        .filter_map(|row: &Vec<Option<String>>| {
            Some((
                (row.get(relation)?.clone()?, row.get(number)?.clone()?),
                row.get(name)?.clone()?,
            ))
        })
        .collect();
    let (oid, kind, table, keys) = (
        place(constraints, "oid")?,
        place(constraints, "contype")?,
        place(constraints, "conrelid")?,
        place(constraints, "conkey")?,
    );
    let mut definitions: BTreeMap<i64, String> = BTreeMap::new();
    for row in &constraints.rows {
        let value = |index: usize| row.get(index).cloned().flatten();
        let (Some(constraint), Some(kind), Some(table), Some(keys)) =
            (value(oid), value(kind), value(table), value(keys))
        else {
            continue;
        };
        let written: &str = match kind.as_str() {
            "p" => "PRIMARY KEY",
            "u" => "UNIQUE",
            _ => continue,
        };
        let columns: Vec<String> = keys
            .trim_matches(['{', '}'])
            .split(',')
            .filter_map(|key: &str| names.get(&(table.clone(), key.to_string())))
            .map(|column: &String| quote_identifier(column))
            .collect();
        if let Ok(constraint) = constraint.parse::<i64>() {
            definitions.insert(constraint, format!("{written} ({})", columns.join(", ")));
        }
    }
    Ok(definitions)
}

/// The rows of `recorded`'s `relation`, each value of `columns` by its name.
fn rows_of<'a>(
    recorded: &'a BTreeMap<String, RecordedRelation>,
    relation: &str,
    columns: &[&str],
) -> Result<Vec<Vec<Option<&'a str>>>, DataFusionError> {
    let relation: &RecordedRelation = recorded
        .get(relation)
        .ok_or_else(|| DataFusionError::Internal(format!("no recorded {relation}")))?;
    let places: Vec<usize> = columns
        .iter()
        .map(|column: &&str| place(relation, column))
        .collect::<Result<_, _>>()?;
    Ok(relation
        .rows
        .iter()
        .map(|row: &Vec<Option<String>>| values_at(row, &places))
        .collect())
}

/// The values of `row` at `places`, in their order.
fn values_at<'a>(row: &'a [Option<String>], places: &[usize]) -> Vec<Option<&'a str>> {
    places
        .iter()
        .map(|index: &usize| row.get(*index).and_then(Option::as_deref))
        .collect()
}

/// Each recorded index, by its oid, as `pg_get_indexdef` writes it: whether it is unique, its name, its table's schema and name, its access method and its columns, each quoted where PostgreSQL would quote it. Every recorded index is one of plain columns with their default operator classes.
pub(crate) fn index_definitions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<i64, IndexColumns>, DataFusionError> {
    let names = |relation: &str,
                 key: &str,
                 name: &str|
     -> Result<BTreeMap<String, String>, DataFusionError> {
        Ok(rows_of(recorded, relation, &[key, name])?
            .into_iter()
            .filter_map(|row: Vec<Option<&str>>| {
                Some((
                    row.first().copied().flatten()?.to_string(),
                    row.get(1).copied().flatten()?.to_string(),
                ))
            })
            .collect())
    };
    let (schemas, methods) = (
        names("pg_namespace", "oid", "nspname")?,
        names("pg_am", "oid", "amname")?,
    );
    let relations: BTreeMap<String, (String, String, String)> = rows_of(
        recorded,
        "pg_class",
        &["oid", "relname", "relnamespace", "relam"],
    )?
    .into_iter()
    .filter_map(|row: Vec<Option<&str>>| {
        let [oid, name, schema, method] = row.as_slice() else {
            return None;
        };
        Some((
            (*oid)?.to_string(),
            (
                (*name)?.to_string(),
                (*schema)?.to_string(),
                (*method)?.to_string(),
            ),
        ))
    })
    .collect();
    let attributes: BTreeMap<(String, String), String> =
        rows_of(recorded, "pg_attribute", &["attrelid", "attnum", "attname"])?
            .into_iter()
            .filter_map(|row: Vec<Option<&str>>| {
                let [table, number, name] = row.as_slice() else {
                    return None;
                };
                Some((
                    ((*table)?.to_string(), (*number)?.to_string()),
                    (*name)?.to_string(),
                ))
            })
            .collect();
    let mut indexes: BTreeMap<i64, IndexColumns> = BTreeMap::new();
    for row in rows_of(
        recorded,
        "pg_index",
        &["indexrelid", "indrelid", "indisunique", "indkey"],
    )? {
        let [Some(index), Some(table), Some(unique), Some(keys)] = row.as_slice() else {
            continue;
        };
        let (Some((name, _, method)), Some((table_name, schema, _))) =
            (relations.get(*index), relations.get(*table))
        else {
            continue;
        };
        let Ok(oid) = index.parse::<i64>() else {
            continue;
        };
        indexes.insert(
            oid,
            IndexColumns {
                unique: *unique == RECORDED_TRUE,
                name: quote_identifier(name),
                schema: schemas.get(schema).cloned().unwrap_or_default(),
                table: quote_identifier(table_name),
                method: methods.get(method).cloned().unwrap_or_default(),
                columns: keys
                    .split_whitespace()
                    .map(|key: &str| index_column(&attributes, table, key))
                    .collect(),
            },
        );
    }
    Ok(indexes)
}

/// The quoted name of the column numbered `key` of the table at oid `table`, empty when there is none.
fn index_column(attributes: &BTreeMap<(String, String), String>, table: &str, key: &str) -> String {
    attributes
        .get(&(table.to_string(), key.to_string()))
        .map(|column: &String| quote_identifier(column))
        .unwrap_or_default()
}

/// Each recorded column's description, by its table's oid and its number, which `col_description` answers.
pub(crate) fn column_descriptions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<(i64, i64), String>, DataFusionError> {
    let class: String = PG_CLASS_OID.to_string();
    Ok(rows_of(
        recorded,
        "pg_description",
        &["objoid", "classoid", "objsubid", "description"],
    )?
    .into_iter()
    .filter_map(|row: Vec<Option<&str>>| {
        let [Some(object), Some(catalog), Some(part), Some(text)] = row.as_slice() else {
            return None;
        };
        if *catalog != class || *part == WHOLE_OBJECT {
            return None;
        }
        match (object.parse::<i64>(), part.parse::<i64>()) {
            (Ok(object), Ok(part)) => Some(((object, part), (*text).to_string())),
            _ => None,
        }
    })
    .collect())
}

/// The text `answer` gives each oid of `args`' first column, cast to a 64-bit integer; NULL for NULL.
fn mapped(
    args: &[ColumnarValue],
    answer: impl Fn(i64) -> Option<String>,
) -> Result<ColumnarValue, DataFusionError> {
    let oids: ArrayRef = cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Int64)?;
    let oids: &Int64Array = oids
        .as_any()
        .downcast_ref::<Int64Array>()
        .ok_or_else(|| expects("an oid function", "an oid"))?;
    let answers: StringArray = oids
        .iter()
        .map(|oid: Option<i64>| oid.and_then(&answer))
        .collect();
    Ok(ColumnarValue::Array(Arc::new(answers)))
}

/// The text `answer` gives each text of `args`' first column; NULL for NULL.
fn texts_mapped(
    args: &[ColumnarValue],
    function: &str,
    answer: impl Fn(&str) -> Option<String>,
) -> Result<ColumnarValue, DataFusionError> {
    let texts: ArrayRef = cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Utf8)?;
    let texts: &StringArray = texts
        .as_any()
        .downcast_ref::<StringArray>()
        .ok_or_else(|| expects(function, "text"))?;
    let answers: StringArray = texts
        .iter()
        .map(|text: Option<&str>| text.and_then(&answer))
        .collect();
    Ok(ColumnarValue::Array(Arc::new(answers)))
}

/// The error for a function `function` given other than `what`.
fn expects(function: &str, what: &str) -> DataFusionError {
    DataFusionError::Execution(format!("{function} expects {what}"))
}

/// A function `name` answering `answer` for every row whose arguments are not all NULL.
#[derive(Debug, Hash, PartialEq, Eq)]
struct Answering {
    name: &'static str,
    signature: Signature,
    answer: ScalarValue,
}

impl ScalarUDFImpl for Answering {
    fn name(&self) -> &str {
        self.name
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(self.answer.data_type())
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let null: ScalarValue = ScalarValue::try_from(self.answer.data_type())?;
        if args.number_rows == 0 {
            return Ok(ColumnarValue::Array(null.to_array_of_size(0)?));
        }
        let answers: Vec<ScalarValue> = (0..args.number_rows)
            .map(|row: usize| {
                if all_null(&columns, row) {
                    null.clone()
                } else {
                    self.answer.clone()
                }
            })
            .collect();
        Ok(ColumnarValue::Array(ScalarValue::iter_to_array(answers)?))
    }
}

/// `pg_get_expr(tree, relation [, pretty])`: NULL for a NULL tree; refused for any other, which only the recorded catalog's own relations hold and dev does not decompile.
#[derive(Debug, Hash, PartialEq, Eq)]
struct UnreadExpressions {
    signature: Signature,
}

impl ScalarUDFImpl for UnreadExpressions {
    fn name(&self) -> &str {
        "pg_get_expr"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let trees: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args[..1])?;
        if trees.iter().any(|tree| tree.null_count() < tree.len()) {
            return Err(refused(FEATURE_NOT_SUPPORTED, UNREAD_EXPRESSION.to_owned()));
        }
        Ok(ColumnarValue::Array(
            ScalarValue::Utf8(None).to_array_of_size(args.number_rows)?,
        ))
    }
}

/// A function `name` answering, for each oid in its first argument, its text in `answers`, or NULL.
#[derive(Debug, PartialEq, Eq, Hash)]
struct ByOid {
    name: &'static str,
    signature: Signature,
    answers: Arc<BTreeMap<i64, String>>,
}

impl ScalarUDFImpl for ByOid {
    fn name(&self) -> &str {
        self.name
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        mapped(&args.args, |oid: i64| self.answers.get(&oid).cloned())
    }
}

/// `pg_get_indexdef(index[, column, pretty])`: the `CREATE INDEX` statement of a recorded index, as `CREATE UNIQUE INDEX pg_class_oid_index ON pg_catalog.pg_class USING btree (oid)`, or the name of its column `column` when that is not 0, empty for a number that names none. A pretty definition leaves out `pg_catalog`, which is on the search path. NULL for an oid that is no recorded index.
#[derive(Debug, PartialEq, Eq, Hash)]
struct IndexDefinition {
    indexes: Arc<BTreeMap<i64, IndexColumns>>,
    signature: Signature,
}

impl ScalarUDFImpl for IndexDefinition {
    fn name(&self) -> &str {
        "pg_get_indexdef"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let integers = |column: &ArrayRef| -> Result<Int64Array, DataFusionError> {
            cast(column, &DataType::Int64)?
                .as_any()
                .downcast_ref::<Int64Array>()
                .cloned()
                .ok_or_else(|| expects("pg_get_indexdef", "an index oid"))
        };
        let oids: Int64Array = integers(&columns[0])?;
        let numbers: Option<Int64Array> = columns.get(1).map(integers).transpose()?;
        let pretty: Option<BooleanArray> = match columns.get(2) {
            Some(column) => cast(column, &DataType::Boolean)?
                .as_any()
                .downcast_ref::<BooleanArray>()
                .cloned(),
            None => None,
        };
        let written: StringArray = (0..args.number_rows)
            .map(|row: usize| {
                if oids.is_null(row) {
                    return None;
                }
                let index: &IndexColumns = self.indexes.get(&oids.value(row))?;
                let number: i64 = match &numbers {
                    Some(numbers) if numbers.is_null(row) => return None,
                    Some(numbers) => numbers.value(row),
                    None => 0,
                };
                let pretty: bool = pretty
                    .as_ref()
                    .is_some_and(|pretty: &BooleanArray| pretty.is_valid(row) && pretty.value(row));
                Some(index_definition(index, number, pretty))
            })
            .collect();
        Ok(ColumnarValue::Array(Arc::new(written)))
    }
}

/// What `pg_get_indexdef` writes for `index`: its `CREATE INDEX` statement for `number` 0, leaving out `pg_catalog`, which is on the search path, when `pretty`, and the name of its column `number` otherwise, empty for a number that names none, as a negative one does.
pub(crate) fn index_definition(index: &IndexColumns, number: i64, pretty: bool) -> String {
    if number != 0 {
        let column: Option<&String> = match usize::try_from(number - 1) {
            Ok(position) => index.columns.get(position),
            Err(_) => None,
        };
        return column.cloned().unwrap_or_default();
    }
    let table: String = if pretty && index.schema == PG_CATALOG {
        index.table.clone()
    } else {
        format!("{}.{}", quote_identifier(&index.schema), index.table)
    };
    format!(
        "CREATE {}INDEX {} ON {table} USING {} ({})",
        if index.unique { "UNIQUE " } else { "" },
        index.name,
        index.method,
        index.columns.join(", ")
    )
}

/// `array_to_string(array, delimiter [, null_string])` or, when `length`, `array_length(array, dimension)`, and DataFusion's other names for them, over an array the catalog holds as PostgreSQL's text, such as `datacl`, as PostgreSQL answers them, which psql's `\l` calls: its elements joined, each NULL left out or written as `null_string`, or the number of its elements in dimension 1, NULL for an empty array or another dimension; and over any other array as `original`, DataFusion's own.
#[derive(Debug, PartialEq, Eq, Hash)]
struct ArrayText {
    original: Arc<ScalarUDF>,
    length: bool,
    signature: Signature,
}

impl ScalarUDFImpl for ArrayText {
    fn name(&self) -> &str {
        self.original.name()
    }

    /// DataFusion's own names for `original`, so it answers under none of them: a session rebuilt from its functions registers each again, and one left under an alias would replace this one.
    fn aliases(&self) -> &[String] {
        self.original.aliases()
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>, DataFusionError> {
        if is_text(&arg_types[0]) {
            return Ok(vec![DataType::Utf8; arg_types.len()]);
        }
        self.original.coerce_types(arg_types)
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        match (is_text(&arg_types[0]), self.length) {
            (true, true) => Ok(DataType::Int32),
            (true, false) => Ok(DataType::Utf8),
            (false, _) => self.original.return_type(arg_types),
        }
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        if !is_text(&args.args[0].data_type()) {
            return self.original.invoke_with_args(args);
        }
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let texts: Vec<StringArray> = columns
            .iter()
            .map(
                |column: &ArrayRef| -> Result<StringArray, DataFusionError> {
                    cast(column, &DataType::Utf8)?
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .cloned()
                        .ok_or_else(|| expects(self.original.name(), "text"))
                },
            )
            .collect::<Result<_, _>>()?;
        if self.length {
            let lengths: Int32Array = (0..args.number_rows)
                .map(|row: usize| text_length(&texts, row))
                .collect();
            return Ok(ColumnarValue::Array(Arc::new(lengths)));
        }
        let joined: StringArray = (0..args.number_rows)
            .map(|row: usize| joined_text(&texts, row))
            .collect();
        Ok(ColumnarValue::Array(Arc::new(joined)))
    }
}

/// Whether `data_type` is text, as the catalog holds its arrays.
fn is_text(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
    )
}

/// The number of elements of the array at `row` of `texts`' first column in the dimension the second names, which a one-dimensional array has only for 1; NULL when it is empty or either is NULL.
fn text_length(texts: &[StringArray], row: usize) -> Option<i32> {
    let [array, dimension] = texts else {
        return None;
    };
    if array.is_null(row) || dimension.is_null(row) || dimension.value(row) != FIRST_DIMENSION {
        return None;
    }
    let count: usize = array_elements(Some(array.value(row))).len();
    (count > 0).then(|| i32::try_from(count).unwrap_or(i32::MAX))
}

/// The array at `row` of `texts`' first column joined by the second's delimiter, each NULL written as the third's text when there is one and left out otherwise; NULL when the array or delimiter is.
fn joined_text(texts: &[StringArray], row: usize) -> Option<String> {
    let [array, delimiter, rest @ ..] = texts else {
        return None;
    };
    if array.is_null(row) || delimiter.is_null(row) {
        return None;
    }
    let null_text: Option<&str> = rest
        .first()
        .filter(|nulls: &&StringArray| nulls.is_valid(row))
        .map(|nulls: &StringArray| nulls.value(row));
    let elements: Vec<String> = array_elements(Some(array.value(row)))
        .into_iter()
        .filter_map(|element: Option<String>| element.or_else(|| null_text.map(str::to_string)))
        .collect();
    Some(elements.join(delimiter.value(row)))
}

/// `array_lower(array, dimension)` or, when `upper`, `array_upper`: an array's first or last subscript in `dimension`, counting from 1, as PostgreSQL counts an array it did not make otherwise; NULL for a NULL or empty array, or a dimension it lacks, and DataFusion's lists have one.
#[derive(Debug, PartialEq, Eq, Hash)]
struct ArrayBound {
    name: &'static str,
    upper: bool,
    signature: Signature,
}

impl ScalarUDFImpl for ArrayBound {
    fn name(&self) -> &str {
        self.name
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Int32)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let dimensions: ArrayRef = cast(&columns[1], &DataType::Int64)?;
        let dimensions: &Int64Array = dimensions
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or_else(|| expects(self.name, "an integer dimension"))?;
        let bounds: Int32Array = (0..args.number_rows)
            .map(|row: usize| {
                if dimensions.is_null(row) {
                    return None;
                }
                let length: usize = dimension_length(&columns[0], row, dimensions.value(row))?;
                Some(if self.upper {
                    i32::try_from(length).unwrap_or(i32::MAX)
                } else {
                    1
                })
            })
            .collect();
        Ok(ColumnarValue::Array(Arc::new(bounds)))
    }
}

/// Whether every one of `columns` is NULL at `row`.
fn all_null(columns: &[ArrayRef], row: usize) -> bool {
    columns.iter().all(|column: &ArrayRef| column.is_null(row))
}

/// The length of dimension `dimension`, counted from 1, of the array at `row` of `lists`, read along each dimension's first element, as PostgreSQL's arrays are rectangular; none when it is NULL, empty, or has no such dimension.
fn dimension_length(lists: &ArrayRef, row: usize, dimension: i64) -> Option<usize> {
    if lists.is_null(row) || dimension < 1 {
        return None;
    }
    let mut elements: ArrayRef = list_at(lists, row)?;
    for _ in 1..dimension {
        if elements.is_empty() || elements.is_null(0) {
            return None;
        }
        elements = list_at(&elements, 0)?;
    }
    (!elements.is_empty()).then_some(elements.len())
}

/// The elements of the list at `row` of `lists`; none when `lists` holds no lists.
fn list_at(lists: &ArrayRef, row: usize) -> Option<ArrayRef> {
    match lists.data_type() {
        DataType::List(_) => Some(lists.as_list::<i32>().value(row)),
        DataType::LargeList(_) => Some(lists.as_list::<i64>().value(row)),
        DataType::FixedSizeList(_, _) => Some(lists.as_fixed_size_list().value(row)),
        _ => None,
    }
}

/// `parse_ident(text[, strict])`: a qualified identifier split into its names, as `'"Some".name'` into `{Some,name}`, each unquoted one lowercased and each quoted one kept with its doubled quotes made one. Text that is not an identifier is an error; when `strict` is false, text after the identifier is ignored.
#[derive(Debug, PartialEq, Eq, Hash)]
struct ParseIdent {
    signature: Signature,
}

impl ScalarUDFImpl for ParseIdent {
    fn name(&self) -> &str {
        "parse_ident"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::List(Arc::new(Field::new_list_field(
            DataType::Utf8,
            true,
        ))))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let texts: ArrayRef = cast(&columns[0], &DataType::Utf8)?;
        let texts: &StringArray = texts
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or_else(|| expects("parse_ident", "text"))?;
        let strict: Option<BooleanArray> = match columns.get(1) {
            Some(column) => cast(column, &DataType::Boolean)?
                .as_any()
                .downcast_ref::<BooleanArray>()
                .cloned(),
            None => None,
        };
        let mut names = ListBuilder::new(StringBuilder::new());
        for row in 0..args.number_rows {
            if texts.is_null(row) {
                names.append_null();
                continue;
            }
            let strict: bool = strict
                .as_ref()
                .is_none_or(|strict: &BooleanArray| strict.is_null(row) || strict.value(row));
            for name in identifier_names(texts.value(row), strict)? {
                names.values().append_value(name);
            }
            names.append(true);
        }
        Ok(ColumnarValue::Array(Arc::new(names.finish())))
    }
}

/// The names of the qualified identifier `text`, as `parse_ident` splits it.
fn identifier_names(text: &str, strict: bool) -> Result<Vec<String>, DataFusionError> {
    let invalid =
        || DataFusionError::Execution(format!("string is not a valid identifier: \"{text}\""));
    let mut names: Vec<String> = Vec::new();
    let mut rest = text.trim_start().chars().peekable();
    loop {
        let mut name: String = String::new();
        if rest.peek() == Some(&'"') {
            rest.next();
            loop {
                match rest.next() {
                    Some('"') if rest.peek() == Some(&'"') => {
                        rest.next();
                        name.push('"');
                    }
                    Some('"') => break,
                    Some(character) => name.push(character),
                    None => return Err(invalid()),
                }
            }
        } else {
            while let Some(&character) = rest.peek() {
                if character.is_alphanumeric() || character == '_' || character == '$' {
                    name.push(character.to_ascii_lowercase());
                    rest.next();
                } else {
                    break;
                }
            }
        }
        if name.is_empty() {
            return Err(invalid());
        }
        names.push(name);
        while rest
            .peek()
            .is_some_and(|character: &char| character.is_whitespace())
        {
            rest.next();
        }
        match rest.peek() {
            Some('.') => {
                rest.next();
                while rest
                    .peek()
                    .is_some_and(|character: &char| character.is_whitespace())
                {
                    rest.next();
                }
            }
            None => return Ok(names),
            Some(_) if strict => return Err(invalid()),
            Some(_) => return Ok(names),
        }
    }
}

/// A recorded relation that is a function returning rows, answered with its recorded rows.
#[derive(Debug)]
struct Recorded {
    relation: RecordedRelation,
}

impl TableFunctionImpl for Recorded {
    fn call_with_args(
        &self,
        _args: TableFunctionArgs,
    ) -> Result<Arc<dyn TableProvider>, DataFusionError> {
        Ok(Arc::new(MemTable::try_new(
            self.relation.batch.schema(),
            vec![vec![self.relation.batch.clone()]],
        )?))
    }
}

/// `series`, DataFusion's `generate_series` or `range`, taking PostgreSQL's 32-bit integer bounds, which it refuses, as the 64-bit integers it takes: DataFusion calls a table function with its arguments folded to literals before any rule could cast them, so a bound such as `array_upper(...)`, an `int4`, is widened here.
#[derive(Debug)]
struct WiderIntegers {
    series: Arc<dyn TableFunctionImpl>,
}

impl TableFunctionImpl for WiderIntegers {
    fn call_with_args(
        &self,
        args: TableFunctionArgs,
    ) -> Result<Arc<dyn TableProvider>, DataFusionError> {
        let widened: Vec<Expr> = args
            .exprs()
            .iter()
            .map(|expression: &Expr| match expression {
                Expr::Literal(ScalarValue::Int32(value), metadata) => {
                    Expr::Literal(ScalarValue::Int64(value.map(i64::from)), metadata.clone())
                }
                other => other.clone(),
            })
            .collect();
        self.series
            .call_with_args(TableFunctionArgs::new(&widened, args.session()))
    }
}
