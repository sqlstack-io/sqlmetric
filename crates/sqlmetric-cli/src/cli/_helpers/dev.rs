//! `sqlmetric dev`: answer MCP clients on 127.0.0.1, or with `--postgres` Postgres wire clients.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use sqlmetric::context::types::QueryContext;
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::project::models::LoadedProject;
use sqlmetric_serve::cache::errors::CacheError;
use sqlmetric_serve::cache::main::result_cache::result_cache;
use sqlmetric_serve::cache::models::{CacheOptions, ResultCache};
use sqlmetric_serve::dev::constants::{DEV_HOST, MCP_PATH};
use sqlmetric_serve::dev::errors::ServeError;
use sqlmetric_serve::dev::models::{DevDoor, DevSession};

use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::output::emit;
use crate::cli::_helpers::query::{query_context, read_only};
use crate::cli::constants::{EXECUTION_FAILURE, PROJECT_INVALID, QUERY_INVALID};
use crate::cli::models::{DevArgs, ServedArgs};

/// Answers MCP clients at `/mcp` on 127.0.0.1 at `--port` until the process stops, or with `--postgres` Postgres wire clients there, reading the project's semantic views with `--context` for every caller, naming what it serves on stdout and what it leaves out on stderr; fails when the project, the context or the warehouse is unusable.
pub(crate) fn dev_command(
    loaded: &LoadedProject,
    arguments: &DevArgs,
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
    let context: QueryContext = match query_context(&arguments.context) {
        Ok(context) => context,
        Err(message) => {
            emit(stderr, &message);
            return ExitCode::from(QUERY_INVALID);
        }
    };
    let connection: duckdb::Connection = match read_only(&arguments.served.target) {
        Ok(connection) => connection,
        Err(message) => {
            emit(stderr, &format!("error: {message}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let cache: Option<Arc<ResultCache>> = match requested_cache(&arguments.served) {
        Ok(cache) => cache,
        Err(error) => {
            emit(
                stderr,
                &format!("error: cannot use the result cache: {error}\n"),
            );
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let query_log: Option<File> = match opened_query_log(&arguments.served) {
        Ok(query_log) => query_log,
        Err(error) => {
            emit(
                stderr,
                &format!("error: cannot open the query log: {error}\n"),
            );
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let typed: SemanticProject = with_column_types(&loaded.project, &connection);
    let session: DevSession = match sqlmetric_serve::dev_session(
        &typed,
        (&arguments.served.target, &connection),
        &context,
        cache.clone(),
    ) {
        Ok(session) => session,
        Err(error) => {
            if let ServeError::NoViews { omitted } = &error {
                emit(stderr, &left_out_warnings(omitted));
            }
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    drop(connection);
    emit(stderr, &left_out_warnings(&session.omitted));
    let answering: String = if arguments.served.postgres {
        format!("Starting on {DEV_HOST}:{}", arguments.port)
    } else {
        format!(
            "Answering MCP clients at http://{DEV_HOST}:{}{MCP_PATH}",
            arguments.port
        )
    };
    emit(
        stdout,
        &format!(
            "{answering} with {}, without signing anyone in: {}\n",
            plural_views(session.views.len()),
            session.views.join(", ")
        ),
    );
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
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let report =
        |problem: &CacheError| emit(stderr, &format!("warning: result cache: {problem}\n"));
    let door: DevDoor = if arguments.served.postgres {
        DevDoor::Postgres(query_log)
    } else {
        DevDoor::Mcp
    };
    match runtime.block_on(sqlmetric_serve::serve_dev(
        session,
        (arguments.port, door),
        report,
    )) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            ExitCode::from(EXECUTION_FAILURE)
        }
    }
}

/// The file `--log-queries` names, opened to append to, or none without the flag; a new file is readable by its owner only on Unix, since it holds every query and parameter.
pub(crate) fn opened_query_log(arguments: &ServedArgs) -> std::io::Result<Option<File>> {
    let mut options: OpenOptions = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    arguments
        .log_queries
        .as_ref()
        .map(|path| options.open(path))
        .transpose()
}

/// The result cache `arguments` ask for: none with `--no-cache`, else one in `--cache-dir` or the default directory.
pub(crate) fn requested_cache(
    arguments: &ServedArgs,
) -> Result<Option<Arc<ResultCache>>, CacheError> {
    if arguments.no_cache {
        return Ok(None);
    }
    let options: CacheOptions = CacheOptions {
        dir: arguments
            .cache_dir
            .clone()
            .unwrap_or_else(default_cache_dir),
        max_bytes: arguments.cache_size.saturating_mul(1024 * 1024),
        ttl: arguments.cache_ttl.map(Duration::from_secs),
    };
    result_cache(options).map(|cache| Some(Arc::new(cache)))
}

/// The user's own cache directory for SQLMetric: under `XDG_CACHE_HOME`, `~/.cache` or `LOCALAPPDATA`, else the system's temporary directory.
fn default_cache_dir() -> PathBuf {
    let home_cache = || std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache"));
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(home_cache)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir)
        .join("sqlmetric")
}

/// The line saying where answers are cached and until when, or that they are not.
pub(crate) fn caching_line(cache: Option<&ResultCache>) -> String {
    let Some(cache) = cache else {
        return "Answering every query from the target, without a cache\n".to_owned();
    };
    let options: &CacheOptions = &cache.options;
    let until: String = match options.ttl {
        Some(ttl) => format!(
            "until the target's data changes or {} seconds pass",
            ttl.as_secs()
        ),
        None => "until the target's data changes".to_owned(),
    };
    format!(
        "Caching answers in {}, each {until}\n",
        options.dir.display()
    )
}

/// One warning line for each view or column left out.
pub(crate) fn left_out_warnings(omitted: &[String]) -> String {
    omitted
        .iter()
        .map(|left_out| format!("warning: left out {left_out}\n"))
        .collect()
}

/// `1 semantic view`, `5 semantic views`.
pub(crate) fn plural_views(count: usize) -> String {
    if count == 1 {
        "1 semantic view".to_owned()
    } else {
        format!("{count} semantic views")
    }
}
