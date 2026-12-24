//! Binding a set-returning function read in `FROM` as PostgreSQL's parse analysis binds a function range table entry, and `unnest` of an `ARRAY[...]` constructor wherever it is called: its arguments, which may read no column of the query, resolved as a call; its one column named for the function, or for the alias when one names the relation; and `WITH ORDINALITY`'s `bigint` position column after it.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::functions::models::Function;
use sqlbabel_syntax::expressions::names::models::Identifier;

use crate::bind::_helpers::relations::queries::{column, renamed_names};
use crate::bind::_helpers::scalars::coercion::common_type;
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    AggregateContext, Base, Binder, Bound, Expr, Flat, FunctionScan, Op, ScopeColumn, Source,
    Unbound,
};
use crate::constants::{
    ARRAY_CONTEXT, FUNCTIONS_IN_FROM, GENERATE_SERIES, MAX_SERIES_VALUES, ORDINALITY, PG_CATALOG,
    UNNEST, WITH_ORDINALITY,
};
use crate::eval::main::evaluate::evaluate;
use crate::eval::main::series_values::series_values;
use crate::eval::models::Inputs;
use crate::values::models::{PgType, SqlType, Value};

/// The most rows `call`, a set-returning function call, answers, and whether computing them can fail: an `unnest` its elements, which it cannot fail on beyond computing them; a `generate_series` whose arguments are all constants its series computed now, failing when PostgreSQL refuses its step, and one past `MAX_SERIES_VALUES` when it has more, so the statement falls back to name its count; another the limit, and failing.
pub(crate) fn series_bound(call: &Bound, binder: &Binder<'_>) -> (usize, bool) {
    let args: &[Bound] = match &call.expr {
        Expr::Call(Op::Unnest, elements) => return (elements.len(), false),
        Expr::Call(_, args) => args,
        _ => return (MAX_SERIES_VALUES, true),
    };
    let inputs: Inputs = Inputs {
        parameters: &[],
        row: &[],
        sublinks: None,
    };
    let constant = |arg: &Bound| {
        foldable(arg)
            && !arg
                .descendants()
                .iter()
                .any(|each| matches!(each.expr, Expr::Parameter(_)))
    };
    if !args.iter().all(constant) {
        return (MAX_SERIES_VALUES, true);
    }
    let values: Result<Vec<Value>, _> = args
        .iter()
        .map(|arg| evaluate(arg, &inputs, &binder.session))
        .collect();
    let Ok(values) = values else {
        return (0, true);
    };
    if let Some(count) = integer_count(&values) {
        return (count, false);
    }
    match series_values(
        &values,
        call.sql_type.pg_type,
        &binder.session,
        MAX_SERIES_VALUES,
    ) {
        Ok(Some(series)) => (series.len(), false),
        Ok(None) => (MAX_SERIES_VALUES + 1, true),
        Err(_) => (0, true),
    }
}

/// How many values an integer `generate_series` of non-NULL `values` answers, counted without computing them, so a long constant series costs nothing to bound; none for a zero step, which PostgreSQL refuses, or another type.
fn integer_count(values: &[Value]) -> Option<usize> {
    let integer = |value: &Value| match value {
        Value::Int4(value) => Some(i128::from(*value)),
        Value::Int8(value) => Some(i128::from(*value)),
        _ => None,
    };
    let ends: Vec<i128> = values.iter().map(integer).collect::<Option<_>>()?;
    let (start, stop, step): (i128, i128, i128) = match ends[..] {
        [start, stop] => (start, stop, 1),
        [start, stop, step] if step != 0 => (start, stop, step),
        _ => return None,
    };
    let distance: i128 = stop - start;
    if distance.signum() * step.signum() < 0 {
        return Some(0);
    }
    Some(usize::try_from(distance / step + 1).unwrap_or(usize::MAX))
}

