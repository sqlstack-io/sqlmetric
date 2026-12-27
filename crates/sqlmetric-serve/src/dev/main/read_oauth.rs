//! `read_oauth`: the OAuth settings a tokens file gives.

use std::path::Path;

use hyper::Uri;

use crate::dev::_helpers::postgres::tokens::redacted;
use crate::dev::constants::CONTEXT_KEY;
use crate::dev::constants::{
    DEFAULT_NAME_CLAIM, ISSUER_KEY, JWKS_URI_KEY, LOCALHOST, NAME_CLAIM_KEY, OAUTH_TABLE,
    RESOURCE_KEY,
};
use crate::dev::errors::ServeError;
use crate::dev::models::OAuth;

/// The `[oauth]` table of the TOML tokens file at `path`, none when it has none: its `issuer`, `resource` and `jwks_uri`, each text, the last two `https` URLs or `http` ones to a loopback address; its `name_claim`, `sub` when left out; and its `context` table, each context key with the claim it is read from. Fails when the file cannot be read, a key is missing, empty, of another type or unknown, or a URL is neither, without quoting the file.
pub fn read_oauth(path: &Path) -> Result<Option<OAuth>, ServeError> {
    let invalid = |reason: String| ServeError::Tokens {
        path: path.display().to_string(),
        reason,
    };
    let text: String = std::fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
    let file: toml::Table =
        toml::from_str(&text).map_err(|error| invalid(redacted(error.message())))?;
    let Some(table) = file.get(OAUTH_TABLE) else {
        return Ok(None);
    };
    let toml::Value::Table(table) = table else {
        return Err(invalid(format!("[{OAUTH_TABLE}] is not a table")));
    };
    let known: [&str; 5] = [
        ISSUER_KEY,
        RESOURCE_KEY,
        JWKS_URI_KEY,
        NAME_CLAIM_KEY,
        CONTEXT_KEY,
    ];
    if let Some(unknown) = table.keys().find(|key| !known.contains(&key.as_str())) {
        return Err(invalid(format!(
            "[{OAUTH_TABLE}] has the key {unknown}, which is none of {}",
            known.join(", ")
        )));
    }
    let text_value = |key: &str| -> Result<Option<String>, ServeError> {
        match table.get(key) {
            None => Ok(None),
            Some(toml::Value::String(value)) if !value.is_empty() => Ok(Some(value.clone())),
            Some(_) => Err(invalid(format!(
                "[{OAUTH_TABLE}] {key} is not a non-empty string"
            ))),
        }
    };
    let required = |key: &str| -> Result<String, ServeError> {
        text_value(key)?.ok_or_else(|| invalid(format!("[{OAUTH_TABLE}] has no {key}")))
    };
    let issuer: String = required(ISSUER_KEY)?;
    let resource: String = required(RESOURCE_KEY)?;
    let jwks_uri: String = required(JWKS_URI_KEY)?;
    for (key, url) in [(RESOURCE_KEY, &resource), (JWKS_URI_KEY, &jwks_uri)] {
        if !reachable_safely(url) {
            return Err(invalid(format!(
                "[{OAUTH_TABLE}] {key} is not an https URL, or an http one to a loopback address"
            )));
        }
    }
    let name_claim: String =
        text_value(NAME_CLAIM_KEY)?.unwrap_or_else(|| DEFAULT_NAME_CLAIM.to_owned());
    let context_claims: Vec<(String, String)> = match table.get(CONTEXT_KEY) {
        None => Vec::new(),
        Some(toml::Value::Table(claims)) => {
            let mut read: Vec<(String, String)> = Vec::with_capacity(claims.len());
            for (key, claim) in claims {
                let toml::Value::String(claim) = claim else {
                    return Err(invalid(format!(
                        "[{OAUTH_TABLE}.{CONTEXT_KEY}] {key} does not name a claim"
                    )));
                };
                read.push((key.clone(), claim.clone()));
            }
            read
        }
        Some(_) => {
            return Err(invalid(format!(
                "[{OAUTH_TABLE}] {CONTEXT_KEY} is not a table"
            )));
        }
    };
    Ok(Some(OAuth {
        issuer,
        resource,
        jwks_uri,
        name_claim,
        context_claims,
    }))
}

/// Whether `url` is an `https` URL with a host, or an `http` one to a loopback address, such as an authorization server run beside the server in a test.
fn reachable_safely(url: &str) -> bool {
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
