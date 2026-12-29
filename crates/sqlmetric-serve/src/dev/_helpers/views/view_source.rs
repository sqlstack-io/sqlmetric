//! A semantic view as the engine reads it: its columns in the engine's types, and its metric queries planned by the core and computed by the warehouse.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use duckdb::arrow::array::{
    Array, AsArray, BooleanArray, Decimal128Array, Float32Array, Float64Array, RecordBatch,
};
use duckdb::arrow::datatypes::{
    DataType, Date32Type, Field, Int8Type, Int16Type, Int32Type, Int64Type, Schema, SchemaRef,
    TimeUnit, TimestampMicrosecondType, UInt8Type, UInt16Type, UInt32Type, UInt64Type,
};
use num_bigint::BigInt;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::ir::types::Aggregation;
use sqlmetric::planner::models::{MetricQuery, PlannedQuery};
use sqlmetric_engine::{
    EngineError, MetricRequest, MetricRows, MetricSource, Numeric, PgType, RowRange, SemanticView,
    SqlType, Value,
};
use tokio::runtime::{Handle, RuntimeFlavor};

use crate::dev::_helpers::pushdown::warehouse::Batches;
use crate::dev::constants::{INTERNAL_ERROR, SCHEMA};
use crate::dev::models::{RowSource, ViewSource};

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

/// `source`'s view as the engine reads it, with its `min` and `max` metrics, which `MIN` and `MAX` read, its `COUNT(*)` reading the column `row_count` its project returns, or refused with why it has none, its metric queries planned over its project and computed by its warehouse; the name of the first column whose type the engine does not compute with, when one has.
pub(crate) fn engine_view(
    mut source: ViewSource,
    row_count: Result<Field, String>,
) -> Result<SemanticView, String> {
    let columns: Vec<(String, SqlType)> = source
        .view
        .fields()
        .iter()
        .map(|field| match engine_type(field.data_type()) {
            Some(sql_type) => Ok((field.name().clone(), sql_type)),
            None => Err(field.name().clone()),
        })
        .collect::<Result<_, _>>()?;
    let row_count: Result<(String, SqlType), String> = match row_count {
        Ok(field) => {
            let typed = engine_type(field.data_type())
                .map(|sql_type| (field.name().clone(), sql_type))
                .ok_or_else(|| {
                    format!(
                        "semantic view \"{}\" counts its rows as {}, a type sqlmetric dev does not serve",
                        source.view.name,
                        field.data_type()
                    )
                });
            source.row_count = Some(field);
            typed
        }
        Err(reason) => Err(reason),
    };
    let aggregated = |wanted: Aggregation| -> Vec<String> {
        source
            .view
            .metrics
            .iter()
            .filter(|metric| sqlmetric::metric_aggregation(&source.project, metric) == Some(wanted))
            .cloned()
            .collect()
    };
    let row_ranges: Vec<RowRange> = source
        .ranges
        .iter()
        .filter_map(|(metric, largest, field)| {
            Some(RowRange {
                metric: metric.clone(),
                largest: *largest,
                reads: field.name().clone(),
                sql_type: engine_type(field.data_type())?,
            })
        })
        .collect();
    let range_reads = |largest: bool| {
        row_ranges
            .iter()
            .filter(move |range| range.largest == largest)
            .map(|range| range.reads.clone())
    };
    let minimums: Vec<String> = aggregated(Aggregation::Min)
        .into_iter()
        .chain(range_reads(false))
        .collect();
    let maximums: Vec<String> = aggregated(Aggregation::Max)
        .into_iter()
        .chain(range_reads(true))
        .collect();
    Ok(SemanticView {
        schema: SCHEMA.to_owned(),
        name: source.view.name.clone(),
        columns,
        metrics: source.view.metrics.clone(),
        minimums,
        maximums,
        row_count,
        row_ranges,
        row_filters: source.row_filters.clone(),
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
        domain: None,
    })
}

impl ViewSource {
    /// The column `column` its metric queries return: one the view lists, the one counting its rows, or one of a range of a metric's values on its rows.
    fn field(&self, column: &str) -> Option<&Field> {
        match &self.row_count {
            Some(field) if field.name() == column => Some(field),
            _ => self.view.field(column).or_else(|| {
                self.ranges
                    .iter()
                    .map(|(_, _, field)| field)
                    .find(|field| field.name() == column)
            }),
        }
    }

