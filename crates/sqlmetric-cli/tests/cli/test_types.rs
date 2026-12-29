//! The cases the CLI tests run.

/// The shop project with one text replaced once in one file.
pub(crate) struct ShopEdit {
    pub file: &'static str,
    pub from: &'static str,
    pub to: &'static str,
}

/// A copy of the shop project with some edits applied and some files removed.
#[derive(Default)]
pub(crate) struct ProjectSource {
    pub edits: Vec<ShopEdit>,
    pub removed: Vec<&'static str>,
}

/// A run whose exit code, stdout and stderr are known exactly.
pub(crate) struct ExactRunTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_stdout: &'static str,
    pub expected_stderr: &'static str,
}

/// A `compile --json` run and the report's verdict, diagnostic codes and files.
pub(crate) struct JsonReportTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub expected_code: i32,
    pub expected_ok: bool,
    pub expected_codes: Vec<&'static str>,
    pub expected_files: Vec<&'static str>,
}

/// A run whose stdout and stderr must contain, and must not contain, some texts.
pub(crate) struct FragmentRunTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_stdout_prefix: &'static str,
    pub expected_stdout_suffix: &'static str,
    pub expected_present: Vec<&'static str>,
    pub expected_absent: Vec<&'static str>,
}

/// A `schema <metric> --json` run and the metric's kind, inputs and models.
pub(crate) struct MetricJsonTestCase {
    pub description: &'static str,
    pub metric: &'static str,
    pub expected_kind: &'static str,
    pub expected_inputs: Vec<&'static str>,
    pub expected_models: Vec<&'static str>,
}

/// A run from the repository's `tests` directory, with its exit code, first stdout line and stderr fragments.
pub(crate) struct ManifestRunTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_first_line: &'static str,
    pub expected_stderr: Vec<&'static str>,
}

/// DuckDB commands that must work identically with and without optional dbt files.
pub(crate) struct DuckdbManifestTestCase<'a> {
    pub description: &'static str,
    pub arguments: &'a [&'a str],
    pub expected_code: i32,
}

/// A source whose quoted path must survive translation.
pub(crate) struct QuotedSourceTestCase {
    pub description: &'static str,
    pub expected_relation: &'static str,
}

/// A `compile --dialect` of the native shop, and how its output starts or why it is refused.
pub(crate) struct DialectTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_prefix: &'static str,
    pub expected_stderr: Vec<&'static str>,
}

/// A `query` on the shop warehouse in one format and its exact stdout.
pub(crate) struct QueryOutputTestCase {
    pub description: &'static str,
    pub format: &'static str,
    pub expected_stdout: &'static str,
}

/// A `query --output` that names the `--target` database, directly or through a hard link.
pub(crate) struct OutputOntoTargetTestCase {
    pub description: &'static str,
    pub format: &'static str,
    pub output_name: &'static str,
    pub expected_code: i32,
}

/// A parity query from `queries.toml`.
pub(crate) struct ParityQuery {
    pub view: Option<String>,
    pub metrics: Vec<String>,
    pub group_by: Vec<String>,
    pub filters: Vec<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
}

/// Expected compilation counts for the native and MetricFlow shop queries.
pub(crate) struct WarehouseTestCase {
    pub description: &'static str,
    pub expected_counts: [usize; 2],
}

/// A parity query by name and the file in `tests/parity` holding its answer.
pub(crate) struct ParityTestCase {
    pub description: &'static str,
    pub expected_answer: &'static str,
}

/// A `query --format json` on the shop warehouse with one where filter and its exact stdout.
pub(crate) struct JsonRowsTestCase {
    pub description: &'static str,
    pub filter: &'static str,
    pub expected_stdout: &'static str,
}

/// A `query` naming a view, and the same query written out without it, which must print the same rows.
pub(crate) struct ViewEquivalenceTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_same_as: &'static [&'static str],
}

