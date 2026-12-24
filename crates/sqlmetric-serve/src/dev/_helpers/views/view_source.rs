//! A semantic view as the engine reads it: its columns in the engine's types, and its metric queries planned by the core and computed by the warehouse, as the DataFusion pushdown plans and computes them.

use std::sync::Arc;

use datafusion::arrow::array::{Array, RecordBatch};
use datafusion::arrow::datatypes::{DataType, Field, Schema, SchemaRef, TimeUnit};
use datafusion::common::{ScalarValue, TableReference};
use datafusion::prelude::SessionContext;
use num_bigint::BigInt;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::planner::models::{MetricQuery, PlannedQuery};
use sqlmetric_engine::{
    EngineError, MetricRequest, MetricRows, MetricSource, Numeric, PgType, SemanticView, SqlType,
    Value,
};
use tokio::runtime::{Handle, RuntimeFlavor};

use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::constants::{INTERNAL_ERROR, SCHEMA};
use crate::dev::errors::ServeError;
use crate::dev::models::ViewSource;

/// The days from 1970-01-01 to 2000-01-01.
const UNIX_TO_POSTGRES_DAYS: i32 = 10_957;

/// The microseconds from 1970-01-01 to 2000-01-01.
const UNIX_TO_POSTGRES_MICROS: i64 = 946_684_800_000_000;

/// The type modifier of a type that has none.
const NO_TYPMOD: i32 = -1;

/// The days DuckDB stores for a date of `-infinity`.
const DUCKDB_NEGATIVE_INFINITE_DAYS: i32 = -i32::MAX;

/// The microseconds DuckDB stores for a timestamp of `-infinity`.
const DUCKDB_NEGATIVE_INFINITE_MICROS: i64 = -i64::MAX;

/// `view`, its columns typed as `fields`, listed in `session` for DataFusion, and returned as the engine reads it, its metric queries planned over `project` with `context` and computed by `warehouse`: none for the engine when one of its columns has a type the engine does not compute with, so every query over it falls back.
pub(crate) fn listed_view(
    session: &SessionContext,
    view: &sqlmetric::ir::models::SemanticView,
    fields: Vec<Field>,
    (project, context, warehouse): (&Arc<SemanticProject>, &QueryContext, &Arc<Warehouse>),
) -> Result<Option<SemanticView>, ServeError> {
    let table: ViewTable = ViewTable::new(&view.name, fields, &view.metrics);
    session
        .register_table(
            TableReference::bare(table.name.as_str()),
            Arc::new(table.clone()),
        )
        .map_err(|error| ServeError::Catalog(error.to_string()))?;
    Ok(engine_view(ViewSource {
        project: Arc::clone(project),
        context: context.clone(),
        warehouse: Arc::clone(warehouse),
        view: table,
    }))
}

/// `source`'s view as the engine reads it; none when one of its columns has a type the engine does not compute with.
fn engine_view(source: ViewSource) -> Option<SemanticView> {
    let columns: Vec<(String, SqlType)> = source
        .view
        .fields()
        .iter()
        .map(|field| Some((field.name().clone(), engine_type(field.data_type())?)))
        .collect::<Option<_>>()?;
    Some(SemanticView {
        schema: SCHEMA.to_owned(),
        name: source.view.name.clone(),
        columns,
        metrics: source.view.metrics.clone(),
        source: Arc::new(source),
    })
}

/// The engine's type for a view column of `data_type`, as `arrow_types` reads DuckDB's types; PostgreSQL's aggregates drop a type modifier, so none is kept.
fn engine_type(data_type: &DataType) -> Option<SqlType> {
    let pg_type: PgType = match data_type {
        DataType::Boolean => PgType::Bool,
        DataType::Int8 | DataType::Int16 | DataType::UInt8 => PgType::Int2,
        DataType::Int32 | DataType::UInt16 => PgType::Int4,
        DataType::Int64 | DataType::UInt32 => PgType::Int8,
        DataType::UInt64 | DataType::Decimal128(_, _) => PgType::Numeric,
        DataType::Float32 => PgType::Float4,
        DataType::Float64 => PgType::Float8,
        DataType::Utf8 => PgType::Text,
        DataType::Date32 => PgType::Date,
        DataType::Timestamp(TimeUnit::Microsecond, None) => PgType::Timestamp,
        DataType::Timestamp(TimeUnit::Microsecond, Some(_)) => PgType::TimestampTz,
        _ => return None,
    };
    Some(SqlType {
        pg_type,
        typmod: NO_TYPMOD,
    })
}

impl ViewSource {
    /// `request` as the core plans it, with the view's fields for the columns the planned SQL returns; none when the core refuses it or returns a column the view does not list.
    fn planned(&self, request: &MetricRequest) -> Option<(PlannedQuery, SchemaRef)> {
        let query: MetricQuery = MetricQuery {
            view: Some(request.view.clone()),
            metrics: request.metrics.clone(),
            group_by: request.group_by.clone(),
            filters: request.filters.clone(),
            start_time: None,
            end_time: None,
            context: self.context.clone(),
        };
        let planned: PlannedQuery = match sqlmetric::plan_query(&self.project, &query) {
            Ok(planned) => planned,
            Err(_) => return None,
        };
        let fields: Vec<Field> = planned
            .columns
            .iter()
            .map(|column| self.view.field(column).cloned())
            .collect::<Option<_>>()?;
        Some((planned, Arc::new(Schema::new(fields))))
    }
}

