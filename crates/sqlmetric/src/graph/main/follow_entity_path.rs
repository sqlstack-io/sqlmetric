//! `follow_entity_path`: the models an entity path such as `customer__region` joins to.

use crate::graph::_helpers::edges::outgoing_joins;
use crate::ir::models::SemanticProject;

/// The models `path`'s entities join to from `home`, one hop each, or the failing hop and the models before it.
pub fn follow_entity_path(
    project: &SemanticProject,
    home: &str,
    path: &[String],
) -> Result<Vec<String>, (usize, Vec<String>)> {
    let mut reached: Vec<String> = vec![home.to_owned()];
    for (hop, entity) in path.iter().enumerate() {
        let mut next: Vec<String> = Vec::new();
        for model in &reached {
            next.extend(
                outgoing_joins(project, model, hop == 0)
                    .into_iter()
                    .filter(|step| step.entity == *entity)
                    .map(|step| step.to),
            );
        }
        next.sort();
        next.dedup();
        if next.is_empty() {
            return Err((hop, reached));
        }
        reached = next;
    }
    Ok(reached)
}
