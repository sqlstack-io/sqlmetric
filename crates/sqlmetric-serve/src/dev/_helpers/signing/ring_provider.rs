//! The TLS crypto provider `sqlmetric serve` encrypts connections and fetches keys with.

use std::sync::Arc;

use tokio_rustls::rustls::crypto::CryptoProvider;

/// rustls's *ring* provider, which `sqlmetric serve` encrypts HTTP connections and fetches an authorization server's keys with.
#[expect(
    deprecated,
    reason = "rustls deprecates ring for lacking post-quantum key exchange; aws-lc-rs has it but needs a C toolchain in every wheel build"
)]
pub(crate) fn ring_provider() -> Arc<CryptoProvider> {
    Arc::new(tokio_rustls::rustls::crypto::ring::default_provider())
}
