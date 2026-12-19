//! Lowering one `semantic/*.toml` file.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Export, Origin, RowPolicy, SemanticView};
use crate::ir::types::Materialization;
use crate::native::_helpers::lowering::metric::lower_metric;
use crate::native::_helpers::lowering::model::lower_model;
use crate::native::models::{ExportEntry, LoweredFile, MetricSite, SemanticFile, ViewEntry};

/// The models, metrics, views and row policies of `file`, read from the file `name`.
pub(crate) fn lower_semantic_file(name: &str, file: SemanticFile) -> LoweredFile {
    let origin = |item: String| Origin {
        file: name.to_owned(),
        item,
    };
    let mut lowered: LoweredFile = LoweredFile::default();
    for (model_name, mut entry) in file.semantic_model {
        let item: String = format!("semantic_model.{model_name}");
        for (metric_name, metric) in std::mem::take(&mut entry.metrics) {
            let site: MetricSite = MetricSite {
                origin: origin(format!("{item}.metrics.{metric_name}")),
                name: metric_name,
                model: Some(model_name.clone()),
            };
            match lower_metric(site, metric) {
                Ok(metric) => lowered.metrics.push(metric),
                Err(diagnostics) => lowered.diagnostics.extend(diagnostics),
            }
        }
        let (model, diagnostics) = lower_model(model_name, entry, origin(item));
        lowered.semantic_models.push(model);
        lowered.diagnostics.extend(diagnostics);
    }
    for (metric_name, metric) in file.metric {
        let site: MetricSite = MetricSite {
            origin: origin(format!("metric.{metric_name}")),
            name: metric_name,
            model: None,
        };
        match lower_metric(site, metric) {
            Ok(metric) => lowered.metrics.push(metric),
            Err(diagnostics) => lowered.diagnostics.extend(diagnostics),
        }
    }
    for (view_name, view) in file.semantic_view {
        let view_origin: Origin = origin(format!("semantic_view.{view_name}"));
        match lower_view(view_name, view, view_origin) {
            Ok(view) => lowered.views.push(view),
            Err(diagnostic) => lowered.diagnostics.push(diagnostic),
        }
    }
    for (policy_name, policy) in file.row_policy {
        lowered.row_policies.push(RowPolicy {
            origin: origin(format!("row_policy.{policy_name}")),
            name: policy_name,
            models: policy.models,
            filter: policy.filter,
        });
    }
    lowered
}

fn lower_view(name: String, entry: ViewEntry, origin: Origin) -> Result<SemanticView, Diagnostic> {
    let export: Option<Export> = match entry.export {
        Some(export) => Some(lower_export(export, &origin)?),
        None => None,
    };
    Ok(SemanticView {
        name,
        label: entry.label,
        description: entry.description,
        metrics: entry.metrics,
        dimensions: entry.dimensions,
        default_filters: entry.default_filters,
        export,
        origin,
    })
}

fn lower_export(entry: ExportEntry, view: &Origin) -> Result<Export, Diagnostic> {
    let materialized: Materialization = match entry.materialized.as_str() {
        "table" => Materialization::Table,
        "view" => Materialization::View,
        other => {
            return Err(Diagnostic::error(
                DiagnosticCode::UnknownReference,
                format!("export materialized \"{other}\" is unknown; expected table or view"),
                Some(view),
            ));
        }
    };
    Ok(Export {
        materialized,
        schema: entry.schema,
    })
}
