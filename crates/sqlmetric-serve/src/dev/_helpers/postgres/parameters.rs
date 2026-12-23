//! The parameters of a prepared statement: the types a client is told to bind them as, and their bound values. Adapted from datafusion-postgres 0.19's planner.

use std::collections::{HashMap, HashSet};

use arrow_pg::datatypes::df::deserialize_parameters_with_server_types;
use arrow_pg::datatypes::{PG_OID_ALIAS_KEY, into_pg_type, pg_type_for_alias_kind};
use datafusion::arrow::datatypes::{DataType, Field};
use datafusion::common::tree_node::{TreeNode, TreeNodeRecursion};
use datafusion::common::{ParamValues, ScalarValue};
use datafusion::logical_expr::{Expr, LogicalPlan};
use pgwire::api::Type;
use pgwire::api::portal::Portal;
use pgwire::error::{PgWireError, PgWireResult};

use crate::dev::_helpers::postgres::float_cast_rule::float_from_text;
use crate::dev::constants::PARAMETER_PREFIX;

/// The type of each parameter of `plan`, by its placeholder, such as `$1`: DataFusion's, else the type a cast of the bare placeholder gives it, else none.
fn inferred_types(plan: &LogicalPlan) -> PgWireResult<HashMap<String, Option<DataType>>> {
    let mut types: HashMap<String, Option<DataType>> = plan
        .get_parameter_types()
        .map_err(|error| PgWireError::ApiError(Box::new(error)))?;
    if types.values().all(Option::is_some) {
        return Ok(types);
    }
    for (id, cast) in cast_types(plan) {
        let entry = types.entry(id).or_insert(None);
        if entry.is_none() {
            *entry = cast;
        }
    }
    Ok(types)
}

/// The type each placeholder of `plan` is cast to, where it is cast; none for a placeholder first met uncast.
fn cast_types(plan: &LogicalPlan) -> HashMap<String, Option<DataType>> {
    let mut types: HashMap<String, Option<DataType>> = HashMap::new();
    let mut cast: HashSet<String> = HashSet::new();
    let _ = plan.apply(|node: &LogicalPlan| {
        for expression in node.expressions() {
            let _ = expression.apply(|inner: &Expr| {
                if let Expr::Cast(conversion) = inner
                    && let Expr::Placeholder(placeholder) = conversion.expr.as_ref()
                {
                    types.insert(
                        placeholder.id.clone(),
                        Some(conversion.field.data_type().clone()),
                    );
                    cast.insert(placeholder.id.clone());
                }
                if let Expr::Placeholder(placeholder) = inner
                    && !cast.contains(&placeholder.id)
                {
                    types.entry(placeholder.id.clone()).or_insert(None);
                }
                Ok(TreeNodeRecursion::Continue)
            });
        }
        Ok(TreeNodeRecursion::Continue)
    });
    types
}

/// The wire type of each parameter of `plan` compared with or assigned to an `oid` catalog column, by its placeholder: `oid`, so drivers bind their unsigned oids, where its Int32 column would say `int4`. The `reg*` columns hold names, so keep their text type.
fn override_types(plan: &LogicalPlan) -> HashMap<String, Type> {
    let mut overrides: HashMap<String, Type> = HashMap::new();
    let _ = plan.apply(|node: &LogicalPlan| {
        for expression in node.expressions() {
            let _ = expression.apply(|inner: &Expr| {
                if let Some((id, field)) = placeholder_field(inner)
                    && field.data_type() == &DataType::Int32
                    && let Some(kind) = field.metadata().get(PG_OID_ALIAS_KEY)
                    && let Some(wire) = pg_type_for_alias_kind(kind.as_str())
                {
                    overrides.insert(id.to_owned(), wire);
                }
                Ok(TreeNodeRecursion::Continue)
            });
        }
        Ok(TreeNodeRecursion::Continue)
    });
    overrides
}

/// The placeholder `expression` is, bare or under one cast, and the field DataFusion resolved it to, when it resolved one.
fn placeholder_field(expression: &Expr) -> Option<(&str, &Field)> {
    let placeholder = match expression {
        Expr::Placeholder(placeholder) => placeholder,
        Expr::Cast(conversion) => match conversion.expr.as_ref() {
            Expr::Placeholder(placeholder) => placeholder,
            _ => return None,
        },
        _ => return None,
    };
    Some((placeholder.id.as_str(), placeholder.field.as_deref()?))
}

/// `types` in the order of their placeholders' numbers, `$1` first; a placeholder without a number last.
fn ordered(types: HashMap<String, Option<DataType>>) -> Vec<(String, Option<DataType>)> {
    let mut entries: Vec<(String, Option<DataType>)> = types.into_iter().collect();
    entries.sort_by_key(|(id, _)| {
        id.trim_start_matches(PARAMETER_PREFIX)
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    entries
}

/// The type a client is told to bind each parameter of `plan` as, in order, and the type DataFusion reads each bound value as.
fn parameter_types(plan: &LogicalPlan) -> PgWireResult<(Vec<Type>, Vec<Option<DataType>>)> {
    let overrides: HashMap<String, Type> = override_types(plan);
    let mut wire: Vec<Type> = Vec::new();
    let mut inferred: Vec<Option<DataType>> = Vec::new();
    for (id, datatype) in ordered(inferred_types(plan)?) {
        wire.push(match (overrides.get(&id), &datatype) {
            (Some(overridden), _) => overridden.clone(),
            (None, Some(datatype)) => into_pg_type(datatype)?,
            (None, None) => Type::UNKNOWN,
        });
        inferred.push(datatype);
    }
    Ok((wire, inferred))
}

/// The type a client is told to bind each parameter of `plan` as, in order.
pub(crate) fn wire_types(plan: &LogicalPlan) -> PgWireResult<Vec<Type>> {
    Ok(parameter_types(plan)?.0)
}

/// The values `portal` binds to the parameters of `plan`, read as the types the client was told to bind them as; pgwire keeps no record of those on the portal. A float sent as text is read as PostgreSQL reads it, so text beyond its range is refused with 22003 rather than bound as Infinity or 0.
pub(crate) fn bound_values<S: Clone>(
    portal: &Portal<S>,
    plan: &LogicalPlan,
) -> PgWireResult<ParamValues> {
    let (wire, inferred): (Vec<Type>, Vec<Option<DataType>>) = parameter_types(plan)?;
    let wire: Vec<Option<&Type>> = wire.iter().map(Some).collect();
    let inferred: Vec<Option<&DataType>> = inferred.iter().map(Option::as_ref).collect();
    let values: ParamValues = deserialize_parameters_with_server_types(portal, &inferred, &wire)?;
    if let ParamValues::List(bound) = &values {
        for (index, value) in bound.iter().enumerate() {
            let single: bool = match value.value {
                ScalarValue::Float32(Some(_)) => true,
                ScalarValue::Float64(Some(_)) => false,
                _ => continue,
            };
            let Some(Some(written)) = portal.parameters.get(index) else {
                continue;
            };
            if portal.parameter_format.is_text(index) {
                float_from_text(&String::from_utf8_lossy(written), single)
                    .map_err(|error| PgWireError::ApiError(Box::new(error)))?;
            }
        }
    }
    Ok(values)
}
