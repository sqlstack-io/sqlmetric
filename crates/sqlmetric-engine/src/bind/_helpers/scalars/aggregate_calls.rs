//! Aggregate calls bound as PostgreSQL 17's parse analysis binds them: the aggregate a name and its argument types resolve to, its result type, its `DISTINCT`, `FILTER` and `ORDER BY`, and the clauses that refuse one.

use crate::bind::_helpers::relations::set_projection::returns_set;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::models::{
    Aggregate, AggregateCall, AggregateContext, AggregateFunction, Binder, Bound, Expr, SortKey,
    Unbound,
};
use crate::constants::{
    AMBIGUOUS_FUNCTION, FEATURE_NOT_SUPPORTED, GROUPING_ERROR, INVALID_COLUMN_REFERENCE,
};
use crate::errors::EngineError;
use crate::values::models::{Domain, PgType, SqlType};

/// The aggregate `name` calls, `count(*)` when `star`; none for a name that is no aggregate the engine computes.
pub(crate) fn aggregate_function(name: &str, star: bool) -> Option<AggregateFunction> {
    Some(match (name, star) {
        ("count", true) => AggregateFunction::CountRows,
        (_, true) => return None,
        ("count", false) => AggregateFunction::Count,
        ("sum", _) => AggregateFunction::Sum,
        ("avg", _) => AggregateFunction::Avg,
        ("min", _) => AggregateFunction::Min,
        ("max", _) => AggregateFunction::Max,
        ("bool_and" | "every", _) => AggregateFunction::BoolAnd,
        ("bool_or", _) => AggregateFunction::BoolOr,
        ("string_agg", _) => AggregateFunction::StringAgg,
        ("array_agg", _) => AggregateFunction::ArrayAgg,
        ("bit_and", _) => AggregateFunction::BitAnd,
        ("bit_or", _) => AggregateFunction::BitOr,
        ("var_samp" | "variance", _) => AggregateFunction::VarSamp,
        ("var_pop", _) => AggregateFunction::VarPop,
        ("stddev_samp" | "stddev", _) => AggregateFunction::StddevSamp,
        ("stddev_pop", _) => AggregateFunction::StddevPop,
        _ => return None,
    })
}

/// The type `function` returns over an argument of `input`, as `pg_aggregate` resolves it; none for an argument type the engine does not aggregate.
pub(crate) fn aggregate_result(function: AggregateFunction, input: PgType) -> Option<PgType> {
    use AggregateFunction as F;
    use PgType as T;
    Some(match (function, input) {
        (F::CountRows | F::Count, _) => T::Int8,
        (F::Sum, T::Int2 | T::Int4) => T::Int8,
        (F::Sum, T::Int8 | T::Numeric) => T::Numeric,
        (F::Sum, T::Float4 | T::Float8) => input,
        (
            F::Avg | F::VarSamp | F::VarPop | F::StddevSamp | F::StddevPop,
            T::Int2 | T::Int4 | T::Int8 | T::Numeric,
        ) => T::Numeric,
        (F::Avg | F::VarSamp | F::VarPop | F::StddevSamp | F::StddevPop, T::Float4 | T::Float8) => {
            T::Float8
        }
        (
            F::Min | F::Max,
            T::Int2
            | T::Int4
            | T::Int8
            | T::Oid
            | T::Float4
            | T::Float8
            | T::Numeric
            | T::Text
            | T::Bpchar
            | T::Date
            | T::Time
            | T::Timestamp
            | T::TimestampTz
            | T::Interval,
        ) => input,
        (F::BoolAnd | F::BoolOr, T::Bool) => T::Bool,
        (F::BitAnd | F::BitOr, T::Int2 | T::Int4 | T::Int8) => input,
        (F::StringAgg, T::Text) => T::Text,
        (F::ArrayAgg, T::Array(_)) => input,
        (F::ArrayAgg, T::Unknown | T::Int2Vector | T::OidVector) => return None,
        (F::ArrayAgg, _) => input.array_type()?,
        _ => return None,
    })
}

