//! `MetricScanExec`: runs a `MetricScan`'s SQL on the DuckDB target and hands its rows to DataFusion.

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::array::{ArrayRef, RecordBatch, new_empty_array};
use datafusion::arrow::datatypes::{DataType, SchemaRef};
use datafusion::catalog::Session;
use datafusion::common::tree_node::TreeNodeRecursion;
use datafusion::common::{DataFusionError, Result, ScalarValue};
use datafusion::execution::context::QueryPlanner;
use datafusion::execution::{SendableRecordBatchStream, TaskContext};
use datafusion::logical_expr::physical_planning_context::PhysicalPlanningContext;
use datafusion::logical_expr::{LogicalPlan, UserDefinedLogicalNode};
use datafusion::physical_expr::{EquivalenceProperties, PhysicalExpr};
use datafusion::physical_plan::execution_plan::{Boundedness, EmissionType};
use datafusion::physical_plan::stream::RecordBatchReceiverStreamBuilder;
use datafusion::physical_plan::{
    DisplayAs, DisplayFormatType, ExecutionPlan, Partitioning, PlanProperties,
};
use datafusion::physical_planner::{DefaultPhysicalPlanner, ExtensionPlanner, PhysicalPlanner};
use duckdb::types::Value;

use crate::dev::_helpers::pushdown::metric_scan::MetricScan;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::arrow_types::arrow_type;

/// Runs a metric scan's SQL on the target, as one partition.
#[derive(Debug)]
pub(crate) struct MetricScanExec {
    /// The DuckDB SQL.
    sql: String,
    /// The rows' columns, in the SQL's order.
    schema: SchemaRef,
    /// The target, and the cache its answers go through.
    warehouse: Arc<Warehouse>,
    /// One bounded partition.
    properties: Arc<PlanProperties>,
}

impl MetricScanExec {
    /// The exec answering `scan` from `warehouse`.
    fn new(scan: &MetricScan, warehouse: Arc<Warehouse>) -> Self {
        let schema: SchemaRef = Arc::clone(scan.schema.inner());
        let properties = PlanProperties::new(
            EquivalenceProperties::new(Arc::clone(&schema)),
            Partitioning::UnknownPartitioning(1),
            EmissionType::Final,
            Boundedness::Bounded,
        );
        Self {
            sql: scan.sql.clone(),
            schema,
            warehouse,
            properties: Arc::new(properties),
        }
    }
}

impl DisplayAs for MetricScanExec {
    fn fmt_as(
        &self,
        _format: DisplayFormatType,
        formatter: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let columns: Vec<&str> = self
            .schema
            .fields()
            .iter()
            .map(|field| field.name().as_str())
            .collect();
        write!(formatter, "MetricScanExec: {}", columns.join(", "))
    }
}

impl ExecutionPlan for MetricScanExec {
    fn name(&self) -> &str {
        "MetricScanExec"
    }

    fn properties(&self) -> &Arc<PlanProperties> {
        &self.properties
    }

    fn children(&self) -> Vec<&Arc<dyn ExecutionPlan>> {
        Vec::new()
    }

    fn apply_expressions(
        &self,
        _visit: &mut dyn FnMut(&Arc<dyn PhysicalExpr>) -> Result<TreeNodeRecursion>,
    ) -> Result<TreeNodeRecursion> {
        Ok(TreeNodeRecursion::Continue)
    }

    fn with_new_children(
        self: Arc<Self>,
        _children: Vec<Arc<dyn ExecutionPlan>>,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        Ok(self)
    }

    fn execute(
        &self,
        _partition: usize,
        _context: Arc<TaskContext>,
    ) -> Result<SendableRecordBatchStream> {
        let mut builder = RecordBatchReceiverStreamBuilder::new(Arc::clone(&self.schema), 1);
        let sender = builder.tx();
        let (sql, schema, warehouse) = (
            self.sql.clone(),
            Arc::clone(&self.schema),
            Arc::clone(&self.warehouse),
        );
        builder.spawn_blocking(move || {
            let _ = sender.blocking_send(warehouse.answer(&sql, &schema));
            Ok(())
        });
        Ok(builder.build())
    }
}

/// The rows `sql` returns on `connection`, typed as `schema`.
pub(crate) fn rows(
    connection: &duckdb::Connection,
    sql: &str,
    schema: &SchemaRef,
) -> Result<RecordBatch> {
    let external = |error: duckdb::Error| DataFusionError::External(Box::new(error));
    let described: Vec<(String, String)> = connection
        .prepare(&format!("DESCRIBE {sql}"))
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .and_then(Iterator::collect)
        })
        .map_err(external)?;
    if let Some(changed) = changed_column(&described, schema) {
        return Err(DataFusionError::Execution(format!(
            "the target's column {changed} changed type since sqlmetric dev started; restart sqlmetric dev"
        )));
    }
    let mut statement = connection.prepare(sql).map_err(external)?;
    let mut rows = statement.query([]).map_err(external)?;
    let mut columns: Vec<Vec<ScalarValue>> = vec![Vec::new(); schema.fields().len()];
    while let Some(row) = rows.next().map_err(external)? {
        for (index, field) in schema.fields().iter().enumerate() {
            let value: Value = row.get(index).map_err(external)?;
            columns[index].push(scalar(value, field.data_type())?);
        }
    }
    let arrays: Vec<ArrayRef> = columns
        .into_iter()
        .zip(schema.fields())
        .map(|(values, field)| {
            if values.is_empty() {
                Ok(new_empty_array(field.data_type()))
            } else {
                ScalarValue::iter_to_array(values)
            }
        })
        .collect::<Result<_>>()?;
    Ok(RecordBatch::try_new(Arc::clone(schema), arrays)?)
}

