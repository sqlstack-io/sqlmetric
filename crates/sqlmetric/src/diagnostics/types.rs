//! Diagnostic kinds.

use serde::Serialize;

/// Whether a diagnostic stops the project compiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The project compiles, but something is likely wrong.
    Warning,
    /// The project does not compile.
    Error,
}

/// The kind of problem a diagnostic reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum DiagnosticCode {
    /// SM001: two definitions of the same kind share a name.
    #[serde(rename = "SM001")]
    DuplicateName,
    /// SM002: a reference names no definition.
    #[serde(rename = "SM002")]
    UnknownReference,
    /// SM003: an expression is not valid SQL.
    #[serde(rename = "SM003")]
    InvalidExpression,
    /// SM004: an expression reads a column the model's relation does not declare.
    #[serde(rename = "SM004")]
    UnknownColumn,
    /// SM005: metrics depend on each other in a cycle.
    #[serde(rename = "SM005")]
    MetricCycle,
    /// SM006: no join path connects a metric's model to a dimension's model.
    #[serde(rename = "SM006")]
    NoJoinPath,
    /// SM007: more than one join path connects a metric's model to a dimension's model.
    #[serde(rename = "SM007")]
    AmbiguousJoinPath,
    /// SM008: a metric needs the time spine and the project has none.
    #[serde(rename = "SM008")]
    MissingTimeSpine,
    /// SM009: an entity's keys do not line up with the entity it joins.
    #[serde(rename = "SM009")]
    InvalidEntity,
    /// SM010: a metric's definition and modifiers do not fit together.
    #[serde(rename = "SM010")]
    InvalidMetric,
    /// SM011: a time dimension, validity window or time setting is not usable.
    #[serde(rename = "SM011")]
    InvalidTime,
    /// SM012: a definition read from another format uses a feature sqlmetric does not support yet.
    #[serde(rename = "SM012")]
    Unsupported,
    /// SM013: a query's DuckDB SQL has no proven translation to the dialect asked.
    #[serde(rename = "SM013")]
    Untranslatable,
    /// SM014: a condition reads a caller context value the query was not given.
    #[serde(rename = "SM014")]
    MissingContext,
    /// SM015: a median or interpolated percentile reads a value whose type is unknown, or whose scale the interpolation cannot hold.
    #[serde(rename = "SM015")]
    UnknownType,
    /// SM016: a semantic view cannot be exported: it declares no export, or filters rows per caller.
    #[serde(rename = "SM016")]
    InvalidExport,
    /// SM017: a project cannot be read: a file it needs is missing, unreadable or does not parse.
    #[serde(rename = "SM017")]
    UnreadableProject,
}
