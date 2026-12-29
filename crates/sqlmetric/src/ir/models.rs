//! The semantic IR: every format SQLMetric reads lowers into these types.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::ir::types::{
    Aggregation, ConversionCalculation, EntityKind, Grain, Granularity, Materialization, PeriodAgg,
    ProjectFormat, QueryFilters, TimeShift,
};

/// A whole semantic layer: its models, metrics, views and project settings.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SemanticProject {
    /// The format the project was read from.
    pub format: ProjectFormat,
    /// Explicit database and table names keyed by the full source relation.
    #[serde(skip)]
    pub physical_relations: BTreeMap<String, [String; 2]>,
    /// The semantic models, in the order they were read.
    pub semantic_models: Vec<SemanticModel>,
    /// Every metric: model metrics carry their model's name, project metrics none.
    pub metrics: Vec<Metric>,
    /// The curated views BI tools and exports read.
    pub views: Vec<SemanticView>,
    /// The table of one row per period that time shifts and cumulative metrics join to.
    pub time_spine: Option<TimeSpine>,
}

impl SemanticProject {
    /// An empty project in the supplied source format.
    pub fn new(format: ProjectFormat) -> Self {
        Self {
            format,
            physical_relations: BTreeMap::new(),
            semantic_models: Vec::new(),
            metrics: Vec::new(),
            views: Vec::new(),
            time_spine: None,
        }
    }
}

/// Where a definition was read: the file, and the item inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Origin {
    /// The file, relative to the project root where there is one.
    pub file: String,
    /// The item, such as `semantic_model.orders.metrics.revenue`.
    pub item: String,
}

/// A table or view in the warehouse with the entities, dimensions and metrics defined on it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SemanticModel {
    /// The model's name, which qualifies its dimensions and metrics.
    pub name: String,
    /// The warehouse relation, such as `marts.fct_orders`.
    pub relation: String,
    /// A short human name.
    pub label: Option<String>,
    /// What one row is.
    pub description: Option<String>,
    /// The keys other models join on.
    pub entities: Vec<Entity>,
    /// The attributes queries group and filter by.
    pub dimensions: Vec<Dimension>,
    /// The time dimension the model's metrics aggregate over unless they name another.
    pub default_time_dimension: Option<String>,
    /// The time dimensions bounding each row's validity, for slowly changing dimensions.
    pub validity: Option<ValidityWindow>,
    /// The relation's columns, when the project declares them.
    pub columns: Option<Vec<Column>>,
    /// dbt type hints alone cannot rule out other columns. Check each read when planning.
    #[serde(skip)]
    pub columns_partial: bool,
    /// Where the model was defined.
    pub origin: Origin,
}

impl SemanticModel {
    /// A model over a relation with no column declarations yet.
    pub fn new(name: String, relation: String, origin: Origin) -> Self {
        Self {
            name,
            relation,
            origin,
            label: None,
            description: None,
            entities: Vec::new(),
            dimensions: Vec::new(),
            default_time_dimension: None,
            validity: None,
            columns: None,
            columns_partial: false,
        }
    }

    /// Match a column reference against this model's declared or observed columns.
    pub(crate) fn knows_column(&self, parts: &[String]) -> bool {
        let Some(columns) = &self.columns else {
            return !self.columns_partial;
        };
        let relation_name = self.relation.rsplit('.').next().unwrap_or(&self.relation);
        let column = match parts {
            [column] => column,
            [.., qualifier, column] if qualifier == &self.name || qualifier == relation_name => {
                column
            }
            _ => return false,
        };
        columns
            .iter()
            .any(|declared| declared.name.eq_ignore_ascii_case(column))
    }
}

/// A declared column of a model's relation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Column {
    /// The column's name.
    pub name: String,
    /// The column's SQL type, when declared.
    pub data_type: Option<String>,
}

impl Column {
    /// A named column with its SQL type when known.
    pub fn new(name: String, data_type: Option<String>) -> Self {
        Self { name, data_type }
    }
}

/// A key of a semantic model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entity {
    /// The entity's name; models join where one's foreign entity names another's key.
    pub name: String,
    /// How the key identifies rows.
    pub kind: EntityKind,
    /// The SQL expressions forming the key; more than one for a composite key.
    pub key: Vec<String>,
    /// The model a foreign entity joins to when it plays a role, such as a buyer joining users.
    pub references: Option<String>,
    /// A short human name.
    pub label: Option<String>,
    /// What the key identifies.
    pub description: Option<String>,
}

/// An attribute of a semantic model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dimension {
    /// The dimension's name.
    pub name: String,
    /// The SQL expression over the model's columns.
    pub expr: String,
    /// Whether the dimension is a time, and its finest granularity.
    pub time_granularity: Option<Granularity>,
    /// A short human name.
    pub label: Option<String>,
    /// What the dimension means.
    pub description: Option<String>,
}

/// The time dimensions bounding when each version of a slowly changing row is valid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValidityWindow {
    /// The time dimension at which a row becomes valid, inclusive.
    pub start: String,
    /// The time dimension at which a row stops being valid, exclusive; null while current.
    pub end: String,
}

/// A metric: a base aggregation, an expression over metrics, or a stage over one metric.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Metric {
    /// The metric's name, unique among its model's metrics or among project metrics.
    pub name: String,
    /// The model the metric belongs to; none for a project metric.
    pub model: Option<String>,
    /// A short human name.
    pub label: Option<String>,
    /// What the metric measures.
    pub description: Option<String>,
    /// How the metric is computed.
    pub definition: MetricDefinition,
    /// Filters on the rows the metric reads, applied with the query's own filters.
    pub filters: Vec<String>,
    /// How the metric's stage changes the query's grain, filters and time window.
    pub stage: StageModifiers,
    /// Whether the metric is an input of other metrics only, left out of catalogs.
    pub hidden: bool,
    /// The grain `metric_time` takes in a query of this metric that names none, as MetricFlow's `time_granularity` sets it; none for day, or its inputs' coarsest time grain when coarser.
    pub time_granularity: Option<Granularity>,
    /// Where the metric was defined.
    pub origin: Origin,
}

