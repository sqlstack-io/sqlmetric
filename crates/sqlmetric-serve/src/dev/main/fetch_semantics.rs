//! `fetch_semantics`: read the project a SQLBuild server publishes.

use std::path::Path;

use crate::dev::_helpers::connected::fetched::fetched;
use crate::dev::_helpers::connected::https_client::https_client;
use crate::dev::constants::SEMANTICS_DOCUMENT;
use crate::dev::errors::ServeError;
use crate::dev::models::{FetchedProject, SemanticSource};

/// The project `source` returns now, the semantic document its target's current snapshot published, with the ETag it names it by; fails, saying why without the key, when it cannot be read is no SQLBuild semantic document, or defines no semantic view.
pub async fn fetch_semantics(source: &SemanticSource) -> Result<FetchedProject, ServeError> {
    let failed = |reason: String| ServeError::Semantics {
        url: source.url.clone(),
        reason,
    };
    let client = https_client().map_err(failed)?;
    let Some((etag, text)) = fetched(&client, source, None).await.map_err(failed)? else {
        return Err(failed("the server answered 304 to a first read".to_owned()));
    };
    let loaded = sqlmetric::read_sqlbuild(&text, Path::new(SEMANTICS_DOCUMENT))
        .map_err(|error| failed(error.to_string()))?;
    if loaded.project.views.is_empty() {
        return Err(failed("the project has no semantic view".to_owned()));
    }
    Ok(FetchedProject { etag, loaded })
}
