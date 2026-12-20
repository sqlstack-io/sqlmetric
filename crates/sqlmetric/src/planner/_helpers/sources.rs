//! The models a query's rows read: each a subquery over its relation, left joined along entity paths.

use crate::graph::models::JoinStep;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::{Entity, SemanticModel, SemanticProject};
use crate::ir::types::{EntityKind, Granularity};
use crate::planner::_helpers::inputs::model_named;

/// The joined subqueries rows are read from; the first is the model whose metric is aggregated.
pub(crate) struct Sources<'project> {
    project: &'project SemanticProject,
    sources: Vec<Source<'project>>,
    home_time: Option<(String, Granularity)>,
}

/// One model read as `(SELECT <expressions> FROM <relation>) AS t<n>`.
struct Source<'project> {
    model: &'project SemanticModel,
    steps: Vec<JoinStep>,
    expressions: Vec<String>,
    condition: String,
}

impl<'project> Sources<'project> {
    /// Rows of `home`, whose metric time is `home_time`'s expression read at its granularity.
    pub(crate) fn new(
        project: &'project SemanticProject,
        home: &'project SemanticModel,
        home_time: Option<(String, Granularity)>,
    ) -> Self {
        Self {
            project,
            sources: vec![Source {
                model: home,
                steps: Vec::new(),
                expressions: Vec::new(),
                condition: String::new(),
            }],
            home_time,
        }
    }

    /// Whether a joined model keeps versions in a validity window.
    pub(crate) fn joins_versions(&self) -> bool {
        self.sources
            .iter()
            .skip(1)
            .any(|source| source.model.validity.is_some())
    }

    /// The relation of each model read, in join order.
    pub(crate) fn relations(&self) -> impl Iterator<Item = &'project str> + '_ {
        self.sources
            .iter()
            .map(|source| source.model.relation.as_str())
    }

