//! `sqlmetric serve`: serve the semantic views to clients that sign in with a token.

use std::cell::RefCell;
use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::project::models::LoadedProject;
use sqlmetric_serve::cache::errors::CacheError;
use sqlmetric_serve::cache::models::ResultCache;
use sqlmetric_serve::dev::constants::{MCP_PATH, OAUTH_WITHOUT_HTTP};
use sqlmetric_serve::dev::errors::ServeError;
use sqlmetric_serve::dev::models::OAuth;
use sqlmetric_serve::dev::models::{
    Caller, FetchedProject, Following, Listening, SemanticSource, ServeSession, TlsIdentity,
};

use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::dev::{
    caching_line, left_out_warnings, opened_query_log, plural_views, requested_cache,
};
use crate::cli::_helpers::output::emit;
use crate::cli::_helpers::query::read_only;
use crate::cli::constants::{
    EXECUTION_FAILURE, LOAD_FAILURE, PROJECT_INVALID, SQB_KEY_VARIABLE, USAGE_ERROR,
};
use crate::cli::models::{Cli, Command, ServeArgs};

/// Answers MCP clients at `/mcp` on `--http` until the process stops, and with `--postgres` Postgres wire clients at `--listen`, following the SQLBuild server and the ETag `connected` names when given, signing each client in with its token and answering it with its caller's views; names each caller and its views on stdout, never its token or hash, and what it leaves out on stderr. Fails when the project, the tokens file, the TLS identity, the address or the warehouse is unusable, and refuses an address other machines reach without TLS.
pub(crate) fn serve_command(
    loaded: &LoadedProject,
    (arguments, connected): (&ServeArgs, Option<(SemanticSource, String)>),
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
    let following: Option<Following> = connected.map(|(source, etag)| Following {
        source,
        etag,
        every: Duration::from_secs(arguments.follow_seconds),
        callers: callers.clone(),
        retype: Box::new(with_column_types),
    });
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
    let scheme: &str = if arguments.tls_cert.is_some() {
        "https"
    } else {
        "http"
    };
    let answering: String = match (listening.wire_address(), arguments.http) {
        (Some(address), _) => {
            let encryption: &str = if arguments.tls_cert.is_some() {
                "over TLS only"
            } else {
                "without TLS"
            };
            format!("Starting on {address} {encryption}")
        }
        (None, Some(http)) => format!("Answering MCP clients at {scheme}://{http}{MCP_PATH}"),
        (None, None) => String::new(),
    };
    emit(
        stdout,
        &format!(
            "{answering}, signing in {} by token:\n",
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
    if let Some(http) = arguments.http.filter(|_| arguments.served.postgres) {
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
    if let Some(following) = &following {
        emit(
            stdout,
            &format!(
                "Following the project at {}, read again every {} seconds\n",
                following.source.url, arguments.follow_seconds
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
    let stderr: RefCell<&mut dyn Write> = RefCell::new(stderr);
    let report = |problem: &CacheError| {
        emit(
            *stderr.borrow_mut(),
            &format!("warning: result cache: {problem}\n"),
        );
    };
    let notify = |note: &str| emit(*stderr.borrow_mut(), &format!("{note}\n"));
    let served = runtime.block_on(sqlmetric_serve::serve_signed_in(
        session,
        (listening, query_log),
        (oauth, following),
        (report, notify),
    ));
    let stderr: &mut dyn Write = stderr.into_inner();
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => failed(stderr, &error, EXECUTION_FAILURE),
    }
}

/// The exit code of `sqlmetric serve --sqb-server`, served as `serve_connected` does, when `cli` asks for it; none for any other command.
pub(crate) fn connected_serve(
    cli: &Cli,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> Option<ExitCode> {
    let Command::Serve(arguments) = &cli.command else {
        return None;
    };
    arguments.sqb_server.as_ref()?;
    Some(serve_connected(
        (arguments, cli.source.manifest.as_deref()),
        (stdout, stderr),
    ))
}

/// Serves the project `--sqb-target`'s current snapshot published at `--location` on `--sqb-server`, read with the service-account key in `SQB_KEY_VARIABLE`, and follows it as `serve_command` does; fails before anything else is read when `manifest` names a manifest to read instead, the key is unset or empty, or `semantic_source` refuses the server, location or target, and when the first read fails.
fn serve_connected(
    (arguments, manifest): (&ServeArgs, Option<&std::path::Path>),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    if manifest.is_some() {
        emit(
            stderr,
            "error: --sqb-server reads the project from the SQLBuild server; drop --manifest\n",
        );
        return ExitCode::from(USAGE_ERROR);
    }
    let key: String = match std::env::var(SQB_KEY_VARIABLE) {
        Ok(key) if !key.is_empty() => key,
        _ => {
            emit(
                stderr,
                &format!(
                    "error: --sqb-server signs in with the service-account key in {SQB_KEY_VARIABLE}, which is not set\n"
                ),
            );
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let source: SemanticSource = match sqlmetric_serve::semantic_source(
        arguments.sqb_server.as_deref().unwrap_or_default(),
        (
            arguments.location.as_deref().unwrap_or_default(),
            arguments.sqb_target.as_deref().unwrap_or_default(),
        ),
        key,
    ) {
        Ok(source) => source,
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let fetched: FetchedProject = match runtime.block_on(sqlmetric_serve::fetch_semantics(&source))
    {
        Ok(fetched) => fetched,
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(LOAD_FAILURE);
        }
    };
    drop(runtime);
    serve_command(
        &fetched.loaded,
        (arguments, Some((source, fetched.etag))),
        (stdout, stderr),
    )
}

/// Where `arguments` ask to listen, with the TLS identity `--tls-cert` and `--tls-key` name; refused before anything else is read when the address is not a loopback address and no identity is given.
fn served_address(arguments: &ServeArgs) -> Result<Listening, ServeError> {
    let tls: Option<TlsIdentity> = match (&arguments.tls_cert, &arguments.tls_key) {
        (Some(cert), Some(key)) => Some(sqlmetric_serve::tls_identity(cert, key)?),
        _ => None,
    };
    let wire: Option<SocketAddr> = arguments.served.postgres.then(|| {
        arguments
            .listen
            .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 5432)))
    });
    sqlmetric_serve::listening((wire, arguments.http), tls)
}

/// `1 caller`, `3 callers`.
fn plural_callers(count: usize) -> String {
    if count == 1 {
        "1 caller".to_owned()
    } else {
        format!("{count} callers")
    }
}