impl MetricSource for ViewSource {
    fn plans(&self, request: &MetricRequest) -> bool {
        self.planned(request).is_some()
    }

    fn rows(&self, request: &MetricRequest) -> Result<MetricRows, EngineError> {
        let (planned, schema) = self.planned(request).ok_or_else(|| {
            internal(format!(
                "the metric query over view \"{}\" no longer plans",
                request.view
            ))
        })?;
        let batch: RecordBatch = blocking(|| self.warehouse.answer(&planned.sql, &schema))
            .map_err(|error| internal(error.to_string()))?;
        let mut positions: Vec<usize> = Vec::new();
        for name in request.group_by.iter().chain(&request.metrics) {
            let position: usize = planned
                .columns
                .iter()
                .position(|column| column == name)
                .ok_or_else(|| {
                    internal(format!(
                        "the metric query over view \"{}\" returns no column \"{name}\"",
                        request.view
                    ))
                })?;
            positions.push(position);
        }
        let mut rows: MetricRows = Vec::with_capacity(batch.num_rows());
        for row in 0..batch.num_rows() {
            let mut values: Vec<Value> = Vec::with_capacity(positions.len());
            for position in &positions {
                values.push(engine_value(batch.column(*position).as_ref(), row)?);
            }
            rows.push(values);
        }
        Ok(rows)
    }
}

/// `work`, which blocks, run where the runtime lets other tasks go on meanwhile: on a multi-threaded runtime it hands this thread's tasks to another first.
fn blocking<T>(work: impl FnOnce() -> T) -> T {
    match Handle::try_current().map(|handle| handle.runtime_flavor()) {
        Ok(RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// The value at `row` of `array`, a column the warehouse returned typed as the view lists it, as the engine holds it.
fn engine_value(array: &dyn Array, row: usize) -> Result<Value, EngineError> {
    let scalar: ScalarValue =
        ScalarValue::try_from_array(array, row).map_err(|error| internal(error.to_string()))?;
    if scalar.is_null() {
        return Ok(Value::Null);
    }
    Ok(match scalar {
        ScalarValue::Boolean(Some(flag)) => Value::Bool(flag),
        ScalarValue::Int8(Some(number)) => Value::Int2(i16::from(number)),
        ScalarValue::Int16(Some(number)) => Value::Int2(number),
        ScalarValue::UInt8(Some(number)) => Value::Int2(i16::from(number)),
        ScalarValue::Int32(Some(number)) => Value::Int4(number),
        ScalarValue::UInt16(Some(number)) => Value::Int4(i32::from(number)),
        ScalarValue::Int64(Some(number)) => Value::Int8(number),
        ScalarValue::UInt32(Some(number)) => Value::Int8(i64::from(number)),
        ScalarValue::UInt64(Some(number)) => Value::Numeric(Numeric::Finite {
            digits: BigInt::from(number),
            scale: 0,
        }),
        ScalarValue::Decimal128(Some(number), _, scale) if scale >= 0 => {
            Value::Numeric(Numeric::Finite {
                digits: BigInt::from(number),
                scale: scale.unsigned_abs().into(),
            })
        }
        ScalarValue::Float32(Some(number)) => Value::Float4(number),
        ScalarValue::Float64(Some(number)) => Value::Float8(number),
        ScalarValue::Utf8(Some(text)) => Value::Text(text),
        ScalarValue::Date32(Some(days)) => Value::Date(postgres_days(days)?),
        ScalarValue::TimestampMicrosecond(Some(micros), zone) => {
            let micros: i64 = postgres_micros(micros)?;
            match zone {
                Some(_) => Value::TimestampTz(micros),
                None => Value::Timestamp(micros),
            }
        }
        other => {
            return Err(internal(format!(
                "the warehouse returned a value sqlmetric dev cannot send: {other:?}"
            )));
        }
    })
}

/// DuckDB's `days` from 1970-01-01 as the engine's days from 2000-01-01, its `infinity` and `-infinity` as the engine's; refused when the date lies past what the engine holds.
fn postgres_days(days: i32) -> Result<i32, EngineError> {
    match days {
        i32::MAX => Ok(i32::MAX),
        DUCKDB_NEGATIVE_INFINITE_DAYS => Ok(i32::MIN),
        days => days
            .checked_sub(UNIX_TO_POSTGRES_DAYS)
            .ok_or_else(|| internal("the warehouse returned a date out of range".to_owned())),
    }
}

/// DuckDB's `micros` from 1970-01-01 as the engine's microseconds from 2000-01-01, its `infinity` and `-infinity` as the engine's; refused when the timestamp lies past what the engine holds.
fn postgres_micros(micros: i64) -> Result<i64, EngineError> {
    match micros {
        i64::MAX => Ok(i64::MAX),
        DUCKDB_NEGATIVE_INFINITE_MICROS => Ok(i64::MIN),
        micros => micros
            .checked_sub(UNIX_TO_POSTGRES_MICROS)
            .ok_or_else(|| internal("the warehouse returned a timestamp out of range".to_owned())),
    }
}

/// An internal error with `message`, as PostgreSQL reports one.
fn internal(message: String) -> EngineError {
    EngineError {
        code: INTERNAL_ERROR,
        message,
    }
}
