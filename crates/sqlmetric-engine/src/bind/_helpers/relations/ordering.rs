//! Binding a query's `DISTINCT`, `DISTINCT ON`, `ORDER BY`, `LIMIT`, `OFFSET` and `FETCH FIRST`, as PostgreSQL's parse analysis resolves them.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::Literal;
use sqlbabel_syntax::expressions::queries::models::{OrderBy, Select};

use crate::bind::_helpers::relations::grouped::{Grouped, calls_aggregate};
use crate::bind::_helpers::relations::metric_views::reads_view;
use crate::bind::_helpers::relations::queries::column;
use crate::bind::_helpers::relations::set_projection::{returns_set, stray_set_calls};
use crate::bind::_helpers::relations::windowed::calls_window;
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::costs::fallible;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::models::{
    AggregateContext, Binder, Bound, BoundQuery, Comparison, Expr, Flat, Grouping, Op,
    OutputColumns, Plan, QueryFolds, ScopeColumn, SetParts, SortClause, SortKey, Unbound,
};
use crate::constants::{AMBIGUOUS_COLUMN, FEATURE_NOT_SUPPORTED, INVALID_COLUMN_REFERENCE};
use crate::errors::EngineError;
use crate::values::models::{PgType, SqlType, Value};

/// An `ORDER BY` item resolved to a column: its index, and whether it sorts descending and puts NULLs first.
type Key = (usize, bool, bool);

/// The 1-based position an integer constant names, as `ORDER BY 2` names the second output column; none for any other expression.
pub(crate) fn position(expression: &Expression) -> Option<i64> {
    let Expression::Literal(literal) = expression else {
        return None;
    };
    let Literal::Number(text) = &**literal else {
        return None;
    };
    let Ok(number) = text.parse::<i64>() else {
        return None;
    };
    Some(number)
}

/// The unqualified column name `expression` is, none for anything else.
fn bare_name(expression: &Expression) -> Option<String> {
    match expression {
        Expression::Column(column) if column.table.is_none() && !column.join_mark => {
            Some(identifier_name(&column.name))
        }
        _ => None,
    }
}

/// A refusal with 42P10, PostgreSQL's SQLSTATE for an `ORDER BY` or `DISTINCT ON` that names no column it may.
fn invalid_reference(message: String) -> Unbound {
    Unbound::Refused(EngineError::new(INVALID_COLUMN_REFERENCE, message))
}

