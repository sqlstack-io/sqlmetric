//! `bind_select`: a `SELECT` without `FROM` bound to PostgreSQL 17's types.

use sqlbabel_syntax::Expression;

use crate::bind::_helpers::column_names::column_name;
use crate::bind::_helpers::expressions::plain;
use crate::bind::main::reads_unknown_settings::reads_unknown_settings;
use crate::bind::models::{Binder, Bound, BoundSelect, Expr, Unbound};
use crate::values::models::{PgType, Session};

/// `statement` bound in `session` when it is a plain `SELECT` of expressions, without `FROM`, with at most a `WHERE` condition, its parameters typed as `declared` types them or else as their context does; `Unsupported` for anything else, an expression the engine does not compute, or a value that depends on a session setting the engine does not compute with, so the statement falls back whole.
pub(crate) fn bind_select(
    statement: &Expression,
    declared: &[Option<PgType>],
    session: &Session,
) -> Result<BoundSelect, Unbound> {
    let Expression::Select(select) = statement else {
        return Err(Unbound::Unsupported);
    };
    let plain_select: bool = select.vertica.is_none()
        && select.from.is_none()
        && select.joins.is_empty()
        && select.lateral_views.is_empty()
        && select.prewhere.is_none()
        && select.group_by.is_none()
        && select.having.is_none()
        && select.qualify.is_none()
        && select.order_by.is_none()
        && select.distribute_by.is_none()
        && select.cluster_by.is_none()
        && select.sort_by.is_none()
        && select.limit.is_none()
        && select.offset.is_none()
        && select.limit_by.is_none()
        && select.fetch.is_none()
        && !select.distinct
        && select.distinct_on.is_none()
        && select.top.is_none()
        && select.with.is_none()
        && select.sample.is_none()
        && select.settings.is_none()
        && select.format.is_none()
        && select.windows.is_none()
        && select.hint.is_none()
        && select.connect.is_none()
        && select.into.is_none()
        && select.locks.is_empty()
        && select.for_xml.is_empty()
        && select.for_json.is_empty()
        && select.result_serialization.is_none()
        && select.query_collation.is_none()
        && select.query_hints.is_empty()
        && !select.total_rowcount
        && select.kind.is_none()
        && !select.table_statement
        && !select.expressions.is_empty();
    if !plain_select {
        return Err(Unbound::Unsupported);
    }
    let mut binder: Binder = Binder {
        parameters: declared.to_vec(),
        first_parameter: None,
        session: *session,
    };
    if binder.parameters.contains(&Some(PgType::Unknown)) {
        return Err(Unbound::Unsupported);
    }
    let mut names: Vec<String> = Vec::with_capacity(select.expressions.len());
    let mut targets: Vec<Bound> = Vec::with_capacity(select.expressions.len());
    for target in &select.expressions {
        let (expression, name): (&Expression, String) = match target {
            Expression::Alias(alias) if alias.column_aliases.is_empty() => (
                &alias.this,
                match alias.alias.quoted {
                    true => alias.alias.name.clone(),
                    false => alias.alias.name.to_ascii_lowercase(),
                },
            ),
            Expression::Alias(_) => return Err(Unbound::Unsupported),
            other => (other, column_name(other)),
        };
        let bound: Bound = binder.bind_expression(expression)?;
        let bound: Bound = match (&bound.expr, bound.sql_type.pg_type) {
            (Expr::Parameter(_), PgType::Unknown) => return Err(Unbound::Unsupported),
            (_, PgType::Unknown) => binder.cast_to(bound, plain(PgType::Text))?,
            _ => bound,
        };
        names.push(name);
        targets.push(bound);
    }
    let filter: Option<Bound> = match &select.where_clause {
        Some(condition) => {
            let condition: Bound = binder.bind_expression(&condition.this)?;
            match condition.sql_type.pg_type {
                PgType::Bool | PgType::Unknown => {
                    Some(binder.cast_to(condition, plain(PgType::Bool))?)
                }
                _ => return Err(Unbound::Unsupported),
            }
        }
        None => None,
    };
    let parameters: Vec<PgType> = binder
        .parameters
        .into_iter()
        .map(|parameter| parameter.ok_or(Unbound::Unsupported))
        .collect::<Result<_, _>>()?;
    let select: BoundSelect = BoundSelect {
        names,
        targets,
        filter,
        parameters,
        first_parameter: binder.first_parameter,
    };
    match reads_unknown_settings(&select, session) {
        true => Err(Unbound::Unsupported),
        false => Ok(select),
    }
}
