//! The command line's arguments.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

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
    /// Validate the project: references, columns, join paths and the time spine.
    Compile(OutputArgs),
    /// List the views, metrics and models, or show one in full.
    Schema(SchemaArgs),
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
