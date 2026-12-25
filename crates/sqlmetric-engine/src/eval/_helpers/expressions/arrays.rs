//! Arrays computed as PostgreSQL 17 computes them: `ARRAY[...]`, subscripts, the functions reading an array's dimensions, `op ANY` and `op ALL`, and the order `array_cmp` gives two arrays.

use std::cmp::Ordering;

use crate::bind::models::{ArrayCompare, Op};
use crate::constants::{ARRAY_MAX_DIMENSIONS, ARRAY_SUBSCRIPT_ERROR, PROGRAM_LIMIT_EXCEEDED};
use crate::errors::EngineError;
use crate::eval::_helpers::expressions::calls::{computed, value_compare};
use crate::eval::_helpers::expressions::casts::cast_evaluated;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::main::value_text::value_text;
use crate::values::models::{ArrayDim, ArrayValue, PgType, Session, Value};

/// `op` over `args` in `session` when it is an array call, none otherwise: an array built from its elements, or from arrays of matching dimensions as a further dimension; an array's elements joined as text, and a text split into an array; an element at its subscripts, NULL past the array's bounds or for another number of subscripts than its dimensions; and the bounds, lengths, dimensions and elements of an array, NULL for a dimension it does not have.
pub(crate) fn array_call(
    op: Op,
    args: &[Value],
    session: &Session,
) -> Option<Result<Value, EngineError>> {
    let array = |index: usize| match args.get(index) {
        Some(Value::Array(array)) => Some(&**array),
        _ => None,
    };
    let dimension = |array: &ArrayValue| -> Option<ArrayDim> {
        let Some(Value::Int4(dimension)) = args.get(1) else {
            return None;
        };
        let Ok(index) = usize::try_from(i64::from(*dimension) - 1) else {
            return None;
        };
        array.dims.get(index).copied()
    };
    let int4 = |value: Option<i32>| Ok(value.map_or(Value::Null, Value::Int4));
    Some(match op {
        Op::MakeArray => built(args, false),
        Op::StackArrays => built(args, true),
        Op::ArrayToString => Ok(joined(args, session)),
        Op::RecordField => Ok(match (args.first(), args.get(1)) {
            (Some(Value::Record(fields)), Some(Value::Int4(index))) => fields
                .get(usize::try_from(*index).unwrap_or(usize::MAX))
                .cloned()
                .unwrap_or(Value::Null),
            _ => Value::Null,
        }),
        Op::StringToArray => split(args),
        Op::Subscript => Ok(subscripted(array(0)?, &args[1..])),
        Op::ArrayLower => int4(dimension(array(0)?).map(|dim| dim.lower)),
        Op::ArrayUpper => int4(dimension(array(0)?).map(|dim| dim.lower + dim.length - 1)),
        Op::ArrayLength => int4(dimension(array(0)?).map(|dim| dim.length)),
        Op::ArrayNdims => int4(match array(0)?.dims.len() {
            0 => None,
            dims => Some(i32::try_from(dims).unwrap_or(i32::MAX)),
        }),
        Op::Cardinality => int4(Some(
            i32::try_from(array(0)?.items.len()).unwrap_or(i32::MAX),
        )),
        _ => return None,
    })
}

/// `ARRAY[args]`: one dimension over `args`, or, when `nested`, `args`' arrays stacked as a further dimension, which must all have the same dimensions, refused with 2202E otherwise; NULL and empty arrays among them make an empty array when all are, as PostgreSQL's `ExecEvalArrayExpr` drops them.
fn built(args: &[Value], nested: bool) -> Result<Value, EngineError> {
    if !nested {
        let dims: Vec<ArrayDim> = match args.len() {
            0 => Vec::new(),
            length => vec![ArrayDim {
                lower: 1,
                length: i32::try_from(length).unwrap_or(i32::MAX),
            }],
        };
        return Ok(Value::Array(Box::new(ArrayValue {
            dims,
            items: args.to_vec(),
            vector: false,
        })));
    }
    let mismatch = || {
        EngineError::new(
            ARRAY_SUBSCRIPT_ERROR,
            "multidimensional arrays must have array expressions with matching dimensions",
        )
    };
    let inner: Vec<&ArrayValue> = args
        .iter()
        .filter_map(|arg| match arg {
            Value::Array(array) => Some(&**array),
            _ => None,
        })
        .collect();
    let Some(first) = inner.iter().find(|each| !each.dims.is_empty()) else {
        return Ok(Value::Array(Box::new(ArrayValue {
            dims: Vec::new(),
            items: Vec::new(),
            vector: false,
        })));
    };
    if inner.len() != args.len() || inner.iter().any(|each| each.dims != first.dims) {
        return Err(mismatch());
    }
    if first.dims.len() + 1 > ARRAY_MAX_DIMENSIONS {
        return Err(EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            format!(
                "number of array dimensions ({}) exceeds the maximum allowed ({ARRAY_MAX_DIMENSIONS})",
                first.dims.len() + 1
            ),
        ));
    }
    let mut dims: Vec<ArrayDim> = vec![ArrayDim {
        lower: 1,
        length: i32::try_from(inner.len()).unwrap_or(i32::MAX),
    }];
    dims.extend(first.dims.iter().copied());
    Ok(Value::Array(Box::new(ArrayValue {
        dims,
        items: inner.iter().flat_map(|each| each.items.clone()).collect(),
        vector: false,
    })))
}

