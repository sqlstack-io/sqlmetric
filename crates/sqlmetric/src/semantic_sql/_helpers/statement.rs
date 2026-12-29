//! Reading a Semantic SQL statement into its selected names, view, filter and grouping, or refusing it.

use sqlbabel_syntax::expressions::names::models::{Literal, TableRef};
use sqlbabel_syntax::expressions::queries::models::{GroupBy, Limit, OrderBy, Select};
use sqlbabel_syntax::tokens::models::TokenType;
use sqlbabel_syntax::{Dialect, Expression, ParseOptions};
use sqlbabel_tokenize::TokenKind;

use crate::expressions::main::dotted_name::dotted_name;
use crate::semantic_sql::models::{Grouped, Grouping, SemanticStatement};

/// The form a semantic query takes, as each refusal of another shape shows it.
const ACCEPTED: &str = "a semantic query takes SELECT, FROM, WHERE, GROUP BY, ORDER BY and LIMIT only: SELECT \
     <metrics and dimensions, by name> FROM <view> [WHERE <condition on dimensions>] [GROUP BY \
     <the selected dimensions>] [ORDER BY <selected names or positions> [DESC]] [LIMIT <rows>], such as SELECT order__channel, orders.revenue FROM sales WHERE \
     order__channel = 'web' GROUP BY 1";

/// `sql` as `SELECT <names> FROM <view> [WHERE <filter>] [GROUP BY ...]`, or why it is not one.
pub(crate) fn semantic_statement(sql: &str) -> Result<SemanticStatement, String> {
    let statements =
        sqlbabel_parse::parse_statements(sql, Dialect::DuckDB, &ParseOptions::default())
            .map_err(|error| format!("{error}; {ACCEPTED}"))?;
    let [Expression::Select(select)] = statements.as_slice() else {
        return Err(format!(
            "a semantic query is one SELECT statement; {ACCEPTED}"
        ));
    };
    if let Some(part) = refused_part(select) {
        return Err(format!("{part} is not supported yet; {ACCEPTED}"));
    }
    if **select != allowed_parts(select) {
        return Err(format!("this clause is not supported yet; {ACCEPTED}"));
    }
    if select.expressions.is_empty() {
        return Err(format!(
            "a semantic query selects at least one metric; {ACCEPTED}"
        ));
    }
    let names: Vec<String> = select
        .expressions
        .iter()
        .map(selected_name)
        .collect::<Result<_, _>>()?;
    let filter: Option<String> = match select.where_clause {
        Some(_) => Some(filter_text(sql)?),
        None => None,
    };
    Ok(SemanticStatement {
        names,
        view: view_name(select)?,
        filter,
        grouping: grouping(select.group_by.as_ref())?,
        order_by: order_keys(select.order_by.as_ref())?,
        limit: row_limit(select.limit.as_ref())?,
    })
}

/// What `ORDER BY` lists, each a selected name or a 1-based select-list position, descending or not.
fn order_keys(order_by: Option<&OrderBy>) -> Result<Vec<(Grouped, bool)>, String> {
    let Some(order_by) = order_by else {
        return Ok(Vec::new());
    };
    if order_by.all.is_some() || order_by.siblings {
        return Err(format!("ORDER BY takes names or positions; {ACCEPTED}"));
    }
    let mut keys: Vec<(Grouped, bool)> = Vec::new();
    for item in &order_by.expressions {
        if item.nulls_first.is_some() {
            return Err(format!(
                "NULLS FIRST and NULLS LAST are not supported yet; {ACCEPTED}"
            ));
        }
        let key: Grouped = grouped(&item.this)
            .map_err(|_| format!("ORDER BY takes names or positions; {ACCEPTED}"))?;
        keys.push((key, item.desc));
    }
    Ok(keys)
}

/// The row count `LIMIT` names, a whole number.
fn row_limit(limit: Option<&Limit>) -> Result<Option<u64>, String> {
    let Some(limit) = limit else {
        return Ok(None);
    };
    let refused = || format!("LIMIT takes a whole number of rows; {ACCEPTED}");
    let Expression::Literal(literal) = &limit.this else {
        return Err(refused());
    };
    match (literal.as_ref(), limit.percent) {
        (Literal::Number(number), false) => match number.parse::<u64>() {
            Ok(rows) => Ok(Some(rows)),
            Err(_) => Err(refused()),
        },
        _ => Err(refused()),
    }
}

/// The clause of `select` a semantic query does not take, named as a person writes it, checked in the order they are written; none when it holds only allowed clauses.
fn refused_part(select: &Select) -> Option<&'static str> {
    let tables: usize = select
        .from
        .as_ref()
        .map_or(0, |from| from.expressions.len());
    [
        (select.with.is_some(), "WITH"),
        (select.distinct || select.distinct_on.is_some(), "DISTINCT"),
        (!select.joins.is_empty() || tables > 1, "a join"),
        (select.having.is_some(), "HAVING"),
        (select.qualify.is_some(), "QUALIFY"),
        (select.offset.is_some(), "OFFSET"),
        (select.fetch.is_some(), "FETCH"),
        (select.top.is_some(), "TOP"),
    ]
    .into_iter()
    .find_map(|(present, part)| present.then_some(part))
}

