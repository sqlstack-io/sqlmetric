//! Join paths between semantic models.

use std::fmt;

/// One join: rows of `from` find their row of `to` through `entity`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinStep {
    /// The model joined from.
    pub from: String,
    /// The entity joined on, named as on `from`.
    pub entity: String,
    /// The model joined to.
    pub to: String,
}

/// A chain of many-to-one joins from one model to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinPath {
    /// The joins, in order.
    pub steps: Vec<JoinStep>,
}

impl fmt::Display for JoinPath {
    /// `orders -customer-> customers -region-> regions`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(first) = self.steps.first() else {
            return Ok(());
        };
        write!(formatter, "{}", first.from)?;
        for step in &self.steps {
            write!(formatter, " -{}-> {}", step.entity, step.to)?;
        }
        Ok(())
    }
}
