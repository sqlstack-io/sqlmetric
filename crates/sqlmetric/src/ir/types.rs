//! The closed sets of kinds the semantic IR names.

use serde::Serialize;

/// How an entity's key identifies rows of its semantic model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    /// Each row has a different key, and every key in the domain has a row.
    Primary,
    /// Each row has a different key, but some keys may have no row.
    Unique,
    /// The key of another model's entity: many rows may share it.
    Foreign,
    /// A key whose rows are versions over time, each valid inside the model's validity window.
    Natural,
}

/// A time granularity, finest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    /// One nanosecond.
    Nanosecond,
    /// One microsecond.
    Microsecond,
    /// One millisecond.
    Millisecond,
    /// One second.
    Second,
    /// One minute.
    Minute,
    /// One hour.
    Hour,
    /// One day.
    Day,
    /// One week, starting on Monday.
    Week,
    /// One month.
    Month,
    /// One quarter.
    Quarter,
    /// One year.
    Year,
}

/// How a base metric aggregates its expression.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "function")]
pub enum Aggregation {
    /// The sum of the values.
    Sum,
    /// The number of true values of a boolean expression.
    SumBoolean,
    /// The number of non-null values.
    Count,
    /// The number of different non-null values.
    CountDistinct,
    /// The smallest value.
    Min,
    /// The largest value.
    Max,
    /// The mean of the values.
    Average,
    /// The median of the values.
    Median,
    /// A percentile of the values.
    Percentile {
        /// The percentile, between 0 and 1.
        percentile: f64,
        /// Whether the result is a value of the input rather than an interpolation.
        discrete: bool,
        /// Whether the warehouse may approximate the result.
        approximate: bool,
    },
}

/// Which dimensions a stage metric groups by, relative to the query.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Grain {
    /// Groups by only these of the query's dimensions.
    KeepOnly(Vec<String>),
    /// Groups by every query dimension except these, as for a share of total.
    Exclude(Vec<String>),
    /// Groups by the query's dimensions and these, then aggregates back with `agg`, as daily averages do.
    Include {
        /// The dimensions added.
        dimensions: Vec<String>,
        /// How the finer values aggregate back.
        agg: Aggregation,
    },
}

/// Which of the query's filters a stage metric keeps.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryFilters {
    /// Every query filter applies.
    #[default]
    Keep,
    /// Query filters on these dimensions do not apply.
    Drop(Vec<String>),
    /// No query filter applies; the metric's own filters replace them.
    Replace,
}

/// The time window a stage metric reads, relative to each row's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeShift {
    /// The value `periods` units away: `-1 year` is the value one year earlier.
    Offset {
        /// The signed number of units; negative looks back.
        periods: i32,
        /// The unit.
        unit: Granularity,
    },
    /// The total from the start of the current period up to each row, such as year to date.
    ToDate(Granularity),
    /// The total over the trailing window ending at each row, such as the last 30 days.
    Rolling {
        /// The window's length in units.
        periods: u32,
        /// The unit.
        unit: Granularity,
    },
    /// The total from the first row up to each row.
    Cumulative,
    /// The value of the period at the start of each row's period of this granularity, such as each day reading its month's first day.
    StartOf(Granularity),
}

/// What a conversion metric reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversionCalculation {
    /// The conversions divided by the base metric.
    #[default]
    Rate,
    /// The conversions alone.
    Count,
}

/// Which daily value a cumulative metric reports for a coarser period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodAgg {
    /// The value on the period's first day.
    #[default]
    First,
    /// The value on the period's last day.
    Last,
    /// The mean of the period's daily values.
    Average,
}

/// How an exported semantic view is materialized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Materialization {
    /// A table rebuilt with the data.
    Table,
    /// A view over the warehouse tables.
    View,
}

/// Where a project's definitions were read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFormat {
    /// `sqlmetric.toml` and `semantic/*.toml`.
    Native,
    /// A MetricFlow `semantic_manifest.json`.
    MetricFlow,
    /// SQLBuild's compiled `target/semantic.json`.
    #[serde(rename = "sqlbuild")]
    SqlBuild,
}
