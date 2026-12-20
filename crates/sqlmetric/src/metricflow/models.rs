//! A MetricFlow `semantic_manifest.json`, as dbt and MetricFlow write it; fields sqlmetric does not read are ignored.

use serde::Deserialize;

/// The whole manifest.
#[derive(Debug, Deserialize)]
pub(crate) struct Manifest {
    pub semantic_models: Option<Vec<MfSemanticModel>>,
    pub metrics: Option<Vec<MfMetric>>,
    #[serde(default)]
    pub project_configuration: MfProjectConfiguration,
    pub saved_queries: Option<Vec<MfSavedQuery>>,
}

/// A semantic model: a warehouse relation with entities, dimensions and measures.
#[derive(Debug, Deserialize)]
pub(crate) struct MfSemanticModel {
    pub name: String,
    pub description: Option<String>,
    pub label: Option<String>,
    pub node_relation: MfNodeRelation,
    pub defaults: Option<MfDefaults>,
    pub primary_entity: Option<String>,
    pub entities: Option<Vec<MfEntity>>,
    pub dimensions: Option<Vec<MfDimension>>,
    pub measures: Option<Vec<MfMeasure>>,
    pub metadata: Option<MfMetadata>,
}

/// Where a definition was written in the dbt project.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMetadata {
    pub repo_file_path: Option<String>,
}

/// The warehouse relation a model or time spine reads.
#[derive(Debug, Deserialize)]
pub(crate) struct MfNodeRelation {
    pub alias: String,
    pub schema_name: Option<String>,
    pub relation_name: Option<String>,
}

/// A model's defaults.
#[derive(Debug, Deserialize)]
pub(crate) struct MfDefaults {
    pub agg_time_dimension: Option<String>,
}

/// An entity: a join key.
#[derive(Debug, Deserialize)]
pub(crate) struct MfEntity {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub expr: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// A dimension: categorical or time.
#[derive(Debug, Deserialize)]
pub(crate) struct MfDimension {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub expr: Option<String>,
    pub type_params: Option<MfDimensionTypeParams>,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// A time dimension's granularity and validity role.
#[derive(Debug, Deserialize)]
pub(crate) struct MfDimensionTypeParams {
    pub time_granularity: Option<String>,
    pub validity_params: Option<MfValidityParams>,
}

/// Whether a time dimension starts or ends a row's validity.
#[derive(Debug, Deserialize)]
pub(crate) struct MfValidityParams {
    #[serde(default)]
    pub is_start: bool,
    #[serde(default)]
    pub is_end: bool,
}

/// A measure: an aggregation over the model's rows.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMeasure {
    pub name: String,
    pub agg: String,
    pub expr: Option<String>,
    pub agg_params: Option<MfAggParams>,
    pub non_additive_dimension: Option<MfNonAdditiveDimension>,
    pub agg_time_dimension: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
}

/// Percentile options.
#[derive(Debug, Deserialize)]
pub(crate) struct MfAggParams {
    pub percentile: Option<f64>,
    #[serde(default)]
    pub use_discrete_percentile: bool,
    #[serde(default)]
    pub use_approximate_percentile: bool,
}

/// The dimension a semi-additive measure does not sum over.
#[derive(Debug, Deserialize)]
pub(crate) struct MfNonAdditiveDimension {
    pub name: String,
    pub window_choice: String,
    pub window_groupings: Option<Vec<String>>,
}

/// A metric of type simple, ratio, derived, cumulative or conversion.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMetric {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub description: Option<String>,
    pub label: Option<String>,
    pub type_params: MfMetricTypeParams,
    pub filter: Option<MfWhereFilters>,
    pub time_granularity: Option<String>,
    pub metadata: Option<MfMetadata>,
}

/// The parameters of a metric's type.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMetricTypeParams {
    pub measure: Option<MfMeasureInput>,
    pub numerator: Option<MfMetricInput>,
    pub denominator: Option<MfMetricInput>,
    pub expr: Option<String>,
    pub window: Option<MfWindow>,
    pub grain_to_date: Option<String>,
    pub metrics: Option<Vec<MfMetricInput>>,
    pub cumulative_type_params: Option<MfCumulativeParams>,
    pub conversion_type_params: Option<MfConversionParams>,
    pub metric_aggregation_params: Option<MfMetricAggregationParams>,
    #[serde(default)]
    pub join_to_timespine: bool,
    pub fill_nulls_with: Option<serde_json::Value>,
    pub is_private: Option<bool>,
}

/// A measure a metric reads.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMeasureInput {
    pub name: String,
    pub filter: Option<MfWhereFilters>,
    #[serde(default)]
    pub join_to_timespine: bool,
    pub fill_nulls_with: Option<serde_json::Value>,
}

/// A metric another metric reads, optionally filtered, renamed or shifted.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMetricInput {
    pub name: String,
    pub filter: Option<MfWhereFilters>,
    pub alias: Option<String>,
    pub offset_window: Option<MfWindow>,
    pub offset_to_grain: Option<String>,
}

/// A number of periods.
#[derive(Debug, Deserialize)]
pub(crate) struct MfWindow {
    pub count: i64,
    pub granularity: String,
}

