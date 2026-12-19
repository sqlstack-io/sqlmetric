//! `parse_entity_kind`: the entity kind a word names.

use crate::ir::types::EntityKind;

/// The entity kind `primary`, `unique`, `foreign` or `natural` names.
pub fn parse_entity_kind(word: &str) -> Option<EntityKind> {
    Some(match word {
        "primary" => EntityKind::Primary,
        "unique" => EntityKind::Unique,
        "foreign" => EntityKind::Foreign,
        "natural" => EntityKind::Natural,
        _ => return None,
    })
}
