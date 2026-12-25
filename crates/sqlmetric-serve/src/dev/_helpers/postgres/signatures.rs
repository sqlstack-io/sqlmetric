//! `pg_get_function_result(oid)` and `pg_get_function_arguments(oid)`, which psql's `\df` calls: each function's result and arguments as PostgreSQL 17 writes them, read from the recorded `pg_proc`, `pg_type` and `pg_aggregate`. The catalog is fixed at build time, so a form in it these cannot write is an error when dev starts rather than a NULL a client would show.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, Int64Array, StringArray, StringBuilder};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::DataType;
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::common::DataFusionError;
use datafusion::logical_expr::{ColumnarValue, Volatility, create_udf};
use datafusion::logical_expr::{ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature};
use datafusion::prelude::SessionContext;

use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::constants::{
    AGGREGATE, ARGUMENT_PREFIXES, BIT_OID, BOOL_OID, BPCHAR_NAME, BPCHAR_OID, IMPLICIT_CAST,
    INPUT_MODE, INT2_OID, INT4_OID, INT8_OID, INTERVAL_FIELDS, INTERVAL_FULL_PRECISION,
    INTERVAL_FULL_RANGE, INTERVAL_OID, INTERVAL_RANGE_SHIFT, JSONB_EMPTY_ARRAY, JSONB_EMPTY_OBJECT,
    JSONB_OID, NO_TYPE, NORMAL_AGGREGATE, NULL_ELEMENT, NUMERIC_FORMAT_BITS, NUMERIC_OID,
    NUMERIC_PRECISION_MASK, NUMERIC_PRECISION_SHIFT, NUMERIC_SCALE_MASK, NUMERIC_SCALE_SIGN,
    NUMERIC_SHORT, OUTPUT_MODE, PG_CATALOG, PLAIN_STORAGE, PROCEDURE, QUOTED_BIT_NAME,
    QUOTED_KEYWORDS, SCHEMA, SQL_TYPE_NAMES, TABLE_MODE, TEXT_ARRAY_OID, TEXT_OID, TIME_OID,
    TIMESTAMP_OID, TIMESTAMPTZ_OID, TIMETZ_OID, UNKNOWN_TYPE, VARBIT_OID, VARCHAR_OID, VARHDRSZ,
};
use crate::dev::models::RecordedRelation;

/// A `pg_type` row as `format_type` reads it.
#[derive(Debug)]
struct PgType {
    name: String,
    schema: Option<String>,
    element: i64,
    true_array: bool,
}

/// A function's arguments as `pg_proc` holds them: the input types, every type with its mode when some argument is not an input, the names, the defaults of the last `defaulted` inputs, already written, and, for an ordered-set aggregate, how many arguments come before `ORDER BY`.
struct Arguments {
    input: Vec<i64>,
    all: Vec<i64>,
    modes: Vec<String>,
    names: Vec<String>,
    defaults: Vec<String>,
    defaulted: usize,
    direct: Option<usize>,
}

/// Each function's result, none for a procedure, and arguments, by the function's oid.
type Signatures = HashMap<i64, (Option<String>, String)>;

/// Registers `pg_get_function_result`, `pg_get_function_arguments` and `format_type` on `session`, reading the `recorded` catalog. Each answers NULL for an oid that is not a recorded function, as PostgreSQL does, and `format_type` writes `???` for an oid that is not a recorded type.
pub(crate) fn register_signatures(
    session: &SessionContext,
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<(), DataFusionError> {
    let table = |name: &str| {
        recorded
            .get(name)
            .map(|relation: &RecordedRelation| &relation.batch)
            .ok_or_else(|| DataFusionError::Internal(format!("no recorded pg_catalog.{name}")))
    };
    let types: Arc<HashMap<i64, PgType>> =
        Arc::new(types(table("pg_type")?, table("pg_namespace")?)?);
    let signatures: Arc<Signatures> = Arc::new(signatures(
        table("pg_proc")?,
        &types,
        &ordered_aggregates(table("pg_aggregate")?)?,
    )?);
    session.register_udf(ScalarUDF::new_from_impl(FormatType {
        types: Arc::clone(&types),
        signature: Signature::any(2, Volatility::Stable),
    }));
    for (function, result) in [
        ("pg_get_function_result", true),
        ("pg_get_function_arguments", false),
    ] {
        let signatures: Arc<Signatures> = Arc::clone(&signatures);
        session.register_udf(create_udf(
            function,
            vec![DataType::Int64],
            DataType::Utf8,
            Volatility::Immutable,
            Arc::new(move |args: &[ColumnarValue]| {
                let oids: ArrayRef =
                    cast(&ColumnarValue::values_to_arrays(args)?[0], &DataType::Int64)?;
                let oids: &Int64Array =
                    oids.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
                        DataFusionError::Internal(format!("{function} expects an oid"))
                    })?;
                let mut texts: StringBuilder = StringBuilder::new();
                for oid in oids {
                    match oid.and_then(|oid: i64| signatures.get(&oid)) {
                        Some((returns, _)) if result => texts.append_option(returns.as_deref()),
                        Some((_, arguments)) => texts.append_value(arguments),
                        None => texts.append_null(),
                    }
                }
                Ok(ColumnarValue::Array(Arc::new(texts.finish())))
            }),
        ));
    }
    Ok(())
}

