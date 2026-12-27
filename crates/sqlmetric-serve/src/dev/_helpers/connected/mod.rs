//! Following a project a SQLBuild server publishes: reading its semantic document by ETag, and replacing what callers sign in to when it changes.

pub(crate) mod fetched;
pub(crate) mod follow;
pub(crate) mod https_client;
