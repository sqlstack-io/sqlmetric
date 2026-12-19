//! Metrics and views that read a metric the reader left out, which are left out too.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Metric, SemanticView};
use crate::resolve::main::metric_inputs::metric_inputs;

/// `metrics` and `views` without those reading a `left_out` name, directly or not, warning for each visible one.
pub(crate) fn prune_left_out(
    metrics: Vec<Metric>,
    views: Vec<SemanticView>,
    left_out: Vec<String>,
) -> (Vec<Metric>, Vec<SemanticView>, Vec<Diagnostic>) {
    let mut kept: Vec<Metric> = metrics;
    let mut left_out: Vec<String> = left_out;
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    loop {
        let (dropped, remaining): (Vec<Metric>, Vec<Metric>) = kept
            .into_iter()
            .partition(|metric| missing_input(metric, &left_out).is_some());
        kept = remaining;
        if dropped.is_empty() {
            break;
        }
        for metric in dropped {
            let missing: String = missing_input(&metric, &left_out).unwrap_or_default();
            if !metric.hidden {
                diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::Unsupported,
                    format!(
                        "metric \"{}\" is left out: it reads \"{missing}\", which is left out",
                        metric.name
                    ),
                    Some(&metric.origin),
                ));
            }
            left_out.push(metric.name);
        }
    }
    let (dropped, views): (Vec<SemanticView>, Vec<SemanticView>) = views
        .into_iter()
        .partition(|view| lists_left_out(view, &left_out));
    diagnostics.extend(dropped.iter().map(|view| view_warning(view, &left_out)));
    (kept, views, diagnostics)
}

/// The first name in `left_out` that the project-level `metric` reads, if any.
fn missing_input(metric: &Metric, left_out: &[String]) -> Option<String> {
    let inputs: Vec<String> = match metric.model {
        Some(_) => Vec::new(),
        None => metric_inputs(metric).unwrap_or_default(),
    };
    inputs.into_iter().find(|input| left_out.contains(input))
}

fn lists_left_out(view: &SemanticView, left_out: &[String]) -> bool {
    view.metrics.iter().any(|metric| left_out.contains(metric))
}

fn view_warning(view: &SemanticView, left_out: &[String]) -> Diagnostic {
    let missing: &str = view
        .metrics
        .iter()
        .find(|metric| left_out.contains(metric))
        .map_or("", String::as_str);
    Diagnostic::warning(
        DiagnosticCode::Unsupported,
        format!(
            "saved query \"{}\" is left out: it lists metric \"{missing}\", which is left out",
            view.name
        ),
        Some(&view.origin),
    )
}