/// `select` with only the clauses a semantic query may hold.
fn allowed_parts(select: &Select) -> Select {
    Select {
        expressions: select.expressions.clone(),
        from: select.from.clone(),
        where_clause: select.where_clause.clone(),
        group_by: select.group_by.clone(),
        order_by: select.order_by.clone(),
        limit: select.limit.clone(),
        span: select.span,
        select_span: select.select_span,
        list_head_span: select.list_head_span,
        item_spans: select.item_spans.clone(),
        ..Select::default()
    }
}

/// The metric or dimension a select item names, such as `revenue` or `orders.revenue`.
fn selected_name(item: &Expression) -> Result<String, String> {
    match item {
        Expression::Column(column) => {
            let mut parts: Vec<String> = column
                .table
                .iter()
                .map(|table| table.name.clone())
                .collect();
            parts.push(column.name.name.clone());
            Ok(parts.join("."))
        }
        Expression::Dot(_) => dotted_name(item)
            .map(|parts| parts.join("."))
            .ok_or_else(|| format!("select metrics and dimensions by name; {ACCEPTED}")),
        other => Err(format!(
            "select metrics and dimensions by name: a {} is not supported, since each metric is \
             already aggregated at the grain of the selected dimensions; {ACCEPTED}",
            other.variant_name()
        )),
    }
}

/// The one semantic view `FROM` names, unqualified and without an alias.
fn view_name(select: &Select) -> Result<String, String> {
    let tables: &[Expression] = select
        .from
        .as_ref()
        .map(|from| from.expressions.as_slice())
        .unwrap_or_default();
    match tables {
        [Expression::Table(table)] if only_named(table) => Ok(table.name.name.clone()),
        _ => Err(format!(
            "a semantic query reads FROM one semantic view, by its name alone; {ACCEPTED}"
        )),
    }
}

/// Whether `table` is a name alone: every other part of the reference, such as a schema, alias, time travel or sample, is empty.
fn only_named(table: &TableRef) -> bool {
    let Ok(serde_json::Value::Object(parts)) = serde_json::to_value(table) else {
        return false;
    };
    parts
        .iter()
        .filter(|(part, _)| !matches!(part.as_str(), "name" | "span"))
        .all(|(_, value)| empty(value))
}

/// Whether a serialized part is absent in effect: null, false, or an empty list or map.
fn empty(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(false) => true,
        serde_json::Value::Array(items) => items.is_empty(),
        serde_json::Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// What `GROUP BY` lists: nothing, `ALL`, or positions and names.
fn grouping(group_by: Option<&GroupBy>) -> Result<Grouping, String> {
    let Some(group_by) = group_by else {
        return Ok(Grouping::None);
    };
    if group_by.totals || group_by.all == Some(false) {
        return Err("GROUP BY takes names, positions or ALL".to_owned());
    }
    if group_by.all == Some(true) {
        return Ok(Grouping::All);
    }
    group_by
        .expressions
        .iter()
        .map(grouped)
        .collect::<Result<_, _>>()
        .map(Grouping::Items)
}

/// One `GROUP BY` item: a position such as `1`, or a selected name.
fn grouped(item: &Expression) -> Result<Grouped, String> {
    match item {
        Expression::Literal(literal) => match literal.as_ref() {
            Literal::Number(number) => number
                .parse::<usize>()
                .map(Grouped::Position)
                .map_err(|_| format!("GROUP BY {number} is not a select-list position")),
            _ => Err("GROUP BY takes names, positions or ALL".to_owned()),
        },
        other => selected_name(other)
            .map(Grouped::Name)
            .map_err(|_| "GROUP BY takes names, positions or ALL".to_owned()),
    }
}

/// The text between the outermost `WHERE` and the clause after it.
fn filter_text(sql: &str) -> Result<String, String> {
    let tokens =
        sqlbabel_parse::tokenize(sql, Dialect::DuckDB).map_err(|error| error.to_string())?;
    let mut depth: usize = 0;
    let mut start: Option<usize> = None;
    for token in &tokens {
        let TokenKind::Significant(kind) = token.kind else {
            continue;
        };
        match (kind, depth, start) {
            (TokenType::LParen, _, _) => depth += 1,
            (TokenType::RParen, _, _) => depth = depth.saturating_sub(1),
            (TokenType::Where, 0, None) => start = Some(token.end),
            (
                TokenType::Group
                | TokenType::GroupBy
                | TokenType::Order
                | TokenType::Having
                | TokenType::Limit
                | TokenType::Qualify
                | TokenType::Semicolon,
                0,
                Some(from),
            ) => {
                return Ok(sql
                    .get(from..token.start)
                    .unwrap_or_default()
                    .trim()
                    .to_owned());
            }
            _ => {}
        }
    }
    start
        .map(|from| sql.get(from..).unwrap_or_default().trim().to_owned())
        .ok_or_else(|| "the WHERE condition could not be read".to_owned())
}
