//! `with_empty_outer`: a statement whose subqueries read, as LATERAL, rows of catalog tables dev never holds, answered as PostgreSQL 17 answers it, with its typed columns and no rows. psql's `\d` reads a table's row policies and publications, and pgcli its foreign keys, with subqueries correlated in `FROM` with the publication or foreign-key row they read, which DataFusion cannot plan; the select holding them reads rows only from `EMPTY_CATALOG_TABLES` or from `pg_constraint`'s foreign keys, which dev's catalog never holds, so each subquery is evaluated for no row, and reading each column of such a row as the empty lookup of its type, `(SELECT column FROM pg_catalog.table WHERE false)`, plans the same columns with the same no rows. Every other select is left as it is.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::{
    BinaryOperator, Expr, Join, JoinOperator, Query, Select, Statement, TableFactor,
    TableWithJoins, Value, ValueWithSpan, Visit, VisitMut, Visitor, VisitorMut,
};
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::parser::Parser;

use crate::dev::constants::{EMPTY_CATALOG_TABLES, FOREIGN_KEYS, PG_CATALOG};

/// `statement` with the columns its subqueries read of a row of `EMPTY_CATALOG_TABLES` or of a foreign key read as empty lookups, as the module says, with `context` answering the columns of the tables it reads; none when no select of it reads only such rows.
pub(crate) async fn with_empty_outer(
    statement: &Statement,
    context: &SessionContext,
) -> Option<Statement> {
    let mut names: Tables = Tables(HashSet::new());
    let _ = Visit::visit(statement, &mut names);
    let mut columns: HashMap<String, HashSet<String>> = HashMap::new();
    for name in names.0 {
        let Ok(table) = context.table_provider(name.as_str()).await else {
            continue;
        };
        let read: HashSet<String> = table
            .schema()
            .fields()
            .iter()
            .map(|field| field.name().clone())
            .collect();
        columns.insert(bare(&name), read);
    }
    let mut emptied: Statement = statement.clone();
    let mut outer: EmptyOuter = EmptyOuter {
        columns: &columns,
        changed: false,
    };
    let _ = VisitMut::visit(&mut emptied, &mut outer);
    outer.changed.then_some(emptied)
}

/// The names of the tables a statement reads, as written.
struct Tables(HashSet<String>);

impl Visitor for Tables {
    type Break = ();

    fn pre_visit_table_factor(&mut self, table: &TableFactor) -> ControlFlow<Self::Break> {
        if let TableFactor::Table {
            name, args: None, ..
        } = table
        {
            self.0.insert(name.to_string());
        }
        ControlFlow::Continue(())
    }
}

/// `name`, a table's name as written, without its schema, in lower case.
fn bare(name: &str) -> String {
    name.rsplit('.')
        .next()
        .unwrap_or(name)
        .trim_matches('"')
        .to_ascii_lowercase()
}

/// Reads, in each select whose rows come only from catalog rows dev never holds, the columns of those rows its subqueries read as empty lookups, knowing each table's `columns`; `changed` records whether it read one so.
struct EmptyOuter<'a> {
    columns: &'a HashMap<String, HashSet<String>>,
    changed: bool,
}

impl VisitorMut for EmptyOuter<'_> {
    type Break = ();

    fn pre_visit_select(&mut self, select: &mut Select) -> ControlFlow<Self::Break> {
        let empty: Vec<(String, String)> = empty_rows(select);
        if !empty.is_empty() {
            let mut subqueries: Subqueries = Subqueries {
                empty: &empty,
                columns: self.columns,
                depth: 0,
                changed: false,
            };
            for item in &mut select.projection {
                let _ = VisitMut::visit(item, &mut subqueries);
            }
            if let Some(selection) = &mut select.selection {
                let _ = VisitMut::visit(selection, &mut subqueries);
            }
            self.changed |= subqueries.changed;
        }
        ControlFlow::Continue(())
    }
}

/// The alias and table of each relation of `select` that leaves it no rows, as it reads one of `EMPTY_CATALOG_TABLES`, or `pg_constraint` filtered to foreign keys, first or by an inner join; none when its rows may come from elsewhere.
fn empty_rows(select: &Select) -> Vec<(String, String)> {
    let mut empty: Vec<(String, String)> = Vec::new();
    for from in &select.from {
        let joined: Vec<&TableFactor> = std::iter::once(&from.relation)
            .chain(
                from.joins
                    .iter()
                    .filter(|join: &&Join| inner(&join.join_operator))
                    .map(|join: &Join| &join.relation),
            )
            .collect();
        if !preserves_first(from) {
            continue;
        }
        for relation in joined {
            let TableFactor::Table {
                name,
                alias,
                args: None,
                ..
            } = relation
            else {
                continue;
            };
            let table: String = bare(&name.to_string());
            let named: String = alias
                .as_ref()
                .map_or_else(|| table.clone(), |alias| alias.name.value.clone());
            let (constraints, kind, foreign) = FOREIGN_KEYS;
            let never_held: bool = EMPTY_CATALOG_TABLES.contains(&table.as_str())
                || (table == constraints
                    && select
                        .selection
                        .as_ref()
                        .is_some_and(|filter| requires(filter, &named, kind, foreign)));
            if never_held {
                empty.push((named, table));
            }
        }
    }
    empty
}

