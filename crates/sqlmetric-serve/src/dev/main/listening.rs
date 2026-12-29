//! `listening`: where `sqlmetric serve` may listen.

use std::net::SocketAddr;

use crate::dev::errors::ServeError;
use crate::dev::models::{Listening, TlsIdentity};

/// Listening on `address` for the Postgres wire protocol when given, and on `http` for MCP over HTTP when given, encrypting every connection with `tls` when given; refused when either address is not a loopback address and `tls` is not given, since clients send their tokens over both.
pub fn listening(
    (address, http): (Option<SocketAddr>, Option<SocketAddr>),
    tls: Option<TlsIdentity>,
) -> Result<Listening, ServeError> {
    if let Some(open) = [address, http]
        .into_iter()
        .flatten()
        .find(|address| tls.is_none() && !address.ip().is_loopback())
    {
        return Err(ServeError::Unencrypted(open));
    }
    let (postgres, http_tls) = match tls {
        Some(identity) => (Some(identity.postgres), Some(identity.http)),
        None => (None, None),
    };
    Ok(Listening {
        address,
        tls: postgres,
        http: http.map(|http| (http, http_tls)),
    })
}
