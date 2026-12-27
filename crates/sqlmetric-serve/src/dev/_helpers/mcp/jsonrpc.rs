//! MCP's JSON-RPC messages: initializing, pinging, listing the tools and calling one, for a caller signed in already.

use serde_json::{Map, Value, json};
use sqlmetric::ir::models::SemanticProject;

use crate::dev::_helpers::mcp::tools::{called_tool, listed_tools};
use crate::dev::constants::{
    INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PROTOCOL_VERSIONS, SERVER_NAME,
};
use crate::dev::models::HttpCaller;

/// The response to `message`, one JSON-RPC message, for `caller`, describing its views from `project`; none for a notification or a response, which MCP answers with no body. A tool that fails answers a result marked `isError`, with why, as MCP asks, so the model reading it can act on it.
pub(crate) async fn answered(
    message: &Value,
    (caller, project): (&HttpCaller, &SemanticProject),
) -> Option<Value> {
    let Some(fields) = message.as_object() else {
        return Some(failed(
            &Value::Null,
            INVALID_REQUEST,
            "a message is one JSON object",
        ));
    };
    let id: &Value = fields.get("id")?;
    let Some(method) = fields.get("method").and_then(Value::as_str) else {
        return Some(failed(id, INVALID_REQUEST, "a request names its method"));
    };
    let empty: Map<String, Value> = Map::new();
    let params: &Map<String, Value> = fields
        .get("params")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let result: Value = match method {
        "initialize" => {
            let asked: Option<&str> = params.get("protocolVersion").and_then(Value::as_str);
            let version: &str = asked
                .filter(|asked| PROTOCOL_VERSIONS.contains(asked))
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": listed_tools() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(failed(id, INVALID_PARAMS, "tools/call names its tool"));
            };
            let arguments: &Map<String, Value> = params
                .get("arguments")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            match called_tool(name, arguments, (caller, project)).await {
                Ok(answer) => json!({
                    "content": [{"type": "text", "text": answer.to_string()}],
                    "structuredContent": answer,
                    "isError": false,
                }),
                Err(reason) => json!({
                    "content": [{"type": "text", "text": reason}],
                    "isError": true,
                }),
            }
        }
        _ => {
            return Some(failed(
                id,
                METHOD_NOT_FOUND,
                &format!("this server has no method {method}"),
            ));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// A JSON-RPC error answering the request `id` with `code` and `message`.
pub(crate) fn failed(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}
