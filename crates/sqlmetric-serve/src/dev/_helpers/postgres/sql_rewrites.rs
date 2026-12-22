//! `rewritten`: a client's statement in the forms DataFusion plans where PostgreSQL's differ: function names without their schema, the special registers as calls, no `COLLATE`, `OPERATOR(pg_catalog.~)` as the bare operator, `= ANY` and `<> ALL` of an array as `array_contains`, a `'{...}'` cast to an array as an array, `ARRAY(query)` as an aggregate, the columns of a select beside a wildcard named apart, and `version()` named `version`. Adapted from datafusion-pg-catalog 0.19's rewrite rules.

use std::collections::HashSet;
use std::ops::ControlFlow;

use datafusion::sql::sqlparser::ast::{
    Array, ArrayElemTypeDef, BinaryOperator, CastKind, DataType, Expr, Function, FunctionArg,
    FunctionArgExpr, FunctionArgumentClause, FunctionArgumentList, FunctionArguments, GroupByExpr,
    Ident, ObjectName, OrderBy, OrderByExpr, OrderByKind, Query, Select, SelectItem,
    SelectItemQualifiedWildcardKind, SetExpr, Statement, TableFactor, TableWithJoins,
    UnaryOperator, Value, ValueWithSpan, VisitMut, VisitorMut,
};

use crate::dev::constants::{
    ARRAY, ARRAY_AGG, ARRAY_CONTAINS, BARE_REGISTERS, COALESCE, DUPLICATE_ALIAS_PREFIX,
    FIRST_POSITION, MAKE_ARRAY, PARENTHESIS_LESS_REGISTERS, PG_CATALOG, REGEX_OPERATORS,
    RENAMED_REGISTERS, VERSION,
};

/// `statement` with each rewrite applied.
pub(crate) fn rewritten(mut statement: Statement) -> Statement {
    let _ = VisitMut::visit(&mut statement, &mut Expressions);
    if let Statement::Query(query) = &mut statement {
        qualified_by_wildcard(query);
        if let SetExpr::Select(select) = query.body.as_mut() {
            aliased_beside_wildcard(select);
        }
    }
    statement
}

/// Rewrites each expression and table function DataFusion would not plan as PostgreSQL writes it.
struct Expressions;

impl VisitorMut for Expressions {
    type Break = ();

