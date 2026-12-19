//! `metric_inputs`: the metrics one metric reads directly.

use crate::expressions::errors::ExpressionError;
use crate::expressions::main::expression_references::expression_references;
use crate::ir::models::{Metric, MetricDefinition};

/// The metric references `metric` reads, as written: none for a base metric, one for a stage.
pub fn metric_inputs(metric: &Metric) -> Result<Vec<String>, ExpressionError> {
    match &metric.definition {
        MetricDefinition::Aggregate(_) => Ok(Vec::new()),
        MetricDefinition::Stage { metric } => Ok(vec![metric.clone()]),
        MetricDefinition::Expression { expr } => Ok(expression_references(expr)?
            .iter()
            .map(|reference| reference.dotted())
            .collect()),
    }
}
