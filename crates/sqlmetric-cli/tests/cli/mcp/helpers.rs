//! Helpers for the tests of MCP on `sqlmetric dev` and `sqlmetric serve`, which answer MCP by default.

use std::path::Path;

use crate::helpers::{connected_arguments, free_port, mcp_answer, shop_root, spawned_server};
use crate::test_types::DevServer;

/// `sqlmetric dev` answering MCP on the native project at `project` and the warehouse in `warehouse`, with `arguments`, once it accepts connections.
pub(crate) fn mcp_dev_server(
    (project, warehouse): (&Path, &Path),
    arguments: &[&str],
) -> DevServer {
    spawned_server(
        (project, warehouse),
        ("dev", ("--port={port}", free_port())),
        (arguments, &[]),
    )
}

/// `sqlmetric serve` answering MCP on 127.0.0.1 on the native project at `project` and the warehouse in `warehouse`, with `arguments`, once it accepts connections.
pub(crate) fn mcp_serve_server(
    (project, warehouse): (&Path, &Path),
    arguments: &[&str],
) -> DevServer {
    mcp_serve_server_at(
        (project, warehouse),
        ("--http=127.0.0.1:{port}", free_port()),
        arguments,
    )
}

/// `sqlmetric serve` answering MCP on the native project at `project` and the warehouse in `warehouse`, listening as `listen` says of `port`, which `{port}` stands for, with `arguments`, once it accepts connections on 127.0.0.1.
pub(crate) fn mcp_serve_server_at(
    (project, warehouse): (&Path, &Path),
    listen: (&str, u16),
    arguments: &[&str],
) -> DevServer {
    spawned_server((project, warehouse), ("serve", listen), (arguments, &[]))
}

/// `sqlmetric serve` reading its project from the SQLBuild server on `port` with `key` in `SQLMETRIC_SQB_KEY`, on the shop warehouse in `warehouse`, with `arguments` besides, once it accepts connections.
pub(crate) fn mcp_connected_server(
    (port, key): (u16, &str),
    warehouse: &Path,
    arguments: &[&str],
) -> DevServer {
    let connected: [String; 4] = connected_arguments(&format!("http://127.0.0.1:{port}/"), "prod");
    let mut all: Vec<&str> = connected.iter().map(String::as_str).collect();
    all.extend_from_slice(arguments);
    spawned_server(
        (&shop_root(), warehouse),
        ("serve", ("--http=127.0.0.1:{port}", free_port())),
        (&all, &[("SQLMETRIC_SQB_KEY", key)]),
    )
}

/// The views `search_metrics` lists at 127.0.0.1:`port`, signed in with `token` when given, by name, in order; none when it is refused.
pub(crate) async fn listed_views(port: u16, token: Option<&str>) -> Vec<String> {
    let (_, answer) = mcp_answer(
        port,
        token,
        (
            "tools/call",
            serde_json::json!({"name": "search_metrics", "arguments": {"query": ""}}),
        ),
    )
    .await;
    answer["result"]["structuredContent"]["views"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|view| view["view"].as_str().map(str::to_owned))
        .collect()
}

/// The answer the tool `name` gives `arguments` at 127.0.0.1:`port`, signed in with `token` when given: its text and whether it is an error.
pub(crate) async fn tool_answer(
    port: u16,
    token: Option<&str>,
    (name, arguments): (&str, serde_json::Value),
) -> (String, bool) {
    let (_, answer) = mcp_answer(
        port,
        token,
        (
            "tools/call",
            serde_json::json!({"name": name, "arguments": arguments}),
        ),
    )
    .await;
    let result: &serde_json::Value = &answer["result"];
    (
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        result["isError"] == serde_json::Value::Bool(true),
    )
}

/// The status `tools/list` is answered with at 127.0.0.1:`port` for `token`.
pub(crate) async fn signed_in_status(port: u16, token: &str) -> u16 {
    mcp_answer(port, Some(token), ("tools/list", serde_json::json!({})))
        .await
        .0
}

/// The status, headers and body `method` of `path` answers at 127.0.0.1:`port`, sending `headers`, each a whole header line such as `Host: 127.0.0.1\r\n`, and `body` as JSON.
pub(crate) async fn http_answer_with(
    port: u16,
    (method, path): (&str, &str),
    headers: &[&str],
    body: &str,
) -> (u16, String, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream: tokio::net::TcpStream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the HTTP server listens");
    let request: String = format!(
        "{method} {path} HTTP/1.1\r\n{}Connection: close\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         Content-Length: {}\r\n\r\n{body}",
        headers.concat(),
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send the request");
    let mut answer: Vec<u8> = Vec::new();
    stream
        .read_to_end(&mut answer)
        .await
        .expect("read the answer");
    let answer: String = String::from_utf8(answer).expect("a UTF-8 answer");
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let status: u16 = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .expect("a status");
    (status, head.to_owned(), body.to_owned())
}

/// The values of the first column of `csv` after its header, unquoted, each once, in order; none when `csv` is one line, such as a refusal.
pub(crate) fn unquoted_first_column(csv: &str) -> Vec<String> {
    let mut values: Vec<String> = csv
        .lines()
        .skip(1)
        .filter_map(|row| row.split(',').next())
        .map(|value| value.trim_matches('"').to_owned())
        .collect();
    values.dedup();
    values
}
