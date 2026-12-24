//! `series_values`: the values of a `generate_series` call.

use crate::errors::EngineError;
use crate::eval::_helpers::expressions::series::series;
use crate::values::models::{PgType, Session, Value};

/// The values `generate_series(args)` answers, of `result`, in `session`: none past `limit` values, and PostgreSQL's error for a step it refuses.
pub(crate) fn series_values(
    args: &[Value],
    result: PgType,
    session: &Session,
    limit: usize,
) -> Result<Option<Vec<Value>>, EngineError> {
    series(args, (result, session), limit)
}