    fn post_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
        *query.body = named_apart_in(&query.body);
        if let SetExpr::Select(select) = query.body.as_mut() {
            for item in &mut select.projection {
                if let Some(named) = version_named(item) {
                    *item = named;
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, table: &mut TableFactor) -> ControlFlow<Self::Break> {
        if let TableFactor::Table {
            name,
            args: Some(_),
            ..
        } = table
            && let Some(bare) = unqualified(name)
        {
            *name = bare;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expression: &mut Expr) -> ControlFlow<Self::Break> {
        while let Some(replacement) = replaced(expression) {
            *expression = replacement;
        }
        ControlFlow::Continue(())
    }
}

/// `expression` as DataFusion plans it, when it plans it otherwise; each rewrite yields a form it no longer applies to, so applying them until none does ends, as when a `COLLATE` is stripped from a call that is then unqualified.
fn replaced(expression: &Expr) -> Option<Expr> {
    match expression {
        Expr::Function(function) => {
            array_of_rows(function).or_else(|| called_as_datafusion(function).map(Expr::Function))
        }
        Expr::Identifier(ident) if ident.quote_style.is_none() => BARE_REGISTERS
            .iter()
            .find(|(name, _)| ident.value.eq_ignore_ascii_case(name))
            .map(|(_, call)| called(call, Vec::new())),
        Expr::Collate { expr: inner, .. } => Some(inner.as_ref().clone()),
        Expr::BinaryOp { left, op, right } => {
            builtin_operator(op).map(|op: BinaryOperator| Expr::BinaryOp {
                left: left.clone(),
                op,
                right: right.clone(),
            })
        }
        Expr::AnyOp {
            left,
            compare_op: BinaryOperator::Eq,
            right,
            ..
        } => Some(contains(left, right)),
        Expr::AllOp {
            left,
            compare_op: BinaryOperator::NotEq,
            right,
        } => Some(Expr::UnaryOp {
            op: UnaryOperator::Not,
            expr: Box::new(contains(left, right)),
        }),
        Expr::Cast {
            kind: CastKind::DoubleColon,
            expr: operand,
            data_type: DataType::Array(element),
            ..
        } => array_literal(operand).map(|items| {
            Expr::Array(Array {
                elem: literals(items, text_element(element)),
                named: true,
            })
        }),
        _ => None,
    }
}

/// Each select of `body`, through its set operations, with its columns named apart.
fn named_apart_in(body: &SetExpr) -> SetExpr {
    match body {
        SetExpr::Select(select) => SetExpr::Select(Box::new(Select {
            projection: named_apart(&select.projection),
            ..select.as_ref().clone()
        })),
        SetExpr::SetOperation {
            op,
            set_quantifier,
            left,
            right,
        } => SetExpr::SetOperation {
            op: *op,
            set_quantifier: *set_quantifier,
            left: Box::new(named_apart_in(left)),
            right: Box::new(named_apart_in(right)),
        },
        other => other.clone(),
    }
}

/// `projection` with each unnamed column whose text repeats the name of a column before it named that text and its position, counting from 1, as `NULL_3`: PostgreSQL allows two columns of one name, as psql's `\d` selects `NULL, NULL`, and DataFusion refuses them.
fn named_apart(projection: &[SelectItem]) -> Vec<SelectItem> {
    let mut names: HashSet<String> = HashSet::new();
    projection
        .iter()
        .enumerate()
        .map(|(position, item): (usize, &SelectItem)| match item {
            SelectItem::UnnamedExpr(expression) if !names.insert(expression.to_string()) => {
                SelectItem::ExprWithAlias {
                    expr: expression.clone(),
                    alias: Ident::with_quote('"', format!("{expression}_{}", position + 1)),
                }
            }
            SelectItem::ExprWithAlias { alias, .. } => {
                names.insert(alias.value.clone());
                item.clone()
            }
            _ => item.clone(),
        })
        .collect()
}

/// `item` named `version` when it is an unaliased `version()`, as PostgreSQL names it, where DataFusion names it `version()`.
fn version_named(item: &SelectItem) -> Option<SelectItem> {
    let SelectItem::UnnamedExpr(Expr::Function(function)) = item else {
        return None;
    };
    let FunctionArguments::List(arguments) = &function.args else {
        return None;
    };
    (arguments.args.is_empty() && function.name.to_string().eq_ignore_ascii_case(VERSION)).then(
        || SelectItem::ExprWithAlias {
            expr: Expr::Function(function.clone()),
            alias: Ident::new(VERSION),
        },
    )
}

/// `function`, when it is `ARRAY(query)` of a plain select of one column, as the aggregate PostgreSQL answers it with: `COALESCE((SELECT array_agg(column ORDER BY ...) FROM ...), ARRAY[])`, the query's order, by expression or by position 1, taken into the aggregate, and no rows answering an empty array, as PostgreSQL's does, where `array_agg` answers NULL. DataFusion plans no subquery as a function's argument; a query with a limit, `DISTINCT`, grouping or a set operation is left for the statement guard to refuse.
fn array_of_rows(function: &Function) -> Option<Expr> {
    let FunctionArguments::Subquery(query) = &function.args else {
        return None;
    };
    if !function.name.to_string().eq_ignore_ascii_case(ARRAY)
        || query.limit_clause.is_some()
        || query.fetch.is_some()
        || query.with.is_some()
    {
        return None;
    }
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let ungrouped: bool = matches!(&select.group_by, GroupByExpr::Expressions(expressions, _) if expressions.is_empty());
    if select.distinct.is_some() || select.having.is_some() || !ungrouped {
        return None;
    }
    let [SelectItem::UnnamedExpr(element) | SelectItem::ExprWithAlias { expr: element, .. }] =
        select.projection.as_slice()
    else {
        return None;
    };
    let orders: Vec<OrderByExpr> = match &query.order_by {
        None => Vec::new(),
        Some(OrderBy {
            kind: OrderByKind::Expressions(orders),
            ..
        }) => orders
            .iter()
            .map(|order: &OrderByExpr| ordered_by(order, element))
            .collect::<Option<Vec<OrderByExpr>>>()?,
        Some(_) => return None,
    };
    let aggregate: Expr = Expr::Function(Function {
        args: FunctionArguments::List(FunctionArgumentList {
            clauses: if orders.is_empty() {
                Vec::new()
            } else {
                vec![FunctionArgumentClause::OrderBy(orders)]
            },
            ..argument_list(vec![element.clone()])
        }),
        ..called_function(ARRAY_AGG, Vec::new())
    });
    let aggregated: Query = Query {
        body: Box::new(SetExpr::Select(Box::new(Select {
            projection: vec![SelectItem::UnnamedExpr(aggregate)],
            ..select.as_ref().clone()
        }))),
        order_by: None,
        ..query.as_ref().clone()
    };
    Some(called(
        COALESCE,
        vec![
            Expr::Subquery(Box::new(aggregated)),
            called(MAKE_ARRAY, Vec::new()),
        ],
    ))
}

/// `order` with the select's one column, `element`, for a position, which may only be 1; none for another position.
fn ordered_by(order: &OrderByExpr, element: &Expr) -> Option<OrderByExpr> {
    let Expr::Value(ValueWithSpan {
        value: Value::Number(position, _),
        ..
    }) = &order.expr
    else {
        return Some(order.clone());
    };
    (position == FIRST_POSITION).then(|| OrderByExpr {
        expr: element.clone(),
        ..order.clone()
    })
}

/// `name` without its schema, when it has one: DataFusion knows functions by their bare names.
fn unqualified(name: &ObjectName) -> Option<ObjectName> {
    match name.0.as_slice() {
        [_, .., last] => Some(ObjectName(vec![last.clone()])),
        _ => None,
    }
}

/// `function` as DataFusion calls it, when it calls it otherwise: by its bare name, and under DataFusion's name for it when it is one of `RENAMED_REGISTERS`, called with parentheses unless its new name is one of `PARENTHESIS_LESS_REGISTERS`, which sqlparser reads only without.
fn called_as_datafusion(function: &Function) -> Option<Function> {
    let bare: Option<ObjectName> = unqualified(&function.name);
    let name: &ObjectName = bare.as_ref().unwrap_or(&function.name);
    let renamed: Option<&str> = name
        .0
        .last()
        .and_then(|part| part.as_ident())
        .and_then(|ident: &Ident| {
            RENAMED_REGISTERS
                .iter()
                .find(|(register, _)| ident.value.eq_ignore_ascii_case(register))
        })
        .map(|(_, renamed)| *renamed);
    let Some(renamed) = renamed else {
        return bare.map(|name: ObjectName| Function {
            name,
            ..function.clone()
        });
    };
    let args: FunctionArguments = match &function.args {
        FunctionArguments::None if !PARENTHESIS_LESS_REGISTERS.contains(&renamed) => {
            FunctionArguments::List(argument_list(Vec::new()))
        }
        args => args.clone(),
    };
    Some(Function {
        name: ObjectName::from(vec![Ident::new(renamed)]),
        args,
        ..function.clone()
    })
}

/// The builtin operator DataFusion knows `op` as, when it is a regex operator called as `OPERATOR(pg_catalog.~)`.
fn builtin_operator(op: &BinaryOperator) -> Option<BinaryOperator> {
    let BinaryOperator::PGCustomBinaryOperator(parts) = op else {
        return None;
    };
    let [schema, name] = parts.as_slice() else {
        return None;
    };
    if schema != PG_CATALOG {
        return None;
    }
    REGEX_OPERATORS
        .iter()
        .find(|(symbol, _)| symbol == name)
        .map(|(_, builtin)| builtin.clone())
}

/// `array_contains(right, left)`, `right` read as an array of text when it is a `'{...}'` literal.
fn contains(left: &Expr, right: &Expr) -> Expr {
    let array: Expr = match array_literal(right) {
        Some(items) => Expr::Array(Array {
            elem: literals(items, true),
            named: true,
        }),
        None => right.clone(),
    };
    called(ARRAY_CONTAINS, vec![array, left.clone()])
}

/// The items of `expression` when it is an array literal, `'{a, b}'`.
fn array_literal(expression: &Expr) -> Option<Vec<String>> {
    let Expr::Value(value) = expression else {
        return None;
    };
    let Value::SingleQuotedString(literal) = &value.value else {
        return None;
    };
    let inner: &str = literal.trim().strip_prefix('{')?.strip_suffix('}')?;
    Some(
        inner
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// Whether an array of `element` holds text.
fn text_element(element: &ArrayElemTypeDef) -> bool {
    let data_type: &DataType = match element {
        ArrayElemTypeDef::AngleBracket(data_type)
        | ArrayElemTypeDef::SquareBracket(data_type, _)
        | ArrayElemTypeDef::Parenthesis(data_type) => data_type,
        ArrayElemTypeDef::None => return false,
    };
    matches!(
        data_type,
        DataType::Text | DataType::Varchar(_) | DataType::Char(_) | DataType::String(_)
    )
}

/// `items` as text literals when `text`, else as numbers.
fn literals(items: Vec<String>, text: bool) -> Vec<Expr> {
    items
        .into_iter()
        .map(|item: String| literal_of(item, text))
        .collect()
}

/// `item` as a text literal when `text`, else as a number.
fn literal_of(item: String, text: bool) -> Expr {
    let value: Value = if text {
        Value::SingleQuotedString(item)
    } else {
        Value::Number(item, false)
    };
    Expr::Value(value.into())
}

/// A call of `name` with `arguments`.
fn called(name: &str, arguments: Vec<Expr>) -> Expr {
    Expr::Function(called_function(name, arguments))
}

/// The function call of `name` with `arguments`.
fn called_function(name: &str, arguments: Vec<Expr>) -> Function {
    Function {
        name: ObjectName::from(vec![Ident::new(name)]),
        args: FunctionArguments::List(argument_list(arguments)),
        uses_odbc_syntax: false,
        parameters: FunctionArguments::None,
        filter: None,
        null_treatment: None,
        over: None,
        within_group: Vec::new(),
    }
}

/// `arguments` as a function's argument list.
fn argument_list(arguments: Vec<Expr>) -> FunctionArgumentList {
    FunctionArgumentList {
        args: arguments
            .into_iter()
            .map(|argument| FunctionArg::Unnamed(FunctionArgExpr::Expr(argument)))
            .collect(),
        duplicate_treatment: None,
        clauses: Vec::new(),
    }
}

/// The name of a qualified wildcard, as `n` in `n.*`.
fn wildcard_name(item: &SelectItem) -> Option<String> {
    let SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(name), _) = item
    else {
        return None;
    };
    Some(name.to_string())
}

/// `select` with each column it also selects through a wildcard aliased apart, as `n.oid` beside `n.*`, which PostgreSQL allows and DataFusion refuses as two columns of one name.
fn aliased_beside_wildcard(select: &mut Select) {
    let wildcards: HashSet<String> = select.projection.iter().filter_map(wildcard_name).collect();
    let bare: bool = select
        .projection
        .iter()
        .any(|item| matches!(item, SelectItem::Wildcard(_)));
    if wildcards.is_empty() && !bare {
        return;
    }
    for item in &mut select.projection {
        let SelectItem::UnnamedExpr(expression) = item else {
            continue;
        };
        let column: Option<Ident> = match expression {
            Expr::Identifier(ident) => Some(ident.clone()),
            Expr::CompoundIdentifier(parts) => match parts.split_last() {
                Some((last, table)) if !table.is_empty() => {
                    let table: String = ObjectName::from(table.to_vec()).to_string();
                    wildcards.contains(&table).then(|| last.clone())
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(column) = column {
            *item = SelectItem::ExprWithAlias {
                expr: expression.clone(),
                alias: Ident::new(format!("{DUPLICATE_ALIAS_PREFIX}{}", column.value)),
            };
        }
    }
}

/// `query`'s unqualified columns in its filter and order qualified by its one qualified wildcard's table, when it selects one and reads aliased tables, unless the name is a table alias or a column it selects, as DataFusion cannot tell which table such a column is in.
fn qualified_by_wildcard(query: &mut Query) {
    let SetExpr::Select(select) = query.body.as_mut() else {
        return;
    };
    let aliases: HashSet<String> = select.from.iter().flat_map(table_aliases).collect();
    let wildcards: Vec<String> = select.projection.iter().filter_map(wildcard_name).collect();
    let [wildcard] = wildcards.as_slice() else {
        return;
    };
    if aliases.is_empty() {
        return;
    }
    let selected: HashSet<String> = select
        .projection
        .iter()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { alias, .. } => Some(alias.value.clone()),
            SelectItem::UnnamedExpr(Expr::Identifier(ident)) => Some(ident.value.clone()),
            _ => None,
        })
        .collect();
    let names = Names {
        wildcard,
        aliases: &aliases,
        selected: &selected,
    };
    if let Some(selection) = &mut select.selection {
        *selection = names.qualified(selection);
    }
    if let Some(OrderByKind::Expressions(orders)) =
        query.order_by.as_mut().map(|order| &mut order.kind)
    {
        for order in orders {
            order.expr = names.qualified(&order.expr);
        }
    }
}

/// The names a select's unqualified columns are read against: its wildcard's table, its tables' aliases and the columns it selects.
struct Names<'a> {
    wildcard: &'a str,
    aliases: &'a HashSet<String>,
    selected: &'a HashSet<String>,
}

impl Names<'_> {
    /// `expression` with its unqualified columns, through comparisons and logic, qualified by the wildcard's table.
    fn qualified(&self, expression: &Expr) -> Expr {
        match expression {
            Expr::Identifier(ident)
                if !self.aliases.contains(&ident.value)
                    && !self.selected.contains(&ident.value) =>
            {
                Expr::CompoundIdentifier(vec![Ident::new(self.wildcard), ident.clone()])
            }
            Expr::BinaryOp { left, op, right } => Expr::BinaryOp {
                left: Box::new(self.qualified(left)),
                op: op.clone(),
                right: Box::new(self.qualified(right)),
            },
            other => other.clone(),
        }
    }
}

/// The aliases of the tables `from` reads: its first and each it joins.
fn table_aliases(from: &TableWithJoins) -> Vec<String> {
    std::iter::once(&from.relation)
        .chain(from.joins.iter().map(|join| &join.relation))
        .filter_map(|relation| match relation {
            TableFactor::Table {
                alias: Some(alias), ..
            } => Some(alias.name.value.clone()),
            _ => None,
        })
        .collect()
}
