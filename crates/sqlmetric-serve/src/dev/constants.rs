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

/// The settings `SHOW` answers as PostgreSQL 16.6 does, which drivers read on connecting: the name asked, lowercased with its words joined by spaces, the column it is answered under, and the value.
pub(crate) const SHOW_SETTINGS: &[(&str, &str, &str)] = &[
    ("server_version", "server_version", "16.6"),
    ("server_version_num", "server_version_num", "160006"),
    ("client_encoding", "client_encoding", "UTF8"),
    (
        "standard_conforming_strings",
        "standard_conforming_strings",
        "on",
    ),
    (
        "transaction_isolation",
        "transaction_isolation",
        "read committed",
    ),
    (
        "transaction isolation level",
        "transaction_isolation",
        "read committed",
    ),
];

/// The names `SHOW` takes for the time zone.
pub(crate) const TIME_ZONE_NAMES: [&str; 2] = ["timezone", "time zone"];

/// The column `SHOW` answers the time zone under, PostgreSQL's name for the setting.
pub(crate) const TIME_ZONE_COLUMN: &str = "TimeZone";

/// The time zone a connection that set none is in.
pub(crate) const TIME_ZONE: &str = "Etc/UTC";

/// Where datafusion-postgres keeps the time zone a connection set.
pub(crate) const TIME_ZONE_METADATA: &str = "timezone";

/// The `pg_*_is_visible` functions psql and SQLAlchemy call: every object they ask about is in `pg_catalog`, which is always on the search path.
pub(crate) const VISIBLE_IN_PG_CATALOG: [&str; 3] = [
    "pg_collation_is_visible",
    "pg_type_is_visible",
    "pg_function_is_visible",
];

/// The catalogs whose objects `pg_catalog.pg_description` describes, with each one's oid in PostgreSQL, which `classoid` names: `obj_description(oid, catalog)` reads the description of `oid` in `catalog`.
pub(crate) const DESCRIBED_CATALOGS: [(&str, i64); 13] = [
    ("pg_type", 1247),
    ("pg_proc", 1255),
    ("pg_am", 2601),
    ("pg_conversion", 2607),
    ("pg_language", 2612),
    ("pg_namespace", 2615),
    ("pg_operator", 2617),
    ("pg_extension", 3079),
    ("pg_collation", 3456),
    ("pg_ts_dict", 3600),
    ("pg_ts_parser", 3601),
    ("pg_ts_config", 3602),
    ("pg_ts_template", 3764),
];

/// `pg_size_pretty`'s units with the size below which each is used: bytes below 10 kB, then each larger unit below 20,480 of it.
pub(crate) const SIZE_UNITS: [(&str, u64); 6] = [
    ("bytes", 10 * 1024),
    ("kB", 20 * 1024 - 1),
    ("MB", 20 * 1024 - 1),
    ("GB", 20 * 1024 - 1),
    ("TB", 20 * 1024 - 1),
    ("PB", 20 * 1024 - 1),
];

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