/// Every function of `functions`, the recorded `pg_proc`, with its result and arguments, as `pg_get_function_result` and `pg_get_function_arguments` write them with `types`; `ordered` holds how many direct arguments each ordered-set aggregate takes.
fn signatures(
    functions: &RecordBatch,
    types: &HashMap<i64, PgType>,
    ordered: &HashMap<i64, usize>,
) -> Result<Signatures, DataFusionError> {
    let mut signatures: Signatures = HashMap::new();
    for batch in [functions] {
        let [
            oid,
            kind,
            returns,
            set,
            input,
            all,
            modes,
            names,
            defaults,
            defaulted,
        ] = texts(
            batch,
            "pg_proc",
            [
                "oid",
                "prokind",
                "prorettype",
                "proretset",
                "proargtypes",
                "proallargtypes",
                "proargmodes",
                "proargnames",
                "proargdefaults",
                "pronargdefaults",
            ],
        )?;
        for row in 0..batch.num_rows() {
            let Some(oid) = number(&oid, row)? else {
                continue;
            };
            let kind: Option<&str> = text(&kind, row);
            let result: Option<String> = if kind == Some(PROCEDURE) {
                None
            } else {
                let returns: String = format_type(types, number(&returns, row)?.unwrap_or(0));
                Some(if flag(&set, row)? {
                    format!("SETOF {returns}")
                } else {
                    returns
                })
            };
            let direct: Option<usize> = match kind {
                Some(AGGREGATE) => ordered.get(&oid).copied(),
                _ => None,
            };
            let arguments: Arguments = Arguments {
                input: oids(text(&input, row).unwrap_or_default().split_whitespace())?,
                all: oids(list(text(&all, row)).iter().map(String::as_str))?,
                modes: list(text(&modes, row)),
                names: list(text(&names, row)),
                defaults: expressions(types, text(&defaults, row).unwrap_or_default())?,
                defaulted: usize::try_from(number(&defaulted, row)?.unwrap_or(0))
                    .map_err(|error| unreadable(&format!("pronargdefaults: {error}")))?,
                direct,
            };
            signatures.insert(oid, (result, written(types, &arguments)?));
        }
    }
    Ok(signatures)
}

/// Each row of `rows`, the recorded `pg_type`, by its oid, with the name of its schema in `namespaces`, the recorded `pg_namespace`, when the default `search_path` does not find it, so `format_type` qualifies it as PostgreSQL does.
fn types(
    rows: &RecordBatch,
    namespaces: &RecordBatch,
) -> Result<HashMap<i64, PgType>, DataFusionError> {
    let [namespace_oid, namespace_name] = texts(namespaces, "pg_namespace", ["oid", "nspname"])?;
    let mut schemas: HashMap<i64, String> = HashMap::new();
    for row in 0..namespaces.num_rows() {
        if let (Some(oid), Some(name)) = (number(&namespace_oid, row)?, text(&namespace_name, row))
            && name != PG_CATALOG
            && name != SCHEMA
        {
            schemas.insert(oid, name.to_string());
        }
    }
    let mut types: HashMap<i64, PgType> = HashMap::new();
    for batch in [rows] {
        let [oid, name, element, storage, namespace] = texts(
            batch,
            "pg_type",
            ["oid", "typname", "typelem", "typstorage", "typnamespace"],
        )?;
        for row in 0..batch.num_rows() {
            if let (Some(oid), Some(name)) = (number(&oid, row)?, text(&name, row)) {
                types.insert(
                    oid,
                    PgType {
                        name: name.to_string(),
                        schema: number(&namespace, row)?.and_then(|oid| schemas.get(&oid).cloned()),
                        element: number(&element, row)?.unwrap_or(0),
                        true_array: text(&storage, row) != Some(PLAIN_STORAGE),
                    },
                );
            }
        }
    }
    Ok(types)
}