    /// The model source `index` reads.
    pub(crate) fn model(&self, index: usize) -> Option<&'project SemanticModel> {
        self.sources.get(index).map(|source| source.model)
    }

    /// The column holding `expression` evaluated over source `index`'s relation, such as `t1.c0`.
    pub(crate) fn column(&mut self, index: usize, expression: &str) -> String {
        let Some(source) = self.sources.get_mut(index) else {
            return "NULL".to_owned();
        };
        let position: usize = match source.expressions.iter().position(|e| e == expression) {
            Some(position) => position,
            None => {
                source.expressions.push(expression.to_owned());
                source.expressions.len() - 1
            }
        };
        format!("t{index}.c{position}")
    }

    /// The home model's metric time at `granularity`, or its own granularity, or none when it has none.
    pub(crate) fn metric_time(&mut self, granularity: Option<Granularity>) -> Option<String> {
        let (expression, own) = self.home_time.clone()?;
        let column: String = self.column(0, &expression);
        Some(truncated(granularity.unwrap_or(own), &column))
    }

    /// The source at the end of `steps` from the home model, joining each step not yet joined.
    pub(crate) fn joined(&mut self, steps: &[JoinStep]) -> Result<usize, String> {
        let mut from: usize = 0;
        for length in 1..=steps.len() {
            let prefix: &[JoinStep] = steps.get(..length).unwrap_or_default();
            from = match self
                .sources
                .iter()
                .position(|source| source.steps == prefix)
            {
                Some(index) => index,
                None => self.join(from, prefix)?,
            };
        }
        Ok(from)
    }

    /// `FROM` and `LEFT OUTER JOIN` clauses reading every source.
    pub(crate) fn sql(&self) -> String {
        let mut clauses: Vec<String> = Vec::new();
        for (index, source) in self.sources.iter().enumerate() {
            let items: Vec<String> = source
                .expressions
                .iter()
                .enumerate()
                .map(|(position, expression)| format!("{expression} AS c{position}"))
                .collect();
            let items: String = if items.is_empty() {
                "1 AS c0".to_owned()
            } else {
                items.join(", ")
            };
            let subquery: String = format!(
                "(SELECT {items} FROM {}) AS t{index}",
                source.model.relation
            );
            clauses.push(if index == 0 {
                format!("FROM {subquery}")
            } else {
                format!("LEFT OUTER JOIN {subquery} ON {}", source.condition)
            });
        }
        clauses.join("\n")
    }

    /// Joins the last of `steps` from source `from`, on its entity's keys and any validity window.
    fn join(&mut self, from: usize, steps: &[JoinStep]) -> Result<usize, String> {
        let step: &JoinStep = steps
            .last()
            .ok_or_else(|| "an empty join path".to_owned())?;
        let from_model: &SemanticModel = self
            .model(from)
            .ok_or_else(|| format!("no source for model \"{}\"", step.from))?;
        let to_model: &'project SemanticModel = model_named(self.project, &step.to)
            .ok_or_else(|| format!("model \"{}\" is not defined", step.to))?;
        let (from_entity, to_entity) = joined_entities(from_model, to_model, &step.entity)
            .ok_or_else(|| {
                format!(
                    "model \"{}\" cannot join model \"{}\" on entity \"{}\"",
                    step.from, step.to, step.entity
                )
            })?;
        if from_entity.key.len() != to_entity.key.len() {
            return Err(format!(
                "entity \"{}\" has {} keys on model \"{}\" and {} on model \"{}\"",
                step.entity,
                from_entity.key.len(),
                step.from,
                to_entity.key.len(),
                step.to
            ));
        }
        let index: usize = self.sources.len();
        self.sources.push(Source {
            model: to_model,
            steps: steps.to_vec(),
            expressions: Vec::new(),
            condition: String::new(),
        });
        let mut conditions: Vec<String> = Vec::new();
        for (from_key, to_key) in from_entity.key.iter().zip(&to_entity.key) {
            let left: String = self.column(from, from_key);
            let right: String = self.column(index, to_key);
            conditions.push(format!("{left} = {right}"));
        }
        if let Some(validity) = &to_model.validity {
            conditions.extend(self.validity_conditions(
                index,
                to_model,
                (&validity.start, &validity.end),
            )?);
        }
        if let Some(source) = self.sources.get_mut(index) {
            source.condition = conditions.join(" AND ");
        }
        Ok(index)
    }

    /// The home row's metric time falling inside the version of source `index` it joins.
    fn validity_conditions(
        &mut self,
        index: usize,
        model: &SemanticModel,
        (start, end): (&str, &str),
    ) -> Result<Vec<String>, String> {
        let time: String = self.metric_time(None).ok_or_else(|| {
            format!(
                "model \"{}\" changes over time, and the metric joining it has no time dimension to pick a version",
                model.name
            )
        })?;
        let start_expression: &str = dimension_expression(model, start)?;
        let end_expression: &str = dimension_expression(model, end)?;
        let valid_from: String = self.column(index, start_expression);
        let valid_to: String = self.column(index, end_expression);
        Ok(vec![
            format!("{time} >= {valid_from}"),
            format!("({time} < {valid_to} OR {valid_to} IS NULL)"),
        ])
    }
}

/// `column` truncated to `granularity`.
pub(crate) fn truncated(granularity: Granularity, column: &str) -> String {
    format!("DATE_TRUNC('{}', {column})", granularity_name(granularity))
}

/// The entity `name` on `from`, and the entity of `to` it joins: its key of that name, or its own key for a role.
fn joined_entities<'model>(
    from: &'model SemanticModel,
    to: &'model SemanticModel,
    name: &str,
) -> Option<(&'model Entity, &'model Entity)> {
    let from_entity: &Entity = from
        .entities
        .iter()
        .find(|entity| entity.name == name && entity.kind != EntityKind::Natural)?;
    let to_entity: &Entity = if from_entity.references.is_some() {
        to.entities
            .iter()
            .find(|entity| matches!(entity.kind, EntityKind::Primary | EntityKind::Unique))?
    } else {
        to.entities
            .iter()
            .find(|entity| entity.name == name && entity.kind != EntityKind::Foreign)?
    };
    Some((from_entity, to_entity))
}

/// The SQL expression of `model`'s dimension `name`.
fn dimension_expression<'model>(
    model: &'model SemanticModel,
    name: &str,
) -> Result<&'model str, String> {
    model
        .dimensions
        .iter()
        .find(|dimension| dimension.name == name)
        .map(|dimension| dimension.expr.as_str())
        .ok_or_else(|| format!("model \"{}\" has no dimension \"{name}\"", model.name))
}
