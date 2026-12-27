//! Binding a set-returning function read in `FROM` as PostgreSQL's parse analysis binds a function range table entry, and `unnest` of an array wherever it is called: its arguments, which may read no column of the query, resolved as a call; its one column named for the function, or for the alias when one names the relation; and `WITH ORDINALITY`'s `bigint` position column after it.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::functions::models::Function;
use sqlbabel_syntax::expressions::names::models::Identifier;

use crate::bind::_helpers::relations::queries::{column, renamed_names};
use crate::bind::_helpers::relations::set_projection::{returns_set, series_limit};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::costs::fallible;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    AggregateContext, Base, Binder, Bound, Expr, Flat, FunctionScan, Op, ScopeColumn, Source,
    Unbound,
};
use crate::constants::{
    AMBIGUOUS_FUNCTION, DATATYPE_MISMATCH, FEATURE_NOT_SUPPORTED, FUNCTIONS_IN_FROM,
    GENERATE_SERIES, GENERATE_SUBSCRIPTS, MAX_SERIES_VALUES, ORDINALITY, PG_CATALOG,
    UNDEFINED_COLUMN, UNDEFINED_FUNCTION, UNDEFINED_TABLE, UNNEST, WITH_ORDINALITY,
};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::main::series_values::series_values;
use crate::eval::models::Inputs;
use crate::values::main::type_facts::type_facts;
use crate::values::models::{Domain, PgType, SqlType, Value};

