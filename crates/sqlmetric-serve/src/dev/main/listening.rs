//! `listening`: where `sqlmetric serve` may listen.

use std::net::SocketAddr;

use crate::dev::errors::ServeError;
use crate::dev::models::{Listening, TlsIdentity};

/// Listening on `address`, encrypting every connection with `tls` when given; refused when `address` is not a loopback address and `tls` is not given, since clients send their tokens as passwords.
pub fn listening(address: SocketAddr, tls: Option<TlsIdentity>) -> Result<Listening, ServeError> {
    if tls.is_none() && !address.ip().is_loopback() {
        return Err(ServeError::Unencrypted(address));
    }
    Ok(Listening {
        address,
        tls: tls.map(|identity| identity.0),
    })
}
