//! A MetricFlow saved query as a semantic view.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Export, Origin, SemanticView};
use crate::ir::types::Materialization;
use crate::metricflow::_helpers::lowering::templates::{translate_call, translate_filter};
use crate::metricflow::models::MfSavedQuery;

/// `query` as a semantic view of its metrics and group-bys, with warnings about what it ignores, or why it cannot be one.
pub(crate) fn lower_saved_query(
    query: &MfSavedQuery,
    manifest: &str,
) -> Result<(SemanticView, Vec<Diagnostic>), Diagnostic> {
    let origin: Origin = Origin {
        file: query
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.repo_file_path.clone())
            .unwrap_or_else(|| manifest.to_owned()),
        item: format!("saved_query.{}", query.name),
    };
    let unsupported = |message: String| {
        Diagnostic::warning(
            DiagnosticCode::Unsupported,
            format!("saved query \"{}\" is left out: {message}", query.name),
            Some(&origin),
        )
    };
    let metrics: Vec<String> = query.query_params.metrics.clone().unwrap_or_default();
    if metrics.is_empty() {
        return Err(unsupported(
            "it lists no metrics, and a semantic view needs at least one".to_owned(),
        ));
    }
    let dimensions: Vec<String> = query
        .query_params
        .group_by
        .iter()
        .flatten()
        .map(|group_by| view_dimension(group_by))
        .collect::<Result<_, _>>()
        .map_err(&unsupported)?;
    let default_filters: Vec<String> = query
        .query_params
        .where_filters
        .iter()
        .flat_map(|filters| filters.where_filters.iter().flatten())
        .map(|filter| translate_filter(&filter.where_sql_template))
        .collect::<Result<_, _>>()
        .map_err(&unsupported)?;
    let export: Option<Export> = match query.exports.as_deref().unwrap_or_default() {
        [] => None,
        [export] => Some(Export {
            materialized: match export.config.export_as.as_str() {
                "table" => Materialization::Table,
                "view" => Materialization::View,
                other => {
                    return Err(unsupported(format!(
                        "it exports as \"{other}\", and a semantic view exports as a table or a view"
                    )));
                }
            },
            schema: export.config.schema_name.clone(),
            name: export.config.alias.clone().or_else(|| export.name.clone()),
        }),
        _ => {
            return Err(unsupported(
                "it has several exports, and a semantic view exports once".to_owned(),
            ));
        }
    };
    let ordered: Option<String> = query
        .query_params
        .order_by
        .as_deref()
        .filter(|order_by| !order_by.is_empty())
        .map(|_| "sets order_by, which sqlmetric ignores for now".to_owned());
    let limited: Option<String> = query
        .query_params
        .limit
        .map(|limit| format!("sets limit {limit}, which sqlmetric ignores for now"));
    let warnings: Vec<Diagnostic> = ordered
        .into_iter()
        .chain(limited)
        .map(|warning| {
            Diagnostic::warning(
                DiagnosticCode::Unsupported,
                format!("saved query \"{}\" {warning}", query.name),
                Some(&origin),
            )
        })
        .collect();
    let view: SemanticView = SemanticView {
        name: query.name.clone(),
        label: query.label.clone(),
        description: query.description.clone(),
        metrics,
        dimensions,
        default_filters,
        rls: Vec::new(),
        export,
        origin,
    };
    Ok((view, warnings))
}

/// The dimension a saved query's group-by `group_by` names, or why a semantic view cannot group by it, such as a date part, which translates to an expression rather than a name.
fn view_dimension(group_by: &str) -> Result<String, String> {
    let dimension: String = translate_call(group_by)?;
    let named: bool = dimension
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_');
    match named {
        true => Ok(dimension),
        false => Err(format!(
            "it groups by {group_by}, a date part, which a semantic view does not take yet"
        )),
    }
}
