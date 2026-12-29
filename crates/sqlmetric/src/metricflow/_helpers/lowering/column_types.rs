//! Column declarations and observed types from the dbt artifacts beside a semantic manifest.

use std::path::Path;

use serde_json::Value;

use crate::expressions::main::relation_parts::relation_parts;
use crate::ir::models::Column;
use crate::project::errors::LoadError;
use crate::project::models::LoadedProject;

/// Match the full relation, never just the table name.
pub(crate) fn read_types(
    path: &Path,
    mut loaded: LoadedProject,
) -> Result<LoadedProject, LoadError> {
    for (file, field) in [("manifest.json", "data_type"), ("catalog.json", "type")] {
        let sibling = path.with_file_name(file);
        if sibling == path {
            continue;
        }
        let bytes = match std::fs::read(&sibling) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => {
                return Err(LoadError::Io {
                    path: sibling,
                    source,
                });
            }
        };
        let artifact: Value = serde_json::from_slice(&bytes).map_err(|error| LoadError::Parse {
            path: sibling.clone(),
            message: error.to_string(),
        })?;
        for model in &mut loaded.project.semantic_models {
            let columns = model.columns.take().unwrap_or_default();
            let columns = merge_types(&model.relation, columns, (&artifact, field, &sibling))?;
            model.columns = Some(columns).filter(|columns| !columns.is_empty());
        }
        if let Some(spine) = &mut loaded.project.time_spine {
            let columns = vec![Column {
                name: spine.column.clone(),
                data_type: spine.data_type.take(),
            }];
            let mut columns = merge_types(&spine.relation, columns, (&artifact, field, &sibling))?;
            spine.data_type = columns[0].data_type.take();
        }
    }
    Ok(loaded)
}

fn merge_types(
    relation: &str,
    mut columns: Vec<Column>,
    (artifact, field, path): (&Value, &str, &Path),
) -> Result<Vec<Column>, LoadError> {
    let Some(parts) = relation_parts(relation) else {
        return Ok(columns);
    };
    for node in ["nodes", "sources"]
        .into_iter()
        .filter_map(|key| artifact[key].as_object())
        .flat_map(|nodes| nodes.values())
    {
        if node_parts(node) != parts {
            continue;
        }
        let Some(entries) = node["columns"].as_object() else {
            continue;
        };
        for (key, entry) in entries {
            let name = entry["name"].as_str().unwrap_or(key);
            let Some(kind) = entry[field]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if let Some(column) = columns
                .iter_mut()
                .find(|column| column.name.eq_ignore_ascii_case(name))
            {
                if let Some(known) = &column.data_type
                    && !known.eq_ignore_ascii_case(kind)
                {
                    return Err(LoadError::Parse {
                        path: path.to_owned(),
                        message: format!(
                            "conflicting types for {relation}.{name}: {known} and {kind}"
                        ),
                    });
                }
                column.data_type = Some(kind.to_owned());
            } else {
                columns.push(Column {
                    name: name.to_owned(),
                    data_type: Some(kind.to_owned()),
                });
            }
        }
    }
    Ok(columns)
}

fn node_parts(node: &Value) -> Vec<&str> {
    let metadata = node
        .get("metadata")
        .filter(|meta| meta["name"].is_string())
        .unwrap_or(node);
    let name = ["identifier", "alias", "name"]
        .into_iter()
        .find_map(|field| metadata[field].as_str());
    [
        metadata["database"].as_str(),
        metadata["schema"].as_str(),
        name,
    ]
    .into_iter()
    .flatten()
    .collect()
}
