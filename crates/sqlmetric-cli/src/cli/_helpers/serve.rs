//! `sqlmetric serve`: serve the semantic views to clients that sign in with a token.

use std::fs::File;
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::project::models::LoadedProject;
use sqlmetric_serve::cache::errors::CacheError;
use sqlmetric_serve::cache::models::ResultCache;
use sqlmetric_serve::dev::constants::{MCP_PATH, OAUTH_WITHOUT_HTTP};
use sqlmetric_serve::dev::errors::ServeError;
use sqlmetric_serve::dev::models::OAuth;
use sqlmetric_serve::dev::models::{Caller, Listening, ServeSession, TlsIdentity};

use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::dev::{
    caching_line, left_out_warnings, opened_query_log, plural_views, requested_cache,
};
use crate::cli::_helpers::output::emit;
use crate::cli::_helpers::query::read_only;
use crate::cli::constants::{EXECUTION_FAILURE, PROJECT_INVALID, USAGE_ERROR};
use crate::cli::models::ServeArgs;

/// Serves the project's semantic views at `--listen` until the process stops, signing each client in with its token as its password and answering it with its caller's views; names each caller and its views on stdout, never its token or hash, and what it leaves out on stderr. Fails when the project, the tokens file, the TLS identity, the address or the warehouse is unusable, and refuses an address other machines reach without TLS.
pub(crate) fn serve_command(
    loaded: &LoadedProject,
    arguments: &ServeArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let problems: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    emit(stderr, &sqlmetric::render_diagnostics(&problems));
    if problems
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return ExitCode::from(PROJECT_INVALID);
    }
    let failed = |stderr: &mut dyn Write, error: &dyn std::fmt::Display, code: u8| {
        emit(stderr, &format!("error: {error}\n"));
        ExitCode::from(code)
    };
    let listening: Listening = match served_address(arguments) {
        Ok(listening) => listening,
        Err(error) => return failed(stderr, &error, USAGE_ERROR),
    };
    let callers: Vec<Caller> = match sqlmetric_serve::read_tokens(&arguments.tokens) {
        Ok(callers) => callers,
        Err(error) => return failed(stderr, &error, USAGE_ERROR),
    };
    let oauth: Option<OAuth> = match sqlmetric_serve::read_oauth(&arguments.tokens) {
        Ok(oauth) => oauth,
        Err(error) => return failed(stderr, &error, USAGE_ERROR),
    };
    if oauth.is_some() && arguments.http.is_none() {
        let refused: ServeError = ServeError::Tokens {
            path: arguments.tokens.display().to_string(),
            reason: OAUTH_WITHOUT_HTTP.to_owned(),
        };
        return failed(stderr, &refused, USAGE_ERROR);
    }
    let connection: duckdb::Connection = match read_only(&arguments.served.target) {
        Ok(connection) => connection,
        Err(message) => return failed(stderr, &message, EXECUTION_FAILURE),
    };
    let cache: Option<Arc<ResultCache>> = match requested_cache(&arguments.served) {
        Ok(cache) => cache,
        Err(error) => {
            let reason: String = format!("cannot use the result cache: {error}");
            return failed(stderr, &reason, EXECUTION_FAILURE);
        }
    };
    let query_log: Option<File> = match opened_query_log(&arguments.served) {
        Ok(query_log) => query_log,
        Err(error) => {
            let reason: String = format!("cannot open the query log: {error}");
            return failed(stderr, &reason, EXECUTION_FAILURE);
        }
    };
    let typed: SemanticProject = with_column_types(&loaded.project, &connection);
    let session: ServeSession = match sqlmetric_serve::serve_session(
        &typed,
        (&arguments.served.target, &connection),
        &callers,
        cache.clone(),
    ) {
        Ok(session) => session,
        Err(error) => {
            if let ServeError::NoCallerViews { omitted } = &error {
                emit(stderr, &left_out_warnings(omitted));
            }
            return failed(stderr, &error, EXECUTION_FAILURE);
        }
    };
    drop(connection);
    emit(stderr, &left_out_warnings(&session.omitted));
    let encryption: &str = if arguments.tls_cert.is_some() {
        "over TLS only"
    } else {
        "without TLS"
    };
    emit(
        stdout,
        &format!(
            "Starting on {} {encryption}, signing in {} by token:\n",
            arguments.listen,
            plural_callers(session.views.len())
        ),
    );
    for (caller, views) in &session.views {
        emit(
            stdout,
            &format!(
                "  {caller}: {}: {}\n",
                plural_views(views.len()),
                views.join(", ")
            ),
        );
    }
    if let Some(http) = arguments.http {
        let scheme: &str = if arguments.tls_cert.is_some() {
            "https"
        } else {
            "http"
        };
        emit(
            stdout,
            &format!("Answering MCP clients at {scheme}://{http}{MCP_PATH}\n"),
        );
    }
    if let Some(oauth) = &oauth {
        emit(
            stdout,
            &format!(
                "Signing MCP clients in with access tokens from {} for {}\n",
                oauth.issuer, oauth.resource
            ),
        );
    }
    emit(stdout, &caching_line(cache.as_deref()));
    if let Some(path) = &arguments.served.log_queries {
        emit(
            stdout,
            &format!(
                "Logging each statement clients send to {}\n",
                path.display()
            ),
        );
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return failed(stderr, &error, EXECUTION_FAILURE),
    };
    let report =
        |problem: &CacheError| emit(stderr, &format!("warning: result cache: {problem}\n"));
    let served = runtime.block_on(sqlmetric_serve::serve_signed_in(
        session,
        (listening, query_log),
        oauth,
        report,
    ));
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => failed(stderr, &error, EXECUTION_FAILURE),
    }
}

/// Where `arguments` ask to listen, with the TLS identity `--tls-cert` and `--tls-key` name; refused before anything else is read when the address is not a loopback address and no identity is given.
fn served_address(arguments: &ServeArgs) -> Result<Listening, ServeError> {
    let tls: Option<TlsIdentity> = match (&arguments.tls_cert, &arguments.tls_key) {
        (Some(cert), Some(key)) => Some(sqlmetric_serve::tls_identity(cert, key)?),
        _ => None,
    };
    sqlmetric_serve::listening((arguments.listen, arguments.http), tls)
}

/// `1 caller`, `3 callers`.
fn plural_callers(count: usize) -> String {
    if count == 1 {
        "1 caller".to_owned()
    } else {
        format!("{count} callers")
    }
}
