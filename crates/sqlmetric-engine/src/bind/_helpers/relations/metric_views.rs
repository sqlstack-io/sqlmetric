//! A grouped `SELECT` over one semantic view answered with one metric query: the view's rows become one row per group of the query's dimensions, each metric computed by the semantic layer, so `SUM` of a metric over a group's one row is the metric, as are `MIN` of a minimum and `MAX` of a maximum, and every step above the aggregate runs as over any relation.

use std::sync::Arc;

use sqlbabel_syntax::expressions::names::models::Identifier;

use crate::bind::_helpers::relations::flatten::folds_false;
use crate::bind::_helpers::relations::grouped::substituted;
use crate::bind::_helpers::relations::metric_groups::{metric_groups, only_aggregated, refused};
use crate::bind::_helpers::relations::queries::{column, renamed_names};
use crate::bind::_helpers::scalars::aggregate_calls::aggregate_result;
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::models::{
    Aggregate, AggregateFunction, Base, Binder, Bound, Expr, Flat, Grouping, MetricScan, Op,
    ScopeColumn, Source, Unbound,
};
use crate::constants::{FEATURE_NOT_SUPPORTED, USECS_PER_SEC, UTC_ZONE_NAMES};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::execute::models::{MetricRequest, SemanticView};
use crate::values::main::value_text::value_text;
use crate::values::models::{Numeric, PgType, Session, SqlType, Value, Zone};

/// The view `flat` reads when it reads exactly one semantic view and nothing else, each column of its scope one of the view's columns: the view itself, or a subquery projecting its columns, which PostgreSQL pulls up into the query reading it, as Power BI wraps each table it reads.
fn lone_view(flat: &Flat) -> Option<Arc<SemanticView>> {
    match flat.bases.as_slice() {
        [
            Base {
                source: Source::View(view),
                width,
            },
        ] if flat
            .scope
            .iter()
            .all(|each| matches!(each.expr.expr, Expr::Column(index) if index < *width)) =>
        {
            Some(Arc::clone(view))
        }
        _ => None,
    }
}

/// The metric `aggregate` reads when it is `SUM` of one of `view`'s metric columns, or `MIN` of a minimum or `MAX` of a maximum it lists, without `DISTINCT`, `FILTER` or `ORDER BY`.
fn aggregated_metric<'a>(bound: &Bound, view: &'a SemanticView) -> Option<&'a str> {
    let Expr::Aggregate(aggregate) = &bound.expr else {
        return None;
    };
    let plain_call: bool =
        !aggregate.distinct && aggregate.filter.is_none() && aggregate.order_exprs.is_empty();
    let [
        Bound {
            expr: Expr::Column(index),
            ..
        },
    ] = aggregate.args.as_slice()
    else {
        return None;
    };
    let metric: &str = metric_name(view, *index).filter(|_| plain_call)?;
    let accepted: bool = match aggregate.function {
        AggregateFunction::Sum => true,
        AggregateFunction::Min => view.minimums.iter().any(|each| each == metric),
        AggregateFunction::Max => view.maximums.iter().any(|each| each == metric),
        _ => false,
    };
    accepted.then_some(metric)
}

/// The name of `view`'s column at `index` when it holds a metric, or of the metric counting its rows for the slot past its columns, or of a row range for the slots past that.
fn metric_name(view: &SemanticView, index: usize) -> Option<&str> {
    match view.columns.get(index) {
        Some((name, _)) => view.metrics.contains(name).then_some(name.as_str()),
        None => match &view.row_count {
            Ok((name, _)) if index == view.columns.len() => Some(name.as_str()),
            _ => view
                .row_ranges
                .get(index.checked_sub(view.columns.len() + 1)?)
                .map(|range| range.reads.as_str()),
        },
    }
}