impl Binder<'_> {
    /// `select`'s rows from `flat` with its output columns `names` and `targets`: computed with any column its `ORDER BY` or `DISTINCT ON` reads beyond them, made distinct, sorted, limited, then cut back to its output columns; with the expressions PostgreSQL folds for it, and the output columns it may drop when unread.
    pub(crate) fn finish_select(
        &mut self,
        select: &Select,
        flat: Flat,
        names: Vec<String>,
        targets: Vec<Bound>,
    ) -> Result<BoundQuery, Unbound> {
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Allowed;
        let query = self.finished_select(select, flat, names, targets);
        self.aggregates = context;
        query
    }

    /// `finish_select`'s work, the aggregate context aside. A grouped `SELECT` computes its rows by `grouped_select`, whose aggregates read every input row; an aggregate an ungrouped `SELECT` calls only in its `ORDER BY` is refused. An `ORDER BY` key that is a pseudoconstant, such as a constant or a column of the query around a subquery, is dropped as PostgreSQL drops it, so the rows are not sorted by it; its column is still computed, as PostgreSQL keeps it in the target list.
    fn finished_select(
        &mut self,
        select: &Select,
        flat: Flat,
        names: Vec<String>,
        targets: Vec<Bound>,
    ) -> Result<BoundQuery, Unbound> {
        let width: usize = targets.len();
        let distinct: bool = select.distinct && select.distinct_on.is_none();
        let mut output: OutputColumns = OutputColumns {
            names,
            columns: targets,
            width,
        };
        let mut keys: Vec<Key> = Vec::new();
        for item in order_items(select.order_by.as_ref())? {
            let index: usize;
            (output, index) =
                self.select_column(&item.this, output, SortClause::OrderBy { distinct })?;
            keys.push((index, item.desc, item.nulls_first.unwrap_or(item.desc)));
        }
        let mut on: Vec<usize> = Vec::new();
        for expression in select.distinct_on.iter().flatten() {
            let index: usize;
            (output, index) = self.select_column(expression, output, SortClause::DistinctOn)?;
            on.push(index);
        }
        if !on.is_empty() {
            let mut unmatched: Vec<usize> = on.clone();
            for (index, ..) in &keys {
                if unmatched.is_empty() {
                    break;
                }
                if !on.contains(index) {
                    return Err(invalid_reference(
                        "SELECT DISTINCT ON expressions must match initial ORDER BY expressions"
                            .to_owned(),
                    ));
                }
                unmatched.retain(|each| each != index);
            }
            keys.extend(unmatched.into_iter().map(|index| (index, false, false)));
        }
        let sort_columns: Vec<usize> = keys.iter().map(|(index, ..)| *index).collect();
        keys.retain(|(index, ..)| on.contains(index) || !pseudoconstant(&output.columns[*index]));
        let OutputColumns { names, columns, .. } = output;
        let types: Vec<SqlType> = columns.iter().map(|each| each.sql_type).collect();
        let sorted: bool = distinct || !keys.is_empty() || !on.is_empty();
        let set_returning: Vec<bool> = columns.iter().map(returns_set).collect();
        let expands: bool = set_returning.contains(&true);
        if expands && columns.iter().any(calls_window) {
            return Err(Unbound::Unsupported);
        }
        let grouped: Grouped = self.select_rows(flat, &columns, sorted, distinct)?;
        let Grouped {
            mut plan,
            mut folds,
            grouping_outputs,
        } = grouped;
        let keyed: Vec<usize> = sort_columns
            .into_iter()
            .chain(on.clone())
            .chain(grouping_outputs)
            .collect();
        let prunable: Vec<usize> = match distinct {
            true => Vec::new(),
            false => (0..width)
                .filter(|index| !keyed.contains(index) && !set_returning[*index])
                .collect(),
        };
        let mut ordered: Vec<usize> = keys.iter().map(|(index, ..)| *index).collect();
        if distinct {
            ordered.extend(0..width);
        }
        ordered.extend(on.iter().copied());
        plan = self.windowed(plan, &ordered)?;
        if distinct {
            let all: Vec<Comparison> = self.comparisons(&types[..width])?;
            let grouped: Vec<SortKey> = all.iter().map(|each| ascending(each.clone())).collect();
            plan = Plan::Unique(Box::new(Plan::Sort(Box::new(plan), grouped)), all);
        }
        if !keys.is_empty() {
            let sort_keys: Vec<SortKey> = self.sort_keys(&keys, &types)?;
            plan = Plan::Sort(Box::new(plan), sort_keys);
        }
        if !on.is_empty() {
            let comparisons: Vec<Comparison> = on
                .iter()
                .map(|index| self.comparison(*index, types[*index]))
                .collect::<Result<_, _>>()?;
            plan = Plan::Unique(Box::new(plan), comparisons);
        }
        let expansion_fails: bool = expands && fallible_expansion(&plan);
        if expansion_fails
            && columns
                .iter()
                .zip(&set_returning)
                .any(|(each, set)| !set && fallible(each))
        {
            self.declined = true;
        }
        plan = self.limited(plan, select)?;
        if let Plan::Limit(input, offset, count) = &mut plan
            && let Plan::Project(scanned, _) = input.as_mut()
            && let Plan::MetricScan(scan) = scanned.as_mut()
            && scan.request.rows
        {
            scan.limit = Some((offset.clone(), count.clone()));
        }
        if let Plan::Limit(_, offset, count) = &plan {
            folds.limits = offset.iter().chain(count).cloned().collect();
            if expansion_fails && sorted {
                self.declined = true;
            }
        }
        if stray_set_calls(&plan) {
            return Err(Unbound::Unsupported);
        }
        let trimmed: bool = types.len() > width;
        if trimmed {
            plan = Plan::Project(
                Box::new(plan),
                (0..width)
                    .map(|index| column(index, types[index]))
                    .collect(),
            );
        }
        Ok(BoundQuery {
            names,
            types: types[..width].to_vec(),
            plan,
            folds,
            prunable,
            trimmed,
        })
    }

    /// The rows of a `SELECT` reading `flat` and computing `columns`, before its `DISTINCT`, sort and limits: grouped by `grouped_select` when it groups, else each row of its relations projected; one whose output calls an aggregate PostgreSQL's parse analysis did not group is refused. A `distinct` one over a semantic view calling no aggregate groups by its output columns, which gives the same rows, so the view's metric query lists them.
    fn select_rows(
        &mut self,
        mut flat: Flat,
        columns: &[Bound],
        sorted: bool,
        distinct: bool,
    ) -> Result<Grouped, Unbound> {
        let listed: bool = distinct
            && reads_view(&flat)
            && !columns.iter().chain(&self.dropped).any(calls_aggregate);
        let listing: bool = listed && flat.grouping.is_none();
        if listing {
            flat.grouping = Some(Grouping {
                groups: columns.to_vec(),
                having: None,
            });
        }
        Ok(match flat.grouping.take() {
            Some(grouping) => {
                let (flat, grouping, columns) =
                    self.metric_query(flat, grouping, columns.to_vec(), !listing)?;
                self.grouped_select(flat, grouping, &columns)?
            }
            None if columns.iter().chain(&self.dropped).any(calls_aggregate) => {
                return Err(Unbound::Unsupported);
            }
            None => {
                self.dropped.clear();
                let flat: Flat = match reads_view(&flat) {
                    true => self.row_query(flat)?,
                    false => flat,
                };
                let folds: QueryFolds = QueryFolds {
                    targets: columns.to_vec(),
                    quals: [flat.folded.clone(), flat.quals.clone()].concat(),
                    values: flat.values.clone(),
                    ..QueryFolds::default()
                };
                let input: Plan = self.input_plan(flat, columns, sorted)?;
                let (input, projected): (Plan, Vec<Bound>) =
                    self.set_expanded(input, columns.to_vec())?;
                Grouped {
                    plan: Plan::Project(Box::new(input), projected),
                    folds,
                    grouping_outputs: Vec::new(),
                }
            }
        })
    }

    /// `query`, a set operation's rows, sorted by its `ORDER BY`, which may name only its output columns, by name or position, and limited; a name two output columns share is refused with 42702.
    pub(crate) fn finish_set_operation(
        &mut self,
        query: BoundQuery,
        parts: &SetParts,
    ) -> Result<BoundQuery, Unbound> {
        let mut keys: Vec<Key> = Vec::new();
        for item in order_items(parts.order_by)? {
            let index: usize = match (position(&item.this), bare_name(&item.this)) {
                (Some(number), _) => output_position(number, query.names.len(), "ORDER BY")?,
                (None, Some(name)) => {
                    let mut named = query
                        .names
                        .iter()
                        .enumerate()
                        .filter(|(_, each)| **each == name);
                    match (named.next(), named.next()) {
                        (Some((index, _)), None) => index,
                        (Some(_), Some(_)) => {
                            return Err(Unbound::Refused(EngineError::new(
                                AMBIGUOUS_COLUMN,
                                format!("ORDER BY \"{name}\" is ambiguous"),
                            )));
                        }
                        (None, _) => return Err(Unbound::Unsupported),
                    }
                }
                (None, None) if matches!(item.this, Expression::Column(_)) => {
                    return Err(Unbound::Unsupported);
                }
                (None, None) => {
                    return Err(Unbound::Refused(EngineError::new(
                        FEATURE_NOT_SUPPORTED,
                        "invalid UNION/INTERSECT/EXCEPT ORDER BY clause",
                    )));
                }
            };
            keys.push((index, item.desc, item.nulls_first.unwrap_or(item.desc)));
        }
        let mut plan: Plan = query.plan;
        if !keys.is_empty() {
            plan = Plan::Sort(Box::new(plan), self.sort_keys(&keys, &query.types)?);
        }
        let offset: Option<Bound> = parts
            .offset
            .map(|each| self.row_count(each, "OFFSET"))
            .transpose()?;
        let count: Option<Bound> = match parts.limit {
            Some(Expression::Limit(_)) => return Err(Unbound::Unsupported),
            Some(limit) => Some(self.row_count(limit, "LIMIT")?),
            None => None,
        };
        let mut folds: QueryFolds = query.folds;
        folds.limits = offset.iter().chain(&count).cloned().collect();
        if offset.is_some() || count.is_some() {
            plan = Plan::Limit(Box::new(plan), offset, count);
        }
        Ok(BoundQuery {
            plan,
            folds,
            ..query
        })
    }

    /// The column an `ORDER BY` or `DISTINCT ON` item of `clause` sorts by, as PostgreSQL finds it: an unqualified name of one output column, then a position among the output columns, then an expression over the query's input, which is an output column it repeats or else a column added after them; `output` with any column added. Under `SELECT DISTINCT`, an added column is refused with 42P10, as it sorts only by its output.
    fn select_column(
        &mut self,
        expression: &Expression,
        mut output: OutputColumns,
        clause: SortClause,
    ) -> Result<(OutputColumns, usize), Unbound> {
        let width: usize = output.width;
        let label: &str = match clause {
            SortClause::OrderBy { .. } => "ORDER BY",
            SortClause::DistinctOn => "DISTINCT ON",
        };
        if let Some(name) = bare_name(expression) {
            let matched: Vec<usize> = (0..width)
                .filter(|index| output.names[*index] == name)
                .collect();
            match matched.as_slice() {
                [only] => return Ok((output, *only)),
                [first, rest @ ..]
                    if rest
                        .iter()
                        .all(|other| output.columns[*other] == output.columns[*first]) =>
                {
                    let first: usize = *first;
                    return Ok((output, first));
                }
                [_, ..] => {
                    return Err(Unbound::Refused(EngineError::new(
                        AMBIGUOUS_COLUMN,
                        format!("{label} \"{name}\" is ambiguous"),
                    )));
                }
                [] => {}
            }
        }
        if let Some(number) = position(expression) {
            return Ok((output, output_position(number, width, label)?));
        }
        let bound: Bound = self.bind_expression(expression)?;
        if bound.sql_type.pg_type == PgType::Unknown {
            return Err(Unbound::Unsupported);
        }
        if let Some(index) = output.columns[..width]
            .iter()
            .position(|each| *each == bound)
        {
            return Ok((output, index));
        }
        if clause == (SortClause::OrderBy { distinct: true }) {
            return Err(invalid_reference(
                "for SELECT DISTINCT, ORDER BY expressions must appear in select list".to_owned(),
            ));
        }
        if let Some(index) = output.columns[width..]
            .iter()
            .position(|each| *each == bound)
        {
            return Ok((output, width + index));
        }
        output.columns.push(bound);
        let index: usize = output.columns.len() - 1;
        Ok((output, index))
    }

    /// The sort keys of `keys` over columns of `types`.
    fn sort_keys(&mut self, keys: &[Key], types: &[SqlType]) -> Result<Vec<SortKey>, Unbound> {
        keys.iter()
            .map(|(index, descending, nulls_first)| {
                Ok(SortKey {
                    comparison: self.comparison(*index, types[*index])?,
                    descending: *descending,
                    nulls_first: *nulls_first,
                })
            })
            .collect()
    }

    /// The `<` comparison of the column at `index`, of `sql_type`.
    fn comparison(&mut self, index: usize, sql_type: SqlType) -> Result<Comparison, Unbound> {
        let mut found: Vec<Comparison> = self.comparisons(&[sql_type])?;
        let mut comparison: Comparison = found.remove(0);
        comparison.column = index;
        Ok(comparison)
    }

    /// `plan` limited by `select`'s `OFFSET` and its `LIMIT` or `FETCH FIRST`; a percentage or `WITH TIES` is `Unsupported`.
    fn limited(&mut self, plan: Plan, select: &Select) -> Result<Plan, Unbound> {
        let offset: Option<Bound> = match &select.offset {
            Some(offset) => Some(self.row_count(&offset.this, "OFFSET")?),
            None => None,
        };
        let count: Option<Bound> = match (&select.limit, &select.fetch) {
            (Some(limit), None) if !limit.percent => Some(self.row_count(&limit.this, "LIMIT")?),
            (None, Some(fetch)) if !fetch.percent && !fetch.with_ties => match &fetch.count {
                Some(count) => Some(self.row_count(count, "LIMIT")?),
                None => Some(Bound {
                    expr: Expr::Constant(Value::Int8(1)),
                    sql_type: plain(PgType::Int8),
                }),
            },
            (None, None) => None,
            _ => return Err(Unbound::Unsupported),
        };
        self.limits_rows |= offset.is_some() || count.is_some();
        Ok(match offset.is_some() || count.is_some() {
            true => Plan::Limit(Box::new(plan), offset, count),
            false => plan,
        })
    }

    /// A `LIMIT`, `OFFSET` or `FETCH FIRST` count as the `bigint` PostgreSQL coerces it to, reading no column, an aggregate in it refused with 42803 naming `clause`.
    fn row_count(
        &mut self,
        expression: &Expression,
        clause: &'static str,
    ) -> Result<Bound, Unbound> {
        let scope: Vec<ScopeColumn> = std::mem::take(&mut self.scope);
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused(clause);
        let bound: Result<Bound, Unbound> = self.bind_expression(expression);
        self.aggregates = context;
        self.scope = scope;
        self.coerced(bound?, plain(PgType::Int8))
    }
}

