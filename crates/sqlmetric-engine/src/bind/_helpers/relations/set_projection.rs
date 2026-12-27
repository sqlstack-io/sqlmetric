//! A `SELECT`'s set-returning function calls in its output columns, computed as PostgreSQL's `ProjectSet` computes them: each call lifted out of the columns into a step expanding the input's rows, the columns then reading its values. A call PostgreSQL refuses or computes in its own way, one in `CASE`, `COALESCE`, an aggregate, a window function or another call's arguments, is not lifted, and the statement is refused.

use crate::bind::_helpers::relations::function_items::series_bound;
use crate::bind::_helpers::relations::queries::column;
use crate::bind::models::{AggregateContext, Binder, Bound, Expr, Op, Plan, SetExpansion, Unbound};
use crate::constants::{
    DATATYPE_MISMATCH, FEATURE_NOT_SUPPORTED, FUNCTIONS_IN_FROM, GROUP_BY_CLAUSE,
    MAX_SERIES_VALUES, PROGRAM_LIMIT_EXCEEDED, WINDOW_DEFINITIONS, WINDOW_FRAME_PREFIX,
};
use crate::errors::EngineError;

/// Whether `bound` is a set-returning function call.
fn set_call(bound: &Bound) -> bool {
    matches!(
        bound.expr,
        Expr::Call(
            Op::GenerateSeries | Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray,
            _
        )
    )
}

/// Whether `bound` calls a set-returning function anywhere in it.
pub(crate) fn returns_set(bound: &Bound) -> bool {
    bound.descendants().into_iter().any(set_call)
}

/// `bound`, a condition of `clause`, refused with 0A000 when it calls a set-returning function, as PostgreSQL refuses one there.
pub(crate) fn refuse_set_returning(bound: &Bound, clause: &str) -> Result<(), Unbound> {
    match returns_set(bound) {
        true => Err(Unbound::Refused(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            format!("set-returning functions are not allowed in {clause}"),
        ))),
        false => Ok(()),
    }
}

/// Whether `plan` computes a set-returning function call outside the steps that compute one: a function scan's call or an expansion's calls, whose arguments call none.
pub(crate) fn stray_set_calls(plan: &Plan) -> bool {
    let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = plan.parts();
    let own_stray: bool = match plan {
        Plan::FunctionScan(scan) => scan.call.children().into_iter().any(returns_set),
        Plan::SetExpand(expansion) => expansion
            .calls
            .iter()
            .flat_map(Bound::children)
            .any(returns_set),
        _ => own.into_iter().any(returns_set),
    };
    own_stray || inputs.into_iter().any(stray_set_calls)
}

/// Whether a set-returning function call beneath `bound` may be lifted out of it: through operators, functions, casts, `IS NULL`, `IS DISTINCT FROM`, `IN`, `NULLIF`, `GREATEST` and `LEAST`, not through `CASE`, `COALESCE`, aggregates, window functions or subqueries; `AND`, `OR`, `NOT` and the truth tests refuse one as they bind, as `set_free` does.
fn passes_through(bound: &Bound) -> bool {
    matches!(
        bound.expr,
        Expr::Call(..)
            | Expr::Cast(_)
            | Expr::IsNull(..)
            | Expr::NotDistinct(..)
            | Expr::InList(..)
            | Expr::NullIf(_)
            | Expr::Extreme(..)
    )
}

/// The set-returning function calls `bound` computes that its step lifts, reached as `passes_through` allows; a call whose arguments call another is not lifted.
fn liftable(bound: &Bound) -> Vec<&Bound> {
    match &bound.expr {
        Expr::Call(
            Op::GenerateSeries | Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray,
            args,
        ) if !args.iter().any(returns_set) => {
            vec![bound]
        }
        _ if passes_through(bound) => bound.children().into_iter().flat_map(liftable).collect(),
        _ => Vec::new(),
    }
}

