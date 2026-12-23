//! `MetricPushdown`: answers each aggregate over a semantic view with one metric query the core plans.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::datatypes::{Field, Schema};
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, DFSchema, DataFusionError, Result};
use datafusion::datasource::DefaultTableSource;
use datafusion::logical_expr::{Aggregate, Expr, Extension, LogicalPlan, Projection, TableScan};
use datafusion::optimizer::optimizer::ApplyOrder;
use datafusion::optimizer::{OptimizerConfig, OptimizerRule};
use sqlmetric::context::types::QueryContext;
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::planner::models::{MetricQuery, PlannedQuery};

use crate::dev::_helpers::pushdown::group_keys::{group_key, only_aggregated};
use crate::dev::_helpers::pushdown::metric_scan::MetricScan;
use crate::dev::_helpers::views::filter_text::filter_text;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::constants::FEATURE_NOT_SUPPORTED;
use crate::dev::errors::PostgresError;

/// The aggregates that leave a metric unchanged over a group holding one row, as every group at the view's grain does.
const PASS_THROUGH: [&str; 3] = ["sum", "min", "max"];

/// Rewrites `Aggregate → [Filter | Projection | alias]* → TableScan(view)` into the same aggregate over a `MetricScan`, which returns one row per group of the query's own dimensions; a group-by that buckets metric time, such as `date_trunc('month', metric_time__day)`, reads metric time at that grain, so each row still falls in a group of its own. Over one row, SUM, MIN and MAX of a metric are the metric, so the aggregate keeps the plan's columns and types. Any other aggregate, a metric outside one, or a dimension aggregated without being grouped is refused, so no metric is computed from raw rows.
#[derive(Debug)]
pub(crate) struct MetricPushdown {
    /// The project the core plans against.
    pub(crate) project: Arc<SemanticProject>,
    /// The caller context every query is planned with.
    pub(crate) context: QueryContext,
}

impl OptimizerRule for MetricPushdown {
    fn name(&self) -> &str {
        "sqlmetric_pushdown"
    }

    fn apply_order(&self) -> Option<ApplyOrder> {
        Some(ApplyOrder::TopDown)
    }

    fn supports_rewrite(&self) -> bool {
        true
    }

    fn rewrite(
        &self,
        plan: LogicalPlan,
        _config: &dyn OptimizerConfig,
    ) -> Result<Transformed<LogicalPlan>> {
        let LogicalPlan::Aggregate(aggregate) = &plan else {
            return Ok(Transformed::no(plan));
        };
        let Some((view, expressions)) = view_read(aggregate)? else {
            return Ok(Transformed::no(plan));
        };
        let rewritten: LogicalPlan = self.answer(aggregate, view, expressions)?;
        Ok(Transformed::yes(rewritten))
    }
}