/// A refusal with 42803.
pub(crate) fn grouping_error(message: impl Into<String>) -> Unbound {
    Unbound::Refused(EngineError::new(GROUPING_ERROR, message))
}

impl Binder<'_> {
    /// A call of an aggregate over its arguments, reading each distinct argument list once with `DISTINCT`, the rows its `FILTER` holds for, in the order of its `ORDER BY`: its arguments, then its `FILTER` and `ORDER BY`, bound as PostgreSQL binds them, then refused with 42803 where the query may not call it or when it is inside another's arguments.
    pub(crate) fn bind_aggregate(&mut self, call: AggregateCall<'_>) -> Result<Bound, Unbound> {
        let function: AggregateFunction = call.function;
        let context: AggregateContext = self.aggregates;
        if context == AggregateContext::Nested {
            return Err(grouping_error("aggregate function calls cannot be nested"));
        }
        self.aggregates = match context {
            AggregateContext::Allowed | AggregateContext::Having | AggregateContext::Window => {
                AggregateContext::Nested
            }
            other => other,
        };
        let bound = self.aggregate_parts(call);
        self.aggregates = context;
        let aggregate: Aggregate = bound?;
        if aggregate.args.iter().any(returns_set) {
            return Err(Unbound::Refused(EngineError::new(
                FEATURE_NOT_SUPPORTED,
                "aggregate function calls cannot contain set-returning function calls",
            )));
        }
        let input: PgType = aggregate
            .args
            .first()
            .map_or(PgType::Int8, |arg| arg.sql_type.pg_type);
        let result: PgType = aggregate_result(function, input).ok_or(Unbound::Unsupported)?;
        let domain: Option<Domain> = match function {
            AggregateFunction::ArrayAgg => {
                aggregate.args.first().and_then(|arg| arg.sql_type.domain)
            }
            _ => None,
        };
        match context {
            AggregateContext::Allowed | AggregateContext::Having | AggregateContext::Window => {
                Ok(Bound {
                    expr: Expr::Aggregate(Box::new(aggregate)),
                    sql_type: SqlType {
                        domain,
                        ..plain(result)
                    },
                })
            }
            AggregateContext::Refused(clause) => Err(grouping_error(format!(
                "aggregate functions are not allowed in {clause}"
            ))),
            AggregateContext::Nested | AggregateContext::Unknown => Err(Unbound::Unsupported),
        }
    }

    /// The parts of an aggregate call bound: its arguments coerced to the types its function takes, its `FILTER` condition, refusing an aggregate in it, and its `ORDER BY` items; with `DISTINCT`, each item must be an argument, as PostgreSQL requires with 42P10, and the arguments it leaves out sort after it, ascending.
    pub(crate) fn aggregate_parts(
        &mut self,
        call: AggregateCall<'_>,
    ) -> Result<Aggregate, Unbound> {
        let AggregateCall {
            function,
            args,
            distinct,
            filter,
            order_by,
        } = call;
        let arity: usize = match function {
            AggregateFunction::CountRows => 0,
            AggregateFunction::StringAgg => 2,
            _ => 1,
        };
        let star: bool = function == AggregateFunction::CountRows;
        if (!star && args.len() != arity) || (star && (distinct || !order_by.is_empty())) {
            return Err(Unbound::Unsupported);
        }
        let mut bound: Vec<Bound> = Vec::with_capacity(arity);
        let mut written: Vec<Bound> = Vec::with_capacity(arity);
        for arg in args.iter().take(arity) {
            let arg: Bound = self.bind_expression(arg)?;
            if matches!(arg.expr, Expr::Parameter(_)) && arg.sql_type.pg_type == PgType::Unknown {
                return Err(Unbound::Unsupported);
            }
            written.push(arg.clone());
            bound.push(self.aggregate_argument(function, arg)?);
        }
        let mut order_exprs: Vec<Bound> = Vec::new();
        for item in order_by {
            if item.with_fill.is_some() {
                return Err(Unbound::Unsupported);
            }
            let expr: Bound = self.bind_expression(&item.this)?;
            if expr.sql_type.pg_type == PgType::Unknown {
                return Err(Unbound::Unsupported);
            }
            order_exprs.push(expr);
        }
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused("FILTER");
        let condition: Result<Option<Bound>, Unbound> = filter
            .map(|condition| {
                let condition: Bound = self.bind_expression(condition)?;
                match condition.sql_type.pg_type {
                    PgType::Bool | PgType::Unknown => self.cast_to(condition, plain(PgType::Bool)),
                    _ => Err(Unbound::Unsupported),
                }
            })
            .transpose();
        self.aggregates = context;
        let filter: Option<Bound> = condition?;
        let types: Vec<SqlType> = bound.iter().map(|arg| arg.sql_type).collect();
        let compared: bool =
            distinct || matches!(function, AggregateFunction::Min | AggregateFunction::Max);
        let comparisons = match compared {
            true => self.comparisons(&types)?,
            false => Vec::new(),
        };
        let mut order: Vec<SortKey> = Vec::with_capacity(order_exprs.len());
        for (position, (expr, item)) in order_exprs.iter().zip(order_by).enumerate() {
            let column: usize = match distinct {
                false => bound.len() + position,
                true => written.iter().position(|arg| arg == expr).ok_or_else(|| {
                    Unbound::Refused(EngineError::new(
                        INVALID_COLUMN_REFERENCE,
                        "in an aggregate with DISTINCT, ORDER BY expressions must appear in argument list",
                    ))
                })?,
            };
            let key_type: SqlType = match distinct {
                false => expr.sql_type,
                true => bound[column].sql_type,
            };
            let mut comparison = self.comparisons(&[key_type])?.remove(0);
            comparison.column = column;
            order.push(SortKey {
                comparison,
                descending: item.desc,
                nulls_first: item.nulls_first.unwrap_or(item.desc),
            });
        }
        if distinct {
            for comparison in &comparisons {
                if !order
                    .iter()
                    .any(|key| key.comparison.column == comparison.column)
                {
                    order.push(SortKey {
                        comparison: comparison.clone(),
                        descending: false,
                        nulls_first: false,
                    });
                }
            }
            order_exprs.clear();
        }
        Ok(Aggregate {
            function,
            args: bound,
            distinct,
            filter,
            order_exprs,
            order,
            comparisons,
        })
    }

    /// `arg` as `function` takes it: an untyped literal as `text`, or as `boolean` for `bool_and` and `bool_or`; a `name` or `character varying` as `text` for `min`, `max` and `string_agg`; for `array_agg`, an untyped literal refused with 42725 as PostgreSQL finds no one `array_agg` for it, and an `int2vector` or `oidvector`, whose stacked arrays PostgreSQL refuses to write, `Unsupported`; any other argument as it is.
    fn aggregate_argument(
        &mut self,
        function: AggregateFunction,
        arg: Bound,
    ) -> Result<Bound, Unbound> {
        if function == AggregateFunction::ArrayAgg {
            return match arg.sql_type.pg_type {
                PgType::Unknown => Err(Unbound::Refused(EngineError::new(
                    AMBIGUOUS_FUNCTION,
                    "function array_agg(unknown) is not unique",
                ))),
                PgType::Int2Vector | PgType::OidVector => Err(Unbound::Unsupported),
                _ => Ok(arg),
            };
        }
        let takes: Option<PgType> = match (function, arg.sql_type.pg_type) {
            (AggregateFunction::BoolAnd | AggregateFunction::BoolOr, PgType::Unknown) => {
                Some(PgType::Bool)
            }
            (AggregateFunction::StringAgg, _)
            | (AggregateFunction::Min | AggregateFunction::Max, PgType::Name | PgType::Varchar)
            | (_, PgType::Unknown) => Some(PgType::Text),
            _ => None,
        };
        match takes {
            Some(pg_type) => self.coerced(arg, plain(pg_type)),
            None => Ok(arg),
        }
    }
}