impl Binder<'_> {
    /// `unnest(args)` over one `ARRAY[...]` constructor of at least one element, each element bound and coerced to their common type as PostgreSQL types the array; any other argument, which needs an array type the engine does not have, is `Unsupported`.
    pub(crate) fn bind_unnest(&mut self, args: &[Expression]) -> Result<Bound, Unbound> {
        let [Expression::ArrayFunc(array)] = args else {
            return Err(Unbound::Unsupported);
        };
        if array.bracket_notation || array.use_list_keyword || array.expressions.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let elements: Vec<Bound> = array
            .expressions
            .iter()
            .map(|element| self.bind_expression(element))
            .collect::<Result<_, _>>()?;
        let types: Vec<SqlType> = elements.iter().map(|each| each.sql_type).collect();
        let common: SqlType = common_type(&types, ARRAY_CONTEXT)?;
        let elements: Vec<Bound> = elements
            .into_iter()
            .map(|element| self.coerced(element, common))
            .collect::<Result<_, _>>()?;
        Ok(Bound {
            expr: Expr::Call(Op::Unnest, elements),
            sql_type: common,
        })
    }

    /// `function` read in `FROM` under `alias`, its column renamed by `column_aliases`: `generate_series`, or `unnest` of an `ARRAY[...]` constructor, unqualified or in `pg_catalog`, with or without `WITH ORDINALITY`, as one base relation; an argument that reads a column, as a function after another relation may, falls back, as do any other function and a constant series past `MAX_SERIES_VALUES` values, whose refusal the fallback counts. An aggregate or window function in its arguments is refused with PostgreSQL's error.
    pub(crate) fn bind_function_item(
        &mut self,
        function: &Function,
        alias: Option<&Identifier>,
        column_aliases: &[Identifier],
    ) -> Result<Flat, Unbound> {
        let written: String = function.name.to_ascii_lowercase();
        let (written, ordinality): (&str, bool) = match written.strip_suffix(WITH_ORDINALITY) {
            Some(name) => (name, true),
            None => (written.as_str(), false),
        };
        let name: &str = match function.qualified_name.as_slice() {
            [] => written,
            [schema, _] if schema.name.eq_ignore_ascii_case(PG_CATALOG) => {
                written.rsplit_once('.').map_or(written, |(_, name)| name)
            }
            _ => return Err(Unbound::Unsupported),
        };
        if ![GENERATE_SERIES, UNNEST].contains(&name)
            || function.quoted
            || function.name_clause.is_some()
            || function.on_error.is_some()
            || alias.is_some_and(|alias| alias.name.is_empty())
        {
            return Err(Unbound::Unsupported);
        }
        let scope: Vec<ScopeColumn> = std::mem::take(&mut self.scope);
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused(FUNCTIONS_IN_FROM);
        let call: Result<Bound, Unbound> = match name == UNNEST {
            true => self.bind_unnest(&function.args),
            false => function
                .args
                .iter()
                .map(|arg| self.bind_expression(arg))
                .collect::<Result<Vec<Bound>, Unbound>>()
                .and_then(|args| self.call(GENERATE_SERIES, args, false)),
        };
        self.aggregates = context;
        self.scope = scope;
        let call: Bound = call?;
        if !matches!(call.expr, Expr::Call(Op::GenerateSeries | Op::Unnest, _)) {
            return Err(Unbound::Unsupported);
        }
        let relation: String = alias.map_or_else(|| name.to_owned(), identifier_name);
        let mut names: Vec<String> = vec![relation.clone()];
        let mut types: Vec<PgType> = vec![call.sql_type.pg_type];
        if ordinality {
            names.push(ORDINALITY.to_owned());
            types.push(PgType::Int8);
        }
        let aliases: Vec<String> = column_aliases.iter().map(identifier_name).collect();
        let names: Vec<String> = renamed_names(names, &aliases, &relation)?;
        let (rows, fails): (usize, bool) = series_bound(&call, self);
        if rows > MAX_SERIES_VALUES {
            self.falls_back = true;
        }
        let scope: Vec<ScopeColumn> = names
            .into_iter()
            .zip(&types)
            .enumerate()
            .map(|(index, (name, pg_type))| ScopeColumn {
                schema: None,
                relation: Some(relation.clone()),
                name,
                expr: column(index, plain(*pg_type)),
                readable: true,
                qualified_only: false,
                merged: false,
            })
            .collect();
        let Expr::Call(_, args) = &call.expr else {
            return Err(Unbound::Unsupported);
        };
        let folded: Vec<Bound> = args.clone();
        Ok(Flat {
            bases: vec![Base {
                width: types.len(),
                source: Source::Function(Box::new(FunctionScan {
                    call,
                    ordinality,
                    rows,
                    fails,
                })),
            }],
            scope,
            quals: Vec::new(),
            values: vec![folded],
            folded: Vec::new(),
            grouping: None,
        })
    }
}
