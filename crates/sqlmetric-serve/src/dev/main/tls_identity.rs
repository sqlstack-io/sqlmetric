//! `tls_identity`: the certificate and key `sqlmetric serve` encrypts connections with.

use std::path::Path;
use std::sync::Arc;

use pgwire::tokio::tokio_rustls::TlsAcceptor;
use pgwire::tokio::tokio_rustls::rustls::ServerConfig;
use pgwire::tokio::tokio_rustls::rustls::pki_types::pem::PemObject;
use pgwire::tokio::tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

use crate::dev::_helpers::postgres::ring_provider::ring_provider;
use crate::dev::constants::{HTTP_ALPN, POSTGRESQL_ALPN};
use crate::dev::errors::ServeError;
use crate::dev::models::TlsIdentity;

/// The TLS identity the PEM certificate chain at `cert`, the server's certificate first, and the PEM private key at `key` form, one for the Postgres wire protocol, offering the `postgresql` ALPN protocol so clients negotiating TLS directly connect too, and one for HTTP/1.1; fails when either file cannot be read or the key does not match the certificate.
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
    let acceptor = |alpn: &[u8]| -> Result<TlsAcceptor, ServeError> {
        let mut config: ServerConfig = ServerConfig::builder_with_provider(ring_provider())
            .with_safe_default_protocol_versions()
            .map_err(|error| ServeError::Tls(error.to_string()))?
            .with_no_client_auth()
            .with_single_cert(chain.clone(), private.clone_key())
            .map_err(|error| ServeError::Tls(error.to_string()))?;
        config.alpn_protocols = vec![alpn.to_vec()];
        Ok(TlsAcceptor::from(Arc::new(config)))
    };
    Ok(TlsIdentity {
        postgres: acceptor(POSTGRESQL_ALPN)?,
        http: acceptor(HTTP_ALPN)?,
    })
}
