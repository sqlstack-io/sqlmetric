//! `fetched`: one read of a SQLBuild server's semantic document.

use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Bytes;
use hyper::header::{AUTHORIZATION, ETAG, HeaderValue, IF_NONE_MATCH};
use hyper::{Request, StatusCode, Uri};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use tokio::time::timeout;

use crate::dev::constants::{BEARER_SCHEME, MAX_SEMANTICS_BYTES, SEMANTICS_FETCH_TIMEOUT};
use crate::dev::models::SemanticSource;

/// The semantic document `source` returns now, with the ETag it names it by, read through `client` with the source's key; none when the server answers 304 because it still names `held`. Fails, saying why without the key, when the server cannot be reached within `SEMANTICS_FETCH_TIMEOUT`, answers another status, names no ETag or returns more than `MAX_SEMANTICS_BYTES` or text that is not UTF-8.
pub(crate) async fn fetched(
    client: &Client<HttpsConnector<HttpConnector>, Empty<Bytes>>,
    source: &SemanticSource,
    held: Option<&str>,
) -> Result<Option<(String, String)>, String> {
    let uri: Uri = source
        .url
        .parse::<Uri>()
        .map_err(|error| error.to_string())?;
    let bearer = HeaderValue::from_str(&format!("{BEARER_SCHEME} {}", source.key))
        .map_err(|_| "the key cannot be sent in a header".to_owned())?;
    let mut request = Request::get(uri).header(AUTHORIZATION, bearer);
    if let Some(held) = held {
        request = request.header(IF_NONE_MATCH, held);
    }
    let request = request
        .body(Empty::<Bytes>::new())
        .map_err(|error| error.to_string())?;
    let read = async {
        let response = client
            .request(request)
            .await
            .map_err(|error| error.to_string())?;
        if response.status() == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(format!("the server answered {}", response.status()));
        }
        let etag: String = match response.headers().get(ETAG).map(HeaderValue::to_str) {
            Some(Ok(etag)) => etag.to_owned(),
            Some(Err(_)) | None => return Err("the server named no ETag".to_owned()),
        };
        let body: Bytes = Limited::new(response.into_body(), MAX_SEMANTICS_BYTES)
            .collect()
            .await
            .map(|body| body.to_bytes())
            .map_err(|error| error.to_string())?;
        let text: String =
            String::from_utf8(body.to_vec()).map_err(|_| "the document is not UTF-8".to_owned())?;
        Ok(Some((etag, text)))
    };
    timeout(SEMANTICS_FETCH_TIMEOUT, read)
        .await
        .map_err(|_| "the read timed out".to_owned())?
}
