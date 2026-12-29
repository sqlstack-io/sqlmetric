//! Metric queries and the SQL that answers them.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::context::types::QueryContext;

use crate::ir::models::{AggregateMetric, ConversionMetric, Origin, SemanticModel, TimeSpineFill};
use crate::ir::types::{Grain, Granularity, Materialization, PeriodAgg, TimeShift};
use crate::planner::types::Dialect;

/// A metric query: metrics grouped by dimensions, read inside an optional window of metric time.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[non_exhaustive]
pub struct MetricQuery {
    /// The semantic view asked: its default filters apply, only its metrics and dimensions may be named, and a query naming neither reads all.
    pub view: Option<String>,
    /// The metrics, as referenced, such as `revenue` or `orders.revenue`.
    pub metrics: Vec<String>,
    /// The dimensions grouped by, such as `metric_time__month` or `customer__region__region_name`.
    pub group_by: Vec<String>,
    /// Filters on the rows every metric reads, such as `customer__is_employee = false`.
    pub filters: Vec<String>,
    /// The first moment of metric time read, inclusive, such as `2025-01-01`.
    pub start_time: Option<String>,
    /// The last moment of metric time read, inclusive, such as `2025-12-31`.
    pub end_time: Option<String>,
    /// The caller's context values, which `@@CTX:key` in the view's default filters and rls rules reads as literals.
    pub context: QueryContext,
}

impl MetricQuery {
    /// A query with no filters, time bounds or caller context.
    pub fn new(metrics: Vec<String>, group_by: Vec<String>) -> Self {
        Self {
            metrics,
            group_by,
            ..Self::default()
        }
    }
}

/// The SQL answering a metric query, and the columns it returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PlannedQuery {
    /// DuckDB SQL.
    pub sql: String,
    /// The result's columns: the group-bys, then the metrics, each named as the query names it.
    pub columns: Vec<String>,
    /// The columns of `columns` holding metric values.
    pub metrics: Vec<String>,
    /// The warehouse relations the SQL reads, sorted: each model it joins and the time spine when it reads one.
    pub reads: Vec<String>,
    /// The declared columns, as name and SQL type, of each relation in `reads` whose model declares a type for every column; another dialect's translation binds the SQL's relations to them.
    #[serde(skip)]
    pub declared: BTreeMap<String, Vec<(String, String)>>,
    /// Explicit database and table names for the relations this query reads.
    #[serde(skip)]
    pub physical_relations: BTreeMap<String, [String; 2]>,
}

impl PlannedQuery {
    /// A plan before any warehouse types or physical relation names are supplied.
    pub fn new(
        sql: String,
        columns: Vec<String>,
        metrics: Vec<String>,
        reads: Vec<String>,
    ) -> Self {
        Self {
            sql,
            columns,
            metrics,
            reads,
            declared: BTreeMap::new(),
            physical_relations: BTreeMap::new(),
        }
    }
}

/// A semantic view's export: the relation it writes, how, and the SQL that fills it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PlannedExport {
    /// The view exported.
    pub view: String,
    /// The relation written, quoted, such as `"bi_exports"."sales"`.
    pub relation: String,
    /// A table or a view.
    pub materialized: Materialization,
    /// The query of the whole view: its metrics by its dimensions, after its default filters.
    pub query: PlannedQuery,
    /// The DuckDB statements that write the relation, in order: its schema when missing, then the relation, replacing it when it exists.
    pub statements: Vec<String>,
}

impl PlannedExport {
    /// A view's export with the ordered statements that materialize it.
    pub fn new(
        view: String,
        (relation, materialized): (String, Materialization),
        query: PlannedQuery,
        statements: Vec<String>,
    ) -> Self {
        Self {
            view,
            relation,
            materialized,
            query,
            statements,
        }
    }
}

/// A planned query written in one dialect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DialectSql {
    /// The dialect.
    pub dialect: Dialect,
    /// Logical result labels that differ from their physical column names.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub output_mapping: BTreeMap<String, String>,
    /// The statements to run first, such as the temporary functions the SQL calls.
    pub setup: Vec<String>,
    /// The query.
    pub sql: String,
}

impl DialectSql {
    /// SQL returning the original column labels, with any required setup statements.
    pub fn new(dialect: Dialect, setup: Vec<String>, sql: String) -> Self {
        Self {
            dialect,
            setup,
            sql,
            output_mapping: BTreeMap::new(),
        }
    }
}