/// How many direct arguments each ordered-set and hypothetical-set aggregate of `aggregates`, the recorded `pg_aggregate`, takes, by its function's oid.
fn ordered_aggregates(aggregates: &RecordBatch) -> Result<HashMap<i64, usize>, DataFusionError> {
    let mut ordered: HashMap<i64, usize> = HashMap::new();
    for batch in [aggregates] {
        let [function, kind, direct] = texts(
            batch,
            "pg_aggregate",
            ["aggfnoid", "aggkind", "aggnumdirectargs"],
        )?;
        for row in 0..batch.num_rows() {
            if let (Some(function), Some(direct)) = (number(&function, row)?, number(&direct, row)?)
                && text(&kind, row) != Some(NORMAL_AGGREGATE)
            {
                let direct: usize = usize::try_from(direct)
                    .map_err(|error| unreadable(&format!("aggnumdirectargs: {error}")))?;
                ordered.insert(function, direct);
            }
        }
    }
    Ok(ordered)
}

/// `arguments` as `pg_get_function_arguments` writes them: each with its mode, its name, quoted where PostgreSQL would quote it, its type and, for the last `defaulted` inputs, its default; an ordered-set aggregate's direct arguments come before `ORDER BY` and the ones it aggregates, its last repeated when it aggregates none, which is how PostgreSQL writes a hypothetical-set aggregate's variadic argument.
fn written(types: &HashMap<i64, PgType>, arguments: &Arguments) -> Result<String, DataFusionError> {
    let all: &[i64] = if arguments.all.is_empty() {
        &arguments.input
    } else {
        &arguments.all
    };
    let lacking: usize = arguments
        .input
        .len()
        .checked_sub(arguments.defaulted)
        .ok_or_else(|| unreadable("pronargdefaults exceeds the input arguments"))?;
    let mut defaults = arguments.defaults.iter();
    let mut inputs: usize = 0;
    let mut written: Vec<String> = Vec::new();
    for (position, oid) in all.iter().enumerate() {
        let mode: &str = arguments
            .modes
            .get(position)
            .map_or(INPUT_MODE, String::as_str);
        if mode == TABLE_MODE {
            continue;
        }
        let (_, prefix) = ARGUMENT_PREFIXES
            .iter()
            .find(|(known, _)| *known == mode)
            .ok_or_else(|| unreadable(&format!("argument mode {mode}")))?;
        let mut argument: String = (*prefix).to_string();
        if let Some(name) = arguments
            .names
            .get(position)
            .filter(|name| !name.is_empty())
        {
            argument.push_str(&quote_identifier(name));
            argument.push(' ');
        }
        argument.push_str(&format_type(types, *oid));
        if mode != OUTPUT_MODE {
            inputs += 1;
            if inputs > lacking {
                let default: &String = defaults
                    .next()
                    .ok_or_else(|| unreadable("fewer defaults than pronargdefaults"))?;
                argument.push_str(" DEFAULT ");
                argument.push_str(default);
            }
        }
        written.push(argument);
    }
    let Some(direct) = arguments.direct.filter(|direct| *direct <= written.len()) else {
        return Ok(written.join(", "));
    };
    let (before, mut after) = written.split_at(direct);
    if after.is_empty() {
        after = &written[written.len().saturating_sub(1)..];
    }
    let space: &str = if before.is_empty() { "" } else { " " };
    Ok(format!(
        "{}{space}ORDER BY {}",
        before.join(", "),
        after.join(", ")
    ))
}

/// `format_type(oid, modifier)` over the recorded catalog's types, read once, as the `format_type` registered on DataFusion writes it; `???` for every oid when the recorded catalog cannot be read.
pub(crate) fn written_type(oid: i64, modifier: Option<i64>) -> String {
    static TYPES: std::sync::OnceLock<HashMap<i64, PgType>> = std::sync::OnceLock::new();
    let types: &HashMap<i64, PgType> = TYPES.get_or_init(|| {
        let Ok(recorded) = recorded_catalog() else {
            return HashMap::new();
        };
        match (recorded.get("pg_type"), recorded.get("pg_namespace")) {
            (Some(rows), Some(namespaces)) => {
                types(&rows.batch, &namespaces.batch).unwrap_or_default()
            }
            _ => HashMap::new(),
        }
    });
    match modifier {
        Some(modifier) => format_type_modified(types, oid, modifier),
        None => format_type(types, oid),
    }
}

