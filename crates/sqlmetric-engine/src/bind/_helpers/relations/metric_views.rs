//! A grouped `SELECT` over one semantic view answered with one metric query: the view's rows become one row per group of the query's dimensions, each metric computed by the semantic layer, so `SUM`, `MIN` and `MAX` of a metric over a group's one row are the metric, and every step above the aggregate runs as over any relation.

use std::sync::Arc;

use sqlbabel_syntax::expressions::names::models::Identifier;

use crate::bind::_helpers::relations::metric_groups::{metric_groups, only_aggregated, refused};
use crate::bind::_helpers::relations::queries::{column, renamed_names};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    AggregateFunction, Base, Binder, Bound, Expr, Flat, Grouping, MetricScan, Op, ScopeColumn,
    Source, Unbound,
};
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::execute::models::{MetricRequest, SemanticView};
use crate::values::main::value_text::value_text;
use crate::values::models::{Numeric, Session, Value};

/// The view `flat` reads when it reads exactly one semantic view and nothing else, its columns in their order.
fn lone_view(flat: &Flat) -> Option<Arc<SemanticView>> {
    match flat.bases.as_slice() {
        [
            Base {
                source: Source::View(view),
                ..
            },
        ] if flat
            .scope
            .iter()
            .enumerate()
            .all(|(index, each)| each.expr.expr == Expr::Column(index)) =>
        {
            Some(Arc::clone(view))
        }
        _ => None,
    }
}

/// The metric `aggregate` reads when it is `SUM`, `MIN` or `MAX` of one of `view`'s metric columns, without `DISTINCT`, `FILTER` or `ORDER BY`.
fn aggregated_metric<'a>(bound: &Bound, view: &'a SemanticView) -> Option<&'a str> {
    let Expr::Aggregate(aggregate) = &bound.expr else {
        return None;
    };
    let plain_call: bool = matches!(
        aggregate.function,
        AggregateFunction::Sum | AggregateFunction::Min | AggregateFunction::Max
    ) && !aggregate.distinct
        && aggregate.filter.is_none()
        && aggregate.order_exprs.is_empty();
    match (plain_call, aggregate.args.as_slice()) {
        (
            true,
            [
                Bound {
                    expr: Expr::Column(index),
                    ..
                },
            ],
        ) => metric_name(view, *index),
        _ => None,
    }
}

/// The name of `view`'s column at `index` when it holds a metric.
fn metric_name(view: &SemanticView, index: usize) -> Option<&str> {
    let (name, _) = view.columns.get(index)?;
    view.metrics.contains(name).then_some(name.as_str())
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
        Some(metric) => refused(only_aggregated(&view.name, metric)),
        None => refused(format!(
            "a query on semantic view \"{}\" reads its metrics only through SUM, MIN or MAX, and its dimensions only as its GROUP BY items read them",
            view.name
        )),
    }
}

/// Why `qual`, a `WHERE` condition over `view`, is not written as the semantic layer's filter text.
fn unfiltered(qual: &Bound, view: &SemanticView) -> Unbound {
    let metric: Option<&str> = qual
        .columns()
        .into_iter()
        .find_map(|index| metric_name(view, index));
    match metric {
        Some(metric) => refused(format!(
            "metric \"{metric}\" of semantic view \"{}\" can be read only through SUM, MIN or MAX in the select list, not in WHERE",
            view.name
        )),
        None => refused(format!(
            "a WHERE condition on semantic view \"{}\" takes its dimensions, constants, comparisons, +, -, *, AND, OR, NOT, IN, LIKE, IS NULL and casts; this one takes more",
            view.name
        )),
    }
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

/// `condition` as the semantic layer's filter text over `view`'s dimensions, such as `(orders.channel = 'web')`; `None` when it reads a metric, a parameter, or anything the text's grammar lacks, so the statement is refused. A part that reads no column is computed now and written as its value.
fn filter_text(condition: &Bound, view: &SemanticView, session: &Session) -> Option<String> {
    let text = |bound: &Bound| filter_text(bound, view, session);
    let constant: bool = condition.columns().is_empty()
        && foldable(condition)
        && !condition
            .descendants()
            .iter()
            .any(|each| matches!(each.expr, Expr::Parameter(_)));
    if constant {
        let inputs: Inputs = Inputs {
            parameters: &[],
            row: &[],
            sublinks: None,
        };
        return match evaluate(condition, &inputs, session) {
            Ok(value) => literal(&value, session),
            Err(_) => None,
        };
    }
    Some(match &condition.expr {
        Expr::Column(index) if metric_name(view, *index).is_none() => {
            view.columns.get(*index)?.0.clone()
        }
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

    /// `flat`, a grouped `SELECT`'s relations with `grouping` and computing `columns`, with its one semantic view replaced by the metric query answering it: its `GROUP BY` items each a dimension, its metrics read only through `SUM`, `MIN` or `MAX`, and its `WHERE` over dimensions in the filter text's grammar, which the query applies, so it leaves the plan. `flat` is unchanged when it reads no view; a view read any other way, or a query the semantic layer does not plan, is refused.
    pub(crate) fn metric_query(
        &self,
        mut flat: Flat,
        grouping: &Grouping,
        columns: &[Bound],
    ) -> Result<Flat, Unbound> {
        if !flat
            .bases
            .iter()
            .any(|base| matches!(base.source, Source::View(_)))
        {
            return Ok(flat);
        }
        let view: Arc<SemanticView> = lone_view(&flat).ok_or(Unbound::Unsupported)?;
        let groups: Vec<(String, Vec<usize>)> = metric_groups(grouping, &view)?;
        let mut read: Vec<&str> = Vec::new();
        for bound in columns.iter().chain(&grouping.having) {
            read.extend(read_metrics(bound, &view).ok_or_else(|| misread(bound, &view))?);
        }
        let metrics: Vec<String> = view
            .metrics
            .iter()
            .filter(|metric| read.contains(&metric.as_str()))
            .cloned()
            .collect();
        if metrics.is_empty() {
            return Err(refused(format!(
                "a query on semantic view \"{}\" selects SUM, MIN or MAX of its metrics; this one reads none",
                view.name
            )));
        }
        if !flat.folded.is_empty() || !flat.values.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let filters: Vec<String> = flat
            .quals
            .iter()
            .flatten()
            .map(|qual| {
                filter_text(qual, &view, &self.session).ok_or_else(|| unfiltered(qual, &view))
            })
            .collect::<Result<_, _>>()?;
        let (group_by, group_columns): (Vec<String>, Vec<Vec<usize>>) = groups.into_iter().unzip();
        let request: MetricRequest = MetricRequest {
            view: view.name.clone(),
            metrics,
            group_by,
            filters,
        };
        view.source.plans(&request).map_err(refused)?;
        flat.quals.clear();
        flat.bases[0].source = Source::Metric(Box::new(MetricScan {
            view,
            request,
            group_columns,
        }));
        Ok(flat)
    }
}
