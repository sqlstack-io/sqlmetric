//! `serve_dev`: run the local server.

use std::sync::Arc;

use datafusion_postgres::hooks::cursor::CursorStatementHook;
use datafusion_postgres::hooks::set_show::SetShowHook;
use datafusion_postgres::hooks::transactions::TransactionStatementHook;
use datafusion_postgres::{QueryHook, ServerOptions, serve_with_hooks};

use crate::cache::errors::CacheError;
use crate::dev::_helpers::statement_guard::StatementGuard;
use crate::dev::constants::DEV_HOST;
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// Serves `session` over the Postgres wire protocol on 127.0.0.1 at `port`, without signing clients in, until the process stops, passing each result cache problem to `report`; fails when the port cannot be bound.
pub async fn serve_dev(
    session: DevSession,
    port: u16,
    mut report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let options: ServerOptions = ServerOptions::new()
        .with_host(DEV_HOST.to_owned())
        .with_port(port);
    let hooks: Vec<Arc<dyn QueryHook>> = vec![
        Arc::new(StatementGuard),
        Arc::new(CursorStatementHook),
        Arc::new(SetShowHook),
        Arc::new(TransactionStatementHook),
    ];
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
