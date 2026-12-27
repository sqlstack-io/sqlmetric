//! Arrays computed as PostgreSQL 17 computes them: `ARRAY[...]`, subscripts, the functions reading an array's dimensions, `op ANY` and `op ALL`, and the order `array_cmp` gives two arrays.

use std::cmp::Ordering;

use crate::bind::models::{ArrayCompare, Op};
use crate::constants::{
    ARRAY_MAX_DIMENSIONS, ARRAY_SUBSCRIPT_ERROR, DATA_EXCEPTION, NUMERIC_VALUE_OUT_OF_RANGE,
    PROGRAM_LIMIT_EXCEEDED,
};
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
        Op::MakeRow => Ok(Value::Record(Box::new(args.to_vec()))),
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
        Op::ArrayCat => concatenated(args),
        Op::ArrayAppend => element_added(args.first(), args.get(1), false),
        Op::ArrayPrepend => element_added(args.get(1), args.first(), true),
        Op::Subscript => Ok(subscripted(array(0)?, &args[1..])),
        Op::Slice(omitted) => Ok(sliced(array(0)?, &args[1..], omitted)),
        Op::ArrayLower => int4(dimension(array(0)?).map(|dim| dim.lower)),
        Op::ArrayUpper => int4(dimension(array(0)?).map(|dim| dim.lower + (dim.length - 1))),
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

/// `array_cat(args)`: NULL when both arrays are, else the other array when one is NULL or empty; two arrays of as many dimensions joined along the first, the left's lower bound kept; an array of one dimension fewer added as one more element before or after the other's, whose bounds are kept. Inner dimensions of other lengths or lower bounds, or dimension counts further apart, are refused with 2202E, and a last subscript of 2147483647 with 54000, as PostgreSQL's `array_cat` refuses them.
fn concatenated(args: &[Value]) -> Result<Value, EngineError> {
    let (left, right): (&ArrayValue, &ArrayValue) = match (args.first(), args.get(1)) {
        (Some(Value::Array(left)), Some(Value::Array(right))) => (left, right),
        (Some(Value::Array(_)), _) => return Ok(args[0].clone()),
        (_, Some(Value::Array(_))) => return Ok(args[1].clone()),
        _ => return Ok(Value::Null),
    };
    if right.dims.is_empty() {
        return Ok(args[0].clone());
    }
    if left.dims.is_empty() {
        return Ok(args[1].clone());
    }
    let incompatible = || {
        EngineError::new(
            ARRAY_SUBSCRIPT_ERROR,
            "cannot concatenate incompatible arrays",
        )
    };
    let (left_count, right_count) = (left.dims.len(), right.dims.len());
    let mut dims: Vec<ArrayDim> = match left_count.cmp(&right_count) {
        Ordering::Equal => {
            if left.dims[1..] != right.dims[1..] {
                return Err(incompatible());
            }
            let mut dims: Vec<ArrayDim> = left.dims.clone();
            dims[0].length += right.dims[0].length;
            dims
        }
        Ordering::Less if left_count + 1 == right_count => {
            if left.dims[..] != right.dims[1..] {
                return Err(incompatible());
            }
            right.dims.clone()
        }
        Ordering::Greater if right_count + 1 == left_count => {
            if right.dims[..] != left.dims[1..] {
                return Err(incompatible());
            }
            left.dims.clone()
        }
        _ => return Err(incompatible()),
    };
    if left_count != right_count {
        dims[0].length += 1;
    }
    let items: Vec<Value> = left.items.iter().chain(&right.items).cloned().collect();
    bounded(ArrayValue {
        dims,
        items,
        vector: false,
    })
}

/// `array` when each dimension's last subscript is below 2147483647, else refused with 54000, as PostgreSQL's `ArrayCheckBounds` refuses an array it builds.
fn bounded(array: ArrayValue) -> Result<Value, EngineError> {
    if let Some(dim) = array
        .dims
        .iter()
        .find(|dim| dim.lower.checked_add(dim.length).is_none())
    {
        return Err(EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            format!("array lower bound is too large: {}", dim.lower),
        ));
    }
    Ok(Value::Array(Box::new(array)))
}

