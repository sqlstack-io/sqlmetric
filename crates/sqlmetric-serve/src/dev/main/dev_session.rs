//! `dev_session`: the catalog `sqlmetric dev` serves.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use datafusion::arrow::datatypes::Field;
use datafusion::execution::session_state::SessionStateBuilder;
use datafusion::optimizer::{Analyzer, AnalyzerRule};
use datafusion::prelude::{SessionConfig, SessionContext};
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::SemanticView;

use crate::cache::models::ResultCache;
use crate::dev::_helpers::postgres::catalog_arrays::VectorText;
use crate::dev::_helpers::postgres::exists_marks::ExistsMarks;
use crate::dev::_helpers::postgres::expandarray_rule::ExpandArrays;
use crate::dev::_helpers::postgres::float_aggregates::FloatAggregates;
use crate::dev::_helpers::postgres::float_cast_rule::FloatTextCasts;
use crate::dev::_helpers::postgres::float_operations::FloatRange;
use crate::dev::_helpers::postgres::float_widening::FloatWidening;
use crate::dev::_helpers::postgres::functions::postgres_catalog;
use crate::dev::_helpers::postgres::integer_cast_rule::IntegerCastsRound;
use crate::dev::_helpers::postgres::nullif_types::NullifTypes;
use crate::dev::_helpers::postgres::numeric_display::NumericDisplay;
use crate::dev::_helpers::postgres::numeric_scales::NumericScales;
use crate::dev::_helpers::postgres::planners::PostgresExprPlanner;
use crate::dev::_helpers::postgres::regproc_casts::RegprocCasts;
use crate::dev::_helpers::postgres::result_types::ResultTypes;
use crate::dev::_helpers::postgres::set_returning_rule::SetReturningRows;
use crate::dev::_helpers::postgres::subquery_rule::PlannableSubqueries;
use crate::dev::_helpers::pushdown::metric_scan_exec::MetricQueryPlanner;
use crate::dev::_helpers::pushdown::pushdown_rule::MetricPushdown;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_columns::view_columns;
use crate::dev::_helpers::views::view_source::listed_view;
use crate::dev::constants::{DATABASE, PARSE_FLOAT_AS_DECIMAL, SCHEMA};
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// A session listing each semantic view of `project` as a table in `pg_catalog` and `information_schema`, its columns typed by planning through `connection`, a connection to the DuckDB database at `target`, with `context`; views and columns that cannot be planned are left out and named. Only views are listed, so no client reaches a model or warehouse table. Each aggregate of a view's metrics is answered by one metric query the core plans with `context`, read from `target` through `cache` when one is given.
pub fn dev_session(
    project: &SemanticProject,
    (target, connection): (&Path, &duckdb::Connection),
    context: &QueryContext,
    cache: Option<Arc<ResultCache>>,
) -> Result<DevSession, ServeError> {
    let (sender, problems) = tokio::sync::mpsc::unbounded_channel();
    let warehouse: Arc<Warehouse> = Arc::new(Warehouse {
        path: std::path::absolute(target)?,
        cache,
        live: std::sync::Mutex::new(std::sync::Weak::new()),
        problems: sender,
    });
    let shared: Arc<SemanticProject> = Arc::new(project.clone());
    let session: SessionContext =
        answering_session(Arc::clone(&shared), Arc::clone(&warehouse), context)?;
    let mut engine_views: HashMap<String, Arc<SemanticView>> = HashMap::new();
    postgres_catalog(&session).map_err(|error| ServeError::Catalog(error.to_string()))?;
    let mut views: Vec<String> = Vec::new();
    let mut listed: Vec<(String, Vec<Field>)> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    for view in &project.views {
        match view_columns(project, view, (connection, context)) {
            Ok((fields, left_out)) => {
                omitted.extend(left_out);
                listed.push((view.name.clone(), fields.clone()));
                if let Some(engine) =
                    listed_view(&session, view, fields, (&shared, context, &warehouse))?
                {
                    engine_views.insert(view.name.clone(), Arc::new(engine));
                }
                views.push(view.name.clone());
            }
            Err(reason) => omitted.push(format!("view {}: {reason}", view.name)),
        }
    }
    if views.is_empty() {
        return Err(ServeError::NoViews { omitted });
    }
    Ok(DevSession {
        context: Arc::new(session),
        views,
        omitted,
        problems,
        engine_views: Arc::new(engine_views),
        listed,
    })
}

/// A DataFusion session that answers each aggregate over a view with one metric query of `project`, planned with `context` and read from `warehouse`. It plans on one partition, so an aggregate adds its rows in the order it reads them, as PostgreSQL does, where partial sums merged across partitions round a float sum differently.
fn answering_session(
    project: Arc<SemanticProject>,
    warehouse: Arc<Warehouse>,
    context: &QueryContext,
) -> Result<SessionContext, ServeError> {
    let config: SessionConfig = SessionConfig::new()
        .with_information_schema(false)
        .with_default_catalog_and_schema(DATABASE, SCHEMA)
        .with_target_partitions(1)
        .set_bool(PARSE_FLOAT_AS_DECIMAL, true);
    let state = SessionStateBuilder::new()
        .with_config(config)
        .with_expr_planners(vec![Arc::new(PostgresExprPlanner)])
        .with_default_features()
        .with_analyzer_rules(postgres_analyzer_rules())
        .with_optimizer_rule(Arc::new(MetricPushdown {
            project,
            context: context.clone(),
        }))
        .with_query_planner(Arc::new(MetricQueryPlanner { warehouse }))
        .build();
    Ok(SessionContext::new_with_state(state))
}

/// The analyzer rules a dev session plans with, in order: set-returning functions' rows, `nullif` of two numbers typed as its first, `real` operands widened where PostgreSQL widens them, float sums and averages computed as PostgreSQL computes them over the widened arguments, and `real` operands widened again beside a `sum` of a `real`, which now reads as one, first, before DataFusion coerces them, then DataFusion's own, then those reading what PostgreSQL reads differently, floats computed as PostgreSQL computes them before `ResultTypes` writes them as text, `NumericScales` and `NumericDisplay` last so they see the plan's final columns.
fn postgres_analyzer_rules() -> Vec<Arc<dyn AnalyzerRule + Send + Sync>> {
    let before: [Arc<dyn AnalyzerRule + Send + Sync>; 5] = [
        Arc::new(SetReturningRows),
        Arc::new(NullifTypes),
        Arc::new(FloatWidening),
        Arc::new(FloatAggregates),
        Arc::new(FloatWidening),
    ];
    let after: [Arc<dyn AnalyzerRule + Send + Sync>; 11] = [
        Arc::new(ExpandArrays),
        Arc::new(ExistsMarks),
        Arc::new(PlannableSubqueries),
        Arc::new(VectorText),
        Arc::new(IntegerCastsRound),
        Arc::new(FloatTextCasts),
        Arc::new(RegprocCasts),
        Arc::new(FloatRange),
        Arc::new(ResultTypes),
        Arc::new(NumericScales),
        Arc::new(NumericDisplay),
    ];
    before
        .into_iter()
        .chain(Analyzer::new().rules)
        .chain(after)
        .collect()
}
