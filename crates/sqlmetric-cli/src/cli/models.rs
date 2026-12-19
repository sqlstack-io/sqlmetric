//! The command line's arguments.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use sqlmetric::planner::types::Dialect;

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
    /// A MetricFlow semantic_manifest.json to read instead, such as dbt's target/semantic_manifest.json.
    #[arg(long, global = true, conflicts_with = "project_dir")]
    pub manifest: Option<PathBuf>,
}

/// The commands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Validate the project, or with --metrics print the SQL answering a metric query.
    Compile(CompileArgs),
    /// Answer a metric query on a DuckDB database.
    Query(QueryCommandArgs),
    /// List the views, metrics and models, or show one in full.
    Schema(SchemaArgs),
}

/// `sqlmetric compile`'s arguments.
#[derive(Debug, Args)]
pub(crate) struct CompileArgs {
    #[command(flatten)]
    pub query: QueryArgs,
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
}

/// A metric query, the same for `compile` and `query`.
#[derive(Debug, Args)]
pub(crate) struct QueryArgs {
    /// A semantic view to ask: its default filters apply, --metrics and --group-by may name only its metrics and dimensions, and by default all of them.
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
}

impl QueryArgs {
    /// Whether any query flag is set, so `compile` plans a query instead of only validating.
    pub(crate) fn is_set(&self) -> bool {
        self.view.is_some()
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

impl OutputArgs {
    /// The format asked for, with --json taking precedence.
    pub(crate) fn chosen(&self) -> Format {
        if self.json { Format::Json } else { self.format }
    }
}
