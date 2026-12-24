//! Ordering and grouping rows as PostgreSQL's sorts and unique steps do, by the `<` of each column's type.

use std::cmp::Ordering;

use crate::bind::models::{Comparison, SortKey};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{Session, Value};

/// How `left` compares with `right` by `comparison`'s `<`, NULLs after every value and equal to each other.
pub(crate) fn compared(
    comparison: &Comparison,
    left: &[Value],
    right: &[Value],
    session: &Session,
) -> Result<Ordering, EngineError> {
    let (left, right): (&Value, &Value) = (&left[comparison.column], &right[comparison.column]);
    let less = |first: &Value, second: &Value| -> Result<bool, EngineError> {
        let pair: [Value; 2] = [first.clone(), second.clone()];
        let inputs: Inputs = Inputs {
            parameters: &[],
            row: &pair,
            sublinks: None,
        };
        Ok(evaluate(&comparison.less, &inputs, session)? == Value::Bool(true))
    };
    Ok(match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        _ if less(left, right)? => Ordering::Less,
        _ if less(right, left)? => Ordering::Greater,
        _ => Ordering::Equal,
    })
}

/// How `left` compares with `right` by `keys`, the first deciding: each key descending or ascending, its NULLs first or last.
pub(crate) fn by_keys(
    keys: &[SortKey],
    left: &[Value],
    right: &[Value],
    session: &Session,
) -> Result<Ordering, EngineError> {
    for key in keys {
        let nulls: (bool, bool) = (
            left[key.comparison.column] == Value::Null,
            right[key.comparison.column] == Value::Null,
        );
        let ordering: Ordering = match nulls {
            (true, false) | (false, true) => match nulls.0 == key.nulls_first {
                true => Ordering::Less,
                false => Ordering::Greater,
            },
            _ => match key.descending {
                true => compared(&key.comparison, left, right, session)?.reverse(),
                false => compared(&key.comparison, left, right, session)?,
            },
        };
        if ordering != Ordering::Equal {
            return Ok(ordering);
        }
    }
    Ok(Ordering::Equal)
}

/// `rows` sorted by `keys`, rows equal in every key kept in their order; the first error a comparison raises.
pub(crate) fn sorted(
    mut rows: Vec<Vec<Value>>,
    keys: &[SortKey],
    session: &Session,
) -> Result<Vec<Vec<Value>>, EngineError> {
    let mut failure: Option<EngineError> = None;
    rows.sort_by(|left, right| match by_keys(keys, left, right, session) {
        Ok(ordering) => ordering,
        Err(error) => {
            failure.get_or_insert(error);
            Ordering::Equal
        }
    });
    match failure {
        Some(error) => Err(error),
        None => Ok(rows),
    }
}

/// Whether `left` and `right` are equal in every column of `comparisons`, NULL equal to NULL, as `DISTINCT` and the set operations match rows.
pub(crate) fn same(
    comparisons: &[Comparison],
    left: &[Value],
    right: &[Value],
    session: &Session,
) -> Result<bool, EngineError> {
    for comparison in comparisons {
        if compared(comparison, left, right, session)? != Ordering::Equal {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The ascending keys, NULLs last, of every column of `comparisons`, which bring equal rows together.
pub(crate) fn grouping_keys(comparisons: &[Comparison]) -> Vec<SortKey> {
    comparisons
        .iter()
        .map(|comparison| SortKey {
            comparison: comparison.clone(),
            descending: false,
            nulls_first: false,
        })
        .collect()
}