impl MetricPushdown {
    /// `aggregate` over a metric scan of `view`, given its group-bys, aggregates and filters read in the view's columns.
    fn answer(
        &self,
        aggregate: &Aggregate,
        view: ViewTable,
        expressions: Vec<Expr>,
    ) -> Result<LogicalPlan> {
        let groups: usize = aggregate.group_expr.len();
        let aggregates: usize = aggregate.aggr_expr.len();
        let (group_expr, rest) = expressions.split_at(groups);
        let (aggr_expr, filters) = rest.split_at(aggregates);
        let mut group_by: Vec<String> = Vec::new();
        let mut regrouped: Vec<Expr> = Vec::new();
        for group in group_expr {
            let (name, over_scan) = group_key(group, &view).map_err(DataFusionError::Plan)?;
            if !group_by.contains(&name) {
                group_by.push(name);
            }
            regrouped.push(over_scan);
        }
        let mut read_metrics: Vec<String> = Vec::new();
        for aggregated in aggr_expr {
            read_metrics.extend(
                aggregated_metrics(aggregated, &view, &group_by).map_err(DataFusionError::Plan)?,
            );
        }
        let metrics: Vec<String> = view
            .metrics
            .iter()
            .filter(|metric| read_metrics.contains(metric))
            .cloned()
            .collect();
        if metrics.is_empty() {
            return Err(DataFusionError::Plan(format!(
                "a query on semantic view \"{}\" aggregates at least one of its metrics with SUM, MIN or MAX",
                view.name
            )));
        }
        let filters: Vec<String> = filters
            .iter()
            .map(|condition| filter_text(condition, &view))
            .collect::<Result<_, _>>()
            .map_err(DataFusionError::Plan)?;
        let query: MetricQuery = MetricQuery {
            view: Some(view.name.clone()),
            metrics: metrics.clone(),
            group_by: group_by.clone(),
            filters: filters.clone(),
            start_time: None,
            end_time: None,
            context: self.context.clone(),
        };
        let planned: PlannedQuery = sqlmetric::plan_query(&self.project, &query)
            .map_err(|diagnostics: Vec<Diagnostic>| refusal(&diagnostics))?;
        let fields: Vec<Field> = planned
            .columns
            .iter()
            .map(|column| {
                view.field(column).cloned().ok_or_else(|| {
                    DataFusionError::Plan(format!(
                        "view \"{}\" lists no column \"{column}\" the planned query returns",
                        view.name
                    ))
                })
            })
            .collect::<Result<_>>()?;
        let scan: MetricScan = MetricScan {
            view: view.name.clone(),
            metrics,
            group_by,
            filters,
            sql: planned.sql,
            schema: Arc::new(DFSchema::try_from(Schema::new(fields))?),
        };
        let unqualified = |expression: &Expr| -> Result<Expr> {
            expression
                .clone()
                .transform(|node| match node {
                    Expr::Column(column) => Ok(Transformed::yes(Expr::Column(
                        Column::new_unqualified(column.name),
                    ))),
                    other => Ok(Transformed::no(other)),
                })
                .data()
        };
        let answered: Aggregate = Aggregate::try_new(
            Arc::new(LogicalPlan::Extension(Extension {
                node: Arc::new(scan),
            })),
            regrouped.iter().map(unqualified).collect::<Result<_>>()?,
            aggr_expr.iter().map(unqualified).collect::<Result<_>>()?,
        )?;
        let renamed: Vec<Expr> = (0..aggregate.schema.fields().len())
            .map(|index| {
                let (qualifier, field) = aggregate.schema.qualified_field(index);
                Expr::Column(Column::from(answered.schema.qualified_field(index)))
                    .alias_qualified(qualifier.cloned(), field.name())
            })
            .collect();
        Ok(LogicalPlan::Projection(Projection::try_new(
            renamed,
            Arc::new(LogicalPlan::Aggregate(answered)),
        )?))
    }
}

/// The view `aggregate` reads, with its group-bys, then its aggregates, then each filter between them, all read in the view's columns; `None` when its input is anything but filters, projections and aliases over one semantic view.
fn view_read(aggregate: &Aggregate) -> Result<Option<(ViewTable, Vec<Expr>)>> {
    let mut expressions: Vec<Expr> = aggregate
        .group_expr
        .iter()
        .chain(&aggregate.aggr_expr)
        .cloned()
        .collect();
    let mut node: &LogicalPlan = aggregate.input.as_ref();
    loop {
        match node {
            LogicalPlan::Filter(filter) => {
                expressions.push(filter.predicate.clone());
                node = filter.input.as_ref();
            }
            LogicalPlan::Projection(projection) => {
                let replacements: Vec<Expr> = projection
                    .expr
                    .iter()
                    .map(|expression| expression.clone().unalias())
                    .collect();
                expressions = substituted(expressions, &projection.schema, replacements)?;
                node = projection.input.as_ref();
            }
            LogicalPlan::SubqueryAlias(alias) => {
                let input: &DFSchema = alias.input.schema();
                let replacements: Vec<Expr> = (0..input.fields().len())
                    .map(|index| Expr::Column(Column::from(input.qualified_field(index))))
                    .collect();
                expressions = substituted(expressions, &alias.schema, replacements)?;
                node = alias.input.as_ref();
            }
            LogicalPlan::TableScan(scan) => {
                let Some(view) = view_table(scan) else {
                    return Ok(None);
                };
                expressions.extend(scan.filters.iter().cloned());
                return Ok(Some((view, expressions)));
            }
            _ => return Ok(None),
        }
    }
}

