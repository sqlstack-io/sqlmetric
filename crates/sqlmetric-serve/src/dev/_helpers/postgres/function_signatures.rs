//! `pg_get_function_result(oid)` and `pg_get_function_arguments(oid)`, which psql's `\df` calls: each function's result and arguments as PostgreSQL 17 writes them, read from the recorded `pg_proc`, `pg_type` and `pg_aggregate`. The catalog is fixed at build time, so a form in it these cannot write refuses every call rather than answering a NULL a client would show.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::_helpers::postgres::signatures::{
    RecordedType, format_type, number, quote_identifier, recorded_types, values,
};
use crate::dev::constants::{
    AGGREGATE, ARGUMENT_PREFIXES, BOOL_OID, IMPLICIT_CAST, INPUT_MODE, INT2_OID, INT4_OID,
    INT8_OID, JSONB_EMPTY_ARRAY, JSONB_EMPTY_OBJECT, JSONB_OID, NORMAL_AGGREGATE, NULL_ELEMENT,
    NUMERIC_FORMAT_BITS, NUMERIC_OID, NUMERIC_SHORT, OUTPUT_MODE, PROCEDURE, RECORDED_TRUE,
    TABLE_MODE, TEXT_ARRAY_OID, TEXT_OID,
};
use crate::dev::models::RecordedRelation;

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
pub(crate) type Signatures = HashMap<i64, (Option<String>, String)>;

/// Every recorded function's result and arguments, read once; the reason when the recorded catalog cannot be read or holds a form they cannot be written from.
pub(crate) fn recorded_signatures() -> Result<&'static Signatures, &'static str> {
    static SIGNATURES: OnceLock<Result<Signatures, String>> = OnceLock::new();
    SIGNATURES
        .get_or_init(|| {
            let recorded: Arc<BTreeMap<String, RecordedRelation>> = recorded_catalog()?;
            let table = |name: &str| {
                recorded
                    .get(name)
                    .ok_or_else(|| format!("no recorded pg_catalog.{name}"))
            };
            signatures(
                table("pg_proc")?,
                recorded_types(),
                &ordered_aggregates(table("pg_aggregate")?)?,
            )
        })
        .as_ref()
        .map_err(String::as_str)
}

/// Every function of `functions`, the recorded `pg_proc`, with its result and arguments, as `pg_get_function_result` and `pg_get_function_arguments` write them with `types`; `ordered` holds how many direct arguments each ordered-set aggregate takes.
fn signatures(
    functions: &RecordedRelation,
    types: &HashMap<i64, RecordedType>,
    ordered: &HashMap<i64, usize>,
) -> Result<Signatures, String> {
    let mut signatures: Signatures = HashMap::new();
    for row in &functions.rows {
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
        ] = values(
            functions,
            row,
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
        );
        let Some(oid) = number(oid) else {
            continue;
        };
        let result: Option<String> = (kind != Some(PROCEDURE)).then(|| {
            let returns: String = format_type(types, number(returns).unwrap_or(0));
            match set == Some(RECORDED_TRUE) {
                true => format!("SETOF {returns}"),
                false => returns,
            }
        });
        let arguments: Arguments = Arguments {
            input: oids(input.unwrap_or_default().split_whitespace())?,
            all: oids(list(all).iter().map(String::as_str))?,
            modes: list(modes),
            names: list(names),
            defaults: expressions(types, defaults.unwrap_or_default())?,
            defaulted: usize::try_from(number(defaulted).unwrap_or(0))
                .map_err(|error| unreadable(&format!("pronargdefaults: {error}")))?,
            direct: match kind {
                Some(AGGREGATE) => ordered.get(&oid).copied(),
                _ => None,
            },
        };
        signatures.insert(oid, (result, written(types, &arguments)?));
    }
    Ok(signatures)
}