/// The type `oid` as `format_type` writes it: by its SQL name where it has one, an array, a type with an element type that is not stored inline, as its element type followed by `[]`, and anything else by its `typname`, quoted where PostgreSQL would quote it.
fn format_type(types: &HashMap<i64, PgType>, oid: i64) -> String {
    if oid == 0 {
        return NO_TYPE.to_string();
    }
    if let Some((_, name)) = SQL_TYPE_NAMES.iter().find(|(known, _)| *known == oid) {
        return (*name).to_string();
    }
    match types.get(&oid) {
        Some(found) if found.true_array && found.element != 0 => {
            format!("{}[]", format_type(types, found.element))
        }
        Some(found) => match &found.schema {
            Some(schema) => format!(
                "{}.{}",
                quote_identifier(schema),
                quote_identifier(&found.name)
            ),
            None => quote_identifier(&found.name),
        },
        None => UNKNOWN_TYPE.to_string(),
    }
}

/// The type `oid` as `format_type` writes it with the type modifier `modifier`, such as `character varying(20)` for 1043 and 24, or `numeric(10,2)`; a type without one, or a modifier of -1, is written by its name alone, except that PostgreSQL writes `character` given -1 as `bpchar` and `bit` as `"bit"`.
fn format_type_modified(types: &HashMap<i64, PgType>, oid: i64, modifier: i64) -> String {
    if let Some(found) = types.get(&oid)
        && found.true_array
        && found.element != 0
    {
        return format!("{}[]", format_type_modified(types, found.element, modifier));
    }
    if oid == BPCHAR_OID && modifier < 0 {
        return BPCHAR_NAME.to_string();
    }
    if oid == BIT_OID && modifier < 0 {
        return QUOTED_BIT_NAME.to_string();
    }
    let name: String = format_type(types, oid);
    let written: Option<String> = match oid {
        BPCHAR_OID | VARCHAR_OID if modifier >= VARHDRSZ => Some((modifier - VARHDRSZ).to_string()),
        NUMERIC_OID if modifier >= VARHDRSZ => {
            let packed: i64 = modifier - VARHDRSZ;
            Some(format!(
                "{},{}",
                (packed >> NUMERIC_PRECISION_SHIFT) & NUMERIC_PRECISION_MASK,
                ((packed & NUMERIC_SCALE_MASK) ^ NUMERIC_SCALE_SIGN) - NUMERIC_SCALE_SIGN
            ))
        }
        INTERVAL_OID if modifier >= 0 => return interval_type(modifier),
        BIT_OID | VARBIT_OID | TIME_OID | TIMESTAMP_OID | TIMESTAMPTZ_OID | TIMETZ_OID
            if modifier >= 0 =>
        {
            Some(modifier.to_string())
        }
        _ => None,
    };
    match (written, name.split_once(' ')) {
        (None, _) => name,
        (Some(written), Some((first, rest)))
            if matches!(oid, TIME_OID | TIMESTAMP_OID | TIMESTAMPTZ_OID | TIMETZ_OID) =>
        {
            format!("{first}({written}) {rest}")
        }
        (Some(written), _) => format!("{name}({written})"),
    }
}

/// `interval` as `format_type` writes it with the type modifier `modifier`: the fields it names, such as `interval day to second`, then its precision, such as `interval(0)`, when it gives one.
fn interval_type(modifier: i64) -> String {
    let range: i64 = (modifier >> INTERVAL_RANGE_SHIFT) & INTERVAL_FULL_RANGE;
    let precision: i64 = modifier & INTERVAL_FULL_PRECISION;
    let fields: &str = INTERVAL_FIELDS
        .iter()
        .find(|(bits, _)| *bits == range)
        .map_or("", |(_, fields)| *fields);
    if precision == INTERVAL_FULL_PRECISION {
        format!("interval{fields}")
    } else {
        format!("interval{fields}({precision})")
    }
}

/// `format_type(oid, modifier)`: a type's name as PostgreSQL writes it, with its modifier when one is given; NULL for a NULL oid.
#[derive(Debug)]
struct FormatType {
    types: Arc<HashMap<i64, PgType>>,
    signature: Signature,
}

