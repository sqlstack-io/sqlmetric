//! The query's own shape, and the final select combining each metric's groups.

use std::collections::BTreeMap;

use crate::catalog::main::row_grain::row_grain;
use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::check_query_filter::check_query_filter;
use crate::ir::models::{Column, OrderKey, SemanticModel, SemanticProject, SemanticView};
use crate::ir::types::{Grain, Granularity, ProjectFormat};
use crate::planner::_helpers::rows::{all_input_ctes, present, quoted};
use crate::planner::_helpers::time::time_window;
use crate::planner::_helpers::tree::{default_grain, metric_columns, metric_trees, shared_inputs};
use crate::planner::_helpers::view::{key_part, viewed_query};
use crate::planner::models::{BaseInput, MetricQuery, PlannedQuery, QueryShape, TimeWindow};
use crate::planner::types::{DeclaredSources, Dialect, Planning};
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::models::DimensionTarget;

/// Each of the query's own filters that is not valid SQL or reaches beyond the allowed expressions; the view's filters are the project's and are not checked here.
fn filter_diagnostics(query: &MetricQuery) -> Vec<Diagnostic> {
    query
        .filters
        .iter()
        .filter_map(|filter| filter_diagnostic(filter))
        .collect()
}

/// Why `filter`, one of the query's own, is refused, or `None` when it is allowed.
fn filter_diagnostic(filter: &str) -> Option<Diagnostic> {
    let error = check_query_filter(filter).err()?;
    Some(Diagnostic::error(
        DiagnosticCode::InvalidExpression,
        format!("filter \"{filter}\" is not valid SQL: {error}"),
        None,
    ))
}

/// Problems with the query's own shape: no metrics, or a column named twice.
pub(crate) fn shape_diagnostics(query: &MetricQuery) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if query.metrics.is_empty() {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::UnknownReference,
            "the query names no metric".to_owned(),
            None,
        ));
    }
    let mut seen: Vec<&String> = Vec::new();
    for column in query.group_by.iter().chain(&query.metrics) {
        if seen.contains(&column) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::DuplicateName,
                format!("the query names \"{column}\" twice"),
                None,
            ));
        }
        seen.push(column);
    }
    diagnostics
}

/// `diagnostics` without repeats, in first-seen order.
pub(crate) fn distinct(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut unique: Vec<Diagnostic> = Vec::new();
    for diagnostic in diagnostics {
        if !unique.contains(&diagnostic) {
            unique.push(diagnostic);
        }
    }
    unique
}

/// The group-bys every metric shares, which of them read metric time, and its finest granularity.
pub(crate) fn query_shape(
    project: &SemanticProject,
    query: &MetricQuery,
    (window, default_grain): (TimeWindow, Option<Granularity>),
) -> QueryShape {
    let mut metric_time: Vec<(String, Granularity)> = Vec::new();
    let mut finest: Option<Granularity> = None;
    for reference in &query.group_by {
        if let Ok(DimensionTarget::MetricTime { granularity }) =
            resolve_dimension(project, reference, &[])
        {
            if let Some(grain) = granularity.or(default_grain) {
                metric_time.push((reference.clone(), grain));
            }
            finest = match (finest, granularity.or(default_grain)) {
                (Some(current), Some(read)) => Some(current.min(read)),
                (current, read) => current.or(read),
            };
        }
    }
    QueryShape {
        group_by: query.group_by.clone(),
        metric_time,
        finest,
        default_grain,
        window,
        spine_filters: Vec::new(),
        metric_filters: query.view.is_none(),
        row_filters: row_filters(project, query),
    }
}

/// The metrics per entity `query`'s filters may read as `QueryShape::row_filters` says: none outside a semantic view, or in a view with no single row grain.
fn row_filters(project: &SemanticProject, query: &MetricQuery) -> Vec<String> {
    let view: Option<&SemanticView> = project
        .views
        .iter()
        .find(|view| query.view.as_ref() == Some(&view.name));
    let Some(Ok(grain)) = view.map(|view| row_grain(project, view)) else {
        return Vec::new();
    };
    grain
        .metrics
        .iter()
        .map(|metric| format!("{}__{metric}", grain.entity))
        .collect()
}

