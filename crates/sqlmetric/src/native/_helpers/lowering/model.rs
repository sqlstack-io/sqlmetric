//! Lowering one semantic model's entities, dimensions and columns.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::parse_entity_kind::parse_entity_kind;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{Column, Dimension, Entity, Origin, SemanticModel, ValidityWindow};
use crate::ir::types::Granularity;
use crate::native::models::{DimensionEntry, EntityEntry, SemanticModelEntry};

/// The model `entry` defines, with the problems in its entities and dimensions.
pub(crate) fn lower_model(
    name: String,
    entry: SemanticModelEntry,
    origin: Origin,
) -> (SemanticModel, Vec<Diagnostic>) {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut entities: Vec<Entity> = Vec::new();
    for (entity_name, entity) in entry.entities {
        match lower_entity(entity_name, entity) {
            Ok(entity) => entities.push(entity),
            Err((code, message)) => {
                diagnostics.push(Diagnostic::error(code, message, Some(&origin)))
            }
        }
    }
    let mut dimensions: Vec<Dimension> = Vec::new();
    for (dimension_name, dimension) in entry.dimensions {
        match lower_dimension(dimension_name, dimension) {
            Ok(dimension) => dimensions.push(dimension),
            Err((code, message)) => {
                diagnostics.push(Diagnostic::error(code, message, Some(&origin)))
            }
        }
    }
    let columns: Option<Vec<Column>> = entry
        .columns
        .map(|columns| columns.into_iter().map(declared_column).collect());
    let model: SemanticModel = SemanticModel {
        name,
        relation: entry.relation,
        label: entry.label,
        description: entry.description,
        entities,
        dimensions,
        default_time_dimension: entry.default_time_dimension,
        validity: entry.validity.map(|validity| ValidityWindow {
            start: validity.start,
            end: validity.end,
        }),
        columns,
        columns_partial: false,
        origin,
    };
    (model, diagnostics)
}

fn declared_column((name, data_type): (String, String)) -> Column {
    Column {
        name,
        data_type: Some(data_type),
    }
}

fn lower_entity(name: String, entry: EntityEntry) -> Result<Entity, (DiagnosticCode, String)> {
    let Some(kind) = parse_entity_kind(&entry.kind) else {
        return Err((
            DiagnosticCode::InvalidEntity,
            format!(
                "entity \"{name}\" has unknown type \"{}\"; expected primary, unique, foreign or natural",
                entry.kind
            ),
        ));
    };
    let key: Vec<String> = match entry.expr {
        Some(expr) => expr.into_vec(),
        None => vec![name.clone()],
    };
    Ok(Entity {
        name,
        kind,
        key,
        references: entry.references,
        label: entry.label,
        description: entry.description,
    })
}

fn lower_dimension(
    name: String,
    entry: DimensionEntry,
) -> Result<Dimension, (DiagnosticCode, String)> {
    let time_granularity: Option<Granularity> = match (
        entry.kind.as_deref(),
        entry.granularity.as_deref(),
    ) {
        (None | Some("categorical"), None) => None,
        (Some("time"), Some(word)) => match parse_granularity(word) {
            Some(granularity) => Some(granularity),
            None => {
                return Err((
                    DiagnosticCode::InvalidTime,
                    format!("time dimension \"{name}\" has unknown granularity \"{word}\""),
                ));
            }
        },
        (Some("time"), None) => {
            return Err((
                DiagnosticCode::InvalidTime,
                format!("time dimension \"{name}\" needs a granularity, such as \"day\""),
            ));
        }
        (None | Some("categorical"), Some(_)) => {
            return Err((
                DiagnosticCode::InvalidTime,
                format!("dimension \"{name}\" has a granularity but is not type = \"time\""),
            ));
        }
        (Some(other), _) => {
            return Err((
                DiagnosticCode::UnknownReference,
                format!(
                    "dimension \"{name}\" has unknown type \"{other}\"; expected categorical or time"
                ),
            ));
        }
    };
    Ok(Dimension {
        expr: entry.expr.unwrap_or_else(|| name.clone()),
        name,
        time_granularity,
        label: entry.label,
        description: entry.description,
    })
}
