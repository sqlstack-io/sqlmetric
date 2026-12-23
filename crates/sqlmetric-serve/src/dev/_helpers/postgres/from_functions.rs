//! `with_from_functions`: the functions a statement calls in `FROM` in the forms DataFusion plans, each answering one column named after its alias, as PostgreSQL names it, `unnest(array) x` among them: a series of literal bounds stays DataFusion's table function, a series of computed bounds, such as Grafana's `generate_series(array_lower(...), array_upper(...)) AS i`, is the series' list unnested, since DataFusion's table function takes only literals, and a function answering one value, such as `string_to_array(...) s`, is a one-row table, which DataFusion does not read a scalar function as. A function whose arguments read a column is left as written.

use std::collections::HashSet;
use std::ops::ControlFlow;

use datafusion::sql::sqlparser::ast::{
    Expr, FunctionArg, FunctionArgExpr, Ident, Query, Statement, TableAlias, TableAliasColumnDef,
    TableFactor, UnaryOperator, Visit, VisitMut, Visitor, VisitorMut,
};
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::parser::Parser;

use crate::dev::constants::SERIES_FUNCTIONS;

/// `statement` with each function it calls in `FROM` in the form DataFusion plans, `table_functions` being those DataFusion answers as tables.
pub(crate) fn with_from_functions(
    mut statement: Statement,
    table_functions: &HashSet<String>,
) -> Statement {
    let _ = VisitMut::visit(&mut statement, &mut FromFunctions { table_functions });
    statement
}

/// Rewrites each function called in `FROM`, knowing `table_functions`.
struct FromFunctions<'a> {
    table_functions: &'a HashSet<String>,
}

impl VisitorMut for FromFunctions<'_> {
    type Break = ();

    fn pre_visit_table_factor(&mut self, table: &mut TableFactor) -> ControlFlow<Self::Break> {
        if let Some(replacement) = from_function(table, self.table_functions) {
            *table = replacement;
        }
        ControlFlow::Continue(())
    }
}

/// Whether the function argument `argument` reads a column outside a subquery of its own, as a function in `FROM` reading another table's row does, which DataFusion cannot plan: such a call is left as written, for the statement guard to refuse. A column a subquery reads is the subquery's own, as in the empty lookups `empty_catalogs` writes.
pub(crate) fn reads_column(argument: &FunctionArg) -> bool {
    let expression: &Expr = match argument {
        FunctionArg::Unnamed(FunctionArgExpr::Expr(expression))
        | FunctionArg::Named {
            arg: FunctionArgExpr::Expr(expression),
            ..
        }
        | FunctionArg::ExprNamed {
            arg: FunctionArgExpr::Expr(expression),
            ..
        } => expression,
        _ => return false,
    };
    expression
        .visit(&mut OwnColumns { subqueries: 0 })
        .is_break()
}

/// Finds a column read outside any subquery, counting the subqueries it is in.
struct OwnColumns {
    subqueries: usize,
}

impl Visitor for OwnColumns {
    type Break = ();

    fn pre_visit_query(&mut self, _query: &Query) -> ControlFlow<Self::Break> {
        self.subqueries += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<Self::Break> {
        self.subqueries -= 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expression: &Expr) -> ControlFlow<Self::Break> {
        match expression {
            Expr::Identifier(_) | Expr::CompoundIdentifier(_) if self.subqueries == 0 => {
                ControlFlow::Break(())
            }
            _ => ControlFlow::Continue(()),
        }
    }
}

/// `table` in the form DataFusion plans, when it calls a function DataFusion would answer otherwise than PostgreSQL.
fn from_function(table: &TableFactor, table_functions: &HashSet<String>) -> Option<TableFactor> {
    if let TableFactor::UNNEST {
        alias: Some(alias),
        array_exprs,
        ..
    } = table
        && alias.columns.is_empty()
        && array_exprs.len() == 1
    {
        let mut named_table: TableFactor = table.clone();
        if let TableFactor::UNNEST { alias, .. } = &mut named_table {
            *alias = alias
                .as_ref()
                .map(|alias: &TableAlias| one_column(Some(alias), ""));
        }
        return Some(named_table);
    }
    let TableFactor::Table {
        name,
        args: Some(arguments),
        alias,
        ..
    } = table
    else {
        return None;
    };
    if arguments.args.iter().any(reads_column) {
        return None;
    }
    let function: String = name.to_string().to_ascii_lowercase();
    let arguments: Vec<Expr> = arguments
        .args
        .iter()
        .map(|argument: &FunctionArg| match argument {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(expression)) => Some(expression.clone()),
            _ => None,
        })
        .collect::<Option<Vec<Expr>>>()?;
    let named: TableAlias = one_column(alias.as_ref(), &function);
    if SERIES_FUNCTIONS.contains(&function.as_str()) {
        if arguments.iter().all(is_literal) {
            if !alias.as_ref()?.columns.is_empty() {
                return None;
            }
            let mut named_table: TableFactor = table.clone();
            if let TableFactor::Table { alias, .. } = &mut named_table {
                *alias = Some(named);
            }
            return Some(named_table);
        }
        let series: Expr = parsed_expression(&format!("{function}({})", listed(&arguments)))?;
        return Some(TableFactor::UNNEST {
            alias: Some(named),
            array_exprs: vec![series],
            with_offset: false,
            with_offset_alias: None,
            with_ordinality: false,
        });
    }
    if table_functions.contains(&function) {
        return None;
    }
    let column: &Ident = named.columns.first().map(|column| &column.name)?;
    let row: Query = parsed_query(&format!(
        "SELECT {function}({}) AS {column}",
        listed(&arguments)
    ))?;
    Some(TableFactor::Derived {
        lateral: false,
        subquery: Box::new(row),
        alias: Some(TableAlias {
            columns: Vec::new(),
            ..named
        }),
        sample: None,
    })
}

/// `alias`, or the function's name when there is none, naming the table and, unless it names its columns, its one column.
fn one_column(alias: Option<&TableAlias>, function: &str) -> TableAlias {
    match alias {
        Some(alias) if !alias.columns.is_empty() => alias.clone(),
        Some(alias) => TableAlias {
            columns: vec![TableAliasColumnDef {
                name: alias.name.clone(),
                data_type: None,
            }],
            ..alias.clone()
        },
        None => TableAlias {
            explicit: true,
            at: None,
            columns: vec![TableAliasColumnDef {
                name: Ident::new(function),
                data_type: None,
            }],
            name: Ident::new(function),
        },
    }
}

/// Whether `expression` is a literal, as DataFusion's table functions take, or one negated.
fn is_literal(expression: &Expr) -> bool {
    match expression {
        Expr::Value(_) => true,
        Expr::UnaryOp {
            op: UnaryOperator::Minus,
            expr,
        } => matches!(expr.as_ref(), Expr::Value(_)),
        _ => false,
    }
}

/// `arguments` written as a call lists them.
fn listed(arguments: &[Expr]) -> String {
    arguments
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<String>>()
        .join(", ")
}

/// `sql` parsed as one PostgreSQL expression; none when it does not parse.
fn parsed_expression(sql: &str) -> Option<Expr> {
    let Ok(expression) = Parser::new(&PostgreSqlDialect {})
        .try_with_sql(sql)
        .and_then(|mut parser| parser.parse_expr())
    else {
        return None;
    };
    Some(expression)
}

/// `sql` parsed as one PostgreSQL query; none when it does not parse as one.
fn parsed_query(sql: &str) -> Option<Query> {
    let Ok(mut statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) else {
        return None;
    };
    match statements.pop()? {
        Statement::Query(query) => Some(*query),
        _ => None,
    }
}
