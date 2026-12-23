//! The cases the dev server's tests run.

use datafusion::arrow::datatypes::DataType;

/// A statement a client prepares, and the type of its plan's first column when dev plans it as it parses it, or `None` when DataFusion plans it as the handlers parse it.
pub(crate) struct ParsedStatementTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_first_column_type: Option<DataType>,
}

/// A `numeric` as PostgreSQL writes it, and its binary `numeric` bytes: base-10000 digit count, weight, sign and display scale, then the digits; `None` when it is no number.
pub(crate) struct NumericBinaryTestCase {
    pub description: &'static str,
    pub text: &'static str,
    pub expected: Option<&'static [u8]>,
}
