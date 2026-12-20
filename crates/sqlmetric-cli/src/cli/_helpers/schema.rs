//! `sqlmetric schema [name]`: the project's catalog, or one definition in full.

use std::fmt::Write as _;
use std::io::Write;
use std::process::ExitCode;

use sqlmetric::catalog::models::{Catalog, Detail};
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::{emit, json_text};
use crate::cli::constants::NOT_FOUND;
use crate::cli::models::{Format, SchemaArgs};

/// Writes the catalog, or every view, metric and model the name names; fails on an unknown name.
pub(crate) fn schema_command(
    loaded: &LoadedProject,
    arguments: &SchemaArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let format: Format = arguments.output.chosen();
    let Some(name) = &arguments.name else {
        let catalog: Catalog = sqlmetric::project_catalog(&loaded.project);
        let text: String = match format {
            Format::Json => json_text(&catalog),
            Format::Text => catalog_text(&catalog),
        };
        emit(stdout, &text);
        return ExitCode::SUCCESS;
    };
    let details: Vec<Detail> = sqlmetric::describe(&loaded.project, name);
    if details.is_empty() {
        let message: String = format!(
            "error: \"{name}\" names no view, metric or semantic model; run `sqlmetric schema` to list them\n"
        );
        emit(stderr, &message);
        return ExitCode::from(NOT_FOUND);
    }
    let text: String = match format {
        Format::Json => json_text(&details),
        Format::Text => {
            let parts: Vec<String> = details.iter().map(detail_text).collect();
            parts.join("\n")
        }
    };
    emit(stdout, &text);
    ExitCode::SUCCESS
}

fn catalog_text(catalog: &Catalog) -> String {
    let views: Vec<Vec<String>> = catalog
        .views
        .iter()
        .map(|view| {
            vec![
                view.name.clone(),
                format!(
                    "{}, {}",
                    plural(view.metrics.len(), "metric"),
                    plural(view.dimensions.len(), "dimension")
                ),
                view.description.clone().unwrap_or_default(),
            ]
        })
        .collect();
    let metrics: Vec<Vec<String>> = catalog
        .metrics
        .iter()
        .map(|metric| vec![metric.name.clone(), metric.summary.clone()])
        .collect();
    let mut text: String = format!(
        "Views\n{}\nMetrics\n{}\nSemantic models\n",
        table(&views, 2),
        table(&metrics, 2)
    );
    for model in &catalog.semantic_models {
        let rows: Vec<Vec<String>> = vec![
            vec!["entities".to_owned(), model.entities.join(", ")],
            vec!["dimensions".to_owned(), model.dimensions.join(", ")],
        ];
        let _ = write!(
            text,
            "  {}  {}\n{}",
            model.name,
            model.relation,
            table(&rows, 4)
        );
    }
    text
}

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

/// The widest cell of `column` in `rows`.
fn column_width(rows: &[Vec<String>], column: usize) -> usize {
    rows.iter()
        .filter_map(|row| row.get(column))
        .map(String::len)
        .max()
        .unwrap_or(0)
}

/// `rows` indented by `indent` spaces, each column but the last padded to its widest cell.
fn table(rows: &[Vec<String>], indent: usize) -> String {
    let columns: usize = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|column| column_width(rows, column))
        .collect();
    let mut text: String = String::new();
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(column, (cell, width))| {
                if column + 1 == row.len() {
                    cell.clone()
                } else {
                    format!("{cell:width$}")
                }
            })
            .collect();
        let _ = writeln!(text, "{:indent$}{}", "", cells.join("  ").trim_end());
    }
    if rows.is_empty() {
        let _ = writeln!(text, "{:indent$}(none)", "");
    }
    text
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn describe_suffix(description: Option<&str>) -> String {
    description.map_or_else(String::new, |description| format!("  {description}"))
}