impl PartialEq for FormatType {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.types, &other.types)
    }
}

impl Eq for FormatType {}

impl std::hash::Hash for FormatType {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.types).hash(state);
    }
}

impl ScalarUDFImpl for FormatType {
    fn name(&self) -> &str {
        "format_type"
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
                .ok_or_else(|| DataFusionError::Internal("format_type expects oids".to_string()))
        };
        let (oids, modifiers) = (integers(&columns[0])?, integers(&columns[1])?);
        let written: StringArray = (0..args.number_rows)
            .map(|row: usize| {
                oids.is_valid(row).then(|| {
                    let oid: i64 = oids.value(row);
                    if modifiers.is_valid(row) {
                        format_type_modified(&self.types, oid, modifiers.value(row))
                    } else {
                        format_type(&self.types, oid)
                    }
                })
            })
            .collect();
        Ok(ColumnarValue::Array(Arc::new(written)))
    }
}

/// `identifier` as `quote_identifier` writes it: bare when it is lowercase letters, digits and underscores, starts with a letter or an underscore, and is no keyword PostgreSQL reserves in any context, and otherwise double-quoted.
pub(crate) fn quote_identifier(identifier: &str) -> String {
    let bare: bool = identifier
        .chars()
        .next()
        .is_some_and(|first: char| first.is_ascii_lowercase() || first == '_')
        && identifier
            .chars()
            .all(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !QUOTED_KEYWORDS.contains(&identifier);
    if bare {
        identifier.to_string()
    } else {
        format!("\"{}\"", identifier.replace('"', "\"\""))
    }
}

/// The items of `written`, a one-dimensional array as PostgreSQL writes it, such as `{a,"b c"}`, each unquoted; an unquoted `NULL` is `NULL`. Nothing is none.
fn list(written: Option<&str>) -> Vec<String> {
    array_elements(written)
        .into_iter()
        .map(|element: Option<String>| element.unwrap_or_else(|| NULL_ELEMENT.to_string()))
        .collect()
}

/// The elements of `written`, a one-dimensional array as PostgreSQL writes it, such as `{a,"b c",NULL}`, each unquoted, and none for an unquoted `NULL`. Nothing, or an empty array, has none.
pub(crate) fn array_elements(written: Option<&str>) -> Vec<Option<String>> {
    let Some(items) = written
        .and_then(|written: &str| written.strip_prefix('{')?.strip_suffix('}'))
        .filter(|items: &&str| !items.is_empty())
    else {
        return Vec::new();
    };
    let mut found: Vec<Option<String>> = Vec::new();
    let mut item: String = String::new();
    let (mut quoted, mut escaped, mut was_quoted) = (false, false, false);
    for character in items.chars() {
        match character {
            _ if escaped => {
                item.push(character);
                escaped = false;
            }
            '\\' if quoted => escaped = true,
            '"' => {
                quoted = !quoted;
                was_quoted = true;
            }
            ',' if !quoted => {
                found.push(element(std::mem::take(&mut item), was_quoted));
                was_quoted = false;
            }
            _ => item.push(character),
        }
    }
    found.push(element(item, was_quoted));
    found
}

/// An array element written as `item`: none when it is an unquoted `NULL`.
fn element(item: String, quoted: bool) -> Option<String> {
    (quoted || !item.eq_ignore_ascii_case(NULL_ELEMENT)).then_some(item)
}

/// The oids in `written`, each a number.
fn oids<'a>(written: impl Iterator<Item = &'a str>) -> Result<Vec<i64>, DataFusionError> {
    let mut oids: Vec<i64> = Vec::new();
    for oid in written {
        oids.push(parse(oid)?);
    }
    Ok(oids)
}

