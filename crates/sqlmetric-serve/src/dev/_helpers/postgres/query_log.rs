//! Each statement a client sends, appended to a file as one JSON line, so a BI tool's session can be replayed.

use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::Mutex;

use crate::dev::_helpers::postgres::hooks::HookClient;
use crate::dev::_helpers::postgres::hooks::QueryHook;
use async_trait::async_trait;
use datafusion::common::{ParamValues, ScalarValue};
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::Statement;
use pgwire::api::ClientInfo;
use pgwire::api::results::Response;
use pgwire::error::{PgWireError, PgWireResult};
use serde_json::{Map, Value, json};
use sqlmetric_engine::SessionStatement;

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
        (sql, params): (&str, Option<&ParamValues>),
    ) -> Option<PgWireError> {
        let mut entry: Map<String, Value> = Map::new();
        entry.insert("client".to_owned(), json!(client.to_string()));
        entry.insert("protocol".to_owned(), json!(protocol));
        entry.insert("sql".to_owned(), json!(sql));
        if let Some(params) = params {
            entry.insert("params".to_owned(), param_texts(params));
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

/// Each bound parameter as text, or null for a NULL: a list by position, or an object by name.
fn param_texts(params: &ParamValues) -> Value {
    match params {
        ParamValues::List(values) => values
            .iter()
            .map(|value| param_text(&value.value))
            .collect(),
        ParamValues::Map(values) => values
            .iter()
            .map(|(name, value)| (name.clone(), param_text(&value.value)))
            .collect::<Map<String, Value>>()
            .into(),
    }
}

/// `value` as text, or null when it is NULL, so a NULL and the text 'NULL' stay apart.
fn param_text(value: &ScalarValue) -> Value {
    if value.is_null() {
        Value::Null
    } else {
        json!(value.to_string())
    }
}

#[async_trait]
impl QueryHook for QueryLog {
    async fn handle_engine_query(
        &self,
        sql: &str,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(client.socket_addr(), SIMPLE_PROTOCOL, (sql, None))
            .map(Err)
    }

    async fn handle_engine_parse(
        &self,
        sql: &str,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireError> {
        self.record(client.socket_addr(), PARSE_PROTOCOL, (sql, None))
    }

    async fn handle_engine_execute(
        &self,
        sql: &str,
        params: &ParamValues,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(client.socket_addr(), EXECUTE_PROTOCOL, (sql, Some(params)))
            .map(Err)
    }

    async fn handle_session_statement(
        &self,
        _statement: &SessionStatement,
        sql: &str,
        params: Option<&ParamValues>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let protocol = match params {
            Some(_) => EXECUTE_PROTOCOL,
            None => SIMPLE_PROTOCOL,
        };
        self.record(client.socket_addr(), protocol, (sql, params))
            .map(Err)
    }

    async fn handle_simple_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(
            client.socket_addr(),
            SIMPLE_PROTOCOL,
            (&statement.to_string(), None),
        )
        .map(Err)
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        self.record(
            client.socket_addr(),
            PARSE_PROTOCOL,
            (&statement.to_string(), None),
        )
        .map(Err)
    }

    async fn handle_extended_query(
        &self,
        statement: &Statement,
        _logical_plan: &LogicalPlan,
        params: &ParamValues,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(
            client.socket_addr(),
            EXECUTE_PROTOCOL,
            (&statement.to_string(), Some(params)),
        )
        .map(Err)
    }
}
