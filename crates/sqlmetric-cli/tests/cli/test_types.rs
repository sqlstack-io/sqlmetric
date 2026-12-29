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

/// A `sqlmetric dev` run and the views `search_metrics` lists.
pub(crate) struct DevListingTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_views: &'static [&'static str],
    pub expected_stdout: &'static str,
    pub expected_stderr: &'static [&'static str],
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

/// An MCP request to `sqlmetric dev` sending `host` and `origin` as its Host and Origin headers, when given, `{port}` standing for dev's port, and the status it is answered with.
pub(crate) struct DevOriginTestCase {
    pub description: &'static str,
    pub host: Option<&'static str>,
    pub origin: Option<&'static str>,
    pub expected_status: u16,
}

/// A view `describe_view` describes on `sqlmetric dev`, and its columns with their types, dimensions first.
pub(crate) struct DevColumnsTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub view: &'static str,
    pub expected_columns: &'static [&'static str],
}

/// A semantic SQL query `query_metrics` answers on `sqlmetric dev` started with `context`, and the rows by which its answer differs from what `sqlmetric query --sql` returns with the same context.
pub(crate) struct DevParityTestCase {
    pub description: &'static str,
    pub context: &'static [&'static str],
    pub sql: &'static str,
    pub expected_differences: &'static [&'static str],
}

/// `sqlmetric dev` started with `context`: the regions `query_metrics` reads from the rls view, and whether each tool reads that view at all.
pub(crate) struct DevContextTestCase {
    pub description: &'static str,
    pub context: &'static [&'static str],
    pub expected_regions: &'static [&'static str],
    pub expected_rls_view: bool,
}

/// A statement `query_metrics` refuses, and the part its refusal names.
pub(crate) struct DevRefusalTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_part: &'static str,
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

/// Queries asked of one server alone, then all at once of a server with `dev_arguments`, and whether every answer equals the query's answer alone.
pub(crate) struct DevConcurrencyTestCase {
    pub description: &'static str,
    pub dev_arguments: &'static [&'static str],
    pub queries: &'static [&'static str],
    pub expected_as_alone: bool,
}

/// Callers of one `sqlmetric serve` reading the rls view through one cache, each a token and the `--context` that `sqlmetric dev` answers the same rows with; the regions each reads, and the answers the cache keeps.
pub(crate) struct ServeRlsTestCase {
    pub description: &'static str,
    pub callers: &'static [(&'static str, &'static str)],
    pub expected_regions: &'static [&'static [&'static str]],
    pub expected_answers_kept: usize,
}

/// An MCP client signing in to `sqlmetric serve` with `token`: the status `tools/list` is answered with, and the views `search_metrics` lists, or none.
pub(crate) struct ServeSignInTestCase {
    pub description: &'static str,
    pub token: &'static str,
    pub expected_status: u16,
    pub expected_views: &'static [&'static str],
}

/// MCP clients querying `sqlmetric serve` with `tokens`: none of `secrets` is written to stdout or stderr, and stdout names each caller.
pub(crate) struct ServeLogTestCase {
    pub description: &'static str,
    pub tokens: &'static [&'static str],
    pub secrets: &'static [&'static str],
    pub expected_stdout: &'static [&'static str],
}

/// `sqlmetric serve` started on a tokens file naming `before`, then restarted on it naming `after`: the status `tools/list` answers each of `tokens` with on each.
pub(crate) struct ServeRestartTestCase {
    pub description: &'static str,
    pub before: &'static [(&'static str, &'static str, &'static str)],
    pub after: &'static [(&'static str, &'static str, &'static str)],
    pub tokens: &'static [&'static str],
    pub expected_before: &'static [u16],
    pub expected_after: &'static [u16],
}

/// `sqlmetric serve` run with `listen`, an address without TLS, another flag or none, and the error its stderr holds.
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

/// A `query_metrics` call to `sqlmetric serve` with a certificate, sent over `scheme`, http or https: whether it is answered, and how many rows, all of its caller's region, it reads.
pub(crate) struct ServeTlsTestCase {
    pub description: &'static str,
    pub scheme: &'static str,
    pub expected_answered: bool,
    pub expected_rows: usize,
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

/// One publication a connected server follows: its ETag and document, and whether a request after it lists the finance view.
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
