//! `MetricScanExec`: runs a `MetricScan`'s SQL on the DuckDB target and hands its rows to DataFusion.

use std::fmt;
use std::sync::{Arc, Mutex};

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

use crate::dev::_helpers::metric_scan::MetricScan;

/// The DuckDB connection metric scans read through, shared by every client.
pub(crate) type SharedConnection = Arc<Mutex<duckdb::Connection>>;

/// Runs a metric scan's SQL on the target, as one partition.
#[derive(Debug)]
pub(crate) struct MetricScanExec {
    /// The DuckDB SQL.
    sql: String,
    /// The rows' columns, in the SQL's order.
    schema: SchemaRef,
    /// The target.
    connection: SharedConnection,
    /// One bounded partition.
    properties: Arc<PlanProperties>,
}

impl MetricScanExec {
    /// The exec answering `scan` through `connection`.
    fn new(scan: &MetricScan, connection: SharedConnection) -> Self {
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
            connection,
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
        let (sql, schema, connection) = (
            self.sql.clone(),
            Arc::clone(&self.schema),
            Arc::clone(&self.connection),
        );
        builder.spawn_blocking(move || {
            let _ = sender.blocking_send(rows(&connection, &sql, &schema));
            Ok(())
        });
        Ok(builder.build())
    }
}

/// The rows `sql` returns on `connection`, typed as `schema`.
fn rows(connection: &SharedConnection, sql: &str, schema: &SchemaRef) -> Result<RecordBatch> {
    let external = |error: duckdb::Error| DataFusionError::External(Box::new(error));
    let connection: duckdb::Connection = connection
        .lock()
        .map_err(|_| DataFusionError::Execution("the warehouse connection is unusable".to_owned()))?
        .try_clone()
        .map_err(external)?;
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

/// Plans each `MetricScan` as a `MetricScanExec` reading through the shared connection.
#[derive(Debug)]
struct MetricScanPlanner {
    /// The target.
    connection: SharedConnection,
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
                Arc::new(MetricScanExec::new(scan, Arc::clone(&self.connection)))
            }))
    }
}

/// DataFusion's physical planner, with metric scans run on the target.
#[derive(Debug)]
pub(crate) struct MetricQueryPlanner {
    /// The target.
    pub(crate) connection: SharedConnection,
}

#[async_trait]
impl QueryPlanner for MetricQueryPlanner {
    async fn create_physical_plan(
        &self,
        logical_plan: &LogicalPlan,
        session: &dyn Session,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        DefaultPhysicalPlanner::with_extension_planners(vec![Arc::new(MetricScanPlanner {
            connection: Arc::clone(&self.connection),
        })])
        .create_physical_plan(logical_plan, session)
        .await
    }
}
