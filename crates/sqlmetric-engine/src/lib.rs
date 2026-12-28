//! The SQL engine behind `sqlmetric dev`: PostgreSQL 17's parsing, typing and evaluation of the statements clients send. It answers a statement it fully binds, and leaves every other statement, whole, to its caller.

#![forbid(unsafe_code)]

pub(crate) mod bind;
pub(crate) mod constants;
pub mod errors;
pub(crate) mod eval;
pub mod execute;
pub mod values;
pub mod wire;

pub use crate::bind::main::numeric_math_refusal::numeric_math_refusal;
pub use crate::constants::NUMERIC_MATH_FUNCTIONS;
pub use crate::errors::EngineError;
pub use crate::eval::main::float_operation::float_operation;
pub use crate::execute::main::execute::execute;
pub use crate::execute::main::fold_constants::fold_constants;
pub use crate::execute::main::parse_statements::parse_statements;
pub use crate::execute::main::prepare::prepare;
pub use crate::execute::main::session_statement::session_statement;
pub use crate::execute::main::table_from_text::table_from_text;
pub use crate::execute::main::writes_float_text::writes_float_text;
pub use crate::execute::models::{
    Column, FetchRows, MetricRequest, Prepared, RowRange, SemanticView, SessionStatement,
    SettingWord, Statement, Table,
};
pub use crate::execute::types::{
    CatalogFunction, CatalogObjects, MetricRows, MetricSource, ObjectKind, Relations,
};
pub use crate::values::main::time_zone_setting::time_zone_setting;
pub use crate::values::main::type_oid::type_oid;
pub use crate::values::main::value_from_text::value_from_text;
pub use crate::values::main::value_text::value_text;
pub use crate::values::models::{Domain, Interval, Numeric, PgType, Session, SqlType, Value, Zone};
pub use crate::wire::main::numeric_binary::numeric_binary;
pub use crate::wire::main::value_wire::value_wire;
