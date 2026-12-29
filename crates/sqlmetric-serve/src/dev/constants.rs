//! Fixed names and addresses.

/// The only address `sqlmetric dev` listens on: it signs no one in, so it serves this machine only.
pub const DEV_HOST: &str = "127.0.0.1";

/// Why `sqlmetric dev` refuses an address to listen on: it signs no one in, so it listens on `DEV_HOST` only.
pub const DEV_ADDRESS_REFUSED: &str = "sqlmetric dev needs no sign-in and listens only on 127.0.0.1, at --port; to answer other machines, run sqlmetric serve --http ADDRESS:PORT --tokens FILE, which signs each caller in";

/// How long the server waits before accepting again after a connection could not be accepted, so it does not spin while, say, no file descriptor is left.
pub(crate) const ACCEPT_RETRY: std::time::Duration = std::time::Duration::from_millis(100);

/// How long ago the target must have last changed for an answer read from it to be kept: longer than the coarsest file clock tick, so a write in the same tick as the read is never hidden.
pub(crate) const SETTLE_TIME: std::time::Duration = std::time::Duration::from_secs(2);

/// The time grains a view lists metric time at, finest first.
pub(crate) const TIME_GRAINS: [&str; 5] = ["day", "week", "month", "quarter", "year"];

/// The dimension a view names to offer metric time, listed once per grain.
pub(crate) const METRIC_TIME: &str = "metric_time";

/// The tokens file's table of callers, each under the SHA-256 of its token.
pub(crate) const TOKENS_TABLE: &str = "tokens";

/// A caller's name in the tokens file.
pub(crate) const NAME_KEY: &str = "name";

/// A caller's context table in the tokens file.
pub(crate) const CONTEXT_KEY: &str = "context";

/// How many hex digits a SHA-256 is written with.
pub(crate) const SHA256_HEX_DIGITS: usize = 64;

/// The description `tools/list` gives `query_metrics`, for the model that calls it: what it accepts, one worked example, and what it does not take.
pub(crate) const QUERY_METRICS_DESCRIPTION: &str = "Answer one semantic SQL query over a semantic view you may read; returns its columns and up to 1000 rows, each value as text, sorted by their values. Write SELECT <metrics and dimensions> FROM <view> [WHERE <condition on dimensions>] [GROUP BY <the selected dimensions>], naming each metric and dimension exactly as describe_view lists it, double-quoted or not. Each metric is already aggregated at the grain of the dimensions you select, so select a metric by its name alone, never inside SUM, COUNT or another aggregate. GROUP BY lists exactly the selected dimensions, by name, by position or as ALL; leave it out when you select only metrics. WHERE filters by dimensions with comparisons, IN, BETWEEN, LIKE, IS NULL, AND, OR and NOT, a date written as DATE '2024-01-01'. Example, for a view sales that describe_view lists with the dimensions orders.channel and metric_time__month and the metric orders.revenue: SELECT orders.channel, orders.revenue FROM sales WHERE metric_time__month >= DATE '2024-01-01' GROUP BY 1. Not taken, and refused with the reason: an aggregate or other expression in the select list, a join, a subquery in FROM, HAVING, DISTINCT, ORDER BY, LIMIT, WITH, or more than one statement.";

/// The host names `sqlmetric dev` answers a request for, in its `Host` header and in its `Origin` when it has one, so a page a browser loads from elsewhere cannot reach it: loopback names only, each with or without a port.
pub(crate) const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Why `sqlmetric dev` refuses a request whose `Host` or `Origin` is not a loopback name.
pub(crate) const NOT_LOOPBACK: &str = "sqlmetric dev answers only requests whose Host, and Origin when there is one, are local: 127.0.0.1, localhost or [::1]";

/// The ALPN protocol HTTP/1.1 clients ask for.
pub(crate) const HTTP_ALPN: &[u8] = b"http/1.1";

/// The path MCP clients post JSON-RPC messages to.
pub const MCP_PATH: &str = "/mcp";

/// The path of the OAuth protected resource metadata (RFC 9728), served bare and with the MCP path after it, as clients insert it into the resource's URL.
pub const PROTECTED_RESOURCE_PATH: &str = "/.well-known/oauth-protected-resource";

/// The MCP protocol versions the server speaks, newest first; a client asking for another is answered with the newest.
pub(crate) const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// The name the server gives itself when a client initializes.
pub(crate) const SERVER_NAME: &str = "sqlmetric";

/// The most bytes a request body may hold, and the most a JWKS document may.
pub(crate) const MAX_BODY_BYTES: usize = 1 << 20;

