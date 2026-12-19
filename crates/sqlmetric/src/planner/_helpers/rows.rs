//! One aggregate metric as two CTEs: its rows with every column the query reads, then their aggregation.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
use crate::expressions::main::rename_references::rename_references;
use crate::graph::models::JoinStep;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::{
    Dimension, Entity, NonAdditiveDimension, SemanticModel, SemanticProject, WindowChoice,
};
use crate::ir::types::Granularity;
use crate::planner::_helpers::aggregates::aggregate_sql;
use crate::planner::_helpers::paths::join_steps;
use crate::planner::_helpers::sources::{Sources, truncated};
use crate::planner::_helpers::time::window_conditions;
use crate::planner::models::{BaseInput, QueryShape};
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::models::DimensionTarget;

/// The column of the value a metric aggregates.
const VALUE: &str = "__value";

/// The column of the time a semi-additive metric keeps one value of.
const WINDOW_TIME: &str = "__window_time";

/// The CTEs `<name>_rows` and `<name>` computing `input` as column `<name>`, grouped by the query's dimensions.
pub(crate) fn input_ctes(
    project: &SemanticProject,
    input: &BaseInput<'_>,
    shape: &QueryShape,
    name: &str,
) -> Result<String, Diagnostic> {
    let home_time: Option<(String, Granularity)> = home_time(input)?;
    let own_granularity: Option<Granularity> = home_time.as_ref().map(|(_, own)| *own);
    let mut rows: Rows<'_, '_> = Rows {
        project,
        input,
        sources: Sources::new(project, input.model, home_time),
        items: Vec::new(),
        default_grain: shape.default_grain,
        own_grain: own_granularity,
    };
    for reference in &shape.group_by {
        let target: DimensionTarget = rows.target(reference)?;
        let sql: String = rows.dimension_sql(reference, &target)?;
        rows.push(reference, sql);
    }
    let value: String = rows.sources.column(0, &input.aggregate.expr);
    rows.push(VALUE, value);
    let mut conditions: Vec<String> = Vec::new();
    for filter in &input.filters {
        let condition: String = rows.filter(filter)?;
        conditions.push(format!("({condition})"));
    }
    let window: Option<String> = match &input.aggregate.non_additive {
        Some(non_additive) => Some(rows.semi_additive_window(non_additive, shape, name)?),
        None => None,
    };
    if shape.window.start.is_some() || shape.window.end.is_some() {
        let (time, own) = rows
            .sources
            .metric_time(None)
            .zip(own_granularity)
            .ok_or_else(|| {
                rows.error(
                    DiagnosticCode::InvalidTime,
                    "the query reads a window of metric time, but the metric has no time dimension"
                        .to_owned(),
                )
            })?;
        let grain: Granularity = shape.finest.or(shape.default_grain).unwrap_or(own);
        conditions.extend(window_conditions(&time, &shape.window, grain, own));
    }
    let items: Vec<String> = rows
        .items
        .iter()
        .map(|(alias, sql)| format!("{sql} AS {}", quoted(alias)))
        .collect();
    let mut rows_sql: String = format!("SELECT {}\n{}", items.join(", "), rows.sources.sql());
    if !conditions.is_empty() {
        rows_sql.push_str(&format!("\nWHERE {}", conditions.join(" AND ")));
    }
    let mut selected: Vec<String> = shape
        .group_by
        .iter()
        .map(|reference| format!("r.{}", quoted(reference)))
        .collect();
    selected.push(format!(
        "{} AS {}",
        aggregate_sql(input.aggregate.agg, &format!("r.{}", quoted(VALUE))),
        quoted(name)
    ));
    selected.push(format!("TRUE AS {}", quoted(&present(name))));
    let mut aggregate: String = format!("SELECT {}\nFROM {name}_rows AS r", selected.join(", "));
    if let Some(window) = window {
        aggregate.push_str(&format!("\n{window}"));
    }
    if !shape.group_by.is_empty() {
        aggregate.push_str("\nGROUP BY ALL");
    }
    Ok(format!(
        "{name}_rows AS (\n{rows_sql}\n),\n{name} AS (\n{aggregate}\n)"
    ))
}

/// The column that is true on the groups the input CTE `name` has a row for.
pub(crate) fn present(name: &str) -> String {
    format!("{name}__present")
}