/// Each expression in `tree`, a `pg_node_tree` list such as `({CONST ...} {FUNCEXPR ...})`, as PostgreSQL deparses it.
fn expressions(types: &HashMap<i64, PgType>, tree: &str) -> Result<Vec<String>, DataFusionError> {
    let mut found: Vec<String> = Vec::new();
    let mut depth: usize = 0;
    let mut start: usize = 0;
    for (position, c) in tree.char_indices() {
        match c {
            '{' => {
                if depth == 0 {
                    start = position + 1;
                }
                depth += 1;
            }
            '}' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| unreadable(&format!("unbalanced node tree {tree}")))?;
                if depth == 0 {
                    found.push(expression(types, &tree[start..position])?);
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

/// One `pg_node_tree` node, without its braces, as PostgreSQL 17's `get_const_expr` deparses it: a boolean, a non-negative integer and a non-negative numeric with a decimal point bare, any other constant quoted and labelled with its type, and an implicit cast as the expression it casts.
fn expression(types: &HashMap<i64, PgType>, node: &str) -> Result<String, DataFusionError> {
    let cannot = || unreadable(&format!("default {node}"));
    if let Some(call) = node.strip_prefix("FUNCEXPR ") {
        if field(call, "funcformat")? != IMPLICIT_CAST {
            return Err(cannot());
        }
        let start: usize = call.find(":args (").ok_or_else(cannot)? + ":args (".len();
        let end: usize = call.rfind(')').ok_or_else(cannot)?;
        let arguments: &str = call.get(start..end).ok_or_else(cannot)?;
        return expressions(types, arguments)?
            .into_iter()
            .next()
            .ok_or_else(cannot);
    }
    let constant: &str = node.strip_prefix("CONST ").ok_or_else(cannot)?;
    let oid: i64 = parse(field(constant, "consttype")?)?;
    let label: String = format_type(types, oid);
    if parse::<bool>(field(constant, "constisnull")?)? {
        return Ok(format!("NULL::{label}"));
    }
    let start: usize = constant.rfind('[').ok_or_else(cannot)? + 1;
    let end: usize = constant.rfind(']').ok_or_else(cannot)?;
    let mut bytes: Vec<u8> = Vec::new();
    for byte in constant
        .get(start..end)
        .ok_or_else(cannot)?
        .split_whitespace()
    {
        bytes.push(parse::<i8>(byte)?.cast_unsigned());
    }
    match oid {
        BOOL_OID => Ok((*bytes.first().ok_or_else(cannot)? != 0).to_string()),
        INT2_OID | INT4_OID | INT8_OID => {
            let (width, bits): (usize, u32) = match oid {
                INT2_OID => (2, 16),
                INT4_OID => (4, 32),
                _ => (8, 64),
            };
            let mut value: [u8; 8] = [0; 8];
            value[..width].copy_from_slice(bytes.get(..width).ok_or_else(cannot)?);
            let shift: u32 = 64 - bits;
            let number: i64 = (i64::from_le_bytes(value) << shift) >> shift;
            Ok(if oid == INT4_OID && number >= 0 {
                number.to_string()
            } else {
                format!("'{number}'::{label}")
            })
        }
        TEXT_OID => {
            let text: &str = std::str::from_utf8(varlena(&bytes)?)
                .map_err(|error| unreadable(&format!("text default: {error}")))?;
            Ok(format!("'{}'::{label}", text.replace('\'', "''")))
        }
        TEXT_ARRAY_OID if little_endian(varlena(&bytes)?)? == 0 => Ok(format!("'{{}}'::{label}")),
        JSONB_OID => match little_endian(varlena(&bytes)?)? {
            JSONB_EMPTY_OBJECT => Ok(format!("'{{}}'::{label}")),
            JSONB_EMPTY_ARRAY => Ok(format!("'[]'::{label}")),
            _ => Err(cannot()),
        },
        NUMERIC_OID => {
            let shown: String = short_numeric(varlena(&bytes)?)?;
            Ok(if shown.contains('.') && !shown.starts_with('-') {
                shown
            } else {
                format!("'{shown}'::{label}")
            })
        }
        _ => Err(cannot()),
    }
}

/// The value `name` holds in `node`, written `:name value`.
fn field<'a>(node: &'a str, name: &str) -> Result<&'a str, DataFusionError> {
    let key: String = format!(":{name} ");
    node.find(&key)
        .and_then(|found: usize| node[found + key.len()..].split_whitespace().next())
        .ok_or_else(|| unreadable(&format!("{name} in {node}")))
}

/// The data of a varlena datum, after its one- or four-byte length header, each counted in its length.
fn varlena(bytes: &[u8]) -> Result<&[u8], DataFusionError> {
    let short: bool = bytes.first().is_some_and(|first: &u8| first & 1 == 1);
    let range: std::ops::Range<usize> = if short {
        1..usize::from(bytes[0] >> 1)
    } else {
        let length: usize = usize::try_from(little_endian(bytes)? >> 2)
            .map_err(|error| unreadable(&format!("varlena length: {error}")))?;
        4..length
    };
    bytes
        .get(range)
        .ok_or_else(|| unreadable("a varlena shorter than its length"))
}

/// The first four bytes of `bytes`, as a little-endian number.
fn little_endian(bytes: &[u8]) -> Result<u32, DataFusionError> {
    let four: &[u8; 4] = bytes
        .first_chunk::<4>()
        .ok_or_else(|| unreadable("a datum shorter than four bytes"))?;
    Ok(u32::from_le_bytes(*four))
}

/// A numeric in PostgreSQL's short on-disk format, as its text: base-10,000 digits from `weight`, signed, with `dscale` decimals.
fn short_numeric(data: &[u8]) -> Result<String, DataFusionError> {
    let (header, rest) = data
        .split_first_chunk::<2>()
        .ok_or_else(|| unreadable("a numeric without its header"))?;
    let header: u16 = u16::from_le_bytes(*header);
    if header & NUMERIC_FORMAT_BITS != NUMERIC_SHORT {
        return Err(unreadable("a numeric not in the short format"));
    }
    let negative: bool = header & 0x2000 != 0;
    let scale: u16 = (header >> 7) & 0x3F;
    let weight: i32 = i32::from(header & 0x3F) - if header & 0x40 != 0 { 0x40 } else { 0 };
    let digits: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair: &[u8; 2]| u16::from_le_bytes(*pair))
        .collect();
    let whole: String = (0..=weight.max(0))
        .rev()
        .map(|position: i32| format!("{:04}", digit(&digits, weight - position)))
        .collect::<String>();
    let whole: &str = whole.trim_start_matches('0');
    let whole: &str = if whole.is_empty() { "0" } else { whole };
    let fraction: String = (1..=i32::from(scale.div_ceil(4)))
        .map(|position: i32| format!("{:04}", digit(&digits, weight + position)))
        .collect::<String>();
    let sign: &str = if negative { "-" } else { "" };
    Ok(match fraction.get(..usize::from(scale)) {
        Some("") | None => format!("{sign}{whole}"),
        Some(fraction) => format!("{sign}{whole}.{fraction}"),
    })
}

