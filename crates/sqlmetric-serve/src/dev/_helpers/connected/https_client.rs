//! `https_client`: the HTTP client `sqlmetric serve` reads other servers with.

use http_body_util::Empty;
use hyper::body::Bytes;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

use crate::dev::_helpers::postgres::ring_provider::ring_provider;

/// A client reading `https` URLs over TLS checked against the web's root certificates, and `http` URLs in clear.
pub(crate) fn https_client() -> Result<Client<HttpsConnector<HttpConnector>, Empty<Bytes>>, String>
{
    let connector: HttpsConnector<HttpConnector> = hyper_rustls::HttpsConnectorBuilder::new()
        .with_provider_and_webpki_roots(ring_provider())
        .map_err(|error| error.to_string())?
        .https_or_http()
        .enable_http1()
        .build();
    Ok(Client::builder(TokioExecutor::new()).build(connector))
}