/// The final `SELECT` of each `(column, sql)` in `metrics`, over the inputs `b0`.. full outer joined on the group-bys.
pub(crate) fn combined(
    query: &MetricQuery,
    input_columns: &[Vec<String>],
    metrics: &[(String, String)],
) -> String {
    let names: Vec<String> = (0..input_columns.len())
        .map(|index| format!("b{index}"))
        .collect();
    let full_grain = |index: &usize| input_columns[*index].len() == query.group_by.len();
    let (full, regrouped): (Vec<usize>, Vec<usize>) = (0..names.len()).partition(full_grain);
    let full_names: Vec<String> = full.iter().map(|index| names[*index].clone()).collect();
    let mut selected: Vec<String> = Vec::new();
    for reference in &query.group_by {
        let column: String = quoted(reference);
        let reads: Vec<String> = full_names
            .iter()
            .map(|name| format!("{name}.{column}"))
            .collect();
        selected.push(match reads.as_slice() {
            [one] => format!("{one} AS {column}"),
            _ => format!("COALESCE({}) AS {column}", reads.join(", ")),
        });
    }
    for name in &names {
        selected.push(format!("{name}.{}", quoted(name)));
        selected.push(format!("{name}.{}", quoted(&present(name))));
    }
    let mut from: String = full_names.first().cloned().unwrap_or_default();
    for (position, name) in full_names.iter().enumerate().skip(1) {
        if query.group_by.is_empty() {
            from.push_str(&format!("\nCROSS JOIN {name}"));
            continue;
        }
        let earlier: &[String] = full_names.get(..position).unwrap_or_default();
        let conditions: Vec<String> = query
            .group_by
            .iter()
            .map(|reference| join_condition(earlier, name, &quoted(reference)))
            .collect();
        from.push_str(&format!(
            "\nFULL OUTER JOIN {name} ON {}",
            conditions.join(" AND ")
        ));
    }
    for index in regrouped {
        let name: &str = &names[index];
        let conditions: Vec<String> = input_columns[index]
            .iter()
            .map(|reference| join_condition(&full_names, name, &quoted(reference)))
            .collect();
        from.push_str(&match conditions.is_empty() {
            true => format!("\nCROSS JOIN {name}"),
            false => format!("\nLEFT JOIN {name} ON {}", conditions.join(" AND ")),
        });
    }
    let mut outer: Vec<String> = query.group_by.iter().map(|column| quoted(column)).collect();
    outer.extend(
        metrics
            .iter()
            .map(|(column, sql)| format!("{sql} AS {}", quoted(column))),
    );
    format!(
        "SELECT {}\nFROM (\nSELECT {}\nFROM {from}\n) AS joined",
        outer.join(", "),
        selected.join(", ")
    )
}

/// `name`'s `column` matching the first non-null `column` of the `earlier` metrics.
fn join_condition(earlier: &[String], name: &str, column: &str) -> String {
    let reads: Vec<String> = earlier
        .iter()
        .map(|other| format!("{other}.{column}"))
        .collect();
    let left: String = match reads.as_slice() {
        [one] => one.clone(),
        _ => format!("COALESCE({})", reads.join(", ")),
    };
    format!("{left} IS NOT DISTINCT FROM {name}.{column}")
}

/// Whether `reference`, read from `home`, names the same dimension as one of `names` at any grain, such as `metric_time__month` for `metric_time` or `order__channel` for `orders.channel`; a composite key part, such as `order_line__order_id`, reads its entity.
pub(crate) fn reads_any(
    project: &SemanticProject,
    home: &[&str],
    (reference, names): (&str, &[String]),
) -> bool {
    if names.iter().any(|name| name == reference) {
        return true;
    }
    let Ok(read) = resolve_dimension(project, reference, home) else {
        return key_part(project, reference, home)
            .is_some_and(|(entity, _)| reads_any(project, home, (&entity, names)));
    };
    names.iter().any(
        |name| match (resolve_dimension(project, name, home), &read) {
            (Ok(DimensionTarget::MetricTime { .. }), DimensionTarget::MetricTime { .. }) => true,
            (
                Ok(DimensionTarget::Model {
                    model,
                    name,
                    entity_path,
                    ..
                }),
                DimensionTarget::Model {
                    model: read_model,
                    name: read_name,
                    entity_path: read_path,
                    ..
                },
            ) => {
                model == *read_model
                    && name == *read_name
                    && (entity_path == *read_path || entity_path.is_empty() || read_path.is_empty())
            }
            _ => false,
        },
    )
}

/// The query's `group_by` columns `input` is grouped by and joined on, as its grain keeps them.
pub(crate) fn input_columns(
    project: &SemanticProject,
    input: &BaseInput<'_>,
    group_by: &[String],
) -> Vec<String> {
    let home: &[&str] = &[input.model.name.as_str()];
    group_by
        .iter()
        .filter(|reference| match &input.grain {
            Some(Grain::KeepOnly(names)) => reads_any(project, home, (reference, names)),
            Some(Grain::Exclude(names)) => !reads_any(project, home, (reference, names)),
            Some(Grain::Include { .. }) | None => true,
        })
        .cloned()
        .collect()
}

