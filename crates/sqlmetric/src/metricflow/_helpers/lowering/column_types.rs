//! Column declarations and observed types from the dbt artifacts beside a semantic manifest.

use std::path::Path;

use serde_json::Value;

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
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
        let artifact: Value = match std::fs::read(&sibling)
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(std::io::Error::other))
        {
            Ok(artifact) => artifact,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                loaded.diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::UnreadableProject,
                    format!("skipping column types from {file}: {error}"),
                    None,
                ));
                continue;
            }
        };
        for model in &mut loaded.project.semantic_models {
            let columns = model.columns.take().unwrap_or_default();
            let columns = merge_types(&model.relation, columns, (&artifact, field, &sibling))?;
            model.columns = Some(columns).filter(|columns| !columns.is_empty());
            model.columns_partial = model.columns.is_some();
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
        let node_name = node_parts(node);
        if node_name.len() != parts.len()
            || !node_name
                .iter()
                .zip(&parts)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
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
                    && !same_type(known, kind)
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

/// Ignore spacing around decimal parameters, never within a name or a number.
fn same_type(left: &str, right: &str) -> bool {
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    let (Some((a, args)), Some((b, other))) = (left.split_once('('), right.split_once('(')) else {
        return false;
    };
    let (Some(args), Some(other)) = (args.strip_suffix(')'), other.strip_suffix(')')) else {
        return false;
    };
    a.trim().eq_ignore_ascii_case(b.trim())
        && matches!(
            a.trim().to_ascii_uppercase().as_str(),
            "DECIMAL" | "NUMERIC"
        )
        && args
            .split(',')
            .map(str::trim)
            .eq(other.split(',').map(str::trim))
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
