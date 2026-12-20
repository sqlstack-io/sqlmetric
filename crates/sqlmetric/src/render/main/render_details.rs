//! `render_details`: every definition a name names, as `sqlmetric schema <name>` prints them.

use std::fmt::Write as _;

use crate::catalog::models::Detail;
use crate::render::_helpers::layout::{describe_suffix, json_text, table};
use crate::render::types::OutputFormat;

/// The details `describe` returns in `format`, text ones separated by a blank line.
pub fn render_details(details: &[Detail], format: OutputFormat) -> String {
    match format {
        OutputFormat::Json => json_text(&details),
        OutputFormat::Text => {
            let parts: Vec<String> = details.iter().map(detail_text).collect();
            parts.join("\n")
        }
    }
}

/// One view, metric or semantic model in full.
fn detail_text(detail: &Detail) -> String {
    match detail {
        Detail::View {
            name,
            description,
            metrics,
            dimensions,
            default_filters,
            rls,
        } => {
            let metric_rows: Vec<Vec<String>> = metrics
                .iter()
                .map(|metric| {
                    vec![
                        metric.name.clone(),
                        metric.summary.clone(),
                        metric.description.clone().unwrap_or_default(),
                    ]
                })
                .collect();
            let dimension_rows: Vec<Vec<String>> = dimensions
                .iter()
                .map(|dimension| {
                    let model: &str = dimension.model.as_deref().unwrap_or("each metric's time");
                    vec![
                        dimension.name.clone(),
                        format!("{} from {model}", dimension.kind),
                        dimension.description.clone().unwrap_or_default(),
                    ]
                })
                .collect();
            let mut text: String = format!(
                "View {name}{}\n  metrics\n{}  dimensions\n{}",
                describe_suffix(description.as_deref()),
                table(&metric_rows, 4),
                table(&dimension_rows, 4)
            );
            if !default_filters.is_empty() {
                let _ = writeln!(text, "  default filters  {}", default_filters.join(" and "));
            }
            if !rls.is_empty() {
                let _ = writeln!(text, "  rls  {}", rls.join(" and "));
            }
            text
        }
        Detail::Metric {
            metric,
            summary,
            inputs,
            models,
        } => {
            let name: String = match &metric.model {
                Some(model) => format!("{model}.{}", metric.name),
                None => metric.name.clone(),
            };
            let mut rows: Vec<Vec<String>> = vec![vec!["definition".to_owned(), summary.clone()]];
            if !inputs.is_empty() {
                rows.push(vec!["reads".to_owned(), inputs.join(", ")]);
            }
            rows.push(vec!["models".to_owned(), models.join(", ")]);
            rows.push(vec![
                "defined in".to_owned(),
                format!("{} ({})", metric.origin.file, metric.origin.item),
            ]);
            format!(
                "Metric {name}{}\n{}",
                describe_suffix(metric.description.as_deref()),
                table(&rows, 2)
            )
        }
        Detail::Model(model) => {
            let mut rows: Vec<Vec<String>> = model
                .entities
                .iter()
                .map(|entity| {
                    vec![
                        "entity".to_owned(),
                        entity.name.clone(),
                        format!("key {}", entity.key.join(", ")),
                    ]
                })
                .collect();
            for dimension in &model.dimensions {
                let kind: &str = if dimension.time_granularity.is_some() {
                    "time"
                } else {
                    "categorical"
                };
                rows.push(vec![
                    "dimension".to_owned(),
                    dimension.name.clone(),
                    format!("{kind}, {}", dimension.expr),
                ]);
            }
            if let Some(validity) = &model.validity {
                rows.push(vec![
                    "valid".to_owned(),
                    format!("from {} to {}", validity.start, validity.end),
                    String::new(),
                ]);
            }
            format!(
                "Semantic model {}  {}{}\n{}  defined in {} ({})\n",
                model.name,
                model.relation,
                describe_suffix(model.description.as_deref()),
                table(&rows, 2),
                model.origin.file,
                model.origin.item
            )
        }
    }
}