/// Whether `bound` is the same for every row of its query, as PostgreSQL's pseudoconstants are: it reads no column of that query, though it may read the query around it, calls no aggregate, window or set-returning function, has no subquery, and nothing volatile. PostgreSQL drops a sort key that is one, since it cannot order the rows.
fn pseudoconstant(bound: &Bound) -> bool {
    !bound.volatile()
        && bound.descendants().iter().all(|each| {
            !matches!(
                each.expr,
                Expr::Column(_)
                    | Expr::Aggregate(_)
                    | Expr::Sublink(_)
                    | Expr::Window(_)
                    | Expr::Call(
                        Op::GenerateSeries | Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray,
                        _
                    )
            )
        })
}

/// The items of `order_by`, none without one; a form PostgreSQL lacks is `Unsupported`.
fn order_items(
    order_by: Option<&OrderBy>,
) -> Result<&[sqlbabel_syntax::expressions::queries::models::Ordered], Unbound> {
    match order_by {
        None => Ok(&[]),
        Some(order_by) if order_by.siblings || order_by.all.is_some() => Err(Unbound::Unsupported),
        Some(order_by)
            if order_by
                .expressions
                .iter()
                .any(|item| item.with_fill.is_some()) =>
        {
            Err(Unbound::Unsupported)
        }
        Some(order_by) => Ok(&order_by.expressions),
    }
}

/// The index of the output column at 1-based `number` of `width` columns, refused with 42P10 when there is none, naming `clause`.
pub(crate) fn output_position(number: i64, width: usize, clause: &str) -> Result<usize, Unbound> {
    match usize::try_from(number) {
        Ok(number) if (1..=width).contains(&number) => Ok(number - 1),
        _ => Err(invalid_reference(format!(
            "{clause} position {number} is not in select list"
        ))),
    }
}

/// `comparison` as an ascending key with NULLs last, which brings equal rows together.
fn ascending(comparison: Comparison) -> SortKey {
    SortKey {
        comparison,
        descending: false,
        nulls_first: false,
    }
}

/// Whether `plan`, a `SELECT`'s rows beneath its sort, `DISTINCT` and limits, expands its rows by set-returning function calls that can fail.
fn fallible_expansion(plan: &Plan) -> bool {
    match plan {
        Plan::Sort(input, _) | Plan::Unique(input, _) | Plan::Project(input, _) => {
            fallible_expansion(input)
        }
        Plan::SetExpand(expansion) => expansion.fails,
        _ => false,
    }
}
