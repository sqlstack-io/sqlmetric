//! `listening`: where `sqlmetric serve` may listen.

use std::net::SocketAddr;

use crate::dev::errors::ServeError;
use crate::dev::models::{Listening, TlsIdentity};

/// Answering MCP over HTTP on `http`, encrypting every connection with `tls` when given; refused when `http` is not a loopback address and `tls` is not given, since clients send their tokens over it.
pub fn listening(http: SocketAddr, tls: Option<TlsIdentity>) -> Result<Listening, ServeError> {
    if tls.is_none() && !http.ip().is_loopback() {
        return Err(ServeError::Unencrypted(http));
    }
    Ok(Listening {
        http,
        tls: tls.map(|identity| identity.http),
    })
}
