//! Where validation reads a definition.

use crate::ir::models::Origin;

/// Where an expression or reference is read, for its diagnostics.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadSite<'site> {
    /// What reads it, such as `view "finance" dimension`.
    pub what: &'site str,
    /// The models of the metrics it is read with.
    pub home: &'site [String],
    /// The base metrics it is read with that have no time dimension, by `model.metric`.
    pub untimed: &'site [String],
    /// Where the reader was defined.
    pub origin: &'site Origin,
}