/// The most rows `query_metrics` returns; a longer answer is cut there and says so.
pub(crate) const MAX_ROWS: usize = 1_000;

/// How many `query_metrics` calls may run at once; one more is refused.
pub(crate) const MAX_RUNNING_QUERIES: usize = 4;

/// How many contexts of callers signed in by access token keep their catalog; the one built longest ago is dropped for a new one.
pub(crate) const MAX_CONTEXT_CATALOGS: usize = 64;

/// How long `query_metrics` may run before it is refused.
pub(crate) const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long an HTTP client may take to finish its TLS handshake, and then to send a request's headers.
pub(crate) const HEADER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The seconds of clock difference an access token's `exp` and `nbf` are allowed.
pub(crate) const TOKEN_LEEWAY_SECONDS: u64 = 30;

/// How long after fetching the authorization server's keys a token naming an unknown key fetches them again, so tokens with made-up key ids cannot make the server fetch them on every request.
pub(crate) const KEYS_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

/// How long fetching the authorization server's keys may take.
pub(crate) const KEYS_FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// JSON-RPC's error codes for a body that is no JSON, a message that is no request, a method the server lacks, and parameters a method cannot read.
pub(crate) const PARSE_ERROR: i64 = -32_700;
pub(crate) const INVALID_REQUEST: i64 = -32_600;
pub(crate) const METHOD_NOT_FOUND: i64 = -32_601;
pub(crate) const INVALID_PARAMS: i64 = -32_602;

/// The table and keys of the tokens file's `[oauth]` table.
pub(crate) const OAUTH_TABLE: &str = "oauth";
pub(crate) const ISSUER_KEY: &str = "issuer";
pub(crate) const RESOURCE_KEY: &str = "resource";
pub(crate) const JWKS_URI_KEY: &str = "jwks_uri";
pub(crate) const NAME_CLAIM_KEY: &str = "name_claim";

/// The claim naming an OAuth caller unless `name_claim` names another.
pub(crate) const DEFAULT_NAME_CLAIM: &str = "sub";

/// The claims every access token must carry, beside the caller's name and context.
pub(crate) const REQUIRED_CLAIMS: [&str; 3] = ["exp", "iss", "aud"];

/// The dots of a JWT in compact form, between its header, claims and signature.
pub(crate) const JWT_DOTS: usize = 2;

/// The host name an `http` URL may name besides a loopback address.
pub(crate) const LOCALHOST: &str = "localhost";

/// The scheme of an `Authorization` header holding an access token: compared without case when read, and sent as written, since some servers, such as DagNet's, accept only `Bearer`.
pub(crate) const BEARER_SCHEME: &str = "Bearer";

/// The tools' names.
pub(crate) const SEARCH_METRICS: &str = "search_metrics";
pub(crate) const DESCRIBE_VIEW: &str = "describe_view";
pub(crate) const QUERY_METRICS: &str = "query_metrics";

/// The prefix of a view's metric time columns, one per grain, such as `metric_time__month`.
pub(crate) const METRIC_TIME_PREFIX: &str = "metric_time__";

/// Why a request is refused before any tool runs, as the response says.
pub(crate) const NO_TOKEN: &str = "this server answers only requests with a bearer token";
pub(crate) const UNKNOWN_TOKEN: &str = "the token is no caller's";
pub(crate) const KEYS_UNREADABLE: &str = "the authorization server's keys cannot be read";

/// How long a read of the project from a SQLBuild server may take.
pub(crate) const SEMANTICS_FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The largest semantic document read from a SQLBuild server.
pub(crate) const MAX_SEMANTICS_BYTES: usize = 64 << 20;

/// The name diagnostics give the semantic document a SQLBuild server returns.
pub(crate) const SEMANTICS_DOCUMENT: &str = "semantic.json";

/// The snapshot document kind SQLBuild publishes its compiled semantic layer as.
pub(crate) const SEMANTIC_DOCUMENT_KIND: &str = "semantic";

/// The characters besides ASCII letters and digits a location id or target name may hold, so it stays one path segment.
pub(crate) const SEMANTIC_SOURCE_NAME_CHARACTERS: &str = "_.-";

/// How a refusal of the SQLBuild server's URL names it, without the URL, which may hold a password.
pub(crate) const SERVER_FLAG: &str = "--sqb-server";

/// The most batches of rows a warehouse read computes ahead of `query_metrics` reading them: it waits while this many are queued unread.
pub(crate) const STREAMED_BATCHES: usize = 2;
/// How often a warehouse read checks whether its statement was cancelled, to interrupt DuckDB's query.
pub(crate) const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(10);