/// A native shop metric query grouped by `metric_time` without a grain, and the grain whose rows it answers.
pub(crate) struct DefaultGrainTestCase {
    pub description: &'static str,
    pub metrics: &'static str,
    pub expected_same_as: &'static str,
}

/// A `query --format parquet` on the shop warehouse and the file's column types and rows, read back by DuckDB.
pub(crate) struct ParquetTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_types: &'static [&'static str],
    pub expected_rows: &'static str,
}

/// A query of the native shop's views, such as `regional_sales`, whose rls rule reads `@@CTX:region`.
pub(crate) struct RlsTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_stdout: &'static str,
    /// Text stderr must contain.
    pub expected_stderr: &'static str,
}

/// A stage metric of the native shop's rls view, queried by channel for the DACH caller.
pub(crate) struct RlsStageTestCase {
    pub description: &'static str,
    pub metric: &'static str,
    /// Each channel's value, in order.
    pub expected_values: [(&'static str, f64); 2],
}

/// A native shop view whose rls rule hides metric time before the caller's `visible_from`, asked for last year's revenue by month.
pub(crate) struct RlsTimeTestCase {
    pub description: &'static str,
    pub visible_from: &'static str,
    /// The first month whose last-year revenue has a value.
    pub expected_first_month: &'static str,
}

/// A native shop query of metrics shifted to the start of their month, and its answer derived from MetricFlow's.
pub(crate) struct RecordedAnswerTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    /// How many of the header's first columns are group-bys.
    pub group_by: usize,
    /// The answer's header: the group-bys, then the metrics.
    pub expected_header: &'static str,
    /// DuckDB SQL over the tables `derived_answer` reads as MetricFlow's recorded answers.
    pub expected_sql: &'static str,
}

/// A native shop query of conversion metrics by one group-by, and its answer derived from MetricFlow's.
pub(crate) struct ConversionTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    /// The answer's header: the group-by, then the metrics.
    pub expected_header: &'static str,
    /// DuckDB SQL over the `CONVERSIONS_` tables, the recorded answers of the conversion parity queries.
    pub expected_sql: &'static str,
}

/// A native shop query grouped by the composite-key entity `order_line`, and its answer derived from MetricFlow's, grouped by the concatenated key.
pub(crate) struct CompositeKeyTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    /// The answer's header: the key parts in key order, then the metrics.
    pub expected_header: &'static str,
    /// DuckDB SQL over `BY_ORDER_LINE`, the recorded answer of the `units_by_order_line` parity query; casting each part of its key to an integer proves the separator cannot collide.
    pub expected_sql: &'static str,
}

/// A query of the ledger's percentiles over postings that are negative, cross zero or fall half-way.
pub(crate) struct PercentileTestCase {
    pub description: &'static str,
    pub metrics: &'static str,
    /// The ledger's postings, as `ledger_warehouse` takes them.
    pub rows: Vec<(&'static str, [&'static str; 5])>,
    pub expected_code: i32,
    pub expected_stdout: &'static str,
    /// Text stderr must contain.
    pub expected_stderr: &'static str,
}

/// A command run on the shop project and on its SQLBuild `semantic.json`, whose outputs must be the same.
pub(crate) struct SqlBuildEquivalenceTestCase {
    pub description: &'static str,
    /// The arguments, where `{target}` stands for the shop warehouse's path.
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
}

/// An export given to a saved query, as `export_as`, `schema_name` and `alias`.
pub(crate) type AddedExport = (&'static str, Option<&'static str>, &'static str);

/// A saved query exported into the shop warehouse, with the export the manifest gives it and the MetricFlow answer its rows must equal.
pub(crate) struct ExportParityTestCase {
    pub description: &'static str,
    pub view: &'static str,
    /// The export added to the saved query, as `export_as`, `schema_name` and `alias`, or `None` for the manifest's own.
    pub added_export: Option<AddedExport>,
    pub expected_relation: &'static str,
    pub expected_table_type: &'static str,
    /// The relations the export reads, sorted.
    pub expected_reads: &'static [&'static str],
    pub expected_answer: &'static str,
}

