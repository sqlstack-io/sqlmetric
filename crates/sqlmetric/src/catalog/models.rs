//! What a project offers: its views, metrics and models, as tools and people browse them.

use serde::Serialize;

use crate::ir::models::{Metric, SemanticModel};

/// Every view, visible metric and model of a project, in short.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Catalog {
    /// The views.
    pub views: Vec<ViewSummary>,
    /// The metrics not marked hidden.
    pub metrics: Vec<MetricSummary>,
    /// The semantic models.
    pub semantic_models: Vec<ModelSummary>,
}

/// A view in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewSummary {
    /// The view's name.
    pub name: String,
    /// What the view is for.
    pub description: Option<String>,
    /// The metrics it offers.
    pub metrics: Vec<String>,
    /// The dimensions it offers.
    pub dimensions: Vec<String>,
}

/// A metric in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetricSummary {
    /// The name queries use: `model.metric` for a model's metric.
    pub name: String,
    /// How it is computed, such as `sum(net_amount)` or `stage of orders.revenue, -1 year`.
    pub summary: String,
    /// What it measures.
    pub description: Option<String>,
}

/// A semantic model in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelSummary {
    /// The model's name.
    pub name: String,
    /// Its warehouse relation.
    pub relation: String,
    /// Its entities, as `name (kind)`.
    pub entities: Vec<String>,
    /// Its dimensions, with a time dimension's granularity, as `ordered_at (time, day)`.
    pub dimensions: Vec<String>,
}

/// Everything about one view, metric or model.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Detail {
    /// A view, with each metric and dimension it offers.
    View {
        /// The view.
        name: String,
        /// What the view is for.
        description: Option<String>,
        /// Its metrics, in full.
        metrics: Vec<MetricSummary>,
        /// Its dimensions, with the model each comes from and how it joins.
        dimensions: Vec<DimensionDetail>,
        /// Filters every query of the view applies.
        default_filters: Vec<String>,
        /// Row-level security rules every query of the view applies.
        rls: Vec<String>,
    },
    /// A metric, with the metrics and models it reads.
    Metric {
        /// The metric.
        metric: Box<Metric>,
        /// How it is computed.
        summary: String,
        /// The metrics it reads directly.
        inputs: Vec<String>,
        /// The models its base metrics aggregate.
        models: Vec<String>,
    },
    /// A semantic model.
    Model(Box<SemanticModel>),
}

/// A view's dimension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DimensionDetail {
    /// The name queries use.
    pub name: String,
    /// The model it belongs to, or none for `metric_time`.
    pub model: Option<String>,
    /// `categorical`, `time, day` or `entity`.
    pub kind: String,
    /// What the dimension means.
    pub description: Option<String>,
}

/// The rows of a view read one by one, as `row_grain` finds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowGrain {
    /// The primary entity of the view's one model, which keys its rows, such as `order`.
    pub entity: String,
    /// The view's metrics with a value on each row, in the view's order.
    pub metrics: Vec<String>,
    /// The view's first metric counting its model's rows, as the view lists it, such as `orders.order_count`, which read without its own filters keeps a group for every row the view keeps; none when it has no such metric, so its rows are not read one by one.
    pub counted: Option<String>,
}
