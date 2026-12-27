//! `sqlmetric dev` and `sqlmetric serve`: servers that list each semantic view as a table, dev on 127.0.0.1 for everyone and serve to clients that sign in with a token.

pub(crate) mod _helpers;
pub mod constants;
pub mod errors;
pub mod main;
pub mod models;
pub(crate) mod types;
