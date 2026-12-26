//! `float_operation`: a float operator or function, or a float narrowed to `real`, as PostgreSQL 17's `float.c` computes it, with its overflow, underflow and domain errors, for a planner that computes floats itself.

use crate::bind::models::Op;
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::floats::{float_call, narrowed};
use crate::values::models::{PgType, Value};

/// `name` over `args` as PostgreSQL computes it, in single precision when `single`: `+`, `-`, `*` and `/`, `exp`, `ln`, `log` of one argument and `log10`, `power` and `pow`, `sqrt`, `cbrt`, and `float4`, a `double precision` narrowed to a `real`. The answer, or PostgreSQL's error, such as 22003 when a finite answer overflows; none for any other name or count of arguments.
pub fn float_operation(name: &str, args: &[f64], single: bool) -> Option<Result<f64, EngineError>> {
    let op: Op = match (name, args) {
        ("float4", [number]) => return Some(narrowed(*number).map(f64::from)),
        ("+", [_, _]) => Op::Add,
        ("-", [_, _]) => Op::Subtract,
        ("*", [_, _]) => Op::Multiply,
        ("/", [_, _]) => Op::Divide,
        ("power" | "pow", [_, _]) => Op::Power,
        ("exp", [_]) => Op::Exp,
        ("ln", [_]) => Op::Ln,
        ("log" | "log10", [_]) => Op::Log10,
        ("sqrt", [_]) => Op::Sqrt,
        ("cbrt", [_]) => Op::Cbrt,
        _ => return None,
    };
    let result: PgType = match single {
        true => PgType::Float4,
        false => PgType::Float8,
    };
    Some(
        float_call(op, args, result).map(|answer: Value| match answer {
            Value::Float4(answer) => f64::from(answer),
            Value::Float8(answer) => answer,
            _ => f64::NAN,
        }),
    )
}