/// `bound` with each plain `MIN` or `MAX`, without `DISTINCT`, `FILTER` or `ORDER BY`, of a metric column that is not a minimum or maximum itself reading the slot of the metric's row range instead, when the view has one, as `SemanticView::row_ranges` says.
fn ranged(bound: &Bound, view: &SemanticView) -> Bound {
    if let Expr::Aggregate(aggregate) = &bound.expr
        && !aggregate.distinct
        && aggregate.filter.is_none()
        && aggregate.order_exprs.is_empty()
        && let [
            Bound {
                expr: Expr::Column(index),
                ..
            },
        ] = aggregate.args.as_slice()
        && let Some(metric) = metric_name(view, *index)
        && let Some((position, range)) = view.row_ranges.iter().enumerate().find(|(_, range)| {
            range.metric == metric
                && match aggregate.function {
                    AggregateFunction::Min => !range.largest,
                    AggregateFunction::Max => range.largest,
                    _ => false,
                }
        })
    {
        let mut read: Aggregate = (**aggregate).clone();
        read.args = vec![column(view.columns.len() + 1 + position, range.sql_type)];
        return Bound {
            expr: Expr::Aggregate(Box::new(read)),
            ..bound.clone()
        };
    }
    bound.mapped(&|child| ranged(child, view))
}

/// The metrics `bound` reads through `aggregated_metric`; `None` when it reads a metric any other way, or calls a window function.
fn read_metrics<'a>(bound: &Bound, view: &'a SemanticView) -> Option<Vec<&'a str>> {
    if let Some(metric) = aggregated_metric(bound, view) {
        return Some(vec![metric]);
    }
    match &bound.expr {
        Expr::Window(_) | Expr::Aggregate(_) | Expr::Sublink(_) => None,
        Expr::Column(index) if metric_name(view, *index).is_some() => None,
        _ => bound
            .children()
            .into_iter()
            .map(|child| read_metrics(child, view))
            .collect::<Option<Vec<Vec<&str>>>>()
            .map(|lists| lists.concat()),
    }
}

/// The metric `bound` reads other than through `aggregated_metric`, if any.
fn misread_metric<'a>(bound: &Bound, view: &'a SemanticView) -> Option<&'a str> {
    if aggregated_metric(bound, view).is_some() {
        return None;
    }
    if let Expr::Column(index) = bound.expr {
        return metric_name(view, index);
    }
    bound
        .children()
        .into_iter()
        .find_map(|child| misread_metric(child, view))
}

/// Why `bound`, of a grouped query's select list or `HAVING`, reads `view` other than as `read_metrics` reads it.
fn misread(bound: &Bound, view: &SemanticView) -> Unbound {
    match misread_metric(bound, view) {
        Some(metric) => refused(only_aggregated(view, metric)),
        None => refused(format!(
            "a query on semantic view \"{}\" reads its metrics only through SUM, or MIN or MAX of a min or max metric or of one with a value on each of its rows, its rows only through COUNT(*), and its dimensions only as its GROUP BY items read them",
            view.name
        )),
    }
}

/// Whether `bound` counts its rows as `COUNT(*)` does: `COUNT(*)`, or `COUNT` of a constant that is not NULL, such as Tableau's `COUNT(1)`, without `DISTINCT`, `FILTER` or `ORDER BY`.
fn counts_rows(bound: &Bound) -> bool {
    let Expr::Aggregate(aggregate) = &bound.expr else {
        return false;
    };
    let plain: bool =
        !aggregate.distinct && aggregate.filter.is_none() && aggregate.order_exprs.is_empty();
    match (&aggregate.function, aggregate.args.as_slice()) {
        (AggregateFunction::CountRows, _) => aggregate.filter.is_none(),
        (
            AggregateFunction::Count,
            [
                Bound {
                    expr: Expr::Constant(value),
                    ..
                },
            ],
        ) => plain && *value != Value::Null,
        _ => false,
    }
}

/// Whether `bound` is `SUM(1)` of a smallint or integer 1, whose bigint is the count of its rows, or NULL over none, as Tableau's count of a table's records reads it, without `DISTINCT`, `FILTER` or `ORDER BY`. A bigint 1 is left out, since its sum is numeric.
fn sums_ones(bound: &Bound) -> bool {
    let Expr::Aggregate(aggregate) = &bound.expr else {
        return false;
    };
    aggregate.function == AggregateFunction::Sum
        && !aggregate.distinct
        && aggregate.filter.is_none()
        && aggregate.order_exprs.is_empty()
        && matches!(
            aggregate.args.as_slice(),
            [Bound {
                expr: Expr::Constant(Value::Int2(1) | Value::Int4(1)),
                ..
            }]
        )
}

