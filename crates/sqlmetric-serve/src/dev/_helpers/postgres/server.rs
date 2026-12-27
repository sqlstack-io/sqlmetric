//! The handlers `sqlmetric dev` and `sqlmetric serve` answer clients with, and the loop that accepts them.

use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, Mutex};

use pgwire::api::ConnectionManager;
use pgwire::tokio::{TlsAcceptor, process_socket};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::postgres::cursors::Cursors;
use crate::dev::_helpers::postgres::handlers::{
    DevHandlers, DevService, StatementParser, TimedQueries, TimedStatements,
};
use crate::dev::_helpers::postgres::hooks::QueryHook;
use crate::dev::_helpers::postgres::query_log::QueryLog;
use crate::dev::_helpers::postgres::settings::ServerSettings;
use crate::dev::_helpers::postgres::sign_in::SignIn;
use crate::dev::_helpers::postgres::transactions::Transactions;
use crate::dev::constants::ACCEPT_RETRY;
use crate::dev::errors::ServeError;
use crate::dev::models::ViewCatalog;

/// The handlers answering each statement from `catalog`, or from the catalog a client signs in to through `sign_in`, appending each statement to `query_log` when given.
pub(crate) fn dev_handlers(
    catalog: ViewCatalog,
    query_log: Option<File>,
    sign_in: Option<SignIn>,
) -> Arc<DevHandlers> {
    let logged = query_log.map(|file| {
        Arc::new(QueryLog {
            file: Mutex::new(file),
        }) as Arc<dyn QueryHook>
    });
    let hooks: Vec<Arc<dyn QueryHook>> = logged
        .into_iter()
        .chain([
            Arc::new(Transactions) as Arc<dyn QueryHook>,
            Arc::new(ServerSettings),
            Arc::new(Cursors),
        ])
        .collect();
    let service: Arc<DevService> = Arc::new(DevService { hooks, catalog });
    Arc::new(DevHandlers {
        queries: Arc::new(TimedQueries {
            service: Arc::clone(&service),
        }),
        statements: Arc::new(TimedStatements {
            parser: Arc::new(StatementParser {
                service: Arc::clone(&service),
            }),
            service,
            clocks: Mutex::new(HashMap::new()),
        }),
        connections: Arc::new(ConnectionManager::new()),
        sign_in: sign_in.map(Arc::new),
    })
}

/// Accepts clients on `listener` until the process stops, each answered by `handlers` over TLS when `tls` is given, passing each result cache problem in `problems` to `report`. A connection that fails ends alone; a connection that cannot be accepted, as when no file descriptor is left, is retried after `ACCEPT_RETRY`.
pub(crate) async fn accept_clients(
    listener: TcpListener,
    (tls, handlers): (Option<TlsAcceptor>, Arc<DevHandlers>),
    mut problems: UnboundedReceiver<CacheError>,
    mut report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((socket, _)) => {
                    let handlers: Arc<DevHandlers> = Arc::clone(&handlers);
                    let tls: Option<TlsAcceptor> = tls.clone();
                    tokio::spawn(async move { process_socket(socket, tls, handlers).await });
                }
                Err(_) => tokio::time::sleep(ACCEPT_RETRY).await,
            },
            Some(problem) = problems.recv() => report(&problem),
        }
    }
}