/// A metric whose stage keeps, drops or replaces the query's filters, and the recorded MetricFlow column its monthly rows must equal under a web-channel filter.
pub(crate) struct StageFilterTestCase {
    pub description: &'static str,
    pub metric: &'static str,
    pub expected_answer: &'static str,
    pub expected_column: &'static str,
}

/// A native shop query reading stage metrics that change their grain, and the SQL deriving its answer from MetricFlow's recorded ones.
pub(crate) struct GrainTestCase {
    pub description: &'static str,
    pub metrics: &'static [&'static str],
    pub group_by: &'static [&'static str],
    pub arguments: &'static [&'static str],
    /// DuckDB SQL over `BY_CHANNEL_AND_STATUS` and `BY_DAY`, the recorded answers of those parity queries.
    pub expected_sql: &'static str,
}

/// A running `sqlmetric dev`, stopped when dropped.
pub(crate) struct DevServer {
    pub child: std::process::Child,
    pub port: u16,
    /// The server's own XDG_CACHE_HOME, so its default cache is under `<cache_home>/sqlmetric` and never the user's.
    pub cache_home: tempfile::TempDir,
}

impl Drop for DevServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A `sqlmetric dev` run and the tables it lists.
pub(crate) struct DevListingTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_tables: &'static [&'static str],
    pub expected_stdout: &'static str,
    pub expected_stderr: &'static [&'static str],
}

/// Two statements reading `now()`, `current_date` and `statement_timestamp()` on one connection, after an `opening` statement that starts a transaction block or not, and whether PostgreSQL 17 answers the second with the first's `now()` and `current_date`.
pub(crate) struct DevClockTestCase {
    pub description: &'static str,
    pub opening: &'static str,
    pub first: &'static str,
    pub second: &'static str,
    pub expected_same_start: bool,
}

/// A statement `sqlmetric dev` refuses, and the SQLSTATE and message it answers with.
pub(crate) struct DevRefusalTestCase {
    pub description: &'static str,
    pub statement: &'static str,
    pub expected_code: &'static str,
    pub expected_message: &'static str,
}

/// A view `sqlmetric dev` lists, and its columns as `name type`, in order.
pub(crate) struct DevColumnsTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub view: &'static str,
    pub expected_columns: &'static [&'static str],
}

/// Statements a driver sends while reading the catalog, and the CSV `sqlmetric dev` answers them with, as PostgreSQL would.
pub(crate) struct DevCatalogAnswerTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_csv: &'static str,
}

/// A query seconds long to compute whose first rows a portal fetches, and those rows.
pub(crate) struct DevStreamedPortalTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_first: &'static [i32],
}

/// A query seconds long under a 50ms `statement_timeout`, and the error dev cancels it with over the simple and the extended protocol.
pub(crate) struct DevTimeoutTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_code: &'static str,
    pub expected_message: &'static str,
}

/// Statements sent one message each on one connection, and what PostgreSQL 17 answers each: its rows as CSV with a header, empty for none, or `ERROR` and its SQLSTATE.
pub(crate) struct DevCursorTestCase {
    pub description: &'static str,
    pub statements: &'static [&'static str],
    pub expected_answers: &'static [&'static str],
}

/// A message a client sends by the simple protocol, its last statement reading a setting with `current_setting` after the statements before it change it, and the rows dev answers.
pub(crate) struct DevSessionSettingTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_csv: &'static str,
}

/// A message a client connecting with `parameters` sends by the simple protocol, changing settings across a transaction block and its savepoints before its last statement reads one, and the rows PostgreSQL 17 answers.
pub(crate) struct DevTransactionSettingTestCase {
    pub description: &'static str,
    pub parameters: &'static str,
    pub sql: &'static str,
    pub expected_csv: &'static str,
}