/// How a metric is computed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum MetricDefinition {
    /// An aggregation of an expression over its model's rows.
    Aggregate(AggregateMetric),
    /// An expression over other metrics, such as `revenue / order_count`.
    Expression {
        /// The SQL expression; its names are metrics.
        expr: String,
    },
    /// One other metric, read with this metric's stage modifiers.
    Stage {
        /// The metric read.
        metric: String,
    },
    /// How many base events, such as sessions, an entity follows with a conversion event, such as an order.
    Conversion(ConversionMetric),
}

/// A conversion metric: each conversion event counts once, at the latest base event of the same entity before it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConversionMetric {
    /// The aggregate metric over base events, such as `sessions.session_count`.
    pub base: String,
    /// The aggregate metric over conversion events, such as `orders.customers_ordering`.
    pub conversion: String,
    /// The entity both models name, such as `customer`.
    pub entity: String,
    /// How long after a base event its conversions count; any time after it when none.
    pub window: Option<ConversionWindow>,
    /// Whether the metric is the conversions' share of the base metric or their count.
    pub calculation: ConversionCalculation,
    /// Dimensions a conversion event must share with its base event, such as the product viewed and bought.
    pub constant_properties: Vec<ConstantProperty>,
}

/// The length of a conversion window, such as 7 days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ConversionWindow {
    /// The number of units.
    pub periods: u32,
    /// The unit.
    pub unit: Granularity,
}

/// A dimension of the base model and one of the conversion model whose values must match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConstantProperty {
    /// The base model's dimension.
    pub base: String,
    /// The conversion model's dimension.
    pub conversion: String,
}

/// A base metric's aggregation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AggregateMetric {
    /// The aggregate function.
    pub agg: Aggregation,
    /// The SQL expression over the model's columns.
    pub expr: String,
    /// The time dimension the metric aggregates over, when not its model's default.
    pub time_dimension: Option<String>,
    /// The dimension a semi-additive metric takes one value of, such as a balance's last day.
    pub non_additive: Option<NonAdditiveDimension>,
}

/// The dimension over which a semi-additive metric takes one row instead of aggregating.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonAdditiveDimension {
    /// The time dimension.
    pub dimension: String,
    /// Whether the first (`min`) or last (`max`) value is kept.
    pub keep: WindowChoice,
    /// Entities the choice is made within, such as each account.
    pub window_groupings: Vec<String>,
}

/// Which row of a non-additive dimension's window a semi-additive metric keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowChoice {
    /// The earliest.
    Min,
    /// The latest.
    Max,
}

/// The orthogonal changes a stage metric makes to the query it is read in.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct StageModifiers {
    /// The dimensions the stage groups by.
    pub grain: Option<Grain>,
    /// The query filters the stage keeps.
    pub query_filters: QueryFilters,
    /// The time window the stage reads.
    pub time_shift: Option<TimeShift>,
    /// How the stage fills periods without a value.
    pub fill: Option<TimeSpineFill>,
    /// Which daily value a cumulative stage reports for a coarser period.
    pub period_agg: PeriodAgg,
}

/// How a metric reports periods without rows, as MetricFlow's `join_to_timespine` and `fill_nulls_with`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TimeSpineFill {
    /// Whether every period of the time spine gets a row, even one without rows.
    pub join_to_time_spine: bool,
    /// The SQL literal reported instead of null, such as `0`.
    pub value: Option<String>,
}

/// A curated set of metrics and dimensions for BI tools and exports.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SemanticView {
    /// The view's name.
    pub name: String,
    /// A short human name.
    pub label: Option<String>,
    /// What the view is for.
    pub description: Option<String>,
    /// The metrics the view offers.
    pub metrics: Vec<String>,
    /// The dimensions the view offers.
    pub dimensions: Vec<String>,
    /// Filters every query of the view applies.
    pub default_filters: Vec<String>,
    /// Row-level security rules every query of the view applies, reading the caller context with `@@CTX:key`; no query removes them.
    pub rls: Vec<String>,
    /// How the view is materialized into the warehouse, if it is.
    pub export: Option<Export>,
    /// Where the view was defined.
    pub origin: Origin,
}

/// How a semantic view is written to the warehouse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Export {
    /// A table or a view.
    pub materialized: Materialization,
    /// The schema written to.
    pub schema: Option<String>,
    /// The relation's name when it is not the view's, such as a MetricFlow export's alias.
    pub name: Option<String>,
}

/// The table of one row per period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TimeSpine {
    /// The warehouse relation.
    pub relation: String,
    /// Its time column.
    pub column: String,
    /// The source type of the time column, when known. A grain alone does not imply a type.
    #[serde(skip)]
    pub data_type: Option<String>,
    /// The period of one row.
    pub granularity: Granularity,
}

impl TimeSpine {
    /// A time spine whose column type has not yet been supplied.
    pub fn new(relation: String, column: String, granularity: Granularity) -> Self {
        Self {
            relation,
            column,
            data_type: None,
            granularity,
        }
    }
}

/// An `agg` word with the percentile options that go with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AggregationWord<'word> {
    /// The word, such as `sum` or `percentile`.
    pub agg: &'word str,
    /// The percentile, for `percentile`.
    pub percentile: Option<f64>,
    /// Whether a percentile is a value of the input.
    pub discrete: bool,
    /// Whether the warehouse may approximate a percentile.
    pub approximate: bool,
}
