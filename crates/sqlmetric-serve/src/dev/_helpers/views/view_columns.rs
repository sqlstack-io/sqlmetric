//! Each column a semantic view lists, typed as the warehouse returns it.

use duckdb::arrow::datatypes::{DataType, Field};
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::{SemanticProject, SemanticView};
use sqlmetric::planner::models::{MetricQuery, PlannedQuery};

use crate::dev::_helpers::views::arrow_types::arrow_type;
use crate::dev::constants::{METRIC_TIME, TIME_GRAINS};

/// The view's columns: metric time at each grain it answers, its other dimensions, then its metrics, named as Semantic SQL names them, each typed by the first metric that answers by it; and each column left out, with why. Fails when no metric of the view answers with `context`, alone or by day, such as when its rls reads a key `context` lacks, or when the warehouse returns none of its metrics.
pub(crate) fn view_columns(
    project: &SemanticProject,
    view: &SemanticView,
    (connection, context): (&duckdb::Connection, &QueryContext),
) -> Result<(Vec<Field>, Vec<String>), String> {
    if view.metrics.is_empty() {
        return Err("it offers no metric".to_owned());
    }
    let probe = |metrics: &[&str], group_by: &[&str]| -> Result<PlannedQuery, String> {
        planned(project, view, (metrics, group_by), context)
    };
    let answered = |metric: &str| -> Result<PlannedQuery, String> {
        probe(&[metric], &[])
            .or_else(|error| probe(&[metric], &["metric_time__day"]).map_err(|_| error))
    };
    let answers: Vec<Result<PlannedQuery, String>> =
        view.metrics.iter().map(|metric| answered(metric)).collect();
    if answers.iter().all(Result::is_err) {
        return Err(answers
            .into_iter()
            .find_map(Result::err)
            .unwrap_or_default());
    }
    let typed_by_any_metric = |column: &str| -> Result<DataType, String> {
        let mut first_error: Option<String> = None;
        for metric in &view.metrics {
            match probe(&[metric], &[column])
                .or_else(|error| probe(&[metric], &[column, "metric_time__day"]).map_err(|_| error))
                .and_then(|planned| column_type(connection, &planned, column))
            {
                Ok(data_type) => return Ok(data_type),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        Err(first_error.unwrap_or_default())
    };
    let mut fields: Vec<Field> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    let mut add = |column: String, outcome: Result<DataType, String>| match outcome {
        Ok(data_type) => fields.push(Field::new(column, data_type, true)),
        Err(reason) => omitted.push(format!("view {} column {column}: {reason}", view.name)),
    };
    for dimension in &view.dimensions {
        if dimension == METRIC_TIME {
            for grain in TIME_GRAINS {
                let column: String = format!("{METRIC_TIME}__{grain}");
                if let Ok(data_type) = typed_by_any_metric(&column) {
                    add(column, Ok(data_type));
                }
            }
        } else {
            add(dimension.clone(), typed_by_any_metric(dimension));
        }
    }
    let mut no_metric_typed: Option<String> = None;
    let mut metrics_typed: bool = false;
    for (metric, answer) in view.metrics.iter().zip(answers) {
        let outcome: Result<DataType, String> =
            answer.and_then(|planned| column_type(connection, &planned, metric));
        match &outcome {
            Ok(_) => metrics_typed = true,
            Err(reason) => {
                no_metric_typed.get_or_insert_with(|| format!("metric {metric}: {reason}"));
            }
        }
        add(metric.clone(), outcome);
    }
    if !metrics_typed {
        return Err(no_metric_typed.unwrap_or_default());
    }
    Ok((fields, omitted))
}

/// The type the warehouse returns `metric` of `view` as, planned alone, or by day when it answers only by a time grain.
pub(crate) fn metric_type(
    project: &SemanticProject,
    view: &SemanticView,
    metric: &str,
    (connection, context): (&duckdb::Connection, &QueryContext),
) -> Result<DataType, String> {
    planned(project, view, (&[metric], &[]), context)
        .or_else(|error| {
            planned(project, view, (&[metric], &["metric_time__day"]), context).map_err(|_| error)
        })
        .and_then(|planned| column_type(connection, &planned, metric))
}

/// The plan of `metrics` by `group_by` through `view`, or its diagnostics as one line.
fn planned(
    project: &SemanticProject,
    view: &SemanticView,
    (metrics, group_by): (&[&str], &[&str]),
    context: &QueryContext,
) -> Result<PlannedQuery, String> {
    let query: MetricQuery = MetricQuery {
        view: Some(view.name.clone()),
        metrics: metrics.iter().map(|metric| (*metric).to_owned()).collect(),
        group_by: group_by.iter().map(|name| (*name).to_owned()).collect(),
        filters: Vec::new(),
        start_time: None,
        end_time: None,
        context: context.clone(),
        order_by: Vec::new(),
        limit: None,
    };
    sqlmetric::plan_query(project, &query).map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(sqlmetric::render_diagnostic)
            .collect::<Vec<String>>()
            .join("; ")
    })
}

/// The Arrow type of `column` in the rows `planned` returns, as DuckDB describes them.
fn column_type(
    connection: &duckdb::Connection,
    planned: &PlannedQuery,
    column: &str,
) -> Result<DataType, String> {
    let mut statement = connection
        .prepare(&format!("DESCRIBE {}", planned.sql))
        .map_err(|error| error.to_string())?;
    let described: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .and_then(Iterator::collect)
        .map_err(|error| error.to_string())?;
    described
        .into_iter()
        .find(|(name, _)| name == column)
        .map(|(_, type_name)| arrow_type(&type_name))
        .ok_or_else(|| "the warehouse returned no such column".to_owned())
}
