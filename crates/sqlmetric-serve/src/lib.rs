//! SQLMetric's semantic views over the Postgres wire protocol, for BI tools and SQL clients.

#![forbid(unsafe_code)]

pub mod cache;
pub mod dev;

pub use crate::dev::main::dev_session::dev_session;
pub use crate::dev::main::serve_dev::serve_dev;