/// `array_to_string(args)`: the array's elements as `session` writes them, joined by the delimiter, a NULL element skipped, or written as the NULL text when one is given; NULL for a NULL array or delimiter.
fn joined(args: &[Value], session: &Session) -> Value {
    let (Some(Value::Array(array)), Some(Value::Text(delimiter))) = (args.first(), args.get(1))
    else {
        return Value::Null;
    };
    let null_text: Option<&String> = match args.get(2) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    };
    let texts: Vec<String> = array
        .items
        .iter()
        .filter_map(|item| value_text(item, session).or_else(|| null_text.cloned()))
        .collect();
    Value::Text(texts.join(delimiter))
}

/// `string_to_array(args)`: the text split at each delimiter, at each character for a NULL delimiter, kept whole for an empty one, none for an empty text; each part equal to the NULL text, when one is given, read as NULL. NULL for a NULL text.
fn split(args: &[Value]) -> Result<Value, EngineError> {
    let Some(Value::Text(text)) = args.first() else {
        return Ok(Value::Null);
    };
    let parts: Vec<String> = match (text.is_empty(), args.get(1)) {
        (true, _) => Vec::new(),
        (false, Some(Value::Text(delimiter))) if delimiter.is_empty() => vec![text.clone()],
        (false, Some(Value::Text(delimiter))) => {
            text.split(delimiter.as_str()).map(str::to_owned).collect()
        }
        (false, _) => text.chars().map(String::from).collect(),
    };
    let null_text: Option<&String> = match args.get(2) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    };
    let items: Vec<Value> = parts
        .into_iter()
        .map(|part| match Some(&part) == null_text {
            true => Value::Null,
            false => Value::Text(part),
        })
        .collect();
    built(&items, false)
}

/// The element of `array` at `subscripts`, each an `integer`, NULL when they are not as many as its dimensions or one is past its dimension's bounds.
fn subscripted(array: &ArrayValue, subscripts: &[Value]) -> Value {
    if subscripts.len() != array.dims.len() {
        return Value::Null;
    }
    let mut offset: usize = 0;
    for (dim, subscript) in array.dims.iter().zip(subscripts) {
        let Value::Int4(subscript) = subscript else {
            return Value::Null;
        };
        let position: i64 = i64::from(*subscript) - i64::from(dim.lower);
        if position < 0 || position >= i64::from(dim.length) {
            return Value::Null;
        }
        offset = offset * usize::try_from(dim.length).unwrap_or_default()
            + usize::try_from(position).unwrap_or_default();
    }
    array.items.get(offset).cloned().unwrap_or(Value::Null)
}

/// `compare.left op ANY (compare.array)`, or `ALL`, over `inputs` in `session`, as `ExecEvalScalarArrayOp` computes it: NULL for a NULL array; for an empty one false for `ANY` and true for `ALL`, even with a NULL left side; else NULL for a NULL left side, and otherwise true for `ANY` when one comparison is, false for `ALL` when one is, NULL when none settles it and one is NULL, else the other answer.
pub(crate) fn array_compared(
    compare: &ArrayCompare,
    inputs: &Inputs,
    session: &Session,
) -> Result<Value, EngineError> {
    let left: Value = evaluate(&compare.left, inputs, session)?;
    let array: Value = evaluate(&compare.array, inputs, session)?;
    let Value::Array(array) = array else {
        return Ok(Value::Null);
    };
    if array.items.is_empty() {
        return Ok(Value::Bool(compare.all));
    }
    if left == Value::Null {
        return Ok(Value::Null);
    }
    let mut unknown: bool = false;
    for item in &array.items {
        let item: Value = match item {
            Value::Null => {
                unknown = true;
                continue;
            }
            item if compare.element == compare.takes.pg_type => item.clone(),
            item => cast_evaluated(compare.element, item.clone(), compare.takes, session)?,
        };
        let holds: Value = computed(compare.op, &[left.clone(), item], PgType::Bool, session)?;
        match (holds, compare.all) {
            (Value::Bool(true), false) => return Ok(Value::Bool(true)),
            (Value::Bool(false), true) => return Ok(Value::Bool(false)),
            (Value::Bool(_), _) => {}
            _ => unknown = true,
        }
    }
    Ok(match unknown {
        true => Value::Null,
        false => Value::Bool(compare.all),
    })
}

/// How `array_cmp` orders two arrays: element by element, a NULL after any value and equal to another NULL; then the one with fewer elements first, then fewer dimensions, then each dimension's length and lower bound.
pub(crate) fn array_order(left: &ArrayValue, right: &ArrayValue) -> Ordering {
    for (left, right) in left.items.iter().zip(&right.items) {
        let order: Ordering = match (left, right) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Null, _) => Ordering::Greater,
            (_, Value::Null) => Ordering::Less,
            (left, right) => value_compare(left, right),
        };
        if order.is_ne() {
            return order;
        }
    }
    left.items
        .len()
        .cmp(&right.items.len())
        .then(left.dims.len().cmp(&right.dims.len()))
        .then_with(|| {
            left.dims
                .iter()
                .zip(&right.dims)
                .map(|(left, right)| {
                    left.length
                        .cmp(&right.length)
                        .then(left.lower.cmp(&right.lower))
                })
                .find(|order| order.is_ne())
                .unwrap_or(Ordering::Equal)
        })
}
