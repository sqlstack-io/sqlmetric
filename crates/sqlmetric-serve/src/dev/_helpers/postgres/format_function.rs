//! `Format`: PostgreSQL's `format(formatstr, args...)`, which Metabase writes a column's type and its table's qualified name with. Each `%s` takes the next argument as text, a NULL as nothing; each `%I` takes it as an identifier, quoted when PostgreSQL would quote it, a NULL refused with 22004; each `%L` takes it as a literal, a NULL as `NULL`; and `%%` is a `%`. A position, flag or width, as in `%1$s` or `%-10s`, is refused with 0A000.

use std::sync::Arc;

use arrow_pg::datatypes::PG_OID_ALIAS_KEY;
use datafusion::arrow::array::{Array, ArrayRef, AsArray, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, FieldRef};
use datafusion::common::Result;
use datafusion::logical_expr::{
    ColumnarValue, ReturnFieldArgs, ScalarFunctionArgs, ScalarUDFImpl, Signature,
};

use crate::dev::_helpers::postgres::numeric::{
    all_scalar, answered, refused, unknown_scale_message, unscaled,
};
use crate::dev::_helpers::postgres::planners::postgres_type_name;
use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::constants::{
    FEATURE_NOT_SUPPORTED, FORMAT, FORMAT_REG_ARGUMENT, FORMAT_SPECIFIERS, INVALID_PARAMETER_VALUE,
    NULL_VALUE_NOT_ALLOWED, POSTGRES_FALSE, POSTGRES_TRUE, REGPROC,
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

    fn return_field_from_args(&self, args: ReturnFieldArgs) -> Result<FieldRef> {
        for field in args.arg_fields {
            written_as_postgres(field)?;
        }
        Ok(Arc::new(Field::new(FORMAT, DataType::Utf8, true)))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let mut columns: Vec<ArrayRef> = Vec::with_capacity(args.args.len());
        for column in ColumnarValue::values_to_arrays(&args.args)? {
            columns.push(match column.as_boolean_opt() {
                Some(truths) => Arc::new(truths.iter().map(boolean_text).collect::<StringArray>()),
                None => cast(&column, &DataType::Utf8)?,
            });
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

/// `sqlmetric_format_reg_argument(kind)`, which a cast to the reg type `kind` passed to `format()` becomes: refused with 0A000 when planned, since dev holds the oid where PostgreSQL writes the name it names.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct FormatRegArgument {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for FormatRegArgument {
    fn name(&self) -> &str {
        FORMAT_REG_ARGUMENT
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn return_field_from_args(&self, args: ReturnFieldArgs) -> Result<FieldRef> {
        let kind: String = match args.scalar_arguments.first().copied().flatten() {
            Some(kind) => kind.to_string(),
            None => FORMAT_REG_ARGUMENT.to_owned(),
        };
        Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!(
                "sqlmetric dev's {FORMAT}() takes text, integer, boolean and numeric arguments; PostgreSQL writes a {kind} as the name it reads"
            ),
        ))
    }

    fn invoke_with_args(&self, _args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!("sqlmetric dev's {FORMAT}() does not take a reg type"),
        ))
    }
}

/// A boolean as PostgreSQL writes it as text, `t` or `f`.
fn boolean_text(truth: Option<bool>) -> Option<&'static str> {
    match truth? {
        true => Some(POSTGRES_TRUE),
        false => Some(POSTGRES_FALSE),
    }
}

/// Refuses an argument whose text DataFusion writes otherwise than PostgreSQL: dev's `format` takes text, integers, booleans and `numeric`s whose display scale dev knows, and refuses with 0A000 a `regproc`, a float, a date or time, an array and any other type.
fn written_as_postgres(field: &FieldRef) -> Result<()> {
    let data_type: &DataType = field.data_type();
    if unscaled(data_type) {
        return Err(refused(
            FEATURE_NOT_SUPPORTED,
            unknown_scale_message(FORMAT),
        ));
    }
    let regproc: bool = field
        .metadata()
        .get(PG_OID_ALIAS_KEY)
        .is_some_and(|alias: &String| alias == REGPROC);
    let written: bool = match data_type {
        DataType::Null
        | DataType::Boolean
        | DataType::Utf8
        | DataType::LargeUtf8
        | DataType::Utf8View => true,
        DataType::Decimal128(_, scale) | DataType::Decimal256(_, scale) => *scale >= 0,
        integer => integer.is_integer() && !regproc,
    };
    match written {
        true => Ok(()),
        false => Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!(
                "sqlmetric dev's {FORMAT}() takes text, integer, boolean and numeric arguments; PostgreSQL writes a {} differently",
                postgres_type_name(data_type)
            ),
        )),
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
