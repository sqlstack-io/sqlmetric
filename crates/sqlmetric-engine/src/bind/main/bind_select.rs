//! `bind_select`: a query bound to PostgreSQL 17's types.

use crate::bind::_helpers::relations::queries::writes;
use crate::bind::_helpers::relations::windowed::limited_window;
use crate::bind::_helpers::scalars::costs::unreached_failing_folds;
use crate::constants::{DOMAIN_TYPE_REFUSAL, FEATURE_NOT_SUPPORTED, NOT_A_QUERY};
use crate::errors::EngineError;
use sqlbabel_syntax::Expression;

use crate::bind::main::reads_unknown_settings::reads_unknown_settings;
use crate::bind::models::{AggregateContext, Binder, BoundQuery, BoundSelect, Fold, Unbound};
use crate::execute::types::Relations;
use crate::values::models::{CatalogType, PgType, Session, SqlType};

/// `statement` bound in `session` when it is a query the engine computes: a `SELECT` over derived tables, `VALUES`, common table expressions or tables `relations` holds, joined by commas, with `WHERE`, `DISTINCT [ON]`, `ORDER BY` and row limits, or a set operation of them; its parameters typed as `declared` types them or else as their context does. A statement that is not a query that only reads (`writes`) is refused as `NOT_A_QUERY`; `Unsupported` for anything else, an expression the engine does not compute, or a value that depends on a session setting the engine does not compute with, so the statement is refused with 0A000.
pub(crate) fn bind_select(
    statement: &Expression,
    declared: &[Option<PgType>],
    session: &Session,
    relations: &dyn Relations,
) -> Result<BoundSelect, Unbound> {
    let mut binder: Binder = Binder {
        parameters: declared.to_vec(),
        first_parameter: None,
        session: *session,
        scope: Vec::new(),
        ctes: Vec::new(),
        relations,
        declined: false,
        cut_risk: false,
        window_risk: false,
        limits_rows: false,
        aggregates: AggregateContext::Unknown,
        sublinks: 0,
        named_windows: Vec::new(),
        outer: Vec::new(),
        var_constants: Vec::new(),
        dropped: Vec::new(),
        settled_groups: Vec::new(),
        written_sublinks: Vec::new(),
        read_levels: Vec::new(),
        domain_casts: false,
        domains: false,
        types_named: false,
        collation: None,
    };
    if writes(statement) {
        return Err(Unbound::Refused(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            NOT_A_QUERY,
        )));
    }
    if binder.parameters.contains(&Some(PgType::Unknown)) {
        return Err(Unbound::Unsupported);
    }
    let mut query: BoundQuery = binder.bind_query(statement, true)?;
    if binder.window_risk && binder.limits_rows {
        query.plan = limited_window(query.plan)?;
    }
    if unreached_failing_folds(&query) {
        return Err(Unbound::Unsupported);
    }
    if binder.declined || (binder.cut_risk && binder.limits_rows) {
        return Err(Unbound::Unsupported);
    }
    if binder.domain_casts && (binder.types_named || query.types.iter().any(names_its_element)) {
        return Err(Unbound::Unsupported);
    }
    if binder.domains && (binder.types_named || query.types.iter().any(names_its_element)) {
        return Err(Unbound::Refused(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            DOMAIN_TYPE_REFUSAL,
        )));
    }
    let folds: Vec<Fold> = query.ordered_folds();
    let parameters: Vec<PgType> = binder
        .parameters
        .into_iter()
        .map(|parameter| parameter.ok_or(Unbound::Unsupported))
        .collect::<Result<_, _>>()?;
    let select: BoundSelect = BoundSelect {
        query,
        parameters,
        first_parameter: binder.first_parameter,
        folds,
    };
    match reads_unknown_settings(&select, session) {
        true => Err(Unbound::Unsupported),
        false => Ok(select),
    }
}

/// Whether a column of type `column` names the type of the values it holds, as PostgreSQL describes an array, and sends each array or record, by its element's or field's type: over a domain, that type is the domain or its array, where the engine has the base type's.
fn names_its_element(column: &SqlType) -> bool {
    matches!(
        column.pg_type,
        PgType::Array(_)
            | PgType::ExpandedArray(_)
            | PgType::Record
            | PgType::Catalog(CatalogType::AnyArray)
    )
}
