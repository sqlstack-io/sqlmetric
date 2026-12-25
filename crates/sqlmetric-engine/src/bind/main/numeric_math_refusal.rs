//! `numeric_math_refusal`: the refusal of a `numeric` square root, exponential, logarithm or power.

use crate::constants::FEATURE_NOT_SUPPORTED;
use crate::errors::EngineError;

/// The 0A000 refusal of `name`, one of `NUMERIC_MATH_FUNCTIONS`, called with `arguments` arguments over `numeric` values, whose digits PostgreSQL 17's `numeric.c` computes and sqlmetric dev does not match, naming the call and the cast to `double precision` that gives PostgreSQL's float answer instead; `log(b, x)`, which PostgreSQL computes only over `numeric`, is pointed to `ln`.
pub fn numeric_math_refusal(name: &str, arguments: usize) -> EngineError {
    let (called, instead): (String, String) = match (name, arguments) {
        ("^", _) => ("the ^ operator".to_owned(), "x::float8 ^ y".to_owned()),
        ("log", 2) => (
            "log(b, x)".to_owned(),
            "ln(x::float8) / ln(b::float8)".to_owned(),
        ),
        ("power" | "pow", _) => (format!("{name}()"), format!("{name}(x::float8, y)")),
        _ => (format!("{name}()"), format!("{name}(x::float8)")),
    };
    EngineError::new(
        FEATURE_NOT_SUPPORTED,
        format!(
            "sqlmetric dev does not compute {called} over numeric values digit for digit as PostgreSQL 17 does, so this statement is refused; cast to double precision for PostgreSQL's float answer, as {instead}"
        ),
    )
}
