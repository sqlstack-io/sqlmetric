//! The project's time spine, chosen from MetricFlow's spines.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{Origin, TimeSpine};
use crate::ir::types::Granularity;
use crate::metricflow::_helpers::lowering::model::relation;
use crate::metricflow::models::MfProjectConfiguration;

/// The daily spine, or the finest when none is daily, of the spines and the legacy spines of other grains, with a warning for each spine or custom granularity left out.
pub(crate) fn lower_time_spine(
    configuration: &MfProjectConfiguration,
    manifest: &str,
) -> (Option<TimeSpine>, Vec<Diagnostic>) {
    let origin: Origin = Origin {
        file: manifest.to_owned(),
        item: "project_configuration.time_spines".to_owned(),
    };
    let mut spines: Vec<TimeSpine> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for spine in configuration.time_spines.iter().flatten() {
        match parse_granularity(&spine.primary_column.time_granularity) {
            Some(granularity) => spines.push(TimeSpine {
                relation: relation(&spine.node_relation),
                column: spine.primary_column.name.clone(),
                granularity,
            }),
            None => diagnostics.push(Diagnostic::warning(
                DiagnosticCode::Unsupported,
                format!(
                    "time spine \"{}\" has granularity \"{}\", which sqlmetric does not know; it is left out",
                    spine.node_relation.alias, spine.primary_column.time_granularity
                ),
                Some(&origin),
            )),
        }
        if !spine
            .custom_granularities
            .as_deref()
            .unwrap_or_default()
            .is_empty()
        {
            diagnostics.push(Diagnostic::warning(
                DiagnosticCode::Unsupported,
                format!(
                    "time spine \"{}\" defines custom granularities, which sqlmetric does not support yet",
                    spine.node_relation.alias
                ),
                Some(&origin),
            ));
        }
    }
    for legacy in configuration
        .time_spine_table_configurations
        .iter()
        .flatten()
    {
        let granularity: Option<Granularity> = parse_granularity(&legacy.grain);
        let covered: bool = spines
            .iter()
            .any(|spine| Some(spine.granularity) == granularity);
        match (granularity, covered) {
            (Some(granularity), false) => spines.push(TimeSpine {
                relation: legacy.location.clone(),
                column: legacy.column_name.clone(),
                granularity,
            }),
            (Some(_), true) => {}
            (None, _) => diagnostics.push(Diagnostic::warning(
                DiagnosticCode::Unsupported,
                format!(
                    "time spine \"{}\" has granularity \"{}\", which sqlmetric does not know; it is left out",
                    legacy.location, legacy.grain
                ),
                Some(&origin),
            )),
        }
    }
    spines.sort_by_key(|spine| (spine.granularity != Granularity::Day, spine.granularity));
    let mut spines = spines.into_iter();
    let chosen: Option<TimeSpine> = spines.next();
    if let (Some(chosen), true) = (&chosen, spines.len() > 0) {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::Unsupported,
            format!(
                "the manifest has {} time spines; sqlmetric uses only {}, one row per {}",
                spines.len() + 1,
                chosen.relation,
                granularity_name(chosen.granularity)
            ),
            Some(&origin),
        ));
    }
    (chosen, diagnostics)
}
