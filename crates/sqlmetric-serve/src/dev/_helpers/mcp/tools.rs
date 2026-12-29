//! MCP's three tools, each over the views one caller reads: `search_metrics` finds views, metrics and dimensions by name or description, `describe_view` lists a view's metrics, dimensions and time grains, and `query_metrics` answers a semantic SQL query over one view, as `sqlmetric query --sql` does, with the caller's context.

use std::sync::Arc;

use duckdb::arrow::array::{Array, AsArray, RecordBatch};
use duckdb::arrow::datatypes::{DataType, Field, Schema, SchemaRef, TimeUnit};
use serde_json::{Map, Value, json};
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::planner::models::PlannedQuery;
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::constants::{
    DESCRIBE_VIEW, MAX_ROWS, MAX_RUNNING_QUERIES, METRIC_TIME_PREFIX, QUERY_METRICS,
    QUERY_METRICS_DESCRIPTION, QUERY_TIMEOUT, SEARCH_METRICS,
};
use crate::dev::models::{Cancellation, HttpCaller};

/// The `query_metrics` calls that may run at once, each holding a permit until its query ends, even one that ran past `QUERY_TIMEOUT` and was answered as refused, so callers cannot fill the server's blocking threads.
static QUERY_PERMITS: Semaphore = Semaphore::const_new(MAX_RUNNING_QUERIES);

/// The tools, as `tools/list` lists them: each name, what it does and the arguments it takes.
pub(crate) fn listed_tools() -> Value {
    json!([
        {
            "name": SEARCH_METRICS,
            "description": "Find the semantic views, metrics and dimensions you may read whose name, label or description contains the query, without regard to case. An empty query lists them all.",
            "inputSchema": {
                "type": "object",
                "properties": {"query": {"type": "string", "description": "Words to look for, such as revenue or region."}},
                "required": ["query"]
            }
        },
        {
            "name": DESCRIBE_VIEW,
            "description": "List one semantic view's metrics and dimensions with their SQL types, and the time grains its metric_time columns answer at.",
            "inputSchema": {
                "type": "object",
                "properties": {"view": {"type": "string", "description": "The view's name, as search_metrics returns it."}},
                "required": ["view"]
            }
        },
        {
            "name": QUERY_METRICS,
            "description": QUERY_METRICS_DESCRIPTION,
            "inputSchema": {
                "type": "object",
                "properties": {"sql": {"type": "string", "description": "One semantic SQL statement: SELECT <metrics and dimensions, by the names describe_view lists> FROM <view> [WHERE <condition on dimensions>] [GROUP BY <the selected dimensions>]."}},
                "required": ["sql"]
            }
        }
    ])
}

/// What the tool `name` answers with `arguments` for `caller`, describing its views from `project`; why it cannot, such as an unknown tool, a missing argument, or a query the planner refuses.
pub(crate) async fn called_tool(
    name: &str,
    arguments: &Map<String, Value>,
    (caller, project): (&HttpCaller, &SemanticProject),
) -> Result<Value, String> {
    let text_argument = |key: &str| -> Result<String, String> {
        match arguments.get(key) {
            Some(Value::String(text)) => Ok(text.clone()),
            _ => Err(format!("{name} takes a {key} string")),
        }
    };
    match name {
        SEARCH_METRICS => Ok(searched(&text_argument("query")?, caller, project)),
        DESCRIBE_VIEW => described(&text_argument("view")?, caller, project),
        QUERY_METRICS => queried(&text_argument("sql")?, caller).await,
        _ => Err(format!("there is no tool {name}")),
    }
}

