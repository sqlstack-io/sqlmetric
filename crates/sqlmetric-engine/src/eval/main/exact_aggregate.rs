//! `exact_aggregate`: the result of a `numeric` sum, average, variance or deviation, as PostgreSQL 17's final functions compute it.

use num_bigint::BigInt;

use crate::bind::models::AggregateFunction;
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::numeric_arithmetic::{
    numeric_divide, numeric_held, numeric_square_root,
};
use crate::eval::models::ExactSums;
use crate::values::models::{Numeric, Value};

/// An integer as a `numeric` of no places.
fn whole(value: &BigInt) -> Numeric {
    Numeric::Finite {
        digits: value.clone(),
        scale: 0,
    }
}

/// The result of `function`, a sum, average, variance or deviation, over `sums`, as `numeric_sum`, `numeric_avg` and `numeric_stddev_internal` compute it: NULL over no values, or for a sample over one; NaN after a NaN, and for a sum or an average over infinities of both signs, else the infinity; the variances and deviations NaN after any; an average the quotient `numeric_div` gives, and a deviation the root of the variance at its scale.
pub(crate) fn exact_aggregate(
    function: AggregateFunction,
    sums: ExactSums,
) -> Result<Value, EngineError> {
    let ExactSums {
        count,
        sum,
        squares,
        scale,
        specials: [nan, positive, negative],
    } = sums;
    let total: i64 = count + i64::from(nan) + i64::from(positive) + i64::from(negative);
    let sample: bool = matches!(
        function,
        AggregateFunction::VarSamp | AggregateFunction::StddevSamp
    );
    if total == 0 || (sample && total == 1) {
        return Ok(Value::Null);
    }
    let summed: bool = matches!(function, AggregateFunction::Sum | AggregateFunction::Avg);
    let special: Option<Numeric> = match (nan, positive, negative) {
        (true, ..) | (_, true, true) => Some(Numeric::NaN),
        (_, true, false) if summed => Some(Numeric::PositiveInfinity),
        (_, false, true) if summed => Some(Numeric::NegativeInfinity),
        (_, true, _) | (_, _, true) => Some(Numeric::NaN),
        _ => None,
    };
    if let Some(special) = special {
        return Ok(Value::Numeric(special));
    }
    let n: BigInt = BigInt::from(count);
    let result: Numeric = match function {
        AggregateFunction::Sum => numeric_held(Numeric::Finite { digits: sum, scale })?,
        AggregateFunction::Avg => {
            numeric_divide(&Numeric::Finite { digits: sum, scale }, &whole(&n))?
        }
        _ => {
            let spread: BigInt = &n * squares - &sum * &sum;
            if spread <= BigInt::ZERO {
                return Ok(Value::Numeric(whole(&BigInt::ZERO)));
            }
            let divisor: BigInt = match sample {
                true => &n * (&n - 1),
                false => &n * &n,
            };
            let spread: Numeric = Numeric::Finite {
                digits: spread,
                scale: 2 * scale,
            };
            let variance: Numeric = numeric_divide(&spread, &whole(&divisor))?;
            match function {
                AggregateFunction::VarSamp | AggregateFunction::VarPop => variance,
                _ => numeric_square_root(&variance),
            }
        }
    };
    Ok(Value::Numeric(result))
}
