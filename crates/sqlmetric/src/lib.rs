//! SQLMetric: a semantic layer that compiles metric definitions to warehouse SQL.

#![forbid(unsafe_code)]

pub mod catalog;
pub mod context;
pub mod diagnostics;
pub mod expressions;
pub mod graph;
pub mod ir;
pub mod metricflow;
pub mod native;
pub mod planner;
pub mod project;
pub mod render;
pub mod resolve;
pub mod semantic_sql;
pub mod sqlbuild;
pub mod validation;

pub use crate::catalog::main::describe::describe;
pub use crate::catalog::main::metric_aggregation::metric_aggregation;
pub use crate::catalog::main::project_catalog::project_catalog;
pub use crate::catalog::main::row_count_metric::row_count_metric;
pub use crate::catalog::main::row_grain::row_grain;
pub use crate::context::main::bind_context::bind_context;
pub use crate::context::main::filter_condition::filter_condition;
pub use crate::diagnostics::main::render_diagnostic::render_diagnostic;
pub use crate::expressions::main::reads_volatile::reads_volatile;
pub use crate::metricflow::main::load_manifest::load_manifest;
pub use crate::metricflow::main::translate_where::translate_where;
pub use crate::native::main::load_project::load_project;
pub use crate::planner::main::check_dialect::check_dialect;
pub use crate::planner::main::plan_export::plan_export;
pub use crate::planner::main::plan_query::plan_query;
pub use crate::planner::main::to_dialect::to_dialect;
pub use crate::project::main::project_diagnostics::project_diagnostics;
pub use crate::render::main::render_catalog::render_catalog;
pub use crate::render::main::render_compiled::render_compiled;
pub use crate::render::main::render_details::render_details;
pub use crate::render::main::render_diagnostics::render_diagnostics;
pub use crate::render::main::render_export::render_export;
pub use crate::render::main::render_rows::render_rows;
pub use crate::render::main::render_summary::render_summary;
pub use crate::render::main::sorted_sql::sorted_sql;
pub use crate::semantic_sql::main::plan_sql::plan_sql;
pub use crate::sqlbuild::main::load_sqlbuild::load_sqlbuild;
pub use crate::sqlbuild::main::read_sqlbuild::read_sqlbuild;
pub use crate::validation::main::validation_diagnostics::validation_diagnostics;