/// The views of `project` `caller` reads, with the metrics and dimensions of each whose name, label or description contains `query`, or all of a view's whose own does; views with no match left out.
fn searched(query: &str, caller: &HttpCaller, project: &SemanticProject) -> Value {
    let needle: String = query.to_lowercase();
    let hit = |texts: &[Option<&str>]| -> bool {
        needle.is_empty()
            || texts
                .iter()
                .flatten()
                .any(|text| text.to_lowercase().contains(&needle))
    };
    let mut found: Vec<Value> = Vec::new();
    for view in &project.views {
        let Some(served) = caller.catalog.views.get(&view.name) else {
            continue;
        };
        let whole: bool = hit(&[
            Some(view.name.as_str()),
            view.label.as_deref(),
            view.description.as_deref(),
        ]);
        let mut metrics: Vec<Value> = Vec::new();
        let mut dimensions: Vec<Value> = Vec::new();
        for field in served.fields() {
            let column: &String = field.name();
            let (label, description) = column_texts(project, column);
            if whole || hit(&[Some(column.as_str()), label, description]) {
                let entry: Value = json!({"name": column, "description": description});
                match served.metrics.contains(column) {
                    true => metrics.push(entry),
                    false => dimensions.push(entry),
                }
            }
        }
        if whole || !metrics.is_empty() || !dimensions.is_empty() {
            found.push(json!({
                "view": view.name,
                "description": view.description,
                "metrics": metrics,
                "dimensions": dimensions,
            }));
        }
    }
    json!({ "views": found })
}

/// The view `name` of those `caller` reads: its metrics and dimensions with their SQL types and descriptions, and the grains its metric time answers at; refused for a view `caller` does not read, without saying whether it exists.
fn described(name: &str, caller: &HttpCaller, project: &SemanticProject) -> Result<Value, String> {
    let served: &Arc<ViewTable> = caller
        .catalog
        .views
        .get(name)
        .ok_or_else(|| format!("you read no view named {name}; search_metrics lists yours"))?;
    let view_description: Option<&str> = project
        .views
        .iter()
        .find(|view| view.name == name)
        .and_then(|view| view.description.as_deref());
    let mut metrics: Vec<Value> = Vec::new();
    let mut dimensions: Vec<Value> = Vec::new();
    let mut grains: Vec<&str> = Vec::new();
    for field in served.fields() {
        let column: &String = field.name();
        let (_, description) = column_texts(project, column);
        let entry: Value = json!({
            "name": column,
            "type": type_name(field.data_type()),
            "description": description,
        });
        if served.metrics.contains(column) {
            metrics.push(entry);
        } else {
            if let Some(grain) = column.strip_prefix(METRIC_TIME_PREFIX) {
                grains.push(grain);
            }
            dimensions.push(entry);
        }
    }
    Ok(json!({
        "view": name,
        "description": view_description,
        "metrics": metrics,
        "dimensions": dimensions,
        "time_granularities": grains,
    }))
}

/// The rows `sql`, one semantic SQL query over a view `caller` reads, answers when planned with the caller's context, so its view's rls and default filters apply, and run on the warehouse as `sqlmetric query --sql` runs it: its columns, typed as the view lists them, and up to `MAX_ROWS` rows sorted by their values, each value as DuckDB writes it as text, with whether more were cut. Refused, with the planner's reason, for anything but such a query, and for one that runs past `QUERY_TIMEOUT` or while `MAX_RUNNING_QUERIES` others run.
async fn queried(sql: &str, caller: &HttpCaller) -> Result<Value, String> {
    let catalog = &caller.catalog;
    let planned: PlannedQuery = sqlmetric::plan_sql(&catalog.project, sql, &catalog.context)
        .map_err(|diagnostics| {
            diagnostics
                .iter()
                .map(sqlmetric::render_diagnostic)
                .collect::<Vec<String>>()
                .join("; ")
        })?;
    let mut columns: Vec<Value> = Vec::new();
    for column in &planned.columns {
        let data_type: Option<&DataType> = catalog
            .views
            .values()
            .find_map(|view| view.field(column))
            .map(Field::data_type);
        let type_name: String = data_type.map_or_else(|| "text".to_owned(), type_name);
        columns.push(json!({"name": column, "type": type_name}));
    }
    let schema: SchemaRef = Arc::new(Schema::new(
        planned
            .columns
            .iter()
            .map(|column| Field::new(column, DataType::Utf8, true))
            .collect::<Vec<Field>>(),
    ));
    let text_sql: String = sqlmetric::sorted_sql(&planned, true);
    let Ok(permit) = QUERY_PERMITS.try_acquire() else {
        return Err(format!(
            "{MAX_RUNNING_QUERIES} queries are running already; try again once one ends"
        ));
    };
    let (warehouse, context) = (Arc::clone(&catalog.warehouse), catalog.context.clone());
    let cancellation: Cancellation = Cancellation::default();
    let cancelled = Arc::clone(&cancellation.0);
    let run = spawn_blocking(move || {
        let read = || -> Result<Vec<Vec<Option<String>>>, String> {
            let mut rows: Vec<Vec<Option<String>>> = Vec::new();
            for batch in warehouse.answer(&text_sql, &schema, &context, &cancelled)? {
                rows.extend(text_rows(&batch?));
                if rows.len() > MAX_ROWS {
                    break;
                }
            }
            Ok(rows)
        };
        let answered = read();
        drop(permit);
        answered
    });
    let rows: Vec<Vec<Option<String>>> = timeout(QUERY_TIMEOUT, run)
        .await
        .map_err(|_| "the query ran past query_metrics' time limit".to_owned())?
        .map_err(|error| format!("the query failed: {error}"))??;
    drop(cancellation);
    let truncated: bool = rows.len() > MAX_ROWS;
    let mut written: Vec<Value> = Vec::new();
    for row in rows.into_iter().take(MAX_ROWS) {
        let values: Vec<Value> = row
            .into_iter()
            .map(|value| value.map_or(Value::Null, Value::String))
            .collect();
        written.push(Value::Array(values));
    }
    Ok(json!({
        "columns": columns,
        "rows": written,
        "truncated": truncated,
    }))
}