/// The group-bys each input is grouped by and joined on, and the error when every input drops one, which leaves no rows to report each group on.
pub(crate) fn inputs_grouping(
    project: &SemanticProject,
    query: &MetricQuery,
    inputs: &[&BaseInput<'_>],
) -> (Vec<Vec<String>>, Option<Diagnostic>) {
    let columns_read: Vec<Vec<String>> = inputs
        .iter()
        .map(|input| input_columns(project, input, &query.group_by))
        .collect();
    let full: bool = columns_read
        .iter()
        .any(|columns| columns.len() == query.group_by.len());
    let problem: Option<Diagnostic> = (!columns_read.is_empty() && !full).then(|| {
        Diagnostic::error(
            DiagnosticCode::Unsupported,
            "every metric of the query changes its grain to drop a group-by, so no metric gives the \
             query's groups; add a metric at the query's grain"
                .to_owned(),
            None,
        )
    });
    (columns_read, problem)
}

/// `shape` grouped by `group_by` instead, with the same window, widened to the query's finest grain as every other input's is.
pub(crate) fn regrouped(
    project: &SemanticProject,
    shape: &QueryShape,
    group_by: Vec<String>,
) -> QueryShape {
    let query: MetricQuery = MetricQuery {
        group_by,
        ..MetricQuery::default()
    };
    QueryShape {
        finest: shape.finest,
        metric_filters: shape.metric_filters,
        row_filters: shape.row_filters.clone(),
        ..query_shape(project, &query, (shape.window.clone(), shape.default_grain))
    }
}

/// `plan_query`, where `metric_filters` false refuses filters reading a metric, as inside another metric filter. A query of a view naming dimensions and no metric lists the groups of the view's metrics that can be computed by those dimensions, under the view's filters and rls, and returns only the dimensions.
pub(crate) fn planned_query(
    project: &SemanticProject,
    query: &MetricQuery,
    metric_filters: bool,
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    let view: Option<&SemanticView> = project
        .views
        .iter()
        .find(|view| query.metrics.is_empty() && Some(&view.name) == query.view.as_ref());
    let Some(view) = view.filter(|_| !query.group_by.is_empty()) else {
        return planned_metrics(project, query, (metric_filters, false));
    };
    let mut grouped: Vec<String> = Vec::new();
    let mut refusals: Vec<Diagnostic> = Vec::new();
    for metric in &view.metrics {
        let alone: MetricQuery = MetricQuery {
            metrics: vec![metric.clone()],
            ..query.clone()
        };
        match planned_metrics(project, &alone, (metric_filters, false)) {
            Ok(_) => grouped.push(metric.clone()),
            Err(diagnostics) => refusals.extend(diagnostics),
        }
    }
    if grouped.is_empty() {
        return Err(distinct(refusals));
    }
    let asked: MetricQuery = MetricQuery {
        metrics: grouped,
        ..query.clone()
    };
    planned_metrics(project, &asked, (metric_filters, true))
}

/// The SQL computing `query`'s metrics, one row per group, returning only its group-bys when `values_only`; or why it cannot be planned.
fn planned_metrics(
    project: &SemanticProject,
    query: &MetricQuery,
    (metric_filters, values_only): (bool, bool),
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    let refused: Vec<Diagnostic> = filter_diagnostics(query);
    if !refused.is_empty() {
        return Err(refused);
    }
    let viewed: MetricQuery = viewed_query(project, query)?;
    let view_filters: usize = viewed.filters.len() - query.filters.len();
    let query: &MetricQuery = &viewed;
    let mut diagnostics: Vec<Diagnostic> = shape_diagnostics(query);
    let window: TimeWindow = time_window(query).unwrap_or_else(|diagnostic| {
        diagnostics.push(diagnostic);
        TimeWindow {
            start: None,
            end: None,
        }
    });
    let (nodes, unresolved) = metric_trees(project, (&query.metrics, &query.filters), view_filters);
    diagnostics.extend(unresolved);
    let inputs: Vec<&BaseInput<'_>> = shared_inputs(&nodes);
    let (default_grain, untimed) = default_grain(project, &query.metrics, &nodes);
    diagnostics.extend(untimed);
    let mut shape: QueryShape = query_shape(project, query, (window, default_grain));
    shape.metric_filters &= metric_filters;
    let (ctes, reads, uncomputable) = all_input_ctes(project, &inputs, &shape);
    diagnostics.extend(uncomputable);
    let (metrics, invalid) = metric_columns(&query.metrics, &nodes, &inputs);
    diagnostics.extend(invalid);
    let (columns_read, ungrouped) = inputs_grouping(project, query, &inputs);
    diagnostics.extend(ungrouped);
    if !diagnostics.is_empty() {
        return Err(distinct(diagnostics));
    }
    let answered: Vec<String> = match values_only {
        true => Vec::new(),
        false => query.metrics.clone(),
    };
    let mut columns: Vec<String> = query.group_by.clone();
    columns.extend(answered.iter().cloned());
    Ok(PlannedQuery {
        sql: format!(
            "WITH {}\n{}",
            ctes.join(",\n"),
            match values_only {
                true => group_values(
                    (&columns, &query.metrics),
                    combined(query, &columns_read, &metrics),
                ),
                false => combined(query, &columns_read, &metrics),
            }
        ),
        columns,
        metrics: answered,
        order_by: Vec::new(),
        limit: None,
        order_from: None,
        declared: declared_sources(project, &reads)?,
        physical_relations: reads
            .iter()
            .filter_map(|relation| {
                Some((
                    relation.clone(),
                    project.physical_relations.get(relation)?.clone(),
                ))
            })
            .collect(),
        reads,
    })
}

/// `select`, which returns the group-bys and then `metrics`, those of a view planned to find the groups a query naming only dimensions lists, returning the group-bys alone, `group_by`, of each group where a metric has a value; a group whose every metric is null, such as the period after the data that a time shift reaches, holds no value.
fn group_values((group_by, metrics): (&[String], &[String]), select: String) -> String {
    let kept: Vec<String> = group_by.iter().map(|column| quoted(column)).collect();
    let valued: Vec<String> = metrics
        .iter()
        .map(|metric| format!("{} IS NOT NULL", quoted(metric)))
        .collect();
    format!(
        "SELECT {}\nFROM (\n{select}\n) AS answered\nWHERE {}",
        kept.join(", "),
        valued.join(" OR ")
    )
}

/// The known columns of each relation read, omitting conflicting declarations.
fn declared_sources(
    project: &SemanticProject,
    reads: &[String],
) -> Result<DeclaredSources, Vec<Diagnostic>> {
    let mut declared: BTreeMap<String, Option<Vec<(String, String)>>> = BTreeMap::new();
    if let Some(spine) = &project.time_spine
        && reads.contains(&spine.relation)
        && let Some(data_type) = &spine.data_type
    {
        if !matches!(
            data_type.trim().to_ascii_uppercase().as_str(),
            "DATE" | "TIMESTAMP"
        ) {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::UnknownType,
                format!(
                    "time spine {}.{} has unsupported type `{data_type}`; use DATE or TIMESTAMP",
                    spine.relation, spine.column
                ),
                None,
            )]);
        }
        declared.insert(
            spine.relation.clone(),
            Some(vec![(spine.column.clone(), data_type.clone())]),
        );
    }
    for (relation, columns) in project
        .semantic_models
        .iter()
        .filter(|model: &&SemanticModel| reads.contains(&model.relation))
        .filter_map(declared_model)
    {
        let known: &mut Option<Vec<(String, String)>> =
            declared.entry(relation).or_insert_with(|| Some(Vec::new()));
        *known = known
            .take()
            .and_then(|known: Vec<(String, String)>| merged_columns(known, columns));
    }
    Ok(declared
        .into_iter()
        .filter_map(|(relation, columns)| Some((relation, columns?)))
        .collect())
}

