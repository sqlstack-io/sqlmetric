//! Each statement a client sends, appended to a file as one JSON line, so a BI tool's session can be replayed.

use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::Mutex;

use async_trait::async_trait;
use pgwire::api::ClientInfo;
use pgwire::api::results::Response;
use pgwire::error::{PgWireError, PgWireResult};
use serde_json::{Map, Value, json};
use sqlmetric_engine::SessionStatement;

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::constants::{EXECUTE_PROTOCOL, PARSE_PROTOCOL, SIMPLE_PROTOCOL};

/// Appends every statement to its file before any other hook sees it, refused ones included; a statement whose line cannot be written fails with the reason.
#[derive(Debug)]
pub(crate) struct QueryLog {
    pub file: Mutex<File>,
}

impl QueryLog {
    /// Writes one line: the client's address, the protocol step, the statement's SQL and, at execute, its bound parameters as text.
    fn record(
        &self,
        client: SocketAddr,
        protocol: &str,
        (sql, params): (&str, Option<&[Option<String>]>),
    ) -> Option<PgWireError> {
        let mut entry: Map<String, Value> = Map::new();
        entry.insert("client".to_owned(), json!(client.to_string()));
        entry.insert("protocol".to_owned(), json!(protocol));
        entry.insert("sql".to_owned(), json!(sql));
        if let Some(params) = params {
            entry.insert("params".to_owned(), json!(params));
        }
        let line: String = format!("{}\n", Value::Object(entry));
        let written = self
            .file
            .lock()
            .map_err(|_| "the query log's lock was poisoned".to_owned())
            .and_then(|mut file| appended(&mut file, &line).map_err(|error| error.to_string()));
        written.err().map(|reason| {
            PgWireError::ApiError(format!("cannot write the query log: {reason}").into())
        })
    }
}

/// Appends `line` to `file`; a write that fails partway is cut back off, so the next line still starts on its own.
fn appended(file: &mut File, line: &str) -> std::io::Result<()> {
    let length: u64 = file.metadata()?.len();
    file.write_all(line.as_bytes()).or_else(|error| {
        file.set_len(length)?;
        Err(error)
    })
}

#[async_trait]
impl QueryHook for QueryLog {
    async fn handle_query(
        &self,
        sql: &str,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(client.socket_addr(), SIMPLE_PROTOCOL, (sql, None))
            .map(Err)
    }

    async fn handle_parse(
        &self,
        sql: &str,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireError> {
        self.record(client.socket_addr(), PARSE_PROTOCOL, (sql, None))
    }

    async fn handle_execute(
        &self,
        sql: &str,
        params: &[Option<String>],
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(client.socket_addr(), EXECUTE_PROTOCOL, (sql, Some(params)))
            .map(Err)
    }

    async fn handle_session_statement(
        &self,
        _statement: &SessionStatement,
        sql: &str,
        params: Option<&[Option<String>]>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let protocol = match params {
            Some(_) => EXECUTE_PROTOCOL,
            None => SIMPLE_PROTOCOL,
        };
        self.record(client.socket_addr(), protocol, (sql, params))
            .map(Err)
    }
}
