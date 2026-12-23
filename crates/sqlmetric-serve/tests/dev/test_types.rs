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
    pub expected_bytes: Option<&'static [u8]>,
}

/// One row a marked binary `numeric` column and two others are written with: its text, a label, whether its interval is NULL, and the DataRow values dev writes, each a 4-byte length, -1 for NULL, and its bytes.
pub(crate) struct NumericRowTestCase {
    pub description: &'static str,
    pub ratio: Option<&'static str>,
    pub label: &'static str,
    pub null_interval: bool,
    pub expected_data: &'static [u8],
}
