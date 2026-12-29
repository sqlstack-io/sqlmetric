//! Signing `sqlmetric serve`'s callers in: the tokens file's callers, the generation they sign in to, and the TLS crypto provider the server encrypts and fetches keys with.

pub(crate) mod ring_provider;
pub(crate) mod sign_in;
pub(crate) mod tokens;
