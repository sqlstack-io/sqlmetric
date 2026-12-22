//! `upper` and `lower` as PostgreSQL writes them in a UTF-8 database: each letter mapped to one letter, so `straße` is `STRAßE`, where DataFusion's expand it to `STRASSE`.

use std::sync::Arc;

use datafusion::arrow::array::{ArrayRef, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::DataType;
use datafusion::common::{DataFusionError, ScalarValue};
use datafusion::logical_expr::{ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature};

use crate::dev::constants::{SIMPLE_LOWERCASE, SIMPLE_UPPERCASE};

/// `upper(text)`, or `lower(text)` unless `upper`, with Unicode's simple case mapping, as PostgreSQL's `C.UTF-8` and glibc's UTF-8 locales map case: a letter whose case is one letter takes it, and one whose case is several, such as `ß` or `ﬁ` in capitals, stays as it is.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct SimpleCase {
    pub(crate) upper: bool,
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for SimpleCase {
    fn name(&self) -> &str {
        if self.upper { "upper" } else { "lower" }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let scalar: bool = matches!(args.args[0], ColumnarValue::Scalar(_));
        let texts: ArrayRef = cast(
            &ColumnarValue::values_to_arrays(&args.args)?[0],
            &DataType::Utf8,
        )?;
        let texts: &StringArray = texts
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or_else(|| DataFusionError::Internal(format!("{} expects text", self.name())))?;
        let mapped: ArrayRef = Arc::new(
            texts
                .iter()
                .map(|text: Option<&str>| mapped(text, self.upper))
                .collect::<StringArray>(),
        );
        Ok(if scalar {
            ColumnarValue::Scalar(ScalarValue::try_from_array(&mapped, 0)?)
        } else {
            ColumnarValue::Array(mapped)
        })
    }
}

/// `text` with each letter in capitals, or in lower case unless `upper`, by its simple mapping; NULL stays NULL.
fn mapped(text: Option<&str>, upper: bool) -> Option<String> {
    Some(
        text?
            .chars()
            .map(|letter: char| simple(letter, upper))
            .collect(),
    )
}

/// `letter`'s simple uppercase, or lowercase unless `upper`: its full mapping when that is one letter, the simple one Unicode lists apart, and otherwise `letter`.
fn simple(letter: char, upper: bool) -> char {
    let (listed, full): (&[(char, char)], Vec<char>) = if upper {
        (SIMPLE_UPPERCASE, letter.to_uppercase().collect())
    } else {
        (SIMPLE_LOWERCASE, letter.to_lowercase().collect())
    };
    if let Some((_, mapped)) = listed.iter().find(|(from, _)| *from == letter) {
        return *mapped;
    }
    match full.as_slice() {
        [one] => *one,
        _ => letter,
    }
}
