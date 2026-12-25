//! `serve_dev`: run the local server.

use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, Mutex};

use pgwire::api::ConnectionManager;
use pgwire::tokio::process_socket;
use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::postgres::client_parser::ClientParser;
use crate::dev::_helpers::postgres::cursors::Cursors;
use crate::dev::_helpers::postgres::engine::engine_listings;
use crate::dev::_helpers::postgres::handlers::{
    DevHandlers, DevService, StatementParser, TimedQueries, TimedStatements,
};
use crate::dev::_helpers::postgres::hooks::QueryHook;
use crate::dev::_helpers::postgres::query_log::QueryLog;
use crate::dev::_helpers::postgres::settings::ServerSettings;
use crate::dev::_helpers::postgres::statement_guard::StatementGuard;
use crate::dev::_helpers::postgres::transactions::Transactions;
use crate::dev::constants::{ACCEPT_RETRY, DEV_HOST};
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// Serves `session` over the Postgres wire protocol on 127.0.0.1 at `port`, without signing clients in, until the process stops, appending each statement clients send to `query_log` when given and passing each result cache problem to `report`; fails when the port cannot be bound. A connection that fails ends alone; a connection that cannot be accepted, as when no file descriptor is left, is retried after `ACCEPT_RETRY`.
pub async fn serve_dev(
    session: DevSession,
    (port, query_log): (u16, Option<File>),
    mut report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let logged = query_log.map(|file| {
        Arc::new(QueryLog {
            file: Mutex::new(file),
        }) as Arc<dyn QueryHook>
    });
    let DevSession {
        context,
        mut problems,
        engine_views,
        listed,
        ..
    } = session;
    let hooks: Vec<Arc<dyn QueryHook>> = logged
        .into_iter()
        .chain([
            Arc::new(Transactions) as Arc<dyn QueryHook>,
            Arc::new(StatementGuard),
            Arc::new(ServerSettings {
                context: Arc::clone(&context),
            }),
            Arc::new(Cursors),
        ])
        .collect();
    let service: Arc<DevService> = Arc::new(DevService {
        parser: Arc::new(ClientParser::new(Arc::clone(&context))),
        context,
        hooks,
        views: engine_views,
        listings: Arc::new(engine_listings(listed)),
    });
    let handlers: Arc<DevHandlers> = Arc::new(DevHandlers {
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
    });
    let listener: TcpListener = TcpListener::bind((DEV_HOST, port)).await?;
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((socket, _)) => {
                    let handlers: Arc<DevHandlers> = Arc::clone(&handlers);
                    tokio::spawn(async move { process_socket(socket, None, handlers).await });
                }
                Err(_) => tokio::time::sleep(ACCEPT_RETRY).await,
            },
            Some(problem) = problems.recv() => report(&problem),
        }
    }
}
