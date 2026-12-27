//! `follow`: keep what callers sign in to in step with the project a SQLBuild server publishes.

use std::path::Path;
use std::sync::Arc;

use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::project::models::LoadedProject;
use tokio::sync::mpsc::UnboundedSender;

use crate::dev::_helpers::connected::fetched::fetched;
use crate::dev::_helpers::connected::https_client::https_client;
use crate::dev::_helpers::postgres::sign_in::SignIn;
use crate::dev::_helpers::views::generation::generation;
use crate::dev::constants::SEMANTICS_DOCUMENT;
use crate::dev::models::{Following, Generation};

/// Reads `following`'s source every `following.every`, sending back the ETag of the document last served, and when it returns a new document, signs callers in to its views from then on: clients signed in before keep the views they read. A read that fails, or a document that has errors, types no column or leaves every caller without a view, keeps the views served and is read again next time; each is sent to `notes`, as is each change served, for the thread that writes the server's output to report.
pub(crate) async fn follow(
    following: Following,
    (sign_in, notes): (Arc<SignIn>, UnboundedSender<String>),
) {
    let client = match https_client() {
        Ok(client) => client,
        Err(reason) => {
            let _ = notes.send(format!(
                "warning: cannot follow the project at {}: {reason}",
                following.source.url
            ));
            return;
        }
    };
    let following: Arc<Following> = Arc::new(following);
    let mut etag: String = following.etag.clone();
    loop {
        tokio::time::sleep(following.every).await;
        let text: String = match fetched(
            &client,
            &following.source,
            Some(etag.as_str()).filter(|held| !held.is_empty()),
        )
        .await
        {
            Ok(None) => continue,
            Ok(Some((changed, text))) => {
                etag = changed;
                text
            }
            Err(reason) => {
                let _ = notes.send(format!(
                    "warning: cannot read the project from {}: {reason}; serving the views read before",
                    following.source.url
                ));
                continue;
            }
        };
        let current: Arc<Generation> = sign_in.current();
        let rebuilt = {
            let following = Arc::clone(&following);
            tokio::task::spawn_blocking(move || rebuilt(&text, &following, &current)).await
        };
        match rebuilt {
            Ok(Ok((next, views, omitted))) => {
                *match sign_in.served.write() {
                    Ok(held) => held,
                    Err(poisoned) => poisoned.into_inner(),
                } = Arc::new(next);
                let _ = notes.send(format!(
                    "Serving the project of snapshot {etag}: {views} views across its callers"
                ));
                for reason in omitted {
                    let _ = notes.send(format!("warning: left out {reason}"));
                }
            }
            Ok(Err(reason)) => {
                let _ = notes.send(format!(
                    "warning: cannot serve the project of snapshot {etag}: {reason}; serving the views read before"
                ));
                etag = String::new();
            }
            Err(_panicked) => {
                let _ = notes.send(format!(
                    "warning: building the views of snapshot {etag} failed; serving the views read before"
                ));
                etag = String::new();
            }
        }
    }
}

/// The generation of the project in `text`, signing in `following`'s callers to its views typed through a read-only connection to the target `current` reads and answered from its warehouse, with how many views its callers read in all and each view or column left out for a caller; fails, saying why, when the text is no project, the project has errors or no semantic view, or no caller reads any view.
fn rebuilt(
    text: &str,
    following: &Following,
    current: &Generation,
) -> Result<(Generation, usize, Vec<String>), String> {
    let loaded: LoadedProject = sqlmetric::read_sqlbuild(text, Path::new(SEMANTICS_DOCUMENT))
        .map_err(|error| error.to_string())?;
    let problems = sqlmetric::project_diagnostics(&loaded);
    if problems
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return Err(sqlmetric::render_diagnostics(&problems).trim().to_owned());
    }
    let target: &Path = &current.catalogs.target;
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .map_err(|error| error.to_string())?;
    let connection = duckdb::Connection::open_with_flags(target, config)
        .map_err(|_| "the target cannot be opened".to_owned())?;
    if loaded.project.views.is_empty() {
        return Err("the project has no semantic view".to_owned());
    }
    let typed: SemanticProject = (following.retype)(&loaded.project, &connection);
    let (next, views, omitted) = generation(
        &typed,
        (target, &connection),
        &following.callers,
        Arc::clone(&current.catalogs.warehouse),
    )
    .map_err(|error| error.to_string())?;
    Ok((
        next,
        views.iter().map(|(_, listed)| listed.len()).sum(),
        omitted,
    ))
}