/// The most rows `call`, a set-returning function call, answers, and whether computing them can fail: one whose arguments are all constants computed now, failing when computing them does, an `unnest` its array's elements, which it cannot fail on beyond computing them, a `generate_series` its series, failing when PostgreSQL refuses its step, and one past `MAX_SERIES_VALUES` when it has more, so the statement is refused to name its count; another the limit, failing unless it reads an array, which fails only when computing its arguments does.
pub(crate) fn series_bound(call: &Bound, binder: &Binder<'_>) -> (usize, bool) {
    let Expr::Call(op, args) = &call.expr else {
        return (MAX_SERIES_VALUES, true);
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
        return match op {
            Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray => {
                (MAX_SERIES_VALUES, fallible(call))
            }
            _ => (MAX_SERIES_VALUES, true),
        };
    }
    let values: Result<Vec<Value>, _> = args
        .iter()
        .map(|arg| evaluate(arg, &inputs, &binder.session))
        .collect();
    let Ok(values) = values else {
        return (0, true);
    };
    if let Some(values) = op.array_values(&values) {
        return (values.len(), false);
    }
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
    /// `unnest(array)`: each element of one array, of every dimension in order, typed as its element type; an `int2vector` or `oidvector` read as its array type, as PostgreSQL casts it implicitly. An untyped argument is refused with 42725 and another type the engine computes with 42883, as PostgreSQL finds no `unnest` for them; a catalog type, or more than one argument, is `Unsupported`.
    pub(crate) fn bind_unnest(&mut self, args: &[Expression]) -> Result<Bound, Unbound> {
        let [arg] = args else {
            return Err(Unbound::Unsupported);
        };
        let array: Bound = self.bind_expression(arg)?;
        let array_type: PgType = match array.sql_type.pg_type {
            PgType::Int2Vector | PgType::OidVector => array
                .sql_type
                .pg_type
                .element_type()
                .and_then(PgType::array_type)
                .ok_or(Unbound::Unsupported)?,
            PgType::Array(_) => array.sql_type.pg_type,
            PgType::Unknown => {
                return Err(Unbound::Refused(EngineError::new(
                    AMBIGUOUS_FUNCTION,
                    "function unnest(unknown) is not unique",
                )));
            }
            PgType::Catalog(_) => return Err(Unbound::Unsupported),
            other => {
                return Err(Unbound::Refused(EngineError::new(
                    UNDEFINED_FUNCTION,
                    format!("function unnest({}) does not exist", type_facts(other).name),
                )));
            }
        };
        let domain: Option<Domain> = array.sql_type.domain;
        let array: Bound = self.coerced(array, plain(array_type))?;
        let element: PgType = array_type.element_type().ok_or(Unbound::Unsupported)?;
        Ok(Bound {
            expr: Expr::Call(Op::Unnest, vec![array]),
            sql_type: SqlType {
                domain,
                ..plain(element)
            },
        })
    }

    /// `generate_subscripts(array, dimension[, reverse])`: the `integer` subscripts of the array's dimension, coerced to `integer`, reversed when `reverse`, coerced to `boolean`; an `int2vector` or `oidvector` read as its array type, from subscript 0. An untyped array is refused with 42804, as PostgreSQL cannot type it, and another type the engine computes with 42883; a catalog type, or another count of arguments, is `Unsupported`.
    pub(crate) fn bind_generate_subscripts(
        &mut self,
        args: &[Expression],
    ) -> Result<Bound, Unbound> {
        let (array, rest): (&Expression, &[Expression]) = match args {
            [array, rest @ ..] if matches!(rest, [_] | [_, _]) => (array, rest),
            _ => return Err(Unbound::Unsupported),
        };
        let array: Bound = self.bind_expression(array)?;
        let array_type: PgType = match array.sql_type.pg_type {
            PgType::Array(_) => array.sql_type.pg_type,
            PgType::Int2Vector | PgType::OidVector => array
                .sql_type
                .pg_type
                .element_type()
                .and_then(PgType::array_type)
                .ok_or(Unbound::Unsupported)?,
            PgType::Unknown => {
                return Err(Unbound::Refused(EngineError::new(
                    DATATYPE_MISMATCH,
                    "could not determine polymorphic type because input has type unknown",
                )));
            }
            PgType::Catalog(_) => return Err(Unbound::Unsupported),
            other => {
                let mut names: Vec<&str> = vec![type_facts(other).name];
                for arg in rest {
                    names.push(type_facts(self.bind_expression(arg)?.sql_type.pg_type).name);
                }
                return Err(Unbound::Refused(EngineError::new(
                    UNDEFINED_FUNCTION,
                    format!(
                        "function generate_subscripts({}) does not exist",
                        names.join(", ")
                    ),
                )));
            }
        };
        let mut bound: Vec<Bound> = vec![self.coerced(array, plain(array_type))?];
        for (arg, takes) in rest.iter().zip([PgType::Int4, PgType::Bool]) {
            let arg: Bound = self.bind_expression(arg)?;
            bound.push(self.coerced(arg, plain(takes))?);
        }
        Ok(Bound {
            expr: Expr::Call(Op::GenerateSubscripts, bound),
            sql_type: plain(PgType::Int4),
        })
    }

    /// `function` read in `FROM` under `alias`, its column renamed by `column_aliases`, unqualified or in `pg_catalog`, with or without `WITH ORDINALITY`, as one base relation: `generate_series`, `generate_subscripts`, or `unnest` of an array, or any function the engine computes that returns no set, as one row; an argument naming a column or relation the function cannot see, which may be a relation before it, is refused, and a constant series past `MAX_SERIES_VALUES` values is refused with 54000 (`series_limit`). An aggregate or window function in its arguments is refused with PostgreSQL's error.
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
        if function.quoted
            || function.name_clause.is_some()
            || function.on_error.is_some()
            || alias.is_some_and(|alias| alias.name.is_empty())
        {
            return Err(Unbound::Unsupported);
        }
        let scope: Vec<ScopeColumn> = std::mem::take(&mut self.scope);
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused(FUNCTIONS_IN_FROM);
        let call: Result<Bound, Unbound> = match name {
            UNNEST => self.bind_unnest(&function.args),
            GENERATE_SUBSCRIPTS => self.bind_generate_subscripts(&function.args),
            GENERATE_SERIES => function
                .args
                .iter()
                .map(|arg| self.bind_expression(arg))
                .collect::<Result<Vec<Bound>, Unbound>>()
                .and_then(|args| self.call(GENERATE_SERIES, args, false)),
            _ => {
                let mut scalar: Function = function.clone();
                scalar.name.truncate(written.len());
                self.bind_expression(&Expression::Function(Box::new(scalar)))
            }
        };
        self.aggregates = context;
        self.scope = scope;
        let call: Bound = call.map_err(|failure| match failure {
            Unbound::Refused(error)
                if [UNDEFINED_COLUMN, UNDEFINED_TABLE].contains(&error.code) =>
            {
                Unbound::Unsupported
            }
            failure => failure,
        })?;
        let relation: String = alias.map_or_else(|| name.to_owned(), identifier_name);
        if ![GENERATE_SERIES, UNNEST, GENERATE_SUBSCRIPTS].contains(&name) {
            return scalar_function_item(call, relation, ordinality, column_aliases);
        }
        if !matches!(
            call.expr,
            Expr::Call(Op::GenerateSeries | Op::Unnest | Op::GenerateSubscripts, _)
        ) {
            return Err(Unbound::Unsupported);
        }
        let mut names: Vec<String> = vec![relation.clone()];
        let mut types: Vec<SqlType> = vec![SqlType {
            typmod: -1,
            ..call.sql_type
        }];
        if ordinality {
            names.push(ORDINALITY.to_owned());
            types.push(plain(PgType::Int8));
        }
        let aliases: Vec<String> = column_aliases.iter().map(identifier_name).collect();
        let names: Vec<String> = renamed_names(names, &aliases, &relation)?;
        let (rows, fails): (usize, bool) = series_bound(&call, self);
        if rows > MAX_SERIES_VALUES {
            return Err(series_limit());
        }
        let scope: Vec<ScopeColumn> = names
            .into_iter()
            .zip(&types)
            .enumerate()
            .map(|(index, (name, sql_type))| ScopeColumn {
                schema: None,
                relation: Some(relation.clone()),
                name,
                expr: column(index, *sql_type),
                readable: true,
                qualified_only: false,
                merged: false,
                row_type: None,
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

/// `call`, a function in `FROM` that returns no set, read under `relation` as one base relation of one row, as PostgreSQL's function scan computes it once: its one column named `relation` unless `column_aliases` renames it, then its ordinality, 1, when asked. Refused with 0A000 when a set-returning function is called inside it, as PostgreSQL refuses one below the top of `FROM`; `Unsupported` for a function returning a record, whose fields PostgreSQL expands into columns.
fn scalar_function_item(
    call: Bound,
    relation: String,
    ordinality: bool,
    column_aliases: &[Identifier],
) -> Result<Flat, Unbound> {
    if returns_set(&call) {
        return Err(Unbound::Refused(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "set-returning functions must appear at top level of FROM",
        )));
    }
    if matches!(call.sql_type.pg_type, PgType::ExpandedArray(_)) {
        return Err(Unbound::Unsupported);
    }
    let mut row: Vec<Bound> = vec![call.clone()];
    let mut names: Vec<String> = vec![relation.clone()];
    if ordinality {
        row.push(Bound {
            expr: Expr::Constant(Value::Int8(1)),
            sql_type: plain(PgType::Int8),
        });
        names.push(ORDINALITY.to_owned());
    }
    let aliases: Vec<String> = column_aliases.iter().map(identifier_name).collect();
    let names: Vec<String> = renamed_names(names, &aliases, &relation)?;
    let scope: Vec<ScopeColumn> = names
        .into_iter()
        .zip(&row)
        .enumerate()
        .map(|(index, (name, bound))| ScopeColumn {
            schema: None,
            relation: Some(relation.clone()),
            name,
            expr: column(index, bound.sql_type),
            readable: true,
            qualified_only: false,
            merged: false,
            row_type: None,
        })
        .collect();
    Ok(Flat {
        bases: vec![Base {
            width: row.len(),
            source: Source::Values(vec![row]),
        }],
        scope,
        quals: Vec::new(),
        values: vec![vec![call]],
        folded: Vec::new(),
        grouping: None,
    })
}
