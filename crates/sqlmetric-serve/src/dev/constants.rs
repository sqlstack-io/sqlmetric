//! Fixed names and addresses.

/// The only address `sqlmetric dev` listens on: it signs no one in, so it serves this machine only.
pub const DEV_HOST: &str = "127.0.0.1";

/// The database name clients see, as `current_database()`.
pub const DATABASE: &str = "sqlmetric";

/// The schema the semantic views are listed in.
pub const SCHEMA: &str = "public";

/// What `version()` answers: PostgreSQL's form, with the version the server reports at startup (pgwire's `server_version`), since clients such as SQLAlchemy refuse a server whose version they cannot read.
pub(crate) const VERSION_TEXT: &str = concat!(
    "PostgreSQL 16.6 (sqlmetric dev ",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// The protocol steps a query log line names: a simple query, and an extended query's parse and execute.
pub(crate) const SIMPLE_PROTOCOL: &str = "simple";
pub(crate) const PARSE_PROTOCOL: &str = "parse";
pub(crate) const EXECUTE_PROTOCOL: &str = "execute";

/// The DataFusion functions a query reading a semantic view may call, anywhere in it: pure scalar functions, plus the clock, which DataFusion folds to one literal per query before any filter reaches the core. Catalog queries that read no view keep every function, so clients can introspect.
pub(crate) const VIEW_QUERY_FUNCTIONS: &[&str] = &[
    "abs",
    "ceil",
    "floor",
    "round",
    "trunc",
    "signum",
    "power",
    "pow",
    "sqrt",
    "cbrt",
    "exp",
    "ln",
    "log",
    "log2",
    "log10",
    "greatest",
    "least",
    "coalesce",
    "nullif",
    "nvl",
    "nvl2",
    "lower",
    "upper",
    "trim",
    "btrim",
    "ltrim",
    "rtrim",
    "length",
    "char_length",
    "character_length",
    "substr",
    "substring",
    "left",
    "right",
    "lpad",
    "rpad",
    "replace",
    "reverse",
    "concat",
    "concat_ws",
    "starts_with",
    "ends_with",
    "strpos",
    "split_part",
    "initcap",
    "date_trunc",
    "datetrunc",
    "date_part",
    "datepart",
    "date_bin",
    "make_date",
    "to_date",
    "to_char",
    "to_timestamp",
    "now",
    "current_date",
    "current_time",
];

/// How long ago the target must have last changed for an answer read from it to be kept: longer than the coarsest file clock tick, so a write in the same tick as the read is never hidden.
pub(crate) const SETTLE_TIME: std::time::Duration = std::time::Duration::from_secs(2);

/// The time grains a view lists metric time at, finest first.
pub(crate) const TIME_GRAINS: [&str; 5] = ["day", "week", "month", "quarter", "year"];

/// The dimension a view names to offer metric time, listed once per grain.
pub(crate) const METRIC_TIME: &str = "metric_time";