/// A conversion metric's base and conversion events, the entity joining them, and its window.
#[derive(Debug, Deserialize)]
pub(crate) struct MfConversionParams {
    pub base_measure: Option<MfMeasureInput>,
    pub base_metric: Option<MfMetricInput>,
    pub conversion_measure: Option<MfMeasureInput>,
    pub conversion_metric: Option<MfMetricInput>,
    pub entity: String,
    pub calculation: Option<String>,
    pub window: Option<MfWindow>,
    pub constant_properties: Option<Vec<MfConstantProperty>>,
}

/// A dimension a conversion event must share with its base event.
#[derive(Debug, Deserialize)]
pub(crate) struct MfConstantProperty {
    pub base_property: String,
    pub conversion_property: String,
}

/// A cumulative metric's window.
#[derive(Debug, Deserialize)]
pub(crate) struct MfCumulativeParams {
    pub window: Option<MfWindow>,
    pub grain_to_date: Option<String>,
    pub period_agg: Option<String>,
    pub metric: Option<MfMetricInput>,
}

/// The aggregation of a simple metric defined without a measure.
#[derive(Debug, Deserialize)]
pub(crate) struct MfMetricAggregationParams {
    pub semantic_model: String,
    pub agg: String,
    pub agg_params: Option<MfAggParams>,
    pub agg_time_dimension: Option<String>,
    pub non_additive_dimension: Option<MfNonAdditiveDimension>,
}

/// SQL filters in MetricFlow's template syntax.
#[derive(Debug, Deserialize)]
pub(crate) struct MfWhereFilters {
    pub where_filters: Option<Vec<MfWhereFilter>>,
}

/// One SQL filter, such as `{{ Dimension('order__status') }} <> 'cancelled'`.
#[derive(Debug, Deserialize)]
pub(crate) struct MfWhereFilter {
    pub where_sql_template: String,
}

/// The project's time spines.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct MfProjectConfiguration {
    pub time_spines: Option<Vec<MfTimeSpine>>,
    pub time_spine_table_configurations: Option<Vec<MfLegacyTimeSpine>>,
}

/// A time spine with one row per period of its primary column.
#[derive(Debug, Deserialize)]
pub(crate) struct MfTimeSpine {
    pub node_relation: MfNodeRelation,
    pub primary_column: MfTimeSpineColumn,
    pub custom_granularities: Option<Vec<serde_json::Value>>,
}

/// A time spine's primary column.
#[derive(Debug, Deserialize)]
pub(crate) struct MfTimeSpineColumn {
    pub name: String,
    pub time_granularity: String,
}

/// A time spine in the format before dbt 1.9.
#[derive(Debug, Deserialize)]
pub(crate) struct MfLegacyTimeSpine {
    pub location: String,
    pub column_name: String,
    pub grain: String,
}

/// A saved query: metrics and group-bys with filters, optionally exported.
#[derive(Debug, Deserialize)]
pub(crate) struct MfSavedQuery {
    pub name: String,
    pub description: Option<String>,
    pub label: Option<String>,
    pub query_params: MfQueryParams,
    pub exports: Option<Vec<MfExport>>,
    pub metadata: Option<MfMetadata>,
}

/// A saved query's metrics, group-bys and filters.
#[derive(Debug, Deserialize)]
pub(crate) struct MfQueryParams {
    pub metrics: Option<Vec<String>>,
    pub group_by: Option<Vec<String>>,
    #[serde(rename = "where")]
    pub where_filters: Option<MfWhereFilters>,
    pub order_by: Option<Vec<String>>,
    pub limit: Option<i64>,
}

/// Where a saved query is materialized.
#[derive(Debug, Deserialize)]
pub(crate) struct MfExport {
    /// The export's name, which names its relation when the config sets no alias.
    pub name: Option<String>,
    pub config: MfExportConfig,
}

/// How a saved query is materialized.
#[derive(Debug, Deserialize)]
pub(crate) struct MfExportConfig {
    pub export_as: String,
    pub schema_name: Option<String>,
    pub alias: Option<String>,
}

/// A template call such as `Dimension('region__region_name', entity_path=['customer']).grain('month')`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TemplateCall {
    pub name: String,
    pub arguments: Vec<TemplateArgument>,
    pub methods: Vec<(String, Vec<TemplateArgument>)>,
}

/// One argument of a template call, positional or by keyword.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TemplateArgument {
    pub keyword: Option<String>,
    pub value: TemplateValue,
}

/// A template argument's value: a string or a list of strings.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TemplateValue {
    Text(String),
    List(Vec<String>),
}

/// A semantic model in the IR, its measures as hidden metrics, and what could not be lowered.
#[derive(Debug)]
pub(crate) struct LoweredModel {
    pub model: crate::ir::models::SemanticModel,
    pub metrics: Vec<crate::ir::models::Metric>,
    pub diagnostics: Vec<crate::diagnostics::models::Diagnostic>,
}

/// A metric in the IR with the hidden metrics it reads through, or why it could not be lowered.
#[derive(Debug)]
pub(crate) struct LoweredMetric {
    pub metrics: Vec<crate::ir::models::Metric>,
    pub diagnostics: Vec<crate::diagnostics::models::Diagnostic>,
}