/// Whether `operator` keeps only rows both sides hold.
fn inner(operator: &JoinOperator) -> bool {
    matches!(
        operator,
        JoinOperator::Join(_) | JoinOperator::Inner(_) | JoinOperator::CrossJoin(_)
    )
}

/// Whether `from` answers no row its first relation does not, joining nothing by a right or full join.
fn preserves_first(from: &TableWithJoins) -> bool {
    from.joins.iter().all(|join: &Join| {
        !matches!(
            join.join_operator,
            JoinOperator::Right(_)
                | JoinOperator::RightOuter(_)
                | JoinOperator::FullOuter(_)
                | JoinOperator::RightSemi(_)
                | JoinOperator::RightAnti(_)
        )
    })
}

/// Whether `filter` requires, among the conditions it joins with `AND`, that `table`'s `column` be `value`.
fn requires(filter: &Expr, table: &str, column: &str, value: &str) -> bool {
    match filter {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => requires(left, table, column, value) || requires(right, table, column, value),
        Expr::Nested(inner) => requires(inner, table, column, value),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Eq,
            right,
        } => {
            let names = |side: &Expr| match side {
                Expr::Identifier(ident) => ident.value == column,
                Expr::CompoundIdentifier(parts) => {
                    matches!(parts.as_slice(), [qualifier, name] if qualifier.value == table && name.value == column)
                }
                _ => false,
            };
            let is_value = |side: &Expr| matches!(side, Expr::Value(ValueWithSpan { value: Value::SingleQuotedString(text), .. }) if text == value);
            (names(left) && is_value(right)) || (names(right) && is_value(left))
        }
        _ => false,
    }
}

/// Finds each outermost subquery of a select, `depth` counting those it is within, and reads in it the columns of the `empty` relations' rows as empty lookups, knowing each table's `columns`.
struct Subqueries<'a> {
    empty: &'a [(String, String)],
    columns: &'a HashMap<String, HashSet<String>>,
    depth: usize,
    changed: bool,
}

impl VisitorMut for Subqueries<'_> {
    type Break = ();

    fn post_visit_query(&mut self, _query: &mut Query) -> ControlFlow<Self::Break> {
        self.depth -= 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
        self.depth += 1;
        if self.depth > 1 {
            return ControlFlow::Continue(());
        }
        let mut read: Tables = Tables(HashSet::new());
        let _ = Visit::visit(&*query, &mut read);
        let own: HashSet<&String> = read
            .0
            .iter()
            .filter_map(|name: &String| self.columns.get(&bare(name)))
            .flatten()
            .collect();
        let mut outer: OuterColumns = OuterColumns {
            empty: self.empty,
            columns: self.columns,
            own: &own,
            changed: false,
        };
        let _ = VisitMut::visit(query, &mut outer);
        self.changed |= outer.changed;
        ControlFlow::Continue(())
    }
}

/// Reads each column of an `empty` relation's row, qualified by its alias or, when no table of the subquery has it, `own`, unqualified, as its empty lookup.
struct OuterColumns<'a> {
    empty: &'a [(String, String)],
    columns: &'a HashMap<String, HashSet<String>>,
    own: &'a HashSet<&'a String>,
    changed: bool,
}

impl VisitorMut for OuterColumns<'_> {
    type Break = ();

    fn post_visit_expr(&mut self, expression: &mut Expr) -> ControlFlow<Self::Break> {
        let read: Option<(&str, String)> = match &*expression {
            Expr::CompoundIdentifier(parts) => match parts.as_slice() {
                [qualifier, column] => self
                    .empty
                    .iter()
                    .find(|(alias, _)| *alias == qualifier.value)
                    .map(|(_, table)| (table.as_str(), column.value.clone())),
                _ => None,
            },
            Expr::Identifier(ident)
                if ident.quote_style.is_none() && !self.own.contains(&ident.value) =>
            {
                self.empty
                    .iter()
                    .find(|(_, table)| {
                        self.columns
                            .get(table)
                            .is_some_and(|columns: &HashSet<String>| columns.contains(&ident.value))
                    })
                    .map(|(_, table)| (table.as_str(), ident.value.clone()))
            }
            _ => None,
        };
        if let Some((table, column)) = read
            && let Ok(lookup) = Parser::new(&PostgreSqlDialect {})
                .try_with_sql(&format!(
                    "(SELECT {column} FROM {PG_CATALOG}.{table} WHERE false)"
                ))
                .and_then(|mut parser| parser.parse_expr())
        {
            *expression = lookup;
            self.changed = true;
        }
        ControlFlow::Continue(())
    }
}