/// Whether `bound` reads the view's row count, as `counts_rows` or `sums_ones` does.
fn reads_row_count(bound: &Bound) -> bool {
    counts_rows(bound) || sums_ones(bound)
}

/// `bound` with each `counts_rows` call replaced by `replacement`, the view's row count, and each `sums_ones` call by `NULLIF(replacement, 0)`, since a sum over no rows is NULL.
fn recounted(bound: &Bound, replacement: &Bound) -> Bound {
    if counts_rows(bound) {
        return replacement.clone();
    }
    if sums_ones(bound) {
        let bigint: SqlType = plain(PgType::Int8);
        return Bound {
            expr: Expr::NullIf(Box::new(Bound {
                expr: Expr::Call(
                    Op::Equal,
                    vec![
                        replacement.clone(),
                        Bound {
                            expr: Expr::Constant(Value::Int8(0)),
                            sql_type: bigint,
                        },
                    ],
                ),
                sql_type: plain(PgType::Bool),
            })),
            sql_type: bigint,
        };
    }
    bound.mapped(&|child| recounted(child, replacement))
}

/// What `COUNT(*)` over `view` computes over the metric query's rows, one per group: `COALESCE(SUM(m)::bigint, 0)` of the slot `m` past the view's columns, where the source returns the metric counting the view's rows, so a group, or a query of no groups, whose count is NULL or missing counts 0, as a count of no rows does. Refused with the view's reason when it has no such metric, or when the source does not return it as an integer.
fn row_count(view: &SemanticView) -> Result<Bound, Unbound> {
    let (metric, sql_type) = view
        .row_count
        .as_ref()
        .map_err(|reason| refused(reason.to_owned()))?;
    let Some(summed @ (PgType::Int8 | PgType::Numeric)) =
        aggregate_result(AggregateFunction::Sum, sql_type.pg_type)
    else {
        return Err(refused(format!(
            "semantic view \"{}\" answers COUNT(*) with metric \"{metric}\", which it does not serve as an integer",
            view.name
        )));
    };
    let (index, sql_type): (usize, SqlType) = (view.columns.len(), *sql_type);
    let bigint: SqlType = plain(PgType::Int8);
    let sum: Bound = Bound {
        expr: Expr::Aggregate(Box::new(Aggregate {
            function: AggregateFunction::Sum,
            args: vec![column(index, sql_type)],
            distinct: false,
            filter: None,
            order_exprs: Vec::new(),
            order: Vec::new(),
            comparisons: Vec::new(),
        })),
        sql_type: plain(summed),
    };
    let count: Bound = match summed {
        PgType::Int8 => sum,
        _ => Bound {
            expr: Expr::Cast(Box::new(sum)),
            sql_type: bigint,
        },
    };
    Ok(Bound {
        expr: Expr::Coalesce(vec![
            count,
            Bound {
                expr: Expr::Constant(Value::Int8(0)),
                sql_type: bigint,
            },
        ]),
        sql_type: bigint,
    })
}

/// Why `qual`, a `WHERE` condition over `view`, is not written as the semantic layer's filter text.
fn unfiltered(qual: &Bound, view: &SemanticView) -> Unbound {
    let metric: Option<&str> = qual
        .columns()
        .into_iter()
        .filter_map(|index| metric_name(view, index))
        .find(|metric| !row_filtered(view, metric));
    match metric {
        Some(metric) if view.row_filters.is_empty() => refused(format!(
            "metric \"{metric}\" of semantic view \"{}\" filters rows in WHERE only on a view whose metrics read one model; filter on SUM of it in HAVING, grouped by the view's dimensions",
            view.name
        )),
        Some(metric) => refused(format!(
            "metric \"{metric}\" of semantic view \"{}\" has no value on each of the view's rows, so WHERE does not filter by it; filter on SUM of it in HAVING, grouped by the view's dimensions",
            view.name
        )),
        None => refused(format!(
            "a WHERE condition on semantic view \"{}\" takes its dimensions, its metrics with a value on each row, constants, comparisons, +, -, *, AND, OR, NOT, IN, LIKE, IS NULL and casts; this one takes more",
            view.name
        )),
    }
}

