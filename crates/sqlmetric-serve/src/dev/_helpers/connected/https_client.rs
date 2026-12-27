//! `https_client`: the HTTP client `sqlmetric serve` reads other servers with, and which servers it may send a credential to.

use http_body_util::Empty;
use hyper::body::Bytes;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

use crate::dev::_helpers::postgres::ring_provider::ring_provider;
use crate::dev::constants::LOCALHOST;
use hyper::Uri;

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

/// Whether `url` is an `https` URL with a host, or an `http` one to a loopback address, such as a server run beside this one in a test.
pub(crate) fn reachable_safely(url: &str) -> bool {
    let Ok(uri) = url.parse::<Uri>() else {
        return false;
    };
    match (uri.scheme_str(), uri.host()) {
        (Some("https"), Some(_)) => true,
        (Some("http"), Some(host)) => {
            host == LOCALHOST
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
        }
        _ => false,
    }
}