/// A statement changing a setting between runs of one prepared statement reading it, and the value the next run answers.
pub(crate) struct DevPreparedSettingTestCase {
    pub description: &'static str,
    pub setup: &'static str,
    pub expected_value: &'static str,
}

/// A statement reading `'now'` as a literal after the connection idles, and whether its value is the clock at Parse, as PostgreSQL 17 reads it, rather than the previous message's.
pub(crate) struct DevFreshClockTestCase {
    pub description: &'static str,
    pub statement: &'static str,
    pub expected_fresh: bool,
}

/// A client connecting with `parameters` that runs `setup`, one simple message each, prepares a statement, then sends `DISCARD ALL` by the extended protocol, as Npgsql resets a pooled connection; the rows `read` answers after it and the SQLSTATE of the prepared statement's next run.
pub(crate) struct DevDiscardTestCase {
    pub description: &'static str,
    pub parameters: &'static str,
    pub setup: &'static [&'static str],
    pub read: &'static str,
    pub expected_csv: &'static str,
    pub expected_prepared_code: &'static str,
}

/// A statement prepared before `setup` changes a setting to one the engine does not compute it with, and the SQLSTATE dev refuses its next run with rather than answer it with the old setting.
pub(crate) struct DevPreparedRefusalTestCase {
    pub description: &'static str,
    pub statement: &'static str,
    pub setup: &'static str,
    pub expected_code: &'static str,
}

/// A statement a client sends after an error in its transaction, and the error dev refuses it with over the simple and the extended protocol.
pub(crate) struct DevFailedTransactionTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_code: &'static str,
    pub expected_message: &'static str,
}

/// A `sqlmetric dev` run that fails before serving, and what it says.
pub(crate) struct DevFailureTestCase {
    pub description: &'static str,
    pub warehouse: fn() -> tempfile::TempDir,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_stdout: &'static str,
    pub expected_stderr: &'static [&'static str],
}

/// A query through `sqlmetric dev`, and the `sqlmetric query` arguments whose rows it is expected to return.
pub(crate) struct DevParityTestCase {
    pub description: &'static str,
    pub dev_arguments: &'static [&'static str],
    pub sql: &'static str,
    pub expected_as_query: &'static [&'static str],
}

/// A query through `sqlmetric dev`, run with `dev_arguments`, and the DuckDB query over the warehouse's own tables whose rows it is expected to return.
pub(crate) struct DevWarehouseParityTestCase {
    pub description: &'static str,
    pub dev_arguments: &'static [&'static str],
    pub sql: &'static str,
    pub expected_sql: &'static str,
}

/// A query a BI tool wraps around an aggregate over a view, and the `sqlmetric query` whose rows, shaped by `expected_shaping` (a DuckDB query over them as `rows`, such as `SELECT * FROM rows ORDER BY 2 DESC LIMIT 3`), dev must answer, in that order.
pub(crate) struct DevOrderedParityTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_as_query: &'static [&'static str],
    pub expected_shaping: &'static str,
}

/// A change to a column's type while `sqlmetric dev` runs, and the refusal of the next query.
pub(crate) struct DevTypeChangeTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub change: &'static str,
    pub expected_message: &'static str,
}

/// A query asked twice of `sqlmetric dev` with a cache, `change` run on the target, and the query asked again, with how many answers the cache then keeps.
pub(crate) struct DevCacheChangeTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub change: &'static str,
    pub expected_answers_kept: usize,
}

/// One query asked of a server per caller context, all sharing one cache, with which earlier answer each answer equals (its own index when none) and how many answers the cache keeps.
pub(crate) struct DevCacheContextTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub contexts: &'static [&'static str],
    pub expected_first_equal: &'static [usize],
    pub expected_answers_kept: usize,
}

