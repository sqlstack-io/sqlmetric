//! `MetricScan`: one metric query of a semantic view, planned by the core, as a leaf of DataFusion's plan.

use std::cmp::Ordering;
use std::fmt;

use datafusion::common::{DFSchemaRef, Result};
use datafusion::logical_expr::{Expr, LogicalPlan, UserDefinedLogicalNodeCore};

/// A view's metrics by its dimensions: one row per group, its columns the group-bys then the metrics, as the core's SQL returns them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct MetricScan {
    /// The semantic view asked.
    pub(crate) view: String,
    /// The metrics, then the group-bys and filters, as the query names them; shown by EXPLAIN.
    pub(crate) metrics: Vec<String>,
    /// The dimensions grouped by.
    pub(crate) group_by: Vec<String>,
    /// The filters, as filter text.
    pub(crate) filters: Vec<String>,
    /// The DuckDB SQL the core planned.
    pub(crate) sql: String,
    /// The rows' columns.
    pub(crate) schema: DFSchemaRef,
}

impl PartialOrd for MetricScan {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let key = |scan: &Self| {
            (
                scan.view.clone(),
                scan.metrics.clone(),
                scan.group_by.clone(),
                scan.filters.clone(),
                scan.sql.clone(),
            )
        };
        match key(self).partial_cmp(&key(other)) {
            Some(Ordering::Equal) if self != other => None,
            ordering => ordering,
        }
    }
}

impl UserDefinedLogicalNodeCore for MetricScan {
    fn name(&self) -> &str {
        "MetricScan"
    }

    fn inputs(&self) -> Vec<&LogicalPlan> {
        Vec::new()
    }

    fn schema(&self) -> &DFSchemaRef {
        &self.schema
    }

    fn expressions(&self) -> Vec<Expr> {
        Vec::new()
    }

    fn fmt_for_explain(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "MetricScan: view={} metrics=[{}] group_by=[{}] filters=[{}]",
            self.view,
            self.metrics.join(", "),
            self.group_by.join(", "),
            self.filters.join(" AND ")
        )
    }

    fn with_exprs_and_inputs(&self, _exprs: Vec<Expr>, _inputs: Vec<LogicalPlan>) -> Result<Self> {
        Ok(self.clone())
    }
}