/// `name` as a quoted identifier.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The expression and granularity of the time dimension `input` aggregates over, if it has one.
pub(crate) fn home_time(
    input: &BaseInput<'_>,
) -> Result<Option<(String, Granularity)>, Diagnostic> {
    let model: &SemanticModel = input.model;
    let Some(name) = input
        .aggregate
        .time_dimension
        .as_ref()
        .or(model.default_time_dimension.as_ref())
    else {
        return Ok(None);
    };
    match time_dimension(model, name) {
        Some(time) => Ok(Some(time)),
        None => Err(Diagnostic::error(
            DiagnosticCode::InvalidTime,
            format!(
                "metric \"{}\" aggregates over \"{name}\", which is not a time dimension of model \"{}\"",
                input.metric, model.name
            ),
            Some(input.origin),
        )),
    }
}

/// The dimension `name` of `model`.
fn dimension_named<'model>(model: &'model SemanticModel, name: &str) -> Option<&'model Dimension> {
    model
        .dimensions
        .iter()
        .find(|dimension| dimension.name == name)
}

/// The entity `name` of `model`.
fn entity_named<'model>(model: &'model SemanticModel, name: &str) -> Option<&'model Entity> {
    model.entities.iter().find(|entity| entity.name == name)
}

/// The expression and granularity of `model`'s time dimension `name`.
fn time_dimension(model: &SemanticModel, name: &str) -> Option<(String, Granularity)> {
    let dimension: &Dimension = dimension_named(model, name)?;
    Some((dimension.expr.clone(), dimension.time_granularity?))
}

/// The columns one aggregate metric's rows carry, and the sources they are read from.
struct Rows<'project, 'input> {
    project: &'project SemanticProject,
    input: &'input BaseInput<'project>,
    sources: Sources<'project>,
    items: Vec<(String, String)>,
    default_grain: Option<Granularity>,
    own_grain: Option<Granularity>,
}

impl Rows<'_, '_> {
    /// Adds column `alias` holding `sql`, unless the rows carry it already.
    fn push(&mut self, alias: &str, sql: String) {
        if !self.items.iter().any(|(existing, _)| existing == alias) {
            self.items.push((alias.to_owned(), sql));
        }
    }

    /// An error about this metric.
    fn error(&self, code: DiagnosticCode, message: String) -> Diagnostic {
        Diagnostic::error(
            code,
            format!("metric \"{}\": {message}", self.input.metric),
            None,
        )
    }

    /// The dimension `reference` names, read from this metric's model.
    fn target(&self, reference: &str) -> Result<DimensionTarget, Diagnostic> {
        resolve_dimension(self.project, reference, &[self.input.model.name.as_str()])
            .map_err(|message| self.error(DiagnosticCode::UnknownReference, message))
    }