    /// `request` as the core plans it, with the view's fields for the columns the planned SQL returns; the core's diagnostic when it refuses it, or a refusal naming a column the planned SQL returns that the view does not list.
    fn planned(&self, request: &MetricRequest) -> Result<(PlannedQuery, SchemaRef), String> {
        let query: MetricQuery = MetricQuery {
            view: Some(request.view.clone()),
            metrics: request.metrics.clone(),
            group_by: request.group_by.clone(),
            filters: request.filters.clone(),
            start_time: None,
            end_time: None,
            context: self.context.clone(),
            order_by: Vec::new(),
            limit: None,
        };
        let counts: bool = self
            .row_count
            .as_ref()
            .is_some_and(|field| request.metrics.contains(field.name()));
        let project: &SemanticProject = match counts {
            true => &self.counting,
            false => &self.project,
        };
        let planned: PlannedQuery =
            sqlmetric::plan_query(project, &query).map_err(|diagnostics| {
                diagnostics
                    .iter()
                    .map(sqlmetric::render_diagnostic)
                    .collect::<Vec<String>>()
                    .join("; ")
            })?;
        let fields: Vec<Field> = planned
            .columns
            .iter()
            .map(|column| {
                self.field(column).cloned().ok_or_else(|| {
                    format!(
                        "the metric query over view \"{}\" returns column \"{column}\", which the view does not list",
                        request.view
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        Ok((planned, Arc::new(Schema::new(fields))))
    }
}

impl ViewSource {
    /// `request`, a read of the view's rows one by one, as the core plans it over `rows`: grouped by its dimensions and the row grain's entity, reading the metrics with a value on each row and the one counting the view's rows, then cut to the requested dimensions and those metrics, and to `request.limit` rows when it sets one; with the warehouse's columns typed as the view lists them and the metrics it reads. Refused with why the view is not read row by row.
    fn planned_rows(
        &self,
        request: &MetricRequest,
    ) -> Result<(String, SchemaRef, Vec<String>), String> {
        let rows: &RowSource = self.rows.as_ref().map_err(Clone::clone)?;
        let query: MetricQuery = MetricQuery {
            view: Some(request.view.clone()),
            metrics: rows
                .metrics
                .iter()
                .chain(std::iter::once(&rows.counted))
                .cloned()
                .collect(),
            group_by: request
                .group_by
                .iter()
                .chain(std::iter::once(&rows.entity))
                .cloned()
                .collect(),
            filters: request.filters.clone(),
            start_time: None,
            end_time: None,
            context: self.context.clone(),
            order_by: Vec::new(),
            limit: None,
        };
        let planned: PlannedQuery =
            sqlmetric::plan_query(&rows.project, &query).map_err(|diagnostics| {
                diagnostics
                    .iter()
                    .map(sqlmetric::render_diagnostic)
                    .collect::<Vec<String>>()
                    .join("; ")
            })?;
        let kept: Vec<&String> = request.group_by.iter().chain(&rows.metrics).collect();
        let fields: Vec<Field> = kept
            .iter()
            .map(|column| {
                self.field(column).cloned().ok_or_else(|| {
                    format!(
                        "the rows of view \"{}\" have column \"{column}\", which the view does not list",
                        request.view
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        let columns: String = kept
            .iter()
            .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
            .collect::<Vec<String>>()
            .join(", ");
        let limit: String = match request.limit {
            Some(limit) => format!(" LIMIT {limit}"),
            None => String::new(),
        };
        let sql: String = format!("SELECT {columns} FROM ({}) AS r{limit}", planned.sql);
        Ok((sql, Arc::new(Schema::new(fields)), rows.metrics.clone()))
    }

    /// The view's rows one by one, as `planned_rows` plans `request`, read as the warehouse computes them, each with its requested dimensions then its requested metrics, NULL for one with no value on a row.
    fn read_rows<'a>(
        &'a self,
        request: &MetricRequest,
        cancelled: &'a AtomicBool,
    ) -> Result<MetricRows<'a>, EngineError> {
        let (sql, schema, valued) = self.planned_rows(request).map_err(internal)?;
        let batches: Batches<'a> = blocking(|| {
            self.warehouse
                .answer(&sql, &schema, &self.context, cancelled)
        })
        .map_err(internal)?;
        let positions: Vec<Option<usize>> = request
            .group_by
            .iter()
            .enumerate()
            .map(|(position, _)| Some(position))
            .chain(
                request
                    .metrics
                    .iter()
                    .map(|metric| valued_position(&valued, metric, request.group_by.len())),
            )
            .collect();
        Ok(batch_rows(batches, positions))
    }
}

/// Each row of `batches`, read one batch at a time where the runtime lets other tasks go on meanwhile, as the values at `positions` in it, NULL where a position is `None`; a batch the warehouse could not read ends the rows with its error.
fn batch_rows<'a>(mut batches: Batches<'a>, positions: Vec<Option<usize>>) -> MetricRows<'a> {
    let positions: Arc<[Option<usize>]> = positions.into();
    Box::new(
        std::iter::from_fn(move || blocking(|| batches.next()))
            .flat_map(move |batch| rows_of(batch, Arc::clone(&positions))),
    )
}

/// The rows of `batch`, each as the values at `positions` in it (`row_values`), or the warehouse's error reading it.
fn rows_of(
    batch: Result<RecordBatch, String>,
    positions: Arc<[Option<usize>]>,
) -> MetricRows<'static> {
    match batch {
        Ok(batch) => {
            Box::new((0..batch.num_rows()).map(move |row| row_values(&batch, row, &positions)))
        }
        Err(problem) => Box::new(std::iter::once(Err(internal(problem)))),
    }
}

/// Row `row` of `batch` as the values at `positions` in it, NULL where a position is `None`.
fn row_values(
    batch: &RecordBatch,
    row: usize,
    positions: &[Option<usize>],
) -> Result<Vec<Value>, EngineError> {
    let mut values: Vec<Value> = Vec::with_capacity(positions.len());
    for position in positions {
        values.push(match position {
            Some(position) => engine_value(batch.column(*position).as_ref(), row)?,
            None => Value::Null,
        });
    }
    Ok(values)
}

/// Where `metric` is in a row of the view's rows read one by one, past its `dimensions` columns then among `valued`, the metrics with a value on a row; None when it has none.
fn valued_position(valued: &[String], metric: &str, dimensions: usize) -> Option<usize> {
    let position: usize = valued.iter().position(|each| each == metric)?;
    Some(dimensions + position)
}

impl MetricSource for ViewSource {
    fn plans(&self, request: &MetricRequest) -> Result<(), String> {
        match request.rows {
            true => self.planned_rows(request).map(|_| ()),
            false => self.planned(request).map(|_| ()),
        }
    }

    fn rows<'a>(
        &'a self,
        request: &MetricRequest,
        cancelled: &'a AtomicBool,
    ) -> Result<MetricRows<'a>, EngineError> {
        if request.rows {
            return self.read_rows(request, cancelled);
        }
        let (planned, schema) = self.planned(request).map_err(internal)?;
        let mut positions: Vec<Option<usize>> = Vec::new();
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
            positions.push(Some(position));
        }
        let batches: Batches<'a> = blocking(|| {
            self.warehouse
                .answer(&planned.sql, &schema, &self.context, cancelled)
        })
        .map_err(internal)?;
        Ok(batch_rows(batches, positions))
    }
}