/// Queries asked of one server alone, then each sent `expected_repeats` times at once, one client per query, to a server with `dev_arguments`; every answer equals the query's answer alone.
pub(crate) struct DevConcurrencyTestCase {
    pub description: &'static str,
    pub dev_arguments: &'static [&'static str],
    pub queries: &'static [&'static str],
    pub expected_repeats: usize,
}

/// One query log line: the protocol step, the SQL and, at execute, each bound parameter or `None` for a NULL.
pub(crate) type LoggedLine = (
    &'static str,
    &'static str,
    Option<&'static [Option<&'static str>]>,
);

/// Statements one client sends to `sqlmetric dev --log-queries`, and the lines the log is expected to hold: protocol step, SQL and any bound parameters.
pub(crate) struct DevQueryLogTestCase {
    pub description: &'static str,
    pub simple_statements: &'static [&'static str],
    pub prepared: &'static [(&'static str, Option<&'static str>)],
    pub expected_lines: &'static [LoggedLine],
}

/// A catalog read a BI tool makes through its driver, pgjdbc for Metabase or SQLAlchemy for Superset, and the CSV `sqlmetric dev` is expected to answer it with.
pub(crate) struct DevDriverCatalogTestCase {
    pub description: &'static str,
    pub step: &'static [&'static str],
    pub expected_csv: &'static str,
}

/// A query sent through a BI tool's driver, plain or prepared, and the `sqlmetric query` arguments whose rows it is expected to return.
pub(crate) struct DevDriverParityTestCase {
    pub description: &'static str,
    pub step: &'static [&'static str],
    pub expected_as_query: &'static [&'static str],
}

/// A replay corpus under `tests/replay`: queries BI tools send, each with the outcome `sqlmetric dev` is recorded to give it, and the queries expected to differ from it, none.
pub(crate) struct DevReplayTestCase {
    pub description: &'static str,
    pub corpus: &'static str,
    pub expected_differences: &'static [&'static str],
}

/// A query a client reads in binary, the type its first column is described with, and the bytes of each of its rows' first value, `None` for NULL.
pub(crate) struct DevBinaryTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_type: tokio_postgres::types::Type,
    pub expected_values: &'static [Option<&'static [u8]>],
}

/// A statement's one value, bound as text to its parameter, and the binary bytes dev answers it with.
pub(crate) struct DevBoundBinaryTestCase {
    pub description: &'static str,
    pub bound: &'static str,
    pub expected_value: &'static [u8],
}

/// The bytes of one value as the server wrote it in binary, whatever its type.
pub(crate) struct WireBytes(pub Vec<u8>);

impl<'a> tokio_postgres::types::FromSql<'a> for WireBytes {
    fn from_sql(
        _ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(WireBytes(raw.to_vec()))
    }

    fn accepts(_ty: &tokio_postgres::types::Type) -> bool {
        true
    }
}

/// Callers of one `sqlmetric serve` reading the rls view through one cache, each a token and the `--context` that `sqlmetric dev` answers the same rows with; the regions each reads, and the answers the cache keeps.
pub(crate) struct ServeRlsTestCase {
    pub description: &'static str,
    pub callers: &'static [(&'static str, &'static str)],
    pub expected_regions: &'static [&'static [&'static str]],
    pub expected_answers_kept: usize,
}

/// A client signing in to `sqlmetric serve` with `password`, then sending `sql`: the SQLSTATE it fails with, or `ok`, and the views its catalog lists, or nothing.
pub(crate) struct ServeSignInTestCase {
    pub description: &'static str,
    pub password: &'static str,
    pub sql: &'static str,
    pub expected_sqlstate: &'static str,
    pub expected_views: &'static str,
}

/// Clients trying `passwords` on a `sqlmetric serve` that logs queries: none of `secrets` is written anywhere, the queries of those signed in are logged, and stdout names each caller.
pub(crate) struct ServeLogTestCase {
    pub description: &'static str,
    pub passwords: &'static [&'static str],
    pub secrets: &'static [&'static str],
    pub expected_logged: usize,
    pub expected_stdout: &'static [&'static str],
}