/// Whether a `WHERE` on `metric` of `view` keeps the rows whose value it holds for, as `SemanticView::row_filters` lists it.
fn row_filtered(view: &SemanticView, metric: &str) -> bool {
    view.row_filters.iter().any(|(each, _)| each == metric)
}

/// `text` quoted as an SQL string.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// `value` as a literal of the semantic layer's filter text, which DuckDB reads: NULL, a boolean, a finite number (a float with the shortest digits that read back exactly, whatever the session's `extra_float_digits`), text quoted, and a date or timestamp typed.
fn literal(value: &Value, session: &Session) -> Option<String> {
    let exact: Session = Session {
        extra_float_digits: 1,
        ..*session
    };
    let text = || value_text(value, &exact);
    Some(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => match flag {
            true => "TRUE".to_owned(),
            false => "FALSE".to_owned(),
        },
        Value::Int2(_) | Value::Int4(_) | Value::Int8(_) => text()?,
        Value::Numeric(Numeric::Finite { .. }) => text()?,
        Value::Float4(number) if number.is_finite() => text()?,
        Value::Float8(number) if number.is_finite() => text()?,
        Value::Text(text) => quoted(text),
        Value::Date(days) if *days != i32::MIN && *days != i32::MAX => {
            format!("DATE {}", quoted(&text()?))
        }
        Value::Timestamp(micros) if *micros != i64::MIN && *micros != i64::MAX => {
            format!("TIMESTAMP {}", quoted(&text()?))
        }
        _ => return None,
    })
}

/// The SQL of `op` as a binary operator of the filter text; division is left out, since DuckDB's differs from PostgreSQL's.
fn operator(op: Op) -> Option<&'static str> {
    Some(match op {
        Op::Equal => "=",
        Op::NotEqual => "<>",
        Op::Less => "<",
        Op::LessEqual => "<=",
        Op::Greater => ">",
        Op::GreaterEqual => ">=",
        Op::Add => "+",
        Op::Subtract => "-",
        Op::Multiply => "*",
        _ => return None,
    })
}

impl MetricScan {
    /// The request this scan sends in an execution's `session` with its `parameters`: its filters written again in that session, as `filter_text` writes each, so the current time and the parameters are the execution's, and the rows its pushed `LIMIT` and `OFFSET` read, computed there, failing as PostgreSQL fails computing them before it reads a row; refused when a filter has no text there.
    pub(crate) fn request(
        &self,
        session: &Session,
        parameters: &[Value],
    ) -> Result<MetricRequest, EngineError> {
        let filters: Vec<String> = self
            .quals
            .iter()
            .map(|qual| filter_text(qual, &self.view, session, Some(parameters)))
            .collect::<Option<_>>()
            .ok_or_else(|| {
                EngineError::new(
                    FEATURE_NOT_SUPPORTED,
                    format!(
                        "a WHERE condition on semantic view \"{}\" has no filter text in this execution",
                        self.view.name
                    ),
                )
            })?;
        let rows = |bound: &Option<Bound>| -> Result<Option<Option<u64>>, EngineError> {
            let Some(bound) = bound else {
                return Ok(Some(None));
            };
            let inputs: Inputs = Inputs {
                parameters,
                row: &[],
                sublinks: None,
            };
            Ok(match evaluate(bound, &inputs, session)? {
                Value::Int8(value) => Some(Some(value.max(0).unsigned_abs())),
                Value::Null => Some(None),
                _ => None,
            })
        };
        let limit: Option<u64> = match &self.limit {
            Some((offset, count)) => match (rows(offset)?, rows(count)?) {
                (Some(offset), Some(Some(count))) => {
                    Some(count.saturating_add(offset.unwrap_or(0)))
                }
                _ => None,
            },
            None => None,
        };
        Ok(MetricRequest {
            filters,
            limit,
            ..self.request.clone()
        })
    }
}

