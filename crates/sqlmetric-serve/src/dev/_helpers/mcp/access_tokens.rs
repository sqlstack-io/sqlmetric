//! Signing callers in by OAuth access token: a JWT the configured issuer signed with one of the keys it publishes, for this server, current, and carrying the claims that name its caller and give its context.

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use http_body_util::{BodyExt, Empty, Limited};
use hyper::Uri;
use hyper::body::Bytes;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::{AlgorithmParameters, EllipticCurve, Jwk, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde_json::{Map, Value};
use sqlmetric::context::models::ContextValue;
use sqlmetric::context::types::QueryContext;
use tokio::time::timeout;

use crate::dev::_helpers::postgres::ring_provider::ring_provider;
use crate::dev::constants::{
    KEYS_FETCH_TIMEOUT, KEYS_REFRESH_INTERVAL, MAX_BODY_BYTES, REQUIRED_CLAIMS,
    TOKEN_LEEWAY_SECONDS,
};
use crate::dev::models::{KeySet, OAuth};

/// Why an access token signs no caller in: the token is refused, with a reason that quotes nothing of it, or the issuer's keys cannot be fetched to check it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Invalid(String),
    KeysUnreadable,
}

/// The access tokens `oauth`'s issuer signs, checked with the keys last fetched from its `jwks_uri` through `client`, one fetch at a time, each holding `fetching`.
pub(crate) struct AccessTokens {
    pub(crate) oauth: OAuth,
    keys: tokio::sync::Mutex<KeySet>,
    fetching: tokio::sync::Mutex<()>,
    client: Client<HttpsConnector<HttpConnector>, Empty<Bytes>>,
}

impl std::fmt::Debug for AccessTokens {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AccessTokens")
            .field("oauth", &self.oauth)
            .finish_non_exhaustive()
    }
}

impl AccessTokens {
    /// Access tokens of `oauth`'s issuer, whose keys are fetched when a token first needs them, over TLS checked against the web's root certificates.
    pub(crate) fn new(oauth: OAuth) -> Result<Self, String> {
        let connector: HttpsConnector<HttpConnector> = hyper_rustls::HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(ring_provider())
            .map_err(|error| error.to_string())?
            .https_or_http()
            .enable_http1()
            .build();
        Ok(Self {
            oauth,
            keys: tokio::sync::Mutex::new(KeySet::default()),
            fetching: tokio::sync::Mutex::new(()),
            client: Client::builder(TokioExecutor::new()).build(connector),
        })
    }

    /// The caller `token` signs in, its name and context: refused unless it is a JWT whose header names an algorithm its key, found by its `kid` among the issuer's keys, is for, whose signature that key verifies, whose `iss` is the issuer and whose `aud` holds this server's resource, which has not expired and is valid already, allowing `TOKEN_LEEWAY_SECONDS` either way, and which carries the name claim and each context claim as text, a whole number or a boolean.
    pub(crate) async fn caller(&self, token: &str) -> Result<(String, QueryContext), Refusal> {
        let invalid = |reason: &str| Refusal::Invalid(reason.to_owned());
        let header = decode_header(token)
            .map_err(|_| invalid("the token is not a JWT this server reads"))?;
        let key: Jwk = self.key(header.kid.as_deref()).await?;
        if !key_algorithms(&key).contains(&header.alg) {
            return Err(invalid(
                "the token's algorithm is not one its signing key is for",
            ));
        }
        let decoding: DecodingKey = DecodingKey::from_jwk(&key)
            .map_err(|_| invalid("the token's signing key cannot be read"))?;
        let mut validation: Validation = Validation::new(header.alg);
        validation.algorithms = vec![header.alg];
        validation.set_issuer(&[&self.oauth.issuer]);
        validation.set_audience(&[&self.oauth.resource]);
        validation.leeway = TOKEN_LEEWAY_SECONDS;
        validation.validate_exp = true;
        validation.validate_nbf = true;
        validation.required_spec_claims = REQUIRED_CLAIMS
            .iter()
            .map(|claim| (*claim).to_owned())
            .collect::<HashSet<String>>();
        let claims: Map<String, Value> =
            decode::<Map<String, Value>>(token, &decoding, &validation)
                .map_err(|error| Refusal::Invalid(refused_claims(error.kind())))?
                .claims;
        let name: String = match claims.get(&self.oauth.name_claim) {
            Some(Value::String(name)) if !name.is_empty() => name.clone(),
            _ => {
                return Err(Refusal::Invalid(format!(
                    "the token has no {} claim naming its caller",
                    self.oauth.name_claim
                )));
            }
        };
        let mut context: BTreeMap<String, ContextValue> = BTreeMap::new();
        for (key, claim) in &self.oauth.context_claims {
            let value: ContextValue = match claims.get(claim) {
                Some(Value::String(text)) => ContextValue::Text(text.clone()),
                Some(Value::Bool(flag)) => ContextValue::Boolean(*flag),
                Some(Value::Number(number)) => match number.as_i64() {
                    Some(whole) => ContextValue::Integer(whole),
                    None => return Err(not_contextual(claim)),
                },
                None => {
                    return Err(Refusal::Invalid(format!(
                        "the token has no {claim} claim, which gives its caller's {key}"
                    )));
                }
                Some(_) => return Err(not_contextual(claim)),
            };
            context.insert(key.clone(), value);
        }
        Ok((name, context))
    }

