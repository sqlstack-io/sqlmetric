//! The HTTP routes of `sqlmetric dev` and `sqlmetric serve`: MCP at `/mcp`, for anyone on this machine under dev and for callers signed in by bearer token under serve, and serve's OAuth protected resource metadata, which anyone may read.

use std::convert::Infallible;
use std::sync::Arc;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{
    ALLOW, AUTHORIZATION, CONTENT_TYPE, HOST, HeaderMap, HeaderValue, ORIGIN, WWW_AUTHENTICATE,
};
use hyper::{Method, Request, Response, StatusCode, Uri};
use serde_json::{Value, json};
use sqlmetric::context::types::QueryContext;

use crate::dev::_helpers::mcp::access_tokens::{AccessTokens, Refusal};
use crate::dev::_helpers::mcp::jsonrpc::{answered, failed};
use crate::dev::_helpers::signing::sign_in::SignIn;
use crate::dev::constants::{
    BEARER_SCHEME, JWT_DOTS, KEYS_UNREADABLE, LOOPBACK_HOSTS, MAX_BODY_BYTES, MCP_PATH, NO_TOKEN,
    NOT_LOOPBACK, PARSE_ERROR, PROTECTED_RESOURCE_PATH, UNKNOWN_TOKEN,
};
use crate::dev::models::{ContextCatalogs, Generation, HttpCaller};
use crate::dev::models::{SignedInCaller, ViewCatalog};
use sqlmetric::ir::models::SemanticProject;

/// Whom the HTTP surface answers, and from what.
#[derive(Debug)]
pub(crate) enum HttpService {
    /// `sqlmetric dev`: every request whose `Host`, and `Origin` when there is one, are loopback names is answered for `caller`, signing nobody in.
    Local(HttpCaller),
    /// `sqlmetric serve`: the callers of the tokens file and the catalogs built for access tokens' contexts, in the generation `sign_in` holds now, and OAuth access tokens, when the tokens file has an `[oauth]` table.
    SignedIn {
        sign_in: Arc<SignIn>,
        access_tokens: Option<AccessTokens>,
    },
}

impl HttpService {
    /// The OAuth access tokens callers sign in with, when there are any.
    fn access_tokens(&self) -> Option<&AccessTokens> {
        match self {
            Self::Local(_) => None,
            Self::SignedIn { access_tokens, .. } => access_tokens.as_ref(),
        }
    }
}

/// The response to `request`: under dev, 403 when its `Host` or `Origin` is not a loopback name; the protected resource metadata for a GET of its path, MCP's answer for a POST to `/mcp` by a caller dev answers or serve signs in, 405 for another method there, and 404 elsewhere.
pub(crate) async fn routed(
    service: Arc<HttpService>,
    request: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    if matches!(*service, HttpService::Local(_)) && !local_request(request.headers()) {
        return Ok(json_response(
            StatusCode::FORBIDDEN,
            &json!({ "error": NOT_LOOPBACK }),
        ));
    }
    let (method, path): (Method, String) =
        (request.method().clone(), request.uri().path().to_owned());
    let metadata_path: bool = path == PROTECTED_RESOURCE_PATH
        || path
            .strip_prefix(PROTECTED_RESOURCE_PATH)
            .is_some_and(|rest| rest.starts_with('/'));
    Ok(match (&method, path.as_str()) {
        (&Method::GET, _) if metadata_path => match service.access_tokens() {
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

/// MCP's answer to the JSON-RPC message `request` posts, for dev's caller or the caller its bearer token signs in: 401 with a challenge when it signs no one in, 413 for a body past `MAX_BODY_BYTES`, 400 for one that is no JSON, 202 for a notification.
async fn mcp_response(service: &HttpService, request: Request<Incoming>) -> Response<Full<Bytes>> {
    let caller: HttpCaller = match service {
        HttpService::Local(caller) => caller.clone(),
        HttpService::SignedIn {
            sign_in,
            access_tokens,
        } => match signed_in((sign_in, access_tokens.as_ref()), request.headers()).await {
            Ok(caller) => caller,
            Err(refused) => return refused,
        },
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
    (sign_in, access_tokens): (&SignIn, Option<&AccessTokens>),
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
        return Err(challenge(access_tokens, None, NO_TOKEN));
    };
    let generation: Arc<Generation> = sign_in.current();
    let project: Arc<SemanticProject> = Arc::clone(&generation.catalogs.project);
    if let Some(SignedInCaller { catalog, .. }) = generation.caller(token) {
        return Ok(HttpCaller {
            catalog: catalog.clone(),
            project,
        });
    }
    let Some(tokens) = access_tokens.filter(|_| token.matches('.').count() == JWT_DOTS) else {
        return Err(challenge(
            access_tokens,
            Some("invalid_token"),
            UNKNOWN_TOKEN,
        ));
    };
    let context: QueryContext = match tokens.caller(token).await {
        Ok((_name, context)) => context,
        Err(Refusal::Invalid(reason)) => {
            return Err(challenge(access_tokens, Some("invalid_token"), &reason));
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
    access_tokens: Option<&AccessTokens>,
    error: Option<&str>,
    description: &str,
) -> Response<Full<Bytes>> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(tokens) = access_tokens {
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

/// Whether `headers` name a loopback host in `Host`, with or without a port, and either no `Origin` or one whose host is a loopback name, so a page a browser loads from elsewhere, or a name that resolves to this machine by DNS rebinding, cannot reach dev.
fn local_request(headers: &HeaderMap) -> bool {
    let local_host = |authority: &str| -> bool {
        let host: &str = match authority.strip_prefix('[') {
            Some(_) => authority
                .find(']')
                .map_or(authority, |end| &authority[..=end]),
            None => authority.split(':').next().unwrap_or(authority),
        };
        LOOPBACK_HOSTS
            .iter()
            .any(|loopback| host.eq_ignore_ascii_case(loopback))
    };
    let host_local: bool = match headers.get(HOST).map(HeaderValue::to_str) {
        Some(Ok(host)) => local_host(host),
        Some(Err(_unreadable)) | None => false,
    };
    let origin_local: bool = match headers.get(ORIGIN).map(HeaderValue::to_str) {
        None => true,
        Some(Ok(origin)) => origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"))
            .is_some_and(|authority| !authority.contains('/') && local_host(authority)),
        Some(Err(_unreadable)) => false,
    };
    host_local && origin_local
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
