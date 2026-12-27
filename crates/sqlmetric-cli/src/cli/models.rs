//! The command line's arguments.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use sqlmetric::planner::types::Dialect;
use sqlmetric::render::types::OutputFormat;

/// Define metrics once and compile them to warehouse SQL.
#[derive(Debug, Parser)]
#[command(name = "sqlmetric", version, about)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub source: SourceArgs,
    #[command(subcommand)]
    pub command: Command,
}

/// Where the project is read from.
#[derive(Debug, Args)]
pub(crate) struct SourceArgs {
    /// The project directory, holding sqlmetric.toml and semantic/.
    #[arg(long, global = true, default_value = ".")]
    pub project_dir: PathBuf,
    /// A manifest to read instead: dbt's target/semantic_manifest.json, or SQLBuild's target/semantic.json.
    #[arg(long, global = true, conflicts_with = "project_dir")]
    pub manifest: Option<PathBuf>,
}

/// The commands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Validate the project, or with --metrics print the SQL answering a metric query, or with --view and --export the statements materializing a view.
    Compile(CompileArgs),
    /// Answer a metric query on a DuckDB database.
    Query(QueryCommandArgs),
    /// List the views, metrics and models, or show one in full.
    Schema(SchemaArgs),
    /// Serve the semantic views to SQL clients and BI tools over the Postgres wire protocol, on 127.0.0.1 only, without signing anyone in.
    Dev(DevArgs),
    /// Serve the semantic views to SQL clients and BI tools over the Postgres wire protocol, signing each client in with its token as its password, so it reads its own caller's views.
    Serve(ServeArgs),
}

/// `sqlmetric dev`'s arguments.
#[derive(Debug, Args)]
pub(crate) struct DevArgs {
    #[command(flatten)]
    pub served: ServedArgs,
    /// The port to listen on at 127.0.0.1.
    #[arg(long, default_value_t = 5433)]
    pub port: u16,
    /// A caller context value that @@CTX:key reads in a view's rls rules and default filters, for every client of this server, such as region=EMEA. Repeat for more.
    #[arg(long = "context", value_name = "KEY=VALUE")]
    pub context: Vec<String>,
}

/// `sqlmetric serve`'s arguments.
#[derive(Debug, Args)]
pub(crate) struct ServeArgs {
    #[command(flatten)]
    pub served: ServedArgs,
    /// The address and port to listen on. An address other machines reach needs --tls-cert and --tls-key.
    #[arg(long, value_name = "ADDRESS:PORT", default_value = "127.0.0.1:5432")]
    pub listen: std::net::SocketAddr,
    /// Also answer MCP clients over HTTP at /mcp on this address and port, such as 127.0.0.1:8080, signing them in with a bearer token: a token of --tokens, or an OAuth access token when the tokens file has an [oauth] table. An address other machines reach needs --tls-cert and --tls-key.
    #[arg(long, value_name = "ADDRESS:PORT")]
    pub http: Option<std::net::SocketAddr>,
    /// A TOML file naming each caller under [tokens.SHA256], the SHA-256 of its token in hex, with its name and its context table, which @@CTX:key reads. A client signs in with its token as its password. An [oauth] table names the issuer of OAuth access tokens MCP clients sign in with: its issuer, this server's resource URL, its jwks_uri, and a context table naming the claim each context key is read from.
    #[arg(long, value_name = "FILE")]
    pub tokens: PathBuf,
    /// The PEM certificate chain to encrypt connections with, the server's certificate first; every client must then connect with TLS.
    #[arg(long, value_name = "FILE", requires = "tls_key")]
    pub tls_cert: Option<PathBuf>,
    /// The PEM private key of --tls-cert.
    #[arg(long, value_name = "FILE", requires = "tls_cert")]
    pub tls_key: Option<PathBuf>,
    /// Read the project from this SQLBuild server, such as https://sqb.example.com, instead of the project directory: the semantic layer --sqb-target's current snapshot published at --location, read again every --follow-seconds, so clients that sign in after a new snapshot read its views. Signs in with the service-account key in SQLMETRIC_SQB_KEY.
    #[arg(long, value_name = "URL", requires_all = ["location", "sqb_target"])]
    pub sqb_server: Option<String>,
    /// The id of the SQLBuild location whose target --sqb-server reads.
    #[arg(long, value_name = "ID", requires = "sqb_server")]
    pub location: Option<String>,
    /// The SQLBuild target whose current snapshot's semantic layer is served.
    #[arg(long, value_name = "NAME", requires = "sqb_server")]
    pub sqb_target: Option<String>,
    /// Seconds between reads of the project from --sqb-server.
    #[arg(long, value_name = "SECONDS", default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..))]
    pub follow_seconds: u64,
}

/// What `sqlmetric dev` and `sqlmetric serve` read and keep: the target, the result cache and the query log.
#[derive(Debug, Args)]
pub(crate) struct ServedArgs {
    /// The DuckDB database file holding the project's relations, opened read-only.
    #[arg(long)]
    pub target: PathBuf,
    /// Answer every query from the target, without reading or writing the result cache.
    #[arg(long, conflicts_with_all = ["cache_dir", "cache_ttl"])]
    pub no_cache: bool,
    /// The directory the result cache keeps its Parquet files in; by default, sqlmetric in the user's cache directory, such as ~/.cache/sqlmetric.
    #[arg(long, value_name = "DIR")]
    pub cache_dir: Option<PathBuf>,
    /// The most megabytes the result cache keeps; the least recently read answers are removed first.
    #[arg(long, value_name = "MB", default_value_t = 1024)]
    pub cache_size: u64,
    /// Seconds an answer stays cached after it is written. Without it, an answer stays until the target's data changes or the cache is full.
    #[arg(long, value_name = "SECONDS")]
    pub cache_ttl: Option<u64>,
    /// Append each statement clients send, as one JSON line with the client, the protocol step, the SQL and any parameters, to this file, so a BI tool's session can be replayed.
    #[arg(long, value_name = "FILE")]
    pub log_queries: Option<PathBuf>,
}