/// `condition` as the semantic layer's filter text over `view`'s dimensions, such as `(orders.channel = 'web')`; `None` when it reads a metric or anything the text's grammar lacks, so the statement is refused. A part that reads no column and calls no volatile or catalog function is computed in `session` over `parameters` and written as its value, the current time as the statement's transaction reads it, so the scan writes the text again for each execution; while binding, before any execution's `parameters` are known, a part reading one is written as `NULL`, so the semantic layer checks the filter's shape.
fn filter_text(
    condition: &Bound,
    view: &SemanticView,
    session: &Session,
    parameters: Option<&[Value]>,
) -> Option<String> {
    let text = |bound: &Bound| filter_text(bound, view, session, parameters);
    if constant(condition, parameters.is_some()) {
        return literal(&computed(condition, session, parameters)?, session);
    }
    if parameters.is_none() && constant(condition, true) {
        return literal(&Value::Null, session);
    }
    Some(match &condition.expr {
        Expr::Column(index) => match metric_name(view, *index) {
            None => view.columns.get(*index)?.0.clone(),
            Some(metric) => view
                .row_filters
                .iter()
                .find(|(each, _)| each == metric)?
                .1
                .clone(),
        },
        Expr::Call(Op::Like | Op::ILike, args) => {
            let [left, right] = args.as_slice() else {
                return None;
            };
            let keyword: &str = match condition.expr {
                Expr::Call(Op::ILike, _) => "ILIKE",
                _ => "LIKE",
            };
            format!("({} {keyword} {} ESCAPE '\\')", text(left)?, text(right)?)
        }
        Expr::Call(op, args) => {
            let [left, right] = args.as_slice() else {
                return None;
            };
            if let Some(compared) = local_comparison(condition, view, session, parameters) {
                return Some(compared);
            }
            format!("({} {} {})", text(left)?, operator(*op)?, text(right)?)
        }
        Expr::And(left, right) => format!("({} AND {})", text(left)?, text(right)?),
        Expr::Or(left, right) => format!("({} OR {})", text(left)?, text(right)?),
        Expr::Not(input) => format!("(NOT {})", text(input)?),
        Expr::IsNull(input, negated) => match negated {
            true => format!("({} IS NOT NULL)", text(input)?),
            false => format!("({} IS NULL)", text(input)?),
        },
        Expr::InList(comparisons, negated) => {
            let any: String = comparisons
                .iter()
                .map(text)
                .collect::<Option<Vec<String>>>()?
                .join(" OR ");
            match negated {
                true => format!("(NOT ({any}))"),
                false => format!("({any})"),
            }
        }
        Expr::IsTruth(input, Some(truth), negated) => format!(
            "({} IS {}{})",
            text(input)?,
            match negated {
                true => "NOT ",
                false => "",
            },
            match truth {
                true => "TRUE",
                false => "FALSE",
            }
        ),
        Expr::Cast(input) if input.sql_type == condition.sql_type => text(input)?,
        _ => return None,
    })
}

/// Whether `bound` reads no column, no parameter unless `parameters_known`, and calls no volatile function and no catalog function the caller computes, which the filter's grammar leaves out, so it is computed before the scan.
fn constant(bound: &Bound, parameters_known: bool) -> bool {
    bound.columns().is_empty()
        && !bound.volatile()
        && !bound.descendants().iter().any(|each| match each.expr {
            Expr::Parameter(_) => !parameters_known,
            Expr::External(..) => true,
            _ => false,
        })
}

/// The value of `bound`, a `constant` part, computed in `session` over `parameters`; none when computing it fails.
fn computed(bound: &Bound, session: &Session, parameters: Option<&[Value]>) -> Option<Value> {
    let inputs: Inputs = Inputs {
        parameters: parameters.unwrap_or_default(),
        row: &[],
        sublinks: None,
    };
    let Ok(value) = evaluate(bound, &inputs, session) else {
        return None;
    };
    Some(value)
}

