//! `semantic_source`: where a connected server reads its project.

use hyper::Uri;

use crate::dev::_helpers::connected::https_client::reachable_safely;
use crate::dev::constants::{SEMANTIC_DOCUMENT_KIND, SEMANTIC_SOURCE_NAME_CHARACTERS, SERVER_FLAG};
use crate::dev::errors::ServeError;
use crate::dev::models::SemanticSource;

/// The route of the SQLBuild server at `server` returning the semantic document `target`'s current snapshot published at `location`, read with `key`. Refused, so the key never crosses the network in clear, and naming the flag rather than the URL, which may hold a password, unless `server` is an `https` URL, or an `http` one to a loopback address, naming no user or password and no query or fragment; and unless `location` and `target` hold only letters, digits, `_`, `.` and `-`, and more than dots, so each stays one path segment no router reads as `.` or `..`.
pub fn semantic_source(
    server: &str,
    (location, target): (&str, &str),
    key: String,
) -> Result<SemanticSource, ServeError> {
    let refused = |reason: &str| ServeError::Semantics {
        url: SERVER_FLAG.to_owned(),
        reason: reason.to_owned(),
    };
    let more_than_a_server: bool = match server.parse::<Uri>() {
        Ok(uri) => {
            uri.authority()
                .is_some_and(|authority| authority.as_str().contains('@'))
                || uri.query().is_some()
                || server.contains('#')
        }
        Err(_) => true,
    };
    if more_than_a_server || !reachable_safely(server) {
        return Err(refused(
            "the server must be an https URL, or an http one to a loopback address, naming no user or password and no query",
        ));
    }
    for (flag, segment) in [("--location", location), ("--sqb-target", target)] {
        if segment.chars().all(|each| each == '.')
            || !segment.chars().all(|each| {
                each.is_ascii_alphanumeric() || SEMANTIC_SOURCE_NAME_CHARACTERS.contains(each)
            })
        {
            return Err(refused(&format!(
                "{flag} must hold only letters, digits, '_', '.' and '-', and more than dots"
            )));
        }
    }
    Ok(SemanticSource {
        url: format!(
            "{}/api/control/locations/{location}/targets/{target}/snapshot-documents/{SEMANTIC_DOCUMENT_KIND}",
            server.trim_end_matches('/')
        ),
        key,
    })
}