/// `sqlmetric compile`'s arguments.
#[derive(Debug, Args)]
pub(crate) struct CompileArgs {
    #[command(flatten)]
    pub query: QueryArgs,
    /// Print the statements that materialize --view's export: the whole view, as a table or view in the export's schema.
    #[arg(long, requires = "view", conflicts_with_all = ["sql", "metrics", "group_by", "filters", "start_time", "end_time", "context"])]
    pub export: bool,
    #[command(flatten)]
    pub output: OutputArgs,
}

/// `sqlmetric query`'s arguments.
#[derive(Debug, Args)]
pub(crate) struct QueryCommandArgs {
    #[command(flatten)]
    pub query: QueryArgs,
    /// The DuckDB database file holding the project's relations, opened read-only. DuckDB names its catalog after the file, so relations in shop.main_marts need shop.duckdb.
    #[arg(long)]
    pub target: PathBuf,
    /// How the result is printed.
    #[arg(long, value_enum, default_value_t = ResultFormat::Table)]
    pub format: ResultFormat,
    /// A file to write the result to instead of stdout; --format parquet needs one.
    #[arg(long)]
    pub output: Option<PathBuf>,
}

/// A metric query, the same for `compile` and `query`.
#[derive(Debug, Args)]
pub(crate) struct QueryArgs {
    /// Semantic SQL over a view, such as "SELECT order__channel, revenue FROM sales GROUP BY 1", instead of the other query flags.
    #[arg(long, conflicts_with_all = ["view", "metrics", "group_by", "filters", "start_time", "end_time"])]
    pub sql: Option<String>,
    /// A semantic view to ask: its default filters apply, --metrics and --group-by may name only its metrics and dimensions, and by default all of them. --group-by alone lists the dimensions' values where one of the view's metrics has a value.
    #[arg(long)]
    pub view: Option<String>,
    /// The metrics, comma-separated, such as revenue,order_count.
    #[arg(long, value_delimiter = ',')]
    pub metrics: Vec<String>,
    /// The dimensions to group by, comma-separated, such as metric_time__month,customer__region__region_name.
    #[arg(long, value_delimiter = ',')]
    pub group_by: Vec<String>,
    /// A filter every metric applies, such as "customer__is_employee = false"; MetricFlow's {{ Dimension(...) }} also works. Repeat for more.
    #[arg(long = "where")]
    pub filters: Vec<String>,
    /// The SQL dialect to write: duckdb, or bigquery or databricks through SQLBabel's proven translations.
    #[arg(long, value_enum, default_value_t = DialectArg::Duckdb)]
    pub dialect: DialectArg,
    /// The first moment of metric time to read, such as 2025-01-01.
    #[arg(long)]
    pub start_time: Option<String>,
    /// The last moment of metric time to read, inclusive, such as 2025-12-31.
    #[arg(long)]
    pub end_time: Option<String>,
    /// A caller context value that @@CTX:key reads in a view's rls rules and default filters, such as region=EMEA; a JSON number or boolean keeps its type, and a JSON string such as store="12" stays text. Repeat for more.
    #[arg(long = "context", value_name = "KEY=VALUE")]
    pub context: Vec<String>,
}

/// A SQL dialect `compile` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum DialectArg {
    /// DuckDB, the planner's own SQL.
    Duckdb,
    /// Google BigQuery.
    Bigquery,
    /// Databricks SQL.
    Databricks,
}

impl DialectArg {
    /// The library's dialect.
    pub(crate) fn dialect(self) -> Dialect {
        match self {
            DialectArg::Duckdb => Dialect::Duckdb,
            DialectArg::Bigquery => Dialect::Bigquery,
            DialectArg::Databricks => Dialect::Databricks,
        }
    }
}

/// How `sqlmetric query` prints its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ResultFormat {
    /// Aligned columns for people.
    Table,
    /// One JSON object per row, in an array.
    Json,
    /// CSV with a header row.
    Csv,
    /// Parquet with the result's own types, written to --output.
    Parquet,
}

impl QueryArgs {
    /// Whether any query flag is set, so `compile` plans a query instead of only validating.
    pub(crate) fn is_set(&self) -> bool {
        self.sql.is_some()
            || self.view.is_some()
            || !self.metrics.is_empty()
            || !self.group_by.is_empty()
            || !self.filters.is_empty()
            || self.start_time.is_some()
            || self.end_time.is_some()
    }
}

/// `sqlmetric schema`'s arguments.
#[derive(Debug, Args)]
pub(crate) struct SchemaArgs {
    /// A view, metric or semantic model to show in full.
    pub name: Option<String>,
    #[command(flatten)]
    pub output: OutputArgs,
}

/// How a command prints its result.
#[derive(Debug, Args)]
pub(crate) struct OutputArgs {
    /// `text` for people, `json` for programs.
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
    /// Shorthand for --format json.
    #[arg(long)]
    pub json: bool,
}

/// An output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// Text for people.
    Text,
    /// JSON for programs.
    Json,
}

impl From<Format> for OutputFormat {
    fn from(format: Format) -> Self {
        match format {
            Format::Text => Self::Text,
            Format::Json => Self::Json,
        }
    }
}

impl OutputArgs {
    /// The format asked for, with --json taking precedence.
    pub(crate) fn chosen(&self) -> Format {
        if self.json { Format::Json } else { self.format }
    }
}
