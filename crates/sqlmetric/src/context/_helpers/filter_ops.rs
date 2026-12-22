//! Filter operators by the names filters write them with, and as SQL.

use crate::context::constants::FILTER_OPS;
use crate::context::types::FilterOp;

impl FilterOp {
    /// The operator named as a filter writes it, such as `not in`; none for another name.
    pub fn from_name(name: &str) -> Option<Self> {
        FILTER_OPS
            .iter()
            .find(|(written, _)| written.eq_ignore_ascii_case(name.trim()))
            .map(|(_, op)| *op)
    }

    /// The operator as a filter writes it.
    pub fn name(self) -> &'static str {
        FILTER_OPS
            .iter()
            .find(|(_, op)| *op == self)
            .map_or("", |(written, _)| written)
    }

    /// The operator in SQL.
    pub(crate) fn sql(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "<>",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
            Self::In => "IN",
            Self::NotIn => "NOT IN",
            Self::Between => "BETWEEN",
            Self::IsNull => "IS NULL",
            Self::IsNotNull => "IS NOT NULL",
        }
    }

    /// How many values the operator takes, in words.
    pub(crate) fn arity(self) -> &'static str {
        match self {
            Self::IsNull | Self::IsNotNull => "no values",
            Self::Between => "two values",
            Self::In | Self::NotIn => "one or more values",
            _ => "one value",
        }
    }
}
