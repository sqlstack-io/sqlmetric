//! Expressions over a model's columns.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
use crate::expressions::models::Reference;
use crate::ir::models::{Origin, SemanticModel};

/// Problems with `expr`, read as `what`: invalid SQL, or a column `model` does not declare.
pub(crate) fn column_diagnostics(
    model: &SemanticModel,
    expr: &str,
    (what, origin): (&str, &Origin),
) -> Vec<Diagnostic> {
    let references: Vec<Reference> = match expression_references(expr) {
        Ok(references) => references,
        Err(error) => {
            return vec![Diagnostic::error(
                DiagnosticCode::InvalidExpression,
                format!("{what} \"{expr}\" is not valid SQL: {error}"),
                Some(origin),
            )];
        }
    };
    references
        .iter()
        .filter(|reference| !reads_declared_column(model, reference))
        .map(|reference| {
            Diagnostic::error(
                DiagnosticCode::UnknownColumn,
                format!(
                    "{what} \"{expr}\" reads \"{}\", which is not a column of {} ({})",
                    reference.dotted(),
                    model.relation,
                    model.name
                ),
                Some(origin),
            )
        })
        .collect()
}

/// Whether `reference` names a column `model` declares; always true when it declares none.
pub(crate) fn reads_declared_column(model: &SemanticModel, reference: &Reference) -> bool {
    let Some(columns) = &model.columns else {
        return true;
    };
    let relation_name: &str = model.relation.rsplit('.').next().unwrap_or(&model.relation);
    let column: &String = match reference.parts.as_slice() {
        [column] => column,
        [.., qualifier, column] if qualifier == &model.name || qualifier == relation_name => column,
        _ => return false,
    };
    columns
        .iter()
        .any(|declared| declared.name.eq_ignore_ascii_case(column))
}