/// `work`, which blocks, run where the runtime lets other tasks go on meanwhile: on a multi-threaded runtime it hands this thread's tasks to another first.
fn blocking<T>(work: impl FnOnce() -> T) -> T {
    match Handle::try_current().map(|handle| handle.runtime_flavor()) {
        Ok(RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// The value at `row` of `array`, a column the warehouse returned typed as the view lists it (`arrow_types`), as the engine holds it.
fn engine_value(array: &dyn Array, row: usize) -> Result<Value, EngineError> {
    if array.is_null(row) {
        return Ok(Value::Null);
    }
    Ok(match array.data_type() {
        DataType::Boolean => Value::Bool(downcast::<BooleanArray>(array)?.value(row)),
        DataType::Int8 => Value::Int2(i16::from(array.as_primitive::<Int8Type>().value(row))),
        DataType::Int16 => Value::Int2(array.as_primitive::<Int16Type>().value(row)),
        DataType::UInt8 => Value::Int2(i16::from(array.as_primitive::<UInt8Type>().value(row))),
        DataType::Int32 => Value::Int4(array.as_primitive::<Int32Type>().value(row)),
        DataType::UInt16 => Value::Int4(i32::from(array.as_primitive::<UInt16Type>().value(row))),
        DataType::Int64 => Value::Int8(array.as_primitive::<Int64Type>().value(row)),
        DataType::UInt32 => Value::Int8(i64::from(array.as_primitive::<UInt32Type>().value(row))),
        DataType::UInt64 => Value::Numeric(Numeric::Finite {
            digits: BigInt::from(array.as_primitive::<UInt64Type>().value(row)),
            scale: 0,
        }),
        DataType::Decimal128(_, scale) if *scale >= 0 => Value::Numeric(Numeric::Finite {
            digits: BigInt::from(downcast::<Decimal128Array>(array)?.value(row)),
            scale: scale.unsigned_abs().into(),
        }),
        DataType::Float32 => Value::Float4(downcast::<Float32Array>(array)?.value(row)),
        DataType::Float64 => Value::Float8(downcast::<Float64Array>(array)?.value(row)),
        DataType::Utf8 => Value::Text(array.as_string::<i32>().value(row).to_owned()),
        DataType::Date32 => Value::Date(postgres_days(
            array.as_primitive::<Date32Type>().value(row),
        )?),
        DataType::Timestamp(TimeUnit::Microsecond, zone) => {
            let micros: i64 =
                postgres_micros(array.as_primitive::<TimestampMicrosecondType>().value(row))?;
            match zone {
                Some(_) => Value::TimestampTz(micros),
                None => Value::Timestamp(micros),
            }
        }
        other => {
            return Err(internal(format!(
                "the warehouse returned a value sqlmetric dev cannot send: {other}"
            )));
        }
    })
}

/// `array` as the array of type `T` its data type says it is.
fn downcast<T: 'static>(array: &dyn Array) -> Result<&T, EngineError> {
    array.as_any().downcast_ref::<T>().ok_or_else(|| {
        internal(format!(
            "the warehouse returned a column of {} sqlmetric dev cannot read",
            array.data_type()
        ))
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