/// The base-10,000 digit at `index` among `digits`, 0 outside them.
fn digit(digits: &[u16], index: i32) -> u16 {
    match usize::try_from(index) {
        Ok(index) => digits.get(index).copied().unwrap_or(0),
        Err(_) => 0,
    }
}

/// `names` of `batch`, a batch of the recorded `table`, each cast to text.
fn texts<const N: usize>(
    batch: &RecordBatch,
    table: &str,
    names: [&str; N],
) -> Result<[StringArray; N], DataFusionError> {
    let mut columns: Vec<StringArray> = Vec::with_capacity(N);
    for name in names {
        let column: &ArrayRef = batch
            .column_by_name(name)
            .ok_or_else(|| DataFusionError::Internal(format!("pg_catalog.{table} lacks {name}")))?;
        let column: ArrayRef = cast(column, &DataType::Utf8)?;
        columns.push(
            column
                .as_any()
                .downcast_ref::<StringArray>()
                .cloned()
                .ok_or_else(|| DataFusionError::Internal(format!("{table}.{name} is not text")))?,
        );
    }
    columns
        .try_into()
        .map_err(|_| DataFusionError::Internal(format!("pg_catalog.{table} lacks a column")))
}

fn text(column: &StringArray, row: usize) -> Option<&str> {
    column.is_valid(row).then(|| column.value(row))
}

fn number(column: &StringArray, row: usize) -> Result<Option<i64>, DataFusionError> {
    text(column, row).map(parse::<i64>).transpose()
}

fn flag(column: &StringArray, row: usize) -> Result<bool, DataFusionError> {
    Ok(text(column, row)
        .map(parse::<bool>)
        .transpose()?
        .unwrap_or(false))
}

fn parse<T: std::str::FromStr>(written: &str) -> Result<T, DataFusionError>
where
    T::Err: std::fmt::Display,
{
    written
        .parse::<T>()
        .map_err(|error| unreadable(&format!("{written:?}: {error}")))
}

/// The error for a recorded catalog form these functions cannot read.
fn unreadable(what: &str) -> DataFusionError {
    DataFusionError::Internal(format!(
        "the recorded pg_catalog holds what pg_get_function_arguments cannot write: {what}"
    ))
}
