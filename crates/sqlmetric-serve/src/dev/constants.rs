//! Fixed names and addresses.

/// The only address `sqlmetric dev` listens on: it signs no one in, so it serves this machine only.
pub const DEV_HOST: &str = "127.0.0.1";

/// The database name clients see, as `current_database()`.
pub const DATABASE: &str = "sqlmetric";

/// The schema of the SQL standard's catalog views, which clients query by name but which is not listed among the database's schemas.
pub(crate) const INFORMATION_SCHEMA: &str = "information_schema";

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

/// PostgreSQL 16's `information_schema.columns`, the columns clients read from it, over `pg_catalog`: each column of each relation, its type under the SQL standard's name in `data_type` and under PostgreSQL's in `udt_name`, and the sizes PostgreSQL reports for the types the views use. `{database}` is the database's name.
pub(crate) const INFORMATION_SCHEMA_COLUMNS: &str = "\
SELECT '{database}' AS table_catalog, n.nspname AS table_schema, c.relname AS table_name, \
a.attname AS column_name, CAST(a.attnum AS INT) AS ordinal_position, \
CAST(NULL AS VARCHAR) AS column_default, CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END AS is_nullable, \
CASE WHEN t.typelem <> 0 AND t.typlen = -1 THEN 'ARRAY' \
WHEN t.typname = 'int2' THEN 'smallint' WHEN t.typname = 'int4' THEN 'integer' \
WHEN t.typname = 'int8' THEN 'bigint' WHEN t.typname = 'float4' THEN 'real' \
WHEN t.typname = 'float8' THEN 'double precision' WHEN t.typname = 'bool' THEN 'boolean' \
WHEN t.typname = 'varchar' THEN 'character varying' WHEN t.typname = 'bpchar' THEN 'character' \
WHEN t.typname = 'timestamp' THEN 'timestamp without time zone' \
WHEN t.typname = 'timestamptz' THEN 'timestamp with time zone' \
WHEN t.typname = 'time' THEN 'time without time zone' \
WHEN t.typname = 'timetz' THEN 'time with time zone' ELSE t.typname END AS data_type, \
CAST(NULL AS INT) AS character_maximum_length, \
CASE WHEN t.typname IN ('text', 'varchar', 'bpchar') THEN 1073741824 END AS character_octet_length, \
CASE t.typname WHEN 'int2' THEN 16 WHEN 'int4' THEN 32 WHEN 'int8' THEN 64 \
WHEN 'float4' THEN 24 WHEN 'float8' THEN 53 END AS numeric_precision, \
CASE WHEN t.typname IN ('int2', 'int4', 'int8', 'float4', 'float8') THEN 2 END AS numeric_precision_radix, \
CASE WHEN t.typname IN ('int2', 'int4', 'int8') THEN 0 END AS numeric_scale, \
CASE WHEN t.typname = 'date' THEN 0 WHEN t.typname IN ('timestamp', 'timestamptz', 'time', 'timetz') THEN 6 END AS datetime_precision, \
CAST(NULL AS VARCHAR) AS interval_type, CAST(NULL AS VARCHAR) AS character_set_catalog, \
CAST(NULL AS VARCHAR) AS character_set_schema, CAST(NULL AS VARCHAR) AS character_set_name, \
CAST(NULL AS VARCHAR) AS collation_catalog, CAST(NULL AS VARCHAR) AS collation_schema, \
CAST(NULL AS VARCHAR) AS collation_name, CAST(NULL AS VARCHAR) AS domain_catalog, \
CAST(NULL AS VARCHAR) AS domain_schema, CAST(NULL AS VARCHAR) AS domain_name, \
'{database}' AS udt_catalog, tn.nspname AS udt_schema, t.typname AS udt_name, \
CAST(a.attnum AS VARCHAR) AS dtd_identifier, 'NO' AS is_updatable \
FROM pg_catalog.pg_attribute a \
JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
JOIN pg_catalog.pg_namespace tn ON tn.oid = t.typnamespace \
WHERE a.attnum > 0 AND NOT a.attisdropped";

/// The `pg_catalog` columns of type `regproc`, which the bundled catalog holds as their function's name and `RegprocByName` matches a function's oid against by that name.
pub(crate) const REGPROC_COLUMNS: [&str; 13] = [
    "typinput",
    "typoutput",
    "typreceive",
    "typsend",
    "typmodin",
    "typmodout",
    "typanalyze",
    "aggfnoid",
    "aggtransfn",
    "aggfinalfn",
    "oprcode",
    "oprrest",
    "oprjoin",
];

/// The column holding each catalog row's oid, which `RegprocByName` reads as a function's when its relation also has `FUNCTION_NAME`.
pub(crate) const OID_COLUMN: &str = "oid";

/// `pg_proc`'s column naming each function, which a `regproc` prints as.
pub(crate) const FUNCTION_NAME: &str = "proname";