/// The semantic view `scan` reads, if it reads one.
pub(crate) fn view_table(scan: &TableScan) -> Option<ViewTable> {
    let source: &dyn Any = scan.source.as_ref();
    let provider: &dyn Any = source
        .downcast_ref::<DefaultTableSource>()?
        .table_provider
        .as_ref();
    provider.downcast_ref::<ViewTable>().cloned()
}

/// `expressions` with each column of `schema` replaced by the expression at its position in `replacements`.
fn substituted(
    expressions: Vec<Expr>,
    schema: &DFSchema,
    replacements: Vec<Expr>,
) -> Result<Vec<Expr>> {
    let columns: HashMap<Column, Expr> = (0..schema.fields().len())
        .map(|index| Column::from(schema.qualified_field(index)))
        .zip(replacements)
        .collect();
    expressions
        .into_iter()
        .map(|expression| {
            expression
                .transform(|node| match node {
                    Expr::Column(column) => match columns.get(&column) {
                        Some(replacement) => Ok(Transformed::yes(replacement.clone())),
                        None => Ok(Transformed::no(Expr::Column(column))),
                    },
                    other => Ok(Transformed::no(other)),
                })
                .data()
        })
        .collect()
}

/// The metrics one aggregate reads, when it is SUM, MIN or MAX over metrics and grouped dimensions.
fn aggregated_metrics(
    aggregated: &Expr,
    view: &ViewTable,
    group_by: &[String],
) -> Result<Vec<String>, String> {
    let Expr::AggregateFunction(function) = aggregated.clone().unalias() else {
        return Err(format!(
            "a query on semantic view \"{}\" selects SUM, MIN or MAX of its metrics; {aggregated} is not one",
            view.name
        ));
    };
    let columns: Vec<String> = aggregated
        .column_refs()
        .into_iter()
        .map(|column| column.name.clone())
        .collect();
    let metrics: Vec<String> = columns
        .iter()
        .filter(|column| view.is_metric(column))
        .cloned()
        .collect();
    let name: String = function.func.name().to_lowercase();
    if !PASS_THROUGH.contains(&name.as_str()) {
        return Err(match metrics.first() {
            Some(metric) => only_aggregated(&view.name, metric),
            None => format!(
                "a query on semantic view \"{}\" selects SUM, MIN or MAX of its metrics; {aggregated} is not one",
                view.name
            ),
        });
    }
    if metrics.is_empty() {
        return Err(format!(
            "a query on semantic view \"{}\" selects SUM, MIN or MAX of its metrics; {aggregated} reads none",
            view.name
        ));
    }
    if let Some(ungrouped) = columns
        .iter()
        .find(|column| !view.is_metric(column) && !group_by.contains(column))
    {
        return Err(format!(
            "dimension \"{ungrouped}\" of semantic view \"{}\" is read inside {aggregated} without being grouped by",
            view.name
        ));
    }
    Ok(metrics)
}

/// The error the core's `diagnostics` on a view query are reported with, each rendered as `sqlmetric compile` renders it: refused with 0A000, as a feature PostgreSQL clients know is unsupported, when each is `SM012`, so the client reads the diagnostic itself rather than the optimizer rule that met it; a planning error otherwise.
fn refusal(diagnostics: &[Diagnostic]) -> DataFusionError {
    let message: String = diagnostics
        .iter()
        .map(sqlmetric::render_diagnostic)
        .collect::<Vec<String>>()
        .join("; ");
    if !diagnostics.is_empty()
        && diagnostics
            .iter()
            .all(|diagnostic: &Diagnostic| diagnostic.code == DiagnosticCode::Unsupported)
    {
        return DataFusionError::External(Box::new(PostgresError {
            code: FEATURE_NOT_SUPPORTED,
            message,
        }));
    }
    DataFusionError::Plan(message)
}
