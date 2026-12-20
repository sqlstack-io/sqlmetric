//! `render_catalog`: the project's catalog, as `sqlmetric schema` prints it.

use std::fmt::Write as _;

use crate::catalog::models::Catalog;
use crate::render::_helpers::layout::{json_text, plural, table};
use crate::render::types::OutputFormat;

/// The catalog's views, metrics and semantic models in `format`.
pub fn render_catalog(catalog: &Catalog, format: OutputFormat) -> String {
    match format {
        OutputFormat::Json => json_text(catalog),
        OutputFormat::Text => catalog_text(catalog),
    }
}

/// The catalog as three indented tables.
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
