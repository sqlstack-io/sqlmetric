//! The cases the lowering tests run.

use sqlmetric::ir::models::{MetricDefinition, StageModifiers};

/// A shop metric and the stage it lowers to.
pub(crate) struct StageTestCase {
    pub description: &'static str,
    pub model: Option<&'static str>,
    pub metric: &'static str,
    pub expected_stage: StageModifiers,
    pub expected_filters: Vec<String>,
}

/// A shop metric and the definition it lowers to.
pub(crate) struct DefinitionTestCase {
    pub description: &'static str,
    pub model: Option<&'static str>,
    pub metric: &'static str,
    pub expected_definition: MetricDefinition,
}

/// A shop entity and the key columns it lowers to.
pub(crate) struct KeyTestCase {
    pub description: &'static str,
    pub model: &'static str,
    pub entity: &'static str,
    pub expected_key: Vec<&'static str>,
}