/// `sqlmetric serve` started on a tokens file naming `before`, then restarted on it naming `after`: how each of `passwords` signs in to each.
pub(crate) struct ServeRestartTestCase {
    pub description: &'static str,
    pub before: &'static [(&'static str, &'static str, &'static str)],
    pub after: &'static [(&'static str, &'static str, &'static str)],
    pub passwords: &'static [&'static str],
    pub expected_before: &'static [&'static str],
    pub expected_after: &'static [&'static str],
}

/// `sqlmetric serve` asked to listen at `listen` without TLS, and the error it ends stderr with.
pub(crate) struct ServeListenTestCase {
    pub description: &'static str,
    pub listen: &'static str,
    pub expected_stderr: &'static str,
}

/// A tokens file holding `text`, and why `sqlmetric serve` refuses it.
pub(crate) struct ServeTokensFileTestCase {
    pub description: &'static str,
    pub text: &'static str,
    pub expected_reason: &'static str,
}

/// psql signing in to `sqlmetric serve` over TLS with `sslmode`: whether it is answered, how many rows of its region it reads, and the error it gets.
pub(crate) struct ServeTlsTestCase {
    pub description: &'static str,
    pub sslmode: &'static str,
    pub expected_answered: bool,
    pub expected_rows: usize,
    pub expected_error: &'static str,
}

/// An MCP request to `sqlmetric serve`'s HTTP surface, signed in with `token` when given: the status it is answered with, and a part of the answer.
pub(crate) struct ServeMcpTestCase {
    pub description: &'static str,
    pub token: Option<&'static str>,
    pub method: &'static str,
    pub params: &'static str,
    pub expected_status: u16,
    pub expected_part: &'static str,
}

/// An access token MCP signs in with: the status `tools/list` is answered with, and a part of the answer.
pub(crate) struct ServeAccessTokenTestCase {
    pub description: &'static str,
    pub token: String,
    pub expected_status: u16,
    pub expected_part: &'static str,
}

/// One publication a connected server follows: its ETag and document, and whether a client signing in after it lists the finance view.
pub(crate) struct ServeFollowTestCase {
    pub description: &'static str,
    pub etag: &'static str,
    /// The document published, built by one of the shop's semantic document helpers.
    pub published: fn() -> String,
    pub expected_finance: bool,
}

/// A connected server that stops before serving: the key it signs in with, and how it fails.
pub(crate) struct ServeConnectedRefusalTestCase {
    pub description: &'static str,
    /// The server, `{port}` standing for the fake SQLBuild server's port, and the target.
    pub source: (&'static str, &'static str),
    pub key: &'static str,
    pub expected_code: i32,
    pub expected_error: &'static str,
}

/// A run of the generated queries tests/cli/postgres_fuzz.py compares between `sqlmetric dev` and PostgreSQL 17, and whether dev is expected to keep PostgreSQL's answers and errors on every one.
pub(crate) struct DevPostgresFuzzTestCase {
    pub description: &'static str,
    pub queries_per_seed: &'static str,
    pub expected_keeps_postgres_answers: bool,
}

/// A view `describe_view` describes on `sqlmetric dev`, and its columns with their types, dimensions first.
pub(crate) struct McpDevColumnsTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub view: &'static str,
    pub expected_columns: &'static [&'static str],
}

/// Queries asked of one server alone, then all at once of a server with `dev_arguments`, and whether every answer equals the query's answer alone.
pub(crate) struct McpDevConcurrencyTestCase {
    pub description: &'static str,
    pub dev_arguments: &'static [&'static str],
    pub queries: &'static [&'static str],
    pub expected_as_alone: bool,
}