/// `bound` with each call of `calls` it lifts, reached as `liftable` reaches them, replaced by the column after `width` holding that call's values: equal calls read one column, since their arguments read the same row and they compute the same values.
fn lifted(bound: &Bound, calls: &[Bound], width: usize) -> Bound {
    match calls.iter().position(|call| call == bound) {
        Some(index) if set_call(bound) => column(width + index, bound.sql_type),
        _ if passes_through(bound) => bound.mapped(&|child| lifted(child, calls, width)),
        _ => bound.clone(),
    }
}

impl Binder<'_> {
    /// `bound`, an argument of the boolean `construct`, refused when it returns a set: with 0A000 naming the clause binding is in when PostgreSQL refuses a set-returning call there, since it checks where the call sits as it binds the call; else with 42804, as `coerce_to_boolean` refuses one.
    pub(crate) fn set_free(&self, bound: Bound, construct: &str) -> Result<Bound, Unbound> {
        if !returns_set(&bound) {
            return Ok(bound);
        }
        let clause: Option<&str> = match self.aggregates {
            AggregateContext::Refused(clause) if clause.starts_with(WINDOW_FRAME_PREFIX) => {
                Some(WINDOW_DEFINITIONS)
            }
            AggregateContext::Refused(clause)
                if clause != GROUP_BY_CLAUSE && clause != FUNCTIONS_IN_FROM =>
            {
                Some(clause)
            }
            _ => None,
        };
        Err(Unbound::Refused(match clause {
            Some(clause) => EngineError::new(
                FEATURE_NOT_SUPPORTED,
                format!("set-returning functions are not allowed in {clause}"),
            ),
            None => EngineError::new(
                DATATYPE_MISMATCH,
                format!("argument of {construct} must not return a set"),
            ),
        }))
    }

    /// `input` expanded by the set-returning function calls `columns` compute, and `columns` reading their values; unchanged when they call none. Each distinct call is computed once, so two equal volatile calls, which PostgreSQL computes apart, are refused; so are calls whose counts, known as they are bound, together pass `MAX_SERIES_VALUES` values for one row, with 54000 (`series_limit`), since the engine holds them all in memory at once, not counting those reading an array, which answer no more values than the array already held, nor a series whose count is known only as it runs, which stops at that limit then.
    pub(crate) fn set_expanded(
        &mut self,
        input: Plan,
        columns: Vec<Bound>,
    ) -> Result<(Plan, Vec<Bound>), Unbound> {
        let mut calls: Vec<Bound> = Vec::new();
        for call in columns.iter().flat_map(liftable) {
            match calls.contains(call) {
                true if call.volatile() => self.declined = true,
                true => {}
                false => calls.push(call.clone()),
            }
        }
        if calls.is_empty() {
            return Ok((input, columns));
        }
        let width: usize = input.width();
        let columns: Vec<Bound> = columns
            .iter()
            .map(|each| lifted(each, &calls, width))
            .collect();
        let bounds: Vec<(usize, bool)> =
            calls.iter().map(|call| series_bound(call, self)).collect();
        let rows: usize = bounds.iter().map(|(rows, _)| *rows).max().unwrap_or(0);
        let fails: bool = bounds.iter().any(|(_, fails)| *fails);
        let held: usize = calls
            .iter()
            .zip(&bounds)
            .filter(|(call, _)| {
                !matches!(
                    call.expr,
                    Expr::Call(Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray, _)
                )
            })
            .map(|(_, (rows, _))| *rows)
            .filter(|rows| *rows != MAX_SERIES_VALUES)
            .sum();
        if held > MAX_SERIES_VALUES {
            return Err(series_limit());
        }
        let expansion: SetExpansion = SetExpansion {
            input,
            calls,
            rows,
            fails,
        };
        Ok((Plan::SetExpand(Box::new(expansion)), columns))
    }
}

/// The refusal of a statement whose set-returning functions may answer more than `MAX_SERIES_VALUES` values at once, which the engine would hold in memory.
pub(crate) fn series_limit() -> Unbound {
    Unbound::Refused(EngineError::new(
        PROGRAM_LIMIT_EXCEEDED,
        format!(
            "sqlmetric dev answers a generate_series of at most {MAX_SERIES_VALUES} values; this one has more"
        ),
    ))
}
