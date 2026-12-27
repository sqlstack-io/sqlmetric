//! `tls_identity`: the certificate and key `sqlmetric serve` encrypts connections with.

use std::path::Path;
use std::sync::Arc;

use pgwire::tokio::tokio_rustls::TlsAcceptor;
use pgwire::tokio::tokio_rustls::rustls::ServerConfig;
use pgwire::tokio::tokio_rustls::rustls::crypto::CryptoProvider;
use pgwire::tokio::tokio_rustls::rustls::pki_types::pem::PemObject;
use pgwire::tokio::tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

use crate::dev::constants::POSTGRESQL_ALPN;
use crate::dev::errors::ServeError;
use crate::dev::models::TlsIdentity;

/// The TLS identity the PEM certificate chain at `cert`, the server's certificate first, and the PEM private key at `key` form, offering the `postgresql` ALPN protocol so clients negotiating TLS directly connect too; fails when either file cannot be read or the key does not match the certificate.
pub fn tls_identity(cert: &Path, key: &Path) -> Result<TlsIdentity, ServeError> {
    let unusable =
        |file: &Path, reason: String| ServeError::Tls(format!("{}: {reason}", file.display()));
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .map_err(|error| unusable(cert, error.to_string()))?
        .collect::<Result<_, _>>()
        .map_err(|error| unusable(cert, error.to_string()))?;
    if chain.is_empty() {
        return Err(unusable(cert, "it holds no PEM certificate".to_owned()));
    }
    let private: PrivateKeyDer<'static> =
        PrivateKeyDer::from_pem_file(key).map_err(|error| unusable(key, error.to_string()))?;
    let mut config: ServerConfig = ServerConfig::builder_with_provider(ring_provider())
        .with_safe_default_protocol_versions()
        .map_err(|error| ServeError::Tls(error.to_string()))?
        .with_no_client_auth()
        .with_single_cert(chain, private)
        .map_err(|error| ServeError::Tls(error.to_string()))?;
    config.alpn_protocols = vec![POSTGRESQL_ALPN.to_vec()];
    Ok(TlsIdentity(TlsAcceptor::from(Arc::new(config))))
}

/// rustls's *ring* provider, the one pgwire is built with.
#[expect(
    deprecated,
    reason = "rustls deprecates ring for lacking post-quantum key exchange; aws-lc-rs has it but needs a C toolchain in every wheel build"
)]
fn ring_provider() -> Arc<CryptoProvider> {
    Arc::new(pgwire::tokio::tokio_rustls::rustls::crypto::ring::default_provider())
}
