//! `serve_dev`: run the local server.

use std::fs::File;
use std::sync::{Arc, Mutex};

use datafusion_postgres::hooks::cursor::CursorStatementHook;
use datafusion_postgres::hooks::set_show::SetShowHook;
use datafusion_postgres::hooks::transactions::TransactionStatementHook;
use datafusion_postgres::{QueryHook, ServerOptions, serve_with_hooks};

use crate::cache::errors::CacheError;
use crate::dev::_helpers::postgres::query_log::QueryLog;
use crate::dev::_helpers::postgres::settings::ServerSettings;
use crate::dev::_helpers::postgres::statement_guard::StatementGuard;
use crate::dev::constants::DEV_HOST;
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// Serves `session` over the Postgres wire protocol on 127.0.0.1 at `port`, without signing clients in, until the process stops, appending each statement clients send to `query_log` when given and passing each result cache problem to `report`; fails when the port cannot be bound.
pub async fn serve_dev(
    session: DevSession,
    (port, query_log): (u16, Option<File>),
    mut report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let options: ServerOptions = ServerOptions::new()
        .with_host(DEV_HOST.to_owned())
        .with_port(port);
    let logged = query_log.map(|file| {
        Arc::new(QueryLog {
            file: Mutex::new(file),
        }) as Arc<dyn QueryHook>
    });
    let hooks: Vec<Arc<dyn QueryHook>> = logged
        .into_iter()
        .chain([
            Arc::new(StatementGuard) as Arc<dyn QueryHook>,
            Arc::new(ServerSettings),
            Arc::new(CursorStatementHook),
            Arc::new(SetShowHook),
            Arc::new(TransactionStatementHook),
        ])
        .collect();
    let DevSession {
        context,
        mut problems,
        ..
    } = session;
    let mut serving = std::pin::pin!(serve_with_hooks(context, &options, hooks));
    loop {
        tokio::select! {
            served = &mut serving => return served.map_err(ServeError::from),
            Some(problem) = problems.recv() => report(&problem),
        }
    }
}
