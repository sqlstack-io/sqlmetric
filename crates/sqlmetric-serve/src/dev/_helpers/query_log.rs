//! Each statement a client sends, appended to a file as one JSON line, so a BI tool's session can be replayed.

use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::Mutex;

use async_trait::async_trait;
use datafusion::common::ParamValues;
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::Statement;
use datafusion_postgres::QueryHook;
use datafusion_postgres::hooks::HookClient;
use datafusion_postgres::pgwire::api::ClientInfo;
use datafusion_postgres::pgwire::api::results::Response;
use datafusion_postgres::pgwire::error::{PgWireError, PgWireResult};
use serde_json::{Map, Value, json};

use crate::dev::constants::{EXECUTE_PROTOCOL, PARSE_PROTOCOL, SIMPLE_PROTOCOL};

/// Appends every statement to its file before any other hook sees it, refused ones included; a statement whose line cannot be written fails with the reason.
#[derive(Debug)]
pub(crate) struct QueryLog {
    pub file: Mutex<File>,
}

impl QueryLog {
    /// Writes one line: the client's address, the protocol step, the statement as SQL and, at execute, its bound parameters as text.
    fn record(
        &self,
        client: SocketAddr,
        protocol: &str,
        (statement, params): (&Statement, Option<&ParamValues>),
    ) -> Option<PgWireError> {
        let mut entry: Map<String, Value> = Map::new();
        entry.insert("client".to_owned(), json!(client.to_string()));
        entry.insert("protocol".to_owned(), json!(protocol));
        entry.insert("sql".to_owned(), json!(statement.to_string()));
        if let Some(params) = params {
            entry.insert("params".to_owned(), param_texts(params));
        }
        let line: String = format!("{}\n", Value::Object(entry));
        let written = self
            .file
            .lock()
            .map_err(|_| "the query log's lock was poisoned".to_owned())
            .and_then(|mut file| {
                file.write_all(line.as_bytes())
                    .map_err(|error| error.to_string())
            });
        written.err().map(|reason| {
            PgWireError::ApiError(format!("cannot write the query log: {reason}").into())
        })
    }
}

/// Each bound parameter as text: a list by position, or an object by name.
fn param_texts(params: &ParamValues) -> Value {
    match params {
        ParamValues::List(values) => values
            .iter()
            .map(|value| json!(value.value.to_string()))
            .collect(),
        ParamValues::Map(values) => values
            .iter()
            .map(|(name, value)| (name.clone(), json!(value.value.to_string())))
            .collect::<Map<String, Value>>()
            .into(),
    }
}

#[async_trait]
impl QueryHook for QueryLog {
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.record(client.socket_addr(), SIMPLE_PROTOCOL, (statement, None))
            .map(Err)
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        self.record(client.socket_addr(), PARSE_PROTOCOL, (statement, None))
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
            (statement, Some(params)),
        )
        .map(Err)
    }
}