/// `known` with `columns` added, or None when one of them has another type in `known`; names and types are compared ignoring case, as SQLBabel reads them.
fn merged_columns(
    known: Vec<(String, String)>,
    columns: Vec<(String, String)>,
) -> Option<Vec<(String, String)>> {
    let mut merged: Vec<(String, String)> = known;
    for (name, data_type) in columns {
        match merged
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(&name))
        {
            Some((_, known)) if known.eq_ignore_ascii_case(&data_type) => {}
            Some(_) => return None,
            None => merged.push((name, data_type)),
        }
    }
    Some(merged)
}

/// A model's relation and its declared columns, when every column declares a type.
fn declared_model(model: &SemanticModel) -> Option<(String, Vec<(String, String)>)> {
    let columns: Vec<(String, String)> = typed_columns(model.columns.as_deref()?)?;
    Some((model.relation.clone(), columns))
}

/// Each column as its name and type, when every column declares a type.
fn typed_columns(columns: &[Column]) -> Option<Vec<(String, String)>> {
    columns
        .iter()
        .map(|column: &Column| Some((column.name.clone(), column.data_type.clone()?)))
        .collect()
}

impl From<Dialect> for Planning {
    fn from(dialect: Dialect) -> Self {
        match dialect {
            Dialect::Duckdb => Self::Duckdb,
            _ => Self::Warehouse,
        }
    }
}