/// `comparison`, a call of two arguments, as filter text when it compares and one side is a date or `timestamp` dimension, compared as a `timestamptz` or cast to one, and the other a `constant` `timestamptz` over `parameters`, as `now() - interval '7 days'` is: the dimension compared with the constant's local time in `session`'s zone, written as a `TIMESTAMP`, which DuckDB compares a date with at its midnight. Only for a zone of one offset at every instant, where PostgreSQL's cast moves every local time by that offset; none otherwise.
fn local_comparison(
    comparison: &Bound,
    view: &SemanticView,
    session: &Session,
    parameters: Option<&[Value]>,
) -> Option<String> {
    let Expr::Call(op, args) = &comparison.expr else {
        return None;
    };
    let [left, right] = args.as_slice() else {
        return None;
    };
    let op: Op = *op;
    if !matches!(
        op,
        Op::Equal | Op::NotEqual | Op::Less | Op::LessEqual | Op::Greater | Op::GreaterEqual
    ) {
        return None;
    }
    let local = |dimension: &Bound, other: &Bound| -> Option<(String, String)> {
        let input: &Bound = match &dimension.expr {
            Expr::Cast(input) if dimension.sql_type.pg_type == PgType::TimestampTz => input,
            _ => dimension,
        };
        if !matches!(input.sql_type.pg_type, PgType::Date | PgType::Timestamp)
            || other.sql_type.pg_type != PgType::TimestampTz
            || !constant(other, parameters.is_some())
        {
            return None;
        }
        let Value::TimestampTz(micros) = computed(other, session, parameters)? else {
            return None;
        };
        let offset: i64 = fixed_offset(session.time_zone?)?;
        let local: i64 = micros.checked_add(offset.checked_mul(USECS_PER_SEC)?)?;
        Some((
            filter_text(input, view, session, parameters)?,
            literal(&Value::Timestamp(local), session)?,
        ))
    };
    let symbol: &str = operator(op)?;
    if let Some((dimension, constant)) = local(left, right) {
        return Some(format!("({dimension} {symbol} {constant})"));
    }
    let (dimension, constant) = local(right, left)?;
    Some(format!("({constant} {symbol} {dimension})"))
}

/// The one offset, in seconds east of UTC, `zone` gives every instant: a fixed offset's, or 0 for a name of UTC; none for a zone whose offset changes.
fn fixed_offset(zone: Zone) -> Option<i64> {
    match zone {
        Zone::Fixed(seconds) => Some(i64::from(seconds)),
        Zone::Named(named) => UTC_ZONE_NAMES.contains(&named.name()).then_some(0),
    }
}

/// A scope of each of `view`'s columns in its order, which a grouped query's expressions read once `metric_query` rewrites them over the view's columns: each named as the first column of `scope` reading it is, so an error names the relation and column the query wrote, else as the view's own column. Last, the slot `COUNT(*)` reads past the view's columns, then those of its row ranges, which no name reads.
fn view_scope(view: &SemanticView, scope: &[ScopeColumn]) -> Vec<ScopeColumn> {
    let mut columns: Vec<ScopeColumn> = Vec::new();
    for (index, (name, sql_type)) in view.columns.iter().enumerate() {
        let expr: Bound = column(index, *sql_type);
        columns.push(
            match scope.iter().find(|each| each.expr.expr == expr.expr) {
                Some(read) => ScopeColumn {
                    expr,
                    ..read.clone()
                },
                None => ScopeColumn {
                    schema: None,
                    relation: Some(view.name.clone()),
                    name: name.clone(),
                    expr,
                    readable: true,
                    qualified_only: false,
                    merged: false,
                    row_type: None,
                },
            },
        );
    }
    let (counted, counted_type): (&str, SqlType) = match &view.row_count {
        Ok((name, sql_type)) => (name.as_str(), *sql_type),
        Err(_) => ("", plain(PgType::Int8)),
    };
    let slots = std::iter::once((counted, counted_type)).chain(
        view.row_ranges
            .iter()
            .map(|range| (range.reads.as_str(), range.sql_type)),
    );
    for (offset, (name, sql_type)) in slots.enumerate() {
        columns.push(ScopeColumn {
            schema: None,
            relation: None,
            name: name.to_owned(),
            expr: column(view.columns.len() + offset, sql_type),
            readable: false,
            qualified_only: true,
            merged: false,
            row_type: None,
        });
    }
    columns
}