/// The first column `described`, DuckDB's description of a scan's rows as names and types, types differently from `schema`, which holds the types listed when the server started.
fn changed_column(described: &[(String, String)], schema: &SchemaRef) -> Option<String> {
    schema
        .fields()
        .iter()
        .zip(described)
        .find(|(field, (_, type_name))| &arrow_type(type_name) != field.data_type())
        .map(|(field, _)| format!("\"{}\"", field.name()))
}

/// A DuckDB value as a scalar of `data_type`, the type the view lists its column at.
fn scalar(value: Value, data_type: &DataType) -> Result<ScalarValue> {
    let read: ScalarValue = match value {
        Value::Null => return ScalarValue::try_from(data_type),
        Value::Boolean(flag) => ScalarValue::Boolean(Some(flag)),
        Value::TinyInt(number) => ScalarValue::Int8(Some(number)),
        Value::SmallInt(number) => ScalarValue::Int16(Some(number)),
        Value::Int(number) => ScalarValue::Int32(Some(number)),
        Value::BigInt(number) => ScalarValue::Int64(Some(number)),
        Value::HugeInt(number) => ScalarValue::Decimal128(Some(number), 38, 0),
        Value::UTinyInt(number) => ScalarValue::UInt8(Some(number)),
        Value::USmallInt(number) => ScalarValue::UInt16(Some(number)),
        Value::UInt(number) => ScalarValue::UInt32(Some(number)),
        Value::UBigInt(number) => ScalarValue::UInt64(Some(number)),
        Value::Float(number) => ScalarValue::Float32(Some(number)),
        Value::Double(number) => ScalarValue::Float64(Some(number)),
        Value::Decimal(number) => ScalarValue::Decimal128(
            Some(number.value()),
            number.width(),
            i8::try_from(number.scale()).unwrap_or(i8::MAX),
        ),
        Value::Timestamp(unit, instant) => ScalarValue::TimestampMicrosecond(
            Some(match unit {
                duckdb::types::TimeUnit::Second => instant.saturating_mul(1_000_000),
                duckdb::types::TimeUnit::Millisecond => instant.saturating_mul(1_000),
                duckdb::types::TimeUnit::Microsecond => instant,
                duckdb::types::TimeUnit::Nanosecond => instant / 1_000,
            }),
            None,
        ),
        Value::Date32(days) => ScalarValue::Date32(Some(days)),
        Value::Text(text) | Value::Enum(text) => ScalarValue::Utf8(Some(text)),
        other => {
            return Err(DataFusionError::Execution(format!(
                "the warehouse returned a value sqlmetric dev cannot send: {other:?}"
            )));
        }
    };
    if &read.data_type() == data_type {
        Ok(read)
    } else {
        read.cast_to(data_type)
    }
}

/// Plans each `MetricScan` as a `MetricScanExec` reading from the warehouse.
#[derive(Debug)]
struct MetricScanPlanner {
    /// The target, and the cache its answers go through.
    warehouse: Arc<Warehouse>,
}

#[async_trait]
impl ExtensionPlanner for MetricScanPlanner {
    async fn plan_extension(
        &self,
        _planner: &dyn PhysicalPlanner,
        node: &dyn UserDefinedLogicalNode,
        _logical_inputs: &[&LogicalPlan],
        _physical_inputs: &[Arc<dyn ExecutionPlan>],
        _session: &dyn Session,
        _planning_context: &PhysicalPlanningContext,
    ) -> Result<Option<Arc<dyn ExecutionPlan>>> {
        Ok(node
            .as_any()
            .downcast_ref::<MetricScan>()
            .map(|scan| -> Arc<dyn ExecutionPlan> {
                Arc::new(MetricScanExec::new(scan, Arc::clone(&self.warehouse)))
            }))
    }
}

/// DataFusion's physical planner, with metric scans answered from the warehouse.
#[derive(Debug)]
pub(crate) struct MetricQueryPlanner {
    /// The target, and the cache its answers go through.
    pub(crate) warehouse: Arc<Warehouse>,
}

#[async_trait]
impl QueryPlanner for MetricQueryPlanner {
    async fn create_physical_plan(
        &self,
        logical_plan: &LogicalPlan,
        session: &dyn Session,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        DefaultPhysicalPlanner::with_extension_planners(vec![Arc::new(MetricScanPlanner {
            warehouse: Arc::clone(&self.warehouse),
        })])
        .create_physical_plan(logical_plan, session)
        .await
    }
}
