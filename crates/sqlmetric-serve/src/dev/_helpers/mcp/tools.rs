//! MCP's three tools, each over the views one caller reads: `search_metrics` finds views, metrics and dimensions by name or description, `describe_view` lists a view's metrics, dimensions and time grains, and `query_metrics` answers SQL over the views with the same engine, views and rls as the Postgres wire protocol.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pgwire::api::Type;
use serde_json::{Map, Value, json};
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::{
    EngineError, MetricRequest, MetricRows, MetricSource, PgType, Prepared, SemanticView, Session,
    Statement, Value as EngineValue, execute, parse_statements, prepare, session_statement,
    type_oid, value_text,
};
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use crate::dev::_helpers::postgres::engine::request_session;
use crate::dev::constants::{
    DESCRIBE_VIEW, MAX_ROWS, METRIC_TIME_PREFIX, QUERY_METRICS, QUERY_TIMEOUT, SEARCH_METRICS,
};
use crate::dev::models::CatalogRelations;
use crate::dev::models::HttpCaller;

/// A view's metric source that notes the SQL the warehouse runs for each metric query, for `query_metrics` to return beside its rows.
#[derive(Debug)]
struct Recorded {
    source: Arc<dyn MetricSource>,
    sql: Arc<Mutex<Vec<String>>>,
}

impl MetricSource for Recorded {
    fn plans(&self, request: &MetricRequest) -> Result<(), String> {
        self.source.plans(request)
    }

    fn rows(&self, request: &MetricRequest) -> Result<MetricRows, EngineError> {
        if let (Some(sql), Ok(mut noted)) = (self.source.warehouse_sql(request), self.sql.lock()) {
            noted.push(sql);
        }
        self.source.rows(request)
    }
}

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
            "description": "Run one PostgreSQL SELECT over the semantic views you may read, as a BI tool would over the Postgres wire protocol: each view is a table of its dimensions and metrics, and a query groups by dimensions and aggregates metrics, such as SELECT \"orders.channel\", SUM(\"orders.revenue\") FROM sales GROUP BY 1. Returns the columns, up to 1000 rows as text, and the SQL the warehouse ran.",
            "inputSchema": {
                "type": "object",
                "properties": {"sql": {"type": "string", "description": "One SELECT statement."}},
                "required": ["sql"]
            }
        }
    ])
}

/// What the tool `name` answers with `arguments` for `caller`, describing its views from `project`; why it cannot, such as an unknown tool, a missing argument, or a query the engine refuses, with its SQLSTATE.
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
        for (column, _) in &served.columns {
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
    let served: &Arc<SemanticView> = caller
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
    for (column, sql_type) in &served.columns {
        let (_, description) = column_texts(project, column);
        let entry: Value = json!({
            "name": column,
            "type": type_name(sql_type.pg_type),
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

/// The rows `sql`, one PostgreSQL SELECT, answers over the views `caller` reads, prepared and run as the Postgres wire protocol runs a simple query, in a session of PostgreSQL's defaults: its columns, up to `MAX_ROWS` rows with each value as PostgreSQL writes it as text, whether more were cut, and the SQL the warehouse ran. Refused, with the SQLSTATE PostgreSQL or dev gives, for anything but one query, a query the engine does not answer, or one that runs past `QUERY_TIMEOUT`.
async fn queried(sql: &str, caller: &HttpCaller) -> Result<Value, String> {
    let refused = |error: EngineError| format!("{}: {}", error.code, error.message);
    let statements: Vec<Statement> = parse_statements(sql).map_err(refused)?;
    let [statement] = statements.as_slice() else {
        return Err("query_metrics runs exactly one SELECT statement".to_owned());
    };
    if session_statement(statement).is_some() {
        return Err("query_metrics runs a SELECT, not a session statement".to_owned());
    }
    let noted: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let views: HashMap<String, Arc<SemanticView>> = caller
        .catalog
        .views
        .iter()
        .map(|(name, view)| {
            let recorded: SemanticView = SemanticView {
                schema: view.schema.clone(),
                name: view.name.clone(),
                columns: view.columns.clone(),
                metrics: view.metrics.clone(),
                source: Arc::new(Recorded {
                    source: Arc::clone(&view.source),
                    sql: Arc::clone(&noted),
                }),
            };
            (name.clone(), Arc::new(recorded))
        })
        .collect();
    let relations: CatalogRelations = CatalogRelations {
        unqualified: true,
        views: Arc::new(views),
        listings: Arc::clone(&caller.catalog.listings),
        settings: Arc::new(Mutex::new(Arc::new(HashMap::new()))),
    };
    let session: Session = request_session();
    let prepared: Prepared = prepare(statement, &[], &session, &relations)
        .map_err(refused)?
        .ok_or_else(|| "0A000: sqlmetric does not answer this statement yet".to_owned())?;
    if prepared.first_parameter.is_some() {
        return Err(
            "42P02: query_metrics binds no parameters; write each value in the SQL".to_owned(),
        );
    }
    let columns: Vec<Value> = prepared
        .columns
        .iter()
        .map(|column| json!({"name": column.name, "type": type_name(column.sql_type.pg_type)}))
        .collect();
    let run = spawn_blocking(move || execute(&prepared, &[], &session));
    let rows = timeout(QUERY_TIMEOUT, run)
        .await
        .map_err(|_| "57014: the query ran past query_metrics' time limit".to_owned())?
        .map_err(|error| format!("XX000: {error}"))?
        .map_err(refused)?;
    let truncated: bool = rows.len() > MAX_ROWS;
    let written: Vec<Value> = rows
        .iter()
        .take(MAX_ROWS)
        .map(|row| row_json(row, &session))
        .collect();
    let warehouse_sql: Vec<String> = noted.lock().map_or_else(|_| Vec::new(), |sql| sql.clone());
    Ok(json!({
        "columns": columns,
        "rows": written,
        "truncated": truncated,
        "warehouse_sql": warehouse_sql,
    }))
}

/// `row` as a JSON array of each value's Postgres text, `null` for NULL.
fn row_json(row: &[EngineValue], session: &Session) -> Value {
    row.iter()
        .map(|value| value_text(value, session).map_or(Value::Null, Value::String))
        .collect::<Vec<Value>>()
        .into()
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

/// The name PostgreSQL gives `pg_type`, such as `int8` or `timestamptz`.
fn type_name(pg_type: PgType) -> String {
    Type::from_oid(type_oid(pg_type))
        .map_or_else(|| "unknown".to_owned(), |known| known.name().to_owned())
}