    /// The issuer's signing key `kid` names, or its only one when `kid` is none: from the keys read before, else from keys fetched again when they were fetched more than `KEYS_REFRESH_INTERVAL` ago or never, as when the issuer has rotated its keys. The fetch runs without holding the keys, so tokens of keys read before sign in meanwhile, while a token of a key not read yet waits for it, fetches running one at a time; a fetch that fails or finds no key keeps the keys read before and is answered, until the next fetch, as keys that cannot be read.
    async fn key(&self, kid: Option<&str>) -> Result<Jwk, Refusal> {
        if let Some(key) = signing_key(&self.keys.lock().await.keys, kid) {
            return Ok(key.clone());
        }
        let _fetching = self.fetching.lock().await;
        {
            let mut keys = self.keys.lock().await;
            if let Some(key) = signing_key(&keys.keys, kid) {
                return Ok(key.clone());
            }
            if keys
                .fetched
                .is_some_and(|fetched| fetched.elapsed() < KEYS_REFRESH_INTERVAL)
            {
                return Err(match keys.unreadable {
                    true => Refusal::KeysUnreadable,
                    false => unknown_key(),
                });
            }
            keys.fetched = Some(Instant::now());
        }
        let fetched: Result<Vec<Jwk>, String> = self.fetched_keys().await;
        let mut keys = self.keys.lock().await;
        match fetched {
            Ok(fetched) if !fetched.is_empty() => {
                keys.keys = fetched;
                keys.unreadable = false;
            }
            Ok(_) | Err(_) => {
                keys.unreadable = true;
                return Err(Refusal::KeysUnreadable);
            }
        }
        signing_key(&keys.keys, kid)
            .cloned()
            .ok_or_else(unknown_key)
    }

    /// The keys of the JWKS document at the issuer's `jwks_uri`, each key this server reads; fails, saying why, when it cannot be fetched in `KEYS_FETCH_TIMEOUT` or is no JWKS.
    async fn fetched_keys(&self) -> Result<Vec<Jwk>, String> {
        let uri: Uri = self
            .oauth
            .jwks_uri
            .parse::<Uri>()
            .map_err(|error| error.to_string())?;
        let fetched = async {
            let response = self
                .client
                .get(uri)
                .await
                .map_err(|error| error.to_string())?;
            if !response.status().is_success() {
                return Err(format!("the keys were answered with {}", response.status()));
            }
            Limited::new(response.into_body(), MAX_BODY_BYTES)
                .collect()
                .await
                .map(|body| body.to_bytes())
                .map_err(|error| error.to_string())
        };
        let body: Bytes = timeout(KEYS_FETCH_TIMEOUT, fetched)
            .await
            .map_err(|_| "fetching the keys timed out".to_owned())??;
        let document: Value = serde_json::from_slice(&body).map_err(|error| error.to_string())?;
        let Some(listed) = document.get("keys").and_then(Value::as_array) else {
            return Err("the document has no keys array".to_owned());
        };
        let mut keys: Vec<Jwk> = Vec::with_capacity(listed.len());
        for key in listed {
            if let Ok(key) = serde_json::from_value::<Jwk>(key.clone()) {
                keys.push(key);
            }
        }
        Ok(keys)
    }
}