/// Each row of `batch`, whose columns are all text, as its values, NULL as none.
fn text_rows(batch: &RecordBatch) -> Vec<Vec<Option<String>>> {
    let mut rows: Vec<Vec<Option<String>>> = Vec::new();
    for row in 0..batch.num_rows() {
        let values: Vec<Option<String>> = batch
            .columns()
            .iter()
            .map(|column| {
                (!column.is_null(row)).then(|| column.as_string::<i32>().value(row).to_owned())
            })
            .collect();
        rows.push(values);
    }
    rows
}

/// The label and description of the metric or dimension a view lists as `column`, from `project`: a metric by its name, a dimension by its name as `model.dimension` or by the last part of an entity path such as `customer__region__region_name`.
fn column_texts<'project>(
    project: &'project SemanticProject,
    column: &str,
) -> (Option<&'project str>, Option<&'project str>) {
    if let Some(metric) = project.metrics.iter().find(|metric| metric.name == column) {
        return (metric.label.as_deref(), metric.description.as_deref());
    }
    let (model, dimension) = match column.split_once('.') {
        Some((model, dimension)) => (Some(model), dimension),
        None => (None, column.rsplit("__").next().unwrap_or(column)),
    };
    project
        .semantic_models
        .iter()
        .filter(|semantic_model| model.is_none_or(|model| semantic_model.name == model))
        .flat_map(|semantic_model| &semantic_model.dimensions)
        .find(|candidate| candidate.name == dimension)
        .map_or((None, None), |found| {
            (found.label.as_deref(), found.description.as_deref())
        })
}

/// The PostgreSQL name of the type a column of `data_type` holds, such as `int8` or `timestamptz`; `text` for a type with no closer one.
fn type_name(data_type: &DataType) -> String {
    match data_type {
        DataType::Boolean => "bool",
        DataType::Int8 | DataType::Int16 | DataType::UInt8 => "int2",
        DataType::Int32 | DataType::UInt16 => "int4",
        DataType::Int64 | DataType::UInt32 => "int8",
        DataType::UInt64 | DataType::Decimal128(_, _) => "numeric",
        DataType::Float32 => "float4",
        DataType::Float64 => "float8",
        DataType::Date32 => "date",
        DataType::Timestamp(TimeUnit::Microsecond, None) => "timestamp",
        DataType::Timestamp(TimeUnit::Microsecond, Some(_)) => "timestamptz",
        _ => "text",
    }
    .to_owned()
}
