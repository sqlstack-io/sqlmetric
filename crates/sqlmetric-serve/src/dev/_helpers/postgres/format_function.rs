//! `Format`: PostgreSQL's `format(formatstr, args...)`, which Metabase writes a column's type and its table's qualified name with. Each `%s` takes the next argument as text, a NULL as nothing; each `%I` takes it as an identifier, quoted when PostgreSQL would quote it, a NULL refused with 22004; each `%L` takes it as a literal, a NULL as `NULL`; and `%%` is a `%`. A position, flag or width, as in `%1$s` or `%-10s`, is refused with 0A000.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::DataType;
use datafusion::common::Result;
use datafusion::logical_expr::{ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature};

use crate::dev::_helpers::postgres::numeric::{all_scalar, answered, refused};
use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::constants::{
    FEATURE_NOT_SUPPORTED, FORMAT, FORMAT_SPECIFIERS, INVALID_PARAMETER_VALUE,
    NULL_VALUE_NOT_ALLOWED,
};

/// `format(formatstr, args...)`; see the module.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for Format {
    fn name(&self) -> &str {
        FORMAT
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let mut columns: Vec<ArrayRef> = Vec::with_capacity(args.args.len());
        for column in ColumnarValue::values_to_arrays(&args.args)? {
            columns.push(cast(&column, &DataType::Utf8)?);
        }
        let rows: usize = columns.first().map_or(0, |column: &ArrayRef| column.len());
        let mut answers: Vec<Option<String>> = Vec::with_capacity(rows);
        for row in 0..rows {
            let mut values: Vec<Option<&str>> = Vec::with_capacity(columns.len());
            for column in &columns {
                let texts: &StringArray = column.as_string::<i32>();
                values.push(texts.is_valid(row).then(|| texts.value(row)));
            }
            answers.push(match values.split_first() {
                Some((Some(template), arguments)) => Some(formatted(template, arguments)?),
                _ => None,
            });
        }
        answered(Arc::new(StringArray::from(answers)), scalar)
    }
}

/// `template` with each of its specifiers replaced by the next of `arguments`, as PostgreSQL's `format` writes them; see the module.
fn formatted(template: &str, arguments: &[Option<&str>]) -> Result<String> {
    let mut written: String = String::with_capacity(template.len());
    let mut next: std::slice::Iter<'_, Option<&str>> = arguments.iter();
    let mut characters: std::str::Chars<'_> = template.chars();
    while let Some(character) = characters.next() {
        if character != '%' {
            written.push(character);
            continue;
        }
        let specifier: char = characters.next().ok_or_else(|| {
            refused(
                INVALID_PARAMETER_VALUE,
                "unterminated format() type specifier".to_owned(),
            )
        })?;
        if specifier == '%' {
            written.push('%');
            continue;
        }
        if !FORMAT_SPECIFIERS.contains(&specifier) {
            return Err(refused(
                FEATURE_NOT_SUPPORTED,
                format!(
                    "sqlmetric dev's format() takes only %s, %I, %L and %%; \"%{specifier}\" is refused"
                ),
            ));
        }
        let argument: Option<&str> = *next.next().ok_or_else(|| {
            refused(
                INVALID_PARAMETER_VALUE,
                "too few arguments for format()".to_owned(),
            )
        })?;
        match (specifier, argument) {
            ('s', value) => written.push_str(value.unwrap_or_default()),
            ('I', Some(value)) => written.push_str(&quote_identifier(value)),
            ('I', None) => {
                return Err(refused(
                    NULL_VALUE_NOT_ALLOWED,
                    "null values cannot be formatted as an SQL identifier".to_owned(),
                ));
            }
            (_, Some(value)) => written.push_str(&quoted_literal(value)),
            (_, None) => written.push_str("NULL"),
        }
    }
    Ok(written)
}

/// `value` as PostgreSQL's `quote_literal` writes it: in single quotes, each quote doubled, and with each backslash doubled after an `E` when it has one.
fn quoted_literal(value: &str) -> String {
    let doubled: String = value.replace('\'', "''");
    match value.contains('\\') {
        true => format!("E'{}'", doubled.replace('\\', "\\\\")),
        false => format!("'{doubled}'"),
    }
}