impl Planning {
    /// Plan a metric query using the selected source type checks.
    pub fn plan_query(
        self,
        project: &SemanticProject,
        query: &MetricQuery,
    ) -> Result<PlannedQuery, Vec<Diagnostic>> {
        let planned: PlannedQuery = self.plan_unordered(project, query)?;
        planned.ordered(order_and_limit(project, query))
    }

    /// `plan_query` without its order and limit.
    pub(crate) fn plan_unordered(
        self,
        project: &SemanticProject,
        query: &MetricQuery,
    ) -> Result<PlannedQuery, Vec<Diagnostic>> {
        if self != Self::Duckdb
            || (!project
                .semantic_models
                .iter()
                .any(|model| model.columns_partial)
                && !project
                    .time_spine
                    .as_ref()
                    .is_some_and(|spine| spine.data_type.is_some()))
        {
            return planned_query(project, query, true);
        }
        let mut project = project.clone();
        for model in &mut project.semantic_models {
            if model.columns_partial {
                model.columns = None;
                model.columns_partial = false;
            }
        }
        if let Some(spine) = &mut project.time_spine {
            spine.data_type = None;
        }
        planned_query(&project, query, true)
    }
}

/// The order and limit `query` answers with: each its own when it sets it, else that of the view it reads whole, as `mf query --saved-query` overrides them one at a time, with what set them when the view's apply.
fn order_and_limit<'a>(
    project: &'a SemanticProject,
    query: &'a MetricQuery,
) -> (&'a [OrderKey], Option<u64>, Option<String>) {
    let whole: Option<&SemanticView> = project.views.iter().find(|view| {
        query.metrics.is_empty()
            && query.group_by.is_empty()
            && Some(&view.name) == query.view.as_ref()
    });
    let (view_order, view_limit): (&[OrderKey], Option<u64>) =
        whole.map_or((&[], None), |view| (&view.order_by, view.limit));
    let order_by: &[OrderKey] = match query.order_by.is_empty() {
        true => view_order,
        false => &query.order_by,
    };
    let from_view: bool = (query.order_by.is_empty() && !view_order.is_empty())
        || (query.limit.is_none() && view_limit.is_some());
    let kind: &str = match project.format {
        ProjectFormat::MetricFlow => "saved query",
        _ => "view",
    };
    let from: Option<String> = whole
        .filter(|_| from_view)
        .map(|view| format!("the {kind} `{}`", view.name));
    (order_by, query.limit.or(view_limit), from)
}

impl PlannedQuery {
    /// This query with its rows ordered by `order_by`, then by every other column so ties come out the same each time, and cut to `limit` rows; unchanged when both are empty. Refused when a key names a column the query does not select.
    pub(crate) fn ordered(
        self,
        (order_by, limit, order_from): (&[OrderKey], Option<u64>, Option<String>),
    ) -> Result<Self, Vec<Diagnostic>> {
        let planned: PlannedQuery = self;
        if order_by.is_empty() && limit.is_none() {
            return Ok(planned);
        }
        let mut refused: Vec<Diagnostic> = Vec::new();
        for key in order_by {
            if !planned.columns.contains(&key.name) {
                refused.push(Diagnostic::error(
                    DiagnosticCode::InvalidExpression,
                    format!(
                        "the query orders by {}, which it does not select; order by a metric or dimension it selects: {}",
                        key.name,
                        planned.columns.join(", ")
                    ),
                    None,
                ));
            }
        }
        if !refused.is_empty() {
            return Err(refused);
        }
        let mut terms: Vec<String> = Vec::new();
        for key in order_by {
            let direction: &str = if key.descending { " DESC" } else { "" };
            terms.push(format!("{}{direction}", quoted_name(&key.name)));
        }
        for column in &planned.columns {
            if !order_by.iter().any(|key| &key.name == column) {
                terms.push(quoted_name(column));
            }
        }
        let limited: String = limit.map_or_else(String::new, |limit| format!("\nLIMIT {limit}"));
        Ok(PlannedQuery {
            sql: format!(
                "SELECT *\nFROM (\n{}\n) AS ordered\nORDER BY {}{limited}",
                planned.sql,
                terms.join(", ")
            ),
            order_by: order_by.to_vec(),
            limit,
            order_from,
            ..planned
        })
    }
}

/// `name` as a quoted SQL identifier.
fn quoted_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
