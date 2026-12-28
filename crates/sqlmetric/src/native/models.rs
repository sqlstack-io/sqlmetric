//! The native format as written: `sqlmetric.toml` and `semantic/*.toml`.

use std::collections::BTreeMap;

use serde::Deserialize;

/// `sqlmetric.toml` at the project root.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectFile {
    /// Project-wide semantic settings.
    #[serde(default)]
    pub semantic: SemanticSettings,
    /// The warehouses queries run on, which `sqlmetric query` reads.
    #[serde(default, rename = "targets")]
    pub _targets: BTreeMap<String, toml::Table>,
    /// The settings `sqlmetric serve` and `sqlmetric dev` read.
    #[serde(default, rename = "serve")]
    pub _serve: Option<toml::Table>,
}

/// `[semantic]` in `sqlmetric.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticSettings {
    /// The table of one row per period.
    pub time_spine: Option<TimeSpineEntry>,
}

/// `[semantic] time_spine`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TimeSpineEntry {
    pub relation: String,
    pub column: String,
    pub granularity: String,
}

/// One `semantic/*.toml` file.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticFile {
    #[serde(default)]
    pub semantic_model: BTreeMap<String, SemanticModelEntry>,
    #[serde(default)]
    pub metric: BTreeMap<String, MetricEntry>,
    #[serde(default)]
    pub semantic_view: BTreeMap<String, ViewEntry>,
}

/// `[semantic_model.<name>]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticModelEntry {
    pub relation: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub default_time_dimension: Option<String>,
    pub validity: Option<ValidityEntry>,
    /// The relation's columns and their SQL types, when declared.
    pub columns: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub entities: BTreeMap<String, EntityEntry>,
    #[serde(default)]
    pub dimensions: BTreeMap<String, DimensionEntry>,
    #[serde(default)]
    pub metrics: BTreeMap<String, MetricEntry>,
}

/// `validity = { start = "...", end = "..." }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ValidityEntry {
    pub start: String,
    pub end: String,
}

/// One entity of a semantic model.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EntityEntry {
    #[serde(rename = "type")]
    pub kind: String,
    /// One key expression, or several for a composite key; the entity's name when omitted.
    pub expr: Option<OneOrMany>,
    pub references: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// One dimension of a semantic model.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DimensionEntry {
    /// `categorical`, the default, or `time`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub expr: Option<String>,
    pub granularity: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// A metric, in a model's `metrics` table or in `[metric.<name>]`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MetricEntry {
    pub agg: Option<String>,
    pub expr: Option<String>,
    pub metric: Option<String>,
    pub filter: Option<FilterEntry>,
    pub grain: Option<GrainEntry>,
    pub time_shift: Option<String>,
    pub percentile: Option<f64>,
    #[serde(default)]
    pub discrete: bool,
    #[serde(default)]
    pub approximate: bool,
    pub time_dimension: Option<String>,
    pub non_additive: Option<NonAdditiveEntry>,
    pub conversion: Option<ConversionEntry>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub time_granularity: Option<String>,
    #[serde(default)]
    pub hidden: bool,
}

/// `conversion = { base = "...", converted = "...", entity = "...", window = "7 days" }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConversionEntry {
    pub base: String,
    pub converted: String,
    pub entity: String,
    pub window: Option<String>,
    pub calculation: Option<String>,
    #[serde(default)]
    pub constant_properties: Vec<ConstantPropertyEntry>,
}

/// `{ base = "<base dimension>", converted = "<conversion dimension>" }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConstantPropertyEntry {
    pub base: String,
    pub converted: String,
}

/// A metric's `filter`: row filters, or a stage's changes to the query's filters.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum FilterEntry {
    Rows(OneOrMany),
    Stage(StageFilterEntry),
}

/// `filter = { drop = [...] }`, `{ replace = [...] }` or `{ extend = [...] }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageFilterEntry {
    pub drop: Option<Vec<String>>,
    pub replace: Option<Vec<String>>,
    pub extend: Option<Vec<String>>,
}

/// `grain = { keep_only = [...] }`, `{ exclude = [...] }` or `{ include = [...], agg = "..." }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GrainEntry {
    pub keep_only: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub include: Option<Vec<String>>,
    /// How an `include` grain's finer values aggregate back.
    pub agg: Option<String>,
}

/// `non_additive = { dimension = "...", keep = "max", window_groupings = [...] }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NonAdditiveEntry {
    pub dimension: String,
    pub keep: Option<String>,
    #[serde(default)]
    pub window_groupings: Vec<String>,
}

/// `[semantic_view.<name>]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewEntry {
    pub label: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub metrics: Vec<String>,
    #[serde(default)]
    pub dimensions: Vec<String>,
    #[serde(default)]
    pub default_filters: Vec<String>,
    #[serde(default)]
    pub rls: Vec<String>,
    pub export: Option<ExportEntry>,
}

/// `export = { materialized = "table", schema = "..." }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportEntry {
    pub materialized: String,
    pub schema: Option<String>,
}

/// A string, or a list of them.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    /// The strings, in order.
    pub(crate) fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(one) => vec![one],
            Self::Many(many) => many,
        }
    }
}

/// What one semantic file lowers to: its definitions, and the problems lowering found.
#[derive(Debug, Default)]
pub(crate) struct LoweredFile {
    pub semantic_models: Vec<crate::ir::models::SemanticModel>,
    pub metrics: Vec<crate::ir::models::Metric>,
    pub views: Vec<crate::ir::models::SemanticView>,
    pub diagnostics: Vec<crate::diagnostics::models::Diagnostic>,
}

/// Where a metric is defined: its name, its model if any, and its origin.
#[derive(Debug, Clone)]
pub(crate) struct MetricSite {
    pub name: String,
    pub model: Option<String>,
    pub origin: crate::ir::models::Origin,
}