/// `array_append(array, element)`, or `array_prepend(element, array)` when `before`: `element` as the only element of a NULL or empty array, else added after its last element or before its first, keeping its lower bound; an array of more than one dimension is refused with 22000, a bound past `integer` with 22003, and a last subscript of 2147483647 with 54000, as PostgreSQL refuses them.
fn element_added(
    array: Option<&Value>,
    element: Option<&Value>,
    before: bool,
) -> Result<Value, EngineError> {
    let element: Value = element.cloned().unwrap_or(Value::Null);
    let (dims, mut items): (Vec<ArrayDim>, Vec<Value>) = match array {
        Some(Value::Array(array)) => (array.dims.clone(), array.items.clone()),
        _ => (Vec::new(), Vec::new()),
    };
    let dims: Vec<ArrayDim> = match dims.as_slice() {
        [] => vec![ArrayDim {
            lower: 1,
            length: 1,
        }],
        [dim] => {
            let reached: Option<i32> = match before {
                true => dim.lower.checked_sub(1),
                false => dim.lower.checked_add(dim.length),
            };
            if reached.is_none() {
                return Err(EngineError::new(
                    NUMERIC_VALUE_OUT_OF_RANGE,
                    "integer out of range",
                ));
            }
            vec![ArrayDim {
                lower: dim.lower,
                length: dim.length + 1,
            }]
        }
        _ => {
            return Err(EngineError::new(
                DATA_EXCEPTION,
                "argument must be empty or one-dimensional array",
            ));
        }
    };
    match before {
        true => items.insert(0, element),
        false => items.push(element),
    }
    bounded(ArrayValue {
        dims,
        items,
        vector: false,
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

/// `array`'s slice at `bounds`, each dimension's lower and upper bound in turn, a bound whose bit of `omitted` is set read as the array's own, as `array_get_slice` cuts it: each bound held within the array's, the dimensions past the bounds kept whole, and the slice's lower bounds 1; an empty array when the array is, when there are more bounds than dimensions, or when a lower bound passes its upper.
fn sliced(array: &ArrayValue, bounds: &[Value], omitted: u16) -> Value {
    let empty = || {
        Value::Array(Box::new(ArrayValue {
            dims: Vec::new(),
            items: Vec::new(),
            vector: false,
        }))
    };
    let count: usize = bounds.len() / 2;
    if array.dims.is_empty() || count > array.dims.len() {
        return empty();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (index, dim) in array.dims.iter().enumerate() {
        let (low, high): (i64, i64) = (
            i64::from(dim.lower),
            i64::from(dim.lower) + i64::from(dim.length) - 1,
        );
        let read = |side: usize, own: i64| {
            let at: usize = 2 * index + side;
            match (omitted >> at & 1, bounds.get(at)) {
                (0, Some(Value::Int4(bound))) if index < count => i64::from(*bound),
                _ => own,
            }
        };
        let (lower, upper): (i64, i64) = (read(0, low).max(low), read(1, high).min(high));
        if lower > upper {
            return empty();
        }
        ranges.push((
            usize::try_from(lower - low).unwrap_or_default(),
            usize::try_from(upper - lower + 1).unwrap_or_default(),
        ));
    }
    let lengths: Vec<usize> = array
        .dims
        .iter()
        .map(|dim| usize::try_from(dim.length).unwrap_or_default())
        .collect();
    let mut items: Vec<Value> = Vec::new();
    let mut position: Vec<usize> = vec![0; ranges.len()];
    'items: loop {
        let offset: usize = position
            .iter()
            .zip(&ranges)
            .zip(&lengths)
            .fold(0, |offset, ((at, (start, _)), length)| {
                offset * length + start + at
            });
        items.push(array.items.get(offset).cloned().unwrap_or(Value::Null));
        for dimension in (0..ranges.len()).rev() {
            position[dimension] += 1;
            if position[dimension] < ranges[dimension].1 {
                continue 'items;
            }
            position[dimension] = 0;
        }
        break;
    }
    Value::Array(Box::new(ArrayValue {
        dims: ranges
            .iter()
            .map(|(_, length)| ArrayDim {
                lower: 1,
                length: i32::try_from(*length).unwrap_or(i32::MAX),
            })
            .collect(),
        items,
        vector: false,
    }))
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
