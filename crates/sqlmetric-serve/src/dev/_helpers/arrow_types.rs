//! DuckDB column types as Arrow types.

use datafusion::arrow::datatypes::{DataType, TimeUnit};

/// The Arrow type for the DuckDB type `name`, such as `DECIMAL(18,2)`; text for any type without a closer match.
pub(crate) fn arrow_type(name: &str) -> DataType {
    let upper: String = name.trim().to_ascii_uppercase();
    if let Some(arguments) = upper
        .strip_prefix("DECIMAL(")
        .and_then(|rest| rest.strip_suffix(')'))
        && let Some((precision, scale)) = arguments.split_once(',')
        && let (Ok(precision), Ok(scale)) =
            (precision.trim().parse::<u8>(), scale.trim().parse::<i8>())
    {
        return DataType::Decimal128(precision, scale);
    }
    match upper.as_str() {
        "BOOLEAN" => DataType::Boolean,
        "TINYINT" => DataType::Int8,
        "SMALLINT" => DataType::Int16,
        "INTEGER" => DataType::Int32,
        "BIGINT" => DataType::Int64,
        "HUGEINT" => DataType::Decimal128(38, 0),
        "UTINYINT" => DataType::UInt8,
        "USMALLINT" => DataType::UInt16,
        "UINTEGER" => DataType::UInt32,
        "UBIGINT" => DataType::UInt64,
        "FLOAT" => DataType::Float32,
        "DOUBLE" => DataType::Float64,
        "DATE" => DataType::Date32,
        "TIMESTAMP" => DataType::Timestamp(TimeUnit::Microsecond, None),
        "TIMESTAMP WITH TIME ZONE" => {
            DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into()))
        }
        _ => DataType::Utf8,
    }
}