/// How many direct arguments each ordered-set and hypothetical-set aggregate of `aggregates`, the recorded `pg_aggregate`, takes, by its function's oid.
fn ordered_aggregates(aggregates: &RecordedRelation) -> Result<HashMap<i64, usize>, String> {
    let mut ordered: HashMap<i64, usize> = HashMap::new();
    for row in &aggregates.rows {
        let [function, kind, direct] =
            values(aggregates, row, ["aggfnoid", "aggkind", "aggnumdirectargs"]);
        if let (Some(function), Some(direct)) = (number(function), number(direct))
            && kind != Some(NORMAL_AGGREGATE)
        {
            let direct: usize = usize::try_from(direct)
                .map_err(|error| unreadable(&format!("aggnumdirectargs: {error}")))?;
            ordered.insert(function, direct);
        }
    }
    Ok(ordered)
}

/// `arguments` as `pg_get_function_arguments` writes them: each with its mode, its name, quoted where PostgreSQL would quote it, its type and, for the last `defaulted` inputs, its default; an ordered-set aggregate's direct arguments come before `ORDER BY` and the ones it aggregates, its last repeated when it aggregates none, which is how PostgreSQL writes a hypothetical-set aggregate's variadic argument.
fn written(types: &HashMap<i64, RecordedType>, arguments: &Arguments) -> Result<String, String> {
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

/// The items of `written`, a one-dimensional array as PostgreSQL writes it, such as `{a,"b c"}`, each unquoted; an unquoted `NULL` is `NULL`. Nothing is none.
fn list(written: Option<&str>) -> Vec<String> {
    array_elements(written)
        .into_iter()
        .map(|element: Option<String>| element.unwrap_or_else(|| NULL_ELEMENT.to_string()))
        .collect()
}

/// The elements of `written`, a one-dimensional array as PostgreSQL writes it, such as `{a,"b c",NULL}`, each unquoted, and none for an unquoted `NULL`. Nothing, or an empty array, has none.
fn array_elements(written: Option<&str>) -> Vec<Option<String>> {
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
fn oids<'a>(written: impl Iterator<Item = &'a str>) -> Result<Vec<i64>, String> {
    let mut oids: Vec<i64> = Vec::new();
    for oid in written {
        oids.push(parse(oid)?);
    }
    Ok(oids)
}

/// Each expression in `tree`, a `pg_node_tree` list such as `({CONST ...} {FUNCEXPR ...})`, as PostgreSQL deparses it.
fn expressions(types: &HashMap<i64, RecordedType>, tree: &str) -> Result<Vec<String>, String> {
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
fn expression(types: &HashMap<i64, RecordedType>, node: &str) -> Result<String, String> {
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
fn field<'a>(node: &'a str, name: &str) -> Result<&'a str, String> {
    let key: String = format!(":{name} ");
    node.find(&key)
        .and_then(|found: usize| node[found + key.len()..].split_whitespace().next())
        .ok_or_else(|| unreadable(&format!("{name} in {node}")))
}

/// The data of a varlena datum, after its one- or four-byte length header, each counted in its length.
fn varlena(bytes: &[u8]) -> Result<&[u8], String> {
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
fn little_endian(bytes: &[u8]) -> Result<u32, String> {
    let four: &[u8; 4] = bytes
        .first_chunk::<4>()
        .ok_or_else(|| unreadable("a datum shorter than four bytes"))?;
    Ok(u32::from_le_bytes(*four))
}

/// A numeric in PostgreSQL's short on-disk format, as its text: base-10,000 digits from `weight`, signed, with `dscale` decimals.
fn short_numeric(data: &[u8]) -> Result<String, String> {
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

fn parse<T: std::str::FromStr>(written: &str) -> Result<T, String>
where
    T::Err: std::fmt::Display,
{
    written
        .parse::<T>()
        .map_err(|error| unreadable(&format!("{written:?}: {error}")))
}

/// The error for a recorded catalog form these functions cannot read.
fn unreadable(what: &str) -> String {
    format!("the recorded pg_catalog holds what pg_get_function_arguments cannot write: {what}")
}
