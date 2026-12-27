//! The HTTP routes of `sqlmetric serve`: MCP at `/mcp` for callers signed in by bearer token, and the OAuth protected resource metadata, which anyone may read.

use std::convert::Infallible;
use std::sync::Arc;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use hyper::{Method, Request, Response, StatusCode, Uri};
use serde_json::{Value, json};
use sqlmetric::context::types::QueryContext;

use crate::dev::_helpers::mcp::access_tokens::{AccessTokens, Refusal};
use crate::dev::_helpers::mcp::jsonrpc::{answered, failed};
use crate::dev::_helpers::postgres::sign_in::SignIn;
use crate::dev::constants::{
    BEARER_SCHEME, JWT_DOTS, KEYS_UNREADABLE, MAX_BODY_BYTES, MCP_PATH, NO_TOKEN, PARSE_ERROR,
    PROTECTED_RESOURCE_PATH, UNKNOWN_TOKEN,
};
use crate::dev::models::{ContextCatalogs, Generation, HttpCaller};
use crate::dev::models::{SignedInCaller, ViewCatalog};
use sqlmetric::ir::models::SemanticProject;

/// What the HTTP surface signs callers in with and answers them from: the callers of the tokens file and the catalogs built for access tokens' contexts, in the generation `sign_in` holds now; and OAuth access tokens, when the tokens file has an `[oauth]` table.
#[derive(Debug)]
pub(crate) struct HttpService {
    pub(crate) sign_in: Arc<SignIn>,
    pub(crate) access_tokens: Option<AccessTokens>,
}

/// The response to `request`: the protected resource metadata for a GET of its path, MCP's answer for a POST to `/mcp` by a signed-in caller, 405 for another method there, and 404 elsewhere.
pub(crate) async fn routed(
    service: Arc<HttpService>,
    request: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let (method, path): (Method, String) =
        (request.method().clone(), request.uri().path().to_owned());
    let metadata_path: bool = path == PROTECTED_RESOURCE_PATH
        || path
            .strip_prefix(PROTECTED_RESOURCE_PATH)
            .is_some_and(|rest| rest.starts_with('/'));
    Ok(match (&method, path.as_str()) {
        (&Method::GET, _) if metadata_path => match &service.access_tokens {
            Some(tokens) => json_response(
                StatusCode::OK,
                &json!({
                    "resource": tokens.oauth.resource,
                    "authorization_servers": [tokens.oauth.issuer],
                    "bearer_methods_supported": ["header"],
                }),
            ),
            None => status_response(StatusCode::NOT_FOUND),
        },
        (&Method::POST, MCP_PATH) => mcp_response(&service, request).await,
        (_, MCP_PATH) => {
            let mut response: Response<Full<Bytes>> =
                status_response(StatusCode::METHOD_NOT_ALLOWED);
            response
                .headers_mut()
                .insert(ALLOW, hyper::header::HeaderValue::from_static("POST"));
            response
        }
        _ => status_response(StatusCode::NOT_FOUND),
    })
}