/// A `sqlmetric dev` run and the views `search_metrics` lists.
pub(crate) struct McpDevListingTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_views: &'static [&'static str],
    pub expected_stdout: &'static str,
    pub expected_stderr: &'static [&'static str],
}

/// A semantic SQL query `query_metrics` answers on `sqlmetric dev` started with `context`, and the rows by which its answer differs from what `sqlmetric query --sql` returns with the same context.
pub(crate) struct McpDevParityTestCase {
    pub description: &'static str,
    pub context: &'static [&'static str],
    pub sql: &'static str,
    pub expected_differences: &'static [&'static str],
}

/// A statement `query_metrics` refuses, and the part its refusal names.
pub(crate) struct McpDevRefusalTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_part: &'static str,
}

/// `sqlmetric dev` started with `context`: the regions `query_metrics` reads from the rls view, and whether each tool reads that view at all.
pub(crate) struct DevContextTestCase {
    pub description: &'static str,
    pub context: &'static [&'static str],
    pub expected_regions: &'static [&'static str],
    pub expected_rls_view: bool,
}

/// An MCP request to `sqlmetric dev` sending `host` and `origin` as its Host and Origin headers, when given, `{port}` standing for dev's port, and the status it is answered with.
pub(crate) struct DevOriginTestCase {
    pub description: &'static str,
    pub host: Option<&'static str>,
    pub origin: Option<&'static str>,
    pub expected_status: u16,
}

/// One publication a connected server follows: its ETag and document, and whether a request after it lists the finance view.
pub(crate) struct McpServeFollowTestCase {
    pub description: &'static str,
    pub etag: &'static str,
    /// The document published, built by one of the shop's semantic document helpers.
    pub published: fn() -> String,
    pub expected_finance: bool,
}

/// `sqlmetric serve` run with `listen`, an address without TLS, another flag or none, and the error its stderr holds.
pub(crate) struct McpServeListenTestCase {
    pub description: &'static str,
    pub listen: &'static [&'static str],
    pub expected_stderr: &'static str,
}

/// MCP clients querying `sqlmetric serve` with `tokens`: none of `secrets` is written to stdout or stderr, and stdout names each caller.
pub(crate) struct McpServeLogTestCase {
    pub description: &'static str,
    pub tokens: &'static [&'static str],
    pub secrets: &'static [&'static str],
    pub expected_stdout: &'static [&'static str],
}

/// `sqlmetric serve` started on a tokens file naming `before`, then restarted on it naming `after`: the status `tools/list` answers each of `tokens` with on each.
pub(crate) struct McpServeRestartTestCase {
    pub description: &'static str,
    pub before: &'static [(&'static str, &'static str, &'static str)],
    pub after: &'static [(&'static str, &'static str, &'static str)],
    pub tokens: &'static [&'static str],
    pub expected_before: &'static [u16],
    pub expected_after: &'static [u16],
}

/// An MCP client signing in to `sqlmetric serve` with `token`: the status `tools/list` is answered with, and the views `search_metrics` lists, or none.
pub(crate) struct McpServeSignInTestCase {
    pub description: &'static str,
    pub token: &'static str,
    pub expected_status: u16,
    pub expected_views: &'static [&'static str],
}

/// A `query_metrics` call to `sqlmetric serve` with a certificate, sent over `scheme`, http or https: whether it is answered, and how many rows, all of its caller's region, it reads.
pub(crate) struct McpServeTlsTestCase {
    pub description: &'static str,
    pub scheme: &'static str,
    pub expected_answered: bool,
    pub expected_rows: usize,
}

/// A query of a saved query's view that sets only its own order or only its own limit, and the rows MetricFlow 0.214.0 answers for `mf query --saved-query` with the same flag.
pub(crate) struct SavedQueryOverrideTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_rows: &'static [&'static str],
}

/// A `sqlmetric query` on the native shop, and the channels its rows print, in order.
pub(crate) struct OrderTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_channels: &'static [&'static str],
}