    /// The SQL reading `target` on this metric's rows, joining the models on its path.
    fn dimension_sql(
        &mut self,
        reference: &str,
        target: &DimensionTarget,
    ) -> Result<String, Diagnostic> {
        let (model, name, entity_path, granularity) = match target {
            DimensionTarget::MetricTime { granularity } => {
                let grain: Option<Granularity> = granularity.or(self.default_grain);
                if let (Some(grain), Some(own)) = (grain, self.own_grain)
                    && grain < own
                {
                    return Err(self.error(
                        DiagnosticCode::InvalidTime,
                        format!(
                            "\"{reference}\" asks for {}, but the metric's time is only as fine as {}",
                            granularity_name(grain),
                            granularity_name(own)
                        ),
                    ));
                }
                return self.sources.metric_time(grain).ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidTime,
                        format!("\"{reference}\" needs a time dimension, and the metric has none"),
                    )
                });
            }
            DimensionTarget::Model {
                model,
                name,
                entity_path,
                granularity,
            } => (model, name, entity_path, granularity),
        };
        let steps: Vec<JoinStep> = join_steps(
            self.project,
            (&self.input.model.name, model),
            entity_path,
            reference,
        )
        .map_err(|(code, message)| self.error(code, message))?;
        let index: usize = self
            .sources
            .joined(&steps)
            .map_err(|message| self.error(DiagnosticCode::InvalidEntity, message))?;
        let read: Option<&SemanticModel> = self.sources.model(index);
        if let Some(dimension) = read.and_then(|read| dimension_named(read, name)) {
            let column: String = self.sources.column(index, &dimension.expr);
            return Ok(match dimension.time_granularity {
                Some(own) => truncated(granularity.unwrap_or(own), &column),
                None => column,
            });
        }
        match read.and_then(|read| entity_named(read, name)) {
            Some(entity) => match entity.key.as_slice() {
                [key] => Ok(self.sources.column(index, key)),
                _ => Err(self.error(
                    DiagnosticCode::Unsupported,
                    format!("\"{reference}\" groups by an entity with a composite key"),
                )),
            },
            None => Err(self.error(
                DiagnosticCode::UnknownReference,
                format!("\"{reference}\" names nothing on model \"{model}\""),
            )),
        }
    }

    /// `filter` over the joined sources, each dimension it names read as SQL and other single names as model columns.
    fn filter(&mut self, filter: &str) -> Result<String, Diagnostic> {
        let references = expression_references(filter).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })?;
        let mut renames: Vec<(String, String)> = Vec::new();
        for reference in references {
            let dotted: String = reference.dotted();
            let sql: String = match (self.target(&dotted), reference.parts.as_slice()) {
                (Ok(DimensionTarget::MetricTime { granularity: None }), _) => {
                    let own = DimensionTarget::MetricTime {
                        granularity: self.own_grain,
                    };
                    self.dimension_sql(&dotted, &own)?
                }
                (Ok(target), _) => self.dimension_sql(&dotted, &target)?,
                (Err(_), [column]) => self.sources.column(0, column),
                (Err(unresolved), _) => return Err(unresolved),
            };
            renames.push((dotted, format!("({sql})")));
        }
        rename_references(filter, &renames).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })
    }

    /// The join keeping only rows at the first or last time of `non_additive` in each window.
    fn semi_additive_window(
        &mut self,
        non_additive: &NonAdditiveDimension,
        shape: &QueryShape,
        name: &str,
    ) -> Result<String, Diagnostic> {
        let model: &SemanticModel = self.input.model;
        let time: (String, Granularity) = time_dimension(model, &non_additive.dimension)
            .ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidTime,
                    format!(
                        "it keeps one value of \"{}\", which is not a time dimension of model \"{}\"",
                        non_additive.dimension, model.name
                    ),
                )
            })?;
        let time_column: String = self.sources.column(0, &time.0);
        self.push(WINDOW_TIME, truncated(time.1, &time_column));
        let aggregated_over: Option<&String> = self
            .input
            .aggregate
            .time_dimension
            .as_ref()
            .or(model.default_time_dimension.as_ref());
        let windows_metric_time: bool = aggregated_over == Some(&non_additive.dimension);
        let mut keys: Vec<String> = Vec::new();
        for reference in &shape.group_by {
            let matches: bool = match self.target(reference) {
                Ok(DimensionTarget::MetricTime { .. }) => windows_metric_time,
                Ok(DimensionTarget::Model {
                    model: owner,
                    name: dimension,
                    ..
                }) => owner == model.name && dimension == non_additive.dimension,
                Err(_) => false,
            };
            if matches {
                keys.push(reference.clone());
                break;
            }
        }
        for entity_name in &non_additive.window_groupings {
            let key: String = match entity_named(model, entity_name) {
                Some(entity) if entity.key.len() == 1 => {
                    entity.key.first().cloned().unwrap_or_default()
                }
                _ => {
                    return Err(self.error(
                        DiagnosticCode::InvalidEntity,
                        format!(
                            "it keeps one value per \"{entity_name}\", which is no single-key entity of model \"{}\"",
                            model.name
                        ),
                    ));
                }
            };
            let alias: String = format!("__window_entity_{entity_name}");
            let column: String = self.sources.column(0, &key);
            self.push(&alias, column);
            keys.push(alias);
        }
        let choice: &str = match non_additive.keep {
            WindowChoice::Min => "MIN",
            WindowChoice::Max => "MAX",
        };
        let mut selected: Vec<String> = keys.iter().map(|key| quoted(key)).collect();
        selected.push(format!(
            "{choice}({}) AS {}",
            quoted(WINDOW_TIME),
            quoted(WINDOW_TIME)
        ));
        let mut conditions: Vec<String> = vec![format!(
            "r.{} = w.{}",
            quoted(WINDOW_TIME),
            quoted(WINDOW_TIME)
        )];
        conditions.extend(
            keys.iter()
                .map(|key| format!("r.{} = w.{}", quoted(key), quoted(key))),
        );
        let grouped: &str = if keys.is_empty() { "" } else { " GROUP BY ALL" };
        Ok(format!(
            "INNER JOIN (SELECT {} FROM {name}_rows{grouped}) AS w ON {}",
            selected.join(", "),
            conditions.join(" AND ")
        ))
    }
}