/// MCP's answer to the JSON-RPC message `request` posts, for the caller its bearer token signs in: 401 with a challenge when it signs no one in, 413 for a body past `MAX_BODY_BYTES`, 400 for one that is no JSON, 202 for a notification.
async fn mcp_response(service: &HttpService, request: Request<Incoming>) -> Response<Full<Bytes>> {
    let caller: HttpCaller = match signed_in(service, request.headers()).await {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    let Ok(collected) = Limited::new(request.into_body(), MAX_BODY_BYTES)
        .collect()
        .await
    else {
        return status_response(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let message: Value = match serde_json::from_slice::<Value>(&collected.to_bytes()) {
        Ok(message) => message,
        Err(_unparsed) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &failed(&Value::Null, PARSE_ERROR, "the body is no JSON"),
            );
        }
    };
    match answered(&message, (&caller, caller.project.as_ref())).await {
        Some(answer) => json_response(StatusCode::OK, &answer),
        None => status_response(StatusCode::ACCEPTED),
    }
}

/// The caller the bearer token in `headers` signs in: a caller of the tokens file whose token it is, else, when OAuth is set up and it reads as a JWT, the caller its claims name, reading the views of its claims' context. Refused with 401 and a challenge pointing to the protected resource metadata, or 503 when the issuer's keys cannot be fetched.
async fn signed_in(
    service: &HttpService,
    headers: &HeaderMap,
) -> Result<HttpCaller, Response<Full<Bytes>>> {
    let header: Option<&str> = match headers.get(AUTHORIZATION).map(HeaderValue::to_str) {
        Some(Ok(value)) => Some(value),
        Some(Err(_)) | None => None,
    };
    let token: Option<&str> = header
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case(BEARER_SCHEME))
        .map(|(_, token)| token.trim())
        .filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Err(challenge(service, None, NO_TOKEN));
    };
    let generation: Arc<Generation> = service.sign_in.current();
    let project: Arc<SemanticProject> = Arc::clone(&generation.catalogs.project);
    if let Some(SignedInCaller { catalog, .. }) = generation.caller(token) {
        return Ok(HttpCaller {
            catalog: catalog.clone(),
            project,
        });
    }
    let Some(tokens) = service
        .access_tokens
        .as_ref()
        .filter(|_| token.matches('.').count() == JWT_DOTS)
    else {
        return Err(challenge(service, Some("invalid_token"), UNKNOWN_TOKEN));
    };
    let context: QueryContext = match tokens.caller(token).await {
        Ok((_name, context)) => context,
        Err(Refusal::Invalid(reason)) => {
            return Err(challenge(service, Some("invalid_token"), &reason));
        }
        Err(Refusal::KeysUnreadable) => {
            return Err(json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({ "error": KEYS_UNREADABLE }),
            ));
        }
    };
    let catalogs: Arc<ContextCatalogs> = Arc::clone(&generation.catalogs);
    let built = tokio::task::spawn_blocking(move || catalogs.catalog(&context)).await;
    let catalog: ViewCatalog = match built {
        Ok(Ok(catalog)) => catalog,
        Ok(Err(reason)) => {
            return Err(json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({ "error": reason }),
            ));
        }
        Err(_panicked) => return Err(status_response(StatusCode::INTERNAL_SERVER_ERROR)),
    };
    Ok(HttpCaller { catalog, project })
}

/// 401 for a request whose bearer token signs no one in, with `WWW-Authenticate` naming the protected resource metadata when OAuth is set up, and `error` and `description` when a token was given.
fn challenge(
    service: &HttpService,
    error: Option<&str>,
    description: &str,
) -> Response<Full<Bytes>> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(tokens) = &service.access_tokens {
        parts.push(format!(
            "resource_metadata=\"{}\"",
            metadata_url(&tokens.oauth.resource)
        ));
    }
    if let Some(error) = error {
        parts.push(format!("error=\"{error}\""));
        parts.push(format!(
            "error_description=\"{}\"",
            description.replace(['"', '\\'], "'")
        ));
    }
    let header: String = match parts.is_empty() {
        true => "Bearer".to_owned(),
        false => format!("Bearer {}", parts.join(", ")),
    };
    let mut response: Response<Full<Bytes>> =
        json_response(StatusCode::UNAUTHORIZED, &json!({ "error": description }));
    if let Ok(value) = hyper::header::HeaderValue::from_str(&header) {
        response.headers_mut().insert(WWW_AUTHENTICATE, value);
    }
    response
}

/// Where the protected resource metadata of `resource` is, as RFC 9728 places it: the well-known path between the resource URL's host and its path.
fn metadata_url(resource: &str) -> String {
    match resource.parse::<Uri>() {
        Ok(uri) => {
            let path: &str = uri.path().trim_end_matches('/');
            format!(
                "{}://{}{PROTECTED_RESOURCE_PATH}{path}",
                uri.scheme_str().unwrap_or("https"),
                uri.authority().map_or("", |authority| authority.as_str())
            )
        }
        Err(_unparsed) => format!("{resource}{PROTECTED_RESOURCE_PATH}"),
    }
}

/// A response of `status` whose body is `body` as JSON.
fn json_response(status: StatusCode, body: &Value) -> Response<Full<Bytes>> {
    let mut response: Response<Full<Bytes>> =
        Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        hyper::header::HeaderValue::from_static("application/json"),
    );
    response
}

/// A response of `status` with no body.
fn status_response(status: StatusCode) -> Response<Full<Bytes>> {
    let mut response: Response<Full<Bytes>> = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = status;
    response
}