/// Whether `flat` reads a semantic view.
pub(crate) fn reads_view(flat: &Flat) -> bool {
    flat.bases
        .iter()
        .any(|base| matches!(base.source, Source::View(_)))
}

impl Binder<'_> {
    /// `view` read in `FROM` under `relation`, its columns renamed by `aliases` and, when it has no alias, also read by names qualified by its schema: a base relation the engine reads only through an aggregate `metric_query` answers.
    pub(crate) fn view_item(
        &mut self,
        view: Arc<SemanticView>,
        relation: Option<String>,
        aliases: &[Identifier],
        unaliased: bool,
    ) -> Result<Flat, Unbound> {
        let schema: Option<String> = unaliased.then(|| view.schema.clone());
        let aliases: Vec<String> = aliases.iter().map(identifier_name).collect();
        let label: String = relation.clone().unwrap_or_else(|| view.name.clone());
        let names: Vec<String> = renamed_names(
            view.columns.iter().map(|(name, _)| name.clone()).collect(),
            &aliases,
            &label,
        )?;
        let scope: Vec<ScopeColumn> = names
            .into_iter()
            .zip(&view.columns)
            .enumerate()
            .map(|(index, (name, (_, sql_type)))| ScopeColumn {
                schema: schema.clone(),
                relation: relation.clone(),
                name,
                expr: column(index, *sql_type),
                readable: true,
                qualified_only: false,
                merged: false,
                row_type: None,
            })
            .collect();
        Ok(Flat {
            bases: vec![Base {
                width: view.columns.len(),
                source: Source::View(view),
            }],
            scope,
            ..Flat::default()
        })
    }

    /// `flat`, a grouped `SELECT`'s relations with `grouping` and computing `columns`, all over references to the columns in scope when `over_scope`, else over the view's own columns as a listing `SELECT DISTINCT` reads them, rewritten over the view's own columns, with its one semantic view replaced by the metric query answering it: its `GROUP BY` items each a dimension, its metrics read only through `SUM`, `MIN` or `MAX`, or none when it groups by dimensions alone, which lists the groups the view's metrics have, and its `WHERE` over dimensions in the filter text's grammar, which the query applies, so it leaves the plan. `flat` is unchanged when it reads no view; a view read any other way, or a query the semantic layer does not plan, is refused.
    pub(crate) fn metric_query(
        &mut self,
        mut flat: Flat,
        mut grouping: Grouping,
        mut columns: Vec<Bound>,
        over_scope: bool,
    ) -> Result<(Flat, Grouping, Vec<Bound>), Unbound> {
        if !reads_view(&flat) {
            return Ok((flat, grouping, columns));
        }
        let view: Arc<SemanticView> = lone_view(&flat).ok_or(Unbound::Unsupported)?;
        let scope: Vec<ScopeColumn> = std::mem::take(&mut flat.scope);
        flat.scope = view_scope(&view, &scope);
        let over_view = |bound: &Bound| match over_scope {
            true => substituted(bound, &scope),
            false => bound.clone(),
        };
        columns = columns.iter().map(over_view).collect();
        grouping.groups = grouping.groups.iter().map(over_view).collect();
        grouping.having = grouping.having.as_ref().map(over_view);
        self.dropped = self.dropped.iter().map(over_view).collect();
        self.settled_groups = self.settled_groups.iter().map(over_view).collect();
        let groups: Vec<(String, Vec<usize>)> = metric_groups(&grouping, &view)?;
        for bound in columns.iter_mut().chain(&mut grouping.having) {
            *bound = ranged(bound, &view);
        }
        let counting: bool = columns
            .iter()
            .chain(&grouping.having)
            .any(|bound| bound.descendants().into_iter().any(reads_row_count));
        if counting {
            let replacement: Bound = row_count(&view)?;
            for bound in columns.iter_mut().chain(&mut grouping.having) {
                *bound = recounted(bound, &replacement);
            }
        }
        let mut read: Vec<&str> = Vec::new();
        for bound in columns.iter().chain(&grouping.having) {
            read.extend(read_metrics(bound, &view).ok_or_else(|| misread(bound, &view))?);
        }
        let mut metrics: Vec<String> = view
            .metrics
            .iter()
            .filter(|metric| read.contains(&metric.as_str()))
            .cloned()
            .collect();
        if let Ok((counted, _)) = &view.row_count
            && read.contains(&counted.as_str())
        {
            metrics.push(counted.clone());
        }
        metrics.extend(
            view.row_ranges
                .iter()
                .filter(|range| read.contains(&range.reads.as_str()))
                .map(|range| range.reads.clone()),
        );
        if metrics.is_empty() && groups.is_empty() {
            return Err(refused(format!(
                "a query on semantic view \"{}\" selects SUM of its metrics; this one reads none",
                view.name
            )));
        }
        if !flat.folded.is_empty() || !flat.values.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let quals: Vec<Bound> = flat.quals.iter().flatten().cloned().collect();
        let filters: Vec<String> = quals
            .iter()
            .map(|qual| {
                filter_text(qual, &view, &self.session, None).ok_or_else(|| unfiltered(qual, &view))
            })
            .collect::<Result<_, _>>()?;
        let (group_by, group_columns): (Vec<String>, Vec<Vec<usize>>) = groups.into_iter().unzip();
        let request: MetricRequest = MetricRequest {
            view: view.name.clone(),
            metrics,
            group_by,
            filters,
            rows: false,
            limit: None,
        };
        view.source.plans(&request).map_err(refused)?;
        flat.quals.clear();
        flat.bases[0].width = view.width();
        flat.bases[0].source = Source::Metric(Box::new(MetricScan {
            view,
            request,
            quals,
            group_columns,
            limit: None,
        }));
        Ok((flat, grouping, columns))
    }

    /// `flat`, an ungrouped `SELECT`'s relations, with its one semantic view replaced by a scan of the view's rows one by one, every dimension and metric in its column, and its `WHERE` over dimensions in the filter text's grammar, which the scan applies, so it leaves the plan. `flat` is unchanged when it reads no view, reads one beside other relations, or has a condition that folds to false, which the plan answers with no rows; a `WHERE` reading a metric, or a view the semantic layer does not read row by row, is refused.
    pub(crate) fn row_query(&mut self, mut flat: Flat) -> Result<Flat, Unbound> {
        let Some(view) = lone_view(&flat) else {
            return Ok(flat);
        };
        if flat
            .quals
            .iter()
            .flatten()
            .any(|qual| folds_false(qual, &self.session))
        {
            return Ok(flat);
        }
        if !flat.folded.is_empty() || !flat.values.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let quals: Vec<Bound> = flat.quals.iter().flatten().cloned().collect();
        let filters: Vec<String> = quals
            .iter()
            .map(|qual| {
                filter_text(qual, &view, &self.session, None).ok_or_else(|| unfiltered(qual, &view))
            })
            .collect::<Result<_, _>>()?;
        let (group_by, group_columns): (Vec<String>, Vec<Vec<usize>>) = view
            .columns
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| !view.metrics.contains(name))
            .map(|(index, (name, _))| (name.clone(), vec![index]))
            .unzip();
        let request: MetricRequest = MetricRequest {
            view: view.name.clone(),
            metrics: view.metrics.clone(),
            group_by,
            filters,
            rows: true,
            limit: None,
        };
        view.source.plans(&request).map_err(refused)?;
        flat.quals.clear();
        flat.bases[0].width = view.width();
        flat.bases[0].source = Source::Metric(Box::new(MetricScan {
            view,
            request,
            quals,
            group_columns,
            limit: None,
        }));
        Ok(flat)
    }
}