/// The refusal of a token naming a key none of the issuer's keys read last is.
fn unknown_key() -> Refusal {
    Refusal::Invalid("the token's signing key is none of the issuer's".to_owned())
}

/// The key of `keys` meant for signatures that `kid` names, or the only such key when `kid` is none.
fn signing_key<'keys>(keys: &'keys [Jwk], kid: Option<&str>) -> Option<&'keys Jwk> {
    let mut signing = keys
        .iter()
        .filter(|key| key.common.public_key_use != Some(PublicKeyUse::Encryption));
    match kid {
        Some(kid) => signing.find(|key| key.common.key_id.as_deref() == Some(kid)),
        None => {
            let only: Option<&Jwk> = signing.next();
            match signing.next() {
                Some(_) => None,
                None => only,
            }
        }
    }
}

/// The algorithms `key` verifies signatures of: the one its `alg` names when that suits its type, else each its type is for, an RSA key RS* and PS*, a P-256 or P-384 key ES256 or ES384, an Ed25519 key EdDSA. None for a symmetric key, so a token signed with the bytes of a public key as an HMAC secret is refused, nor for any other key.
fn key_algorithms(key: &Jwk) -> Vec<Algorithm> {
    let by_type: Vec<Algorithm> = match &key.algorithm {
        AlgorithmParameters::RSA(_) => vec![
            Algorithm::RS256,
            Algorithm::RS384,
            Algorithm::RS512,
            Algorithm::PS256,
            Algorithm::PS384,
            Algorithm::PS512,
        ],
        AlgorithmParameters::EllipticCurve(parameters) => match parameters.curve {
            EllipticCurve::P256 => vec![Algorithm::ES256],
            EllipticCurve::P384 => vec![Algorithm::ES384],
            _ => Vec::new(),
        },
        AlgorithmParameters::OctetKeyPair(parameters)
            if parameters.curve == EllipticCurve::Ed25519 =>
        {
            vec![Algorithm::EdDSA]
        }
        _ => Vec::new(),
    };
    match key.common.key_algorithm.map(Algorithm::try_from) {
        None => by_type,
        Some(Ok(named)) if by_type.contains(&named) => vec![named],
        Some(_) => Vec::new(),
    }
}

/// The refusal of a token whose `claim`, which gives a context value, is not text, a whole number or a boolean.
fn not_contextual(claim: &str) -> Refusal {
    Refusal::Invalid(format!(
        "the token's {claim} claim is not text, a whole number or a boolean"
    ))
}

/// Why a token whose claims or signature `kind` refuses signs no one in.
fn refused_claims(kind: &ErrorKind) -> String {
    match kind {
        ErrorKind::ExpiredSignature => "the token has expired".to_owned(),
        ErrorKind::ImmatureSignature => "the token is not valid yet".to_owned(),
        ErrorKind::InvalidIssuer => "the token was not issued by this server's issuer".to_owned(),
        ErrorKind::InvalidAudience => "the token is not for this server".to_owned(),
        ErrorKind::InvalidSignature => "the token's signature does not verify".to_owned(),
        ErrorKind::MissingRequiredClaim(claim) => format!("the token has no {claim} claim"),
        ErrorKind::InvalidAlgorithm => {
            "the token's algorithm is not one its signing key is for".to_owned()
        }
        _ => "the token is not one this server reads".to_owned(),
    }
}