/// What a query metric computes: an aggregate metric, or an expression over other metrics.
#[derive(Debug)]
pub(crate) enum MetricNode<'project> {
    /// An aggregate metric's value.
    Base(BaseInput<'project>),
    /// An SQL expression over the metrics it names, each read as its own tree.
    Expression {
        /// The expression, as written.
        expr: String,
        /// Each name the expression reads, and the tree it reads.
        inputs: Vec<(String, MetricNode<'project>)>,
    },
}

/// An aggregate metric a query reads, with the filters of every metric between it and the query.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BaseInput<'project> {
    /// The aggregate metric, qualified by its model, such as `orders.order_total`.
    pub metric: String,
    /// The aggregation.
    pub aggregate: &'project AggregateMetric,
    /// The model whose rows are aggregated.
    pub model: &'project SemanticModel,
    /// The query's filters, then the metric filters, outermost metric first.
    pub filters: Vec<String>,
    /// How many of `filters`, from the first, are the query's, which must name dimensions.
    pub query_filters: usize,
    /// How many of `filters`, from the first, apply after its time shift or fill: the query's and those of the metrics down to the one shifting or filling it.
    pub shifted_filters: usize,
    /// How many of `filters`, from the first, are its view's default filters and rls rules, which always restrict its rows.
    pub view_filters: usize,
    /// The time window a metric between it and the query reads instead of each row's own period.
    pub time_shift: Option<TimeShift>,
    /// How a metric between it and the query fills periods without a value.
    pub fill: Option<TimeSpineFill>,
    /// Which daily value its cumulative window reports for a coarser period.
    pub period_agg: PeriodAgg,
    /// The dimensions a metric between it and the query groups it by instead of the query's.
    pub grain: Option<Grain>,
    /// Where the aggregate metric was defined.
    pub origin: &'project Origin,
    /// The conversion metric whose rows are aggregated instead, each on the base row of `model` it converts, when this input is a conversion's.
    pub conversion: Option<ConversionRead<'project>>,
}

/// The conversion side of a conversion metric's input: its aggregate over the conversion model's rows, each attributed to the latest base row before it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConversionRead<'project> {
    /// The conversion metric.
    pub metric: &'project ConversionMetric,
    /// The aggregation over conversion rows.
    pub aggregate: &'project AggregateMetric,
    /// The model whose rows convert.
    pub model: &'project SemanticModel,
    /// The expression of the conversion rows' time.
    pub time: String,
    /// The granularity base and conversion times are compared at: the coarser of their own.
    pub grain: Granularity,
}

/// The window of metric time a query reads, as SQL literals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TimeWindow {
    /// The first moment, inclusive.
    pub start: Option<String>,
    /// The last moment, inclusive.
    pub end: Option<String>,
}

/// What every metric of one query shares: its group-bys and its window of metric time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueryShape {
    /// The dimensions grouped by, as the query names them.
    pub group_by: Vec<String>,
    /// The group-bys that read metric time, each with the grain it reads.
    pub metric_time: Vec<(String, Granularity)>,
    /// The finest granularity metric time is grouped at, which the time window widens to.
    pub finest: Option<Granularity>,
    /// The grain of a bare `metric_time`, and of the window without one: the coarsest metric's own.
    pub default_grain: Option<Granularity>,
    /// The window of metric time read.
    pub window: TimeWindow,
    /// Conditions on the time spine's rows, as alias `s`, from an input's filters on metric time after its shift or fill.
    pub spine_filters: Vec<String>,
    /// Whether a filter may read a metric per entity: not in a semantic view's query, whose rules and metrics the metric's own rows would bypass, nor inside another metric filter.
    pub metric_filters: bool,
    /// The metrics per entity a semantic view's query may filter by all the same, such as `order__orders.revenue`: each metric of the view with a value on each of its rows, per the primary entity of its one model, as `row_grain` finds them. Such a filter reads one row's own value, which the view's rules keep or drop with the row.
    pub row_filters: Vec<String>,
}

/// An input's filters, split by where they apply.
#[derive(Debug)]
pub(crate) struct SplitFilters<'input> {
    /// Conditions on the input's rows.
    pub conditions: Vec<String>,
    /// Conditions on the time spine's rows, as alias `s`.
    pub spine_filters: Vec<String>,
    /// The filters left on the input's rows, as written.
    pub row_filters: Vec<&'input String>,
}

/// Which kinds of dimension a filter reads.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TimeReads {
    /// Metric time, at any grain.
    pub metric_time: bool,
    /// The time dimension the metric aggregates over, named directly.
    pub aggregated_time: bool,
    /// Any dimension other than metric time.
    pub other: bool,
}

/// What the metrics above an aggregate metric add to it on the way down from the query.
#[derive(Debug, Clone, Default)]
pub(crate) struct Inherited {
    /// The query's filters, then theirs, outermost first.
    pub filters: Vec<String>,
    /// How many of `filters`, from the first, are the query's.
    pub query_filters: usize,
    /// How many of `filters`, from the first, are its view's default filters and rls rules, which no metric drops.
    pub view_filters: usize,
    /// How many of `filters`, from the first, apply after the time shift or fill one of them reads with.
    pub shifted_filters: usize,
    /// The time shift one of them reads with.
    pub time_shift: Option<TimeShift>,
    /// The fill one of them reports with.
    pub fill: Option<TimeSpineFill>,
    /// Which daily value the time-shifting one reports for a coarser period.
    pub period_agg: PeriodAgg,
    /// The dimensions one of them groups by instead of the query's.
    pub grain: Option<Grain>,
}

/// The type of the value a median or interpolated percentile interpolates between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValueType {
    /// `DECIMAL(width, scale)`: the result keeps the type, rounded half away from zero.
    Decimal { width: u8, scale: u8 },
    /// Any other type, whose interpolation the warehouse returns as it computes it.
    Other,
}
