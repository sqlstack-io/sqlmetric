//! Fixed names and addresses.

use datafusion::arrow::datatypes::DataType;
use datafusion::sql::sqlparser::ast::BinaryOperator;

use crate::dev::models::{CatalogArrayColumn, DateField, LetterCase};

/// The only address `sqlmetric dev` listens on: it signs no one in, so it serves this machine only.
pub const DEV_HOST: &str = "127.0.0.1";

/// How long the server waits before accepting again after a connection could not be accepted, so it does not spin while, say, no file descriptor is left.
pub(crate) const ACCEPT_RETRY: std::time::Duration = std::time::Duration::from_millis(100);

/// The database name clients see, as `current_database()`.
pub const DATABASE: &str = "sqlmetric";

/// The schema of the SQL standard's catalog views, which clients query by name but which is not listed among the database's schemas.
pub(crate) const INFORMATION_SCHEMA: &str = "information_schema";

/// PostgreSQL's own catalog schema, which the recorded catalog answers.
pub(crate) const PG_CATALOG: &str = "pg_catalog";

/// The reg type a relation name is cast to for its oid, which PostgreSQL looks up along its search path, `pg_catalog` first.
pub(crate) const REGCLASS: &str = "regclass";

/// The reg type a type name is cast to for its oid, which PostgreSQL writes in its answers as the type's name.
pub(crate) const REGTYPE: &str = "regtype";

/// Each reg type a name is cast to for its oid, with the lookup that answers it, whose `$1` is the name: a relation's, unqualified or in its schema, a schema's, a type's or a function's. Each lookup is an aggregate, so it answers one row, or NULL, even for a function name that is overloaded.
pub(crate) const REG_CAST_LOOKUPS: [(&str, &str); 4] = [
    (
        REGCLASS,
        "SELECT max(c.oid) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON c.relnamespace = n.oid \
         CROSS JOIN (SELECT parse_ident($1::TEXT) AS parts) \
         WHERE (array_length(parts, 1) = 1 AND n.nspname = current_schema() AND c.relname = parts[1]) \
         OR (array_length(parts, 1) = 2 AND n.nspname = parts[1] AND c.relname = parts[2])",
    ),
    (
        "regnamespace",
        "SELECT max(oid) FROM pg_catalog.pg_namespace WHERE nspname = $1",
    ),
    (REGTYPE, "SELECT sqlmetric_regtype($1::TEXT)"),
    (
        "regproc",
        "SELECT max(oid) FROM pg_catalog.pg_proc WHERE proname = $1",
    ),
];

/// PostgreSQL's `ARRAY(query)`, the aggregate DataFusion answers it with, the function that answers an empty array where the aggregate finds no rows, and an empty array.
pub(crate) const ARRAY: &str = "array";
pub(crate) const ARRAY_AGG: &str = "array_agg";
pub(crate) const COALESCE: &str = "coalesce";
pub(crate) const MAKE_ARRAY: &str = "make_array";

/// The value a `SET` gives a setting to restore its default, and the name `RESET` gives the time zone.
pub(crate) const DEFAULT_VALUE: &str = "default";
pub(crate) const TIME_ZONE_SETTING: &str = "timezone";

/// The list setting whose quoted names keep their quotes, as PostgreSQL shows `"$user"`, and the prefix a setting the client gave on connecting is kept under, for `RESET` to restore.
pub(crate) const SEARCH_PATH_SETTING: &str = "search_path";

/// PostgreSQL's SQLSTATE for a `name` past its 63 bytes.
pub(crate) const NAME_TOO_LONG: &str = "42622";

/// The most bytes a binary `name` parameter holds: `NAMEDATALEN` less its terminator.
pub(crate) const NAME_BYTES: usize = 63;

/// The setting whose words PostgreSQL shows in upper case, as `ISO, MDY`, which pgjdbc requires its report to start with.
pub(crate) const DATESTYLE_SETTING: &str = "datestyle";

/// The setting naming how an `interval` is written as text.
pub(crate) const INTERVAL_STYLE_SETTING: &str = "intervalstyle";

/// The start of each `DateStyle` that writes dates and times as ISO 8601, in upper case.
pub(crate) const ISO_DATE_STYLE: &str = "ISO";

/// The `IntervalStyle` PostgreSQL writes intervals in by default, as `1 day 02:00:00`.
pub(crate) const POSTGRES_INTERVAL_STYLE: &str = "postgres";
pub(crate) const STARTUP_SETTING_PREFIX: &str = "sqlmetric.startup.";

/// The function reading a setting, which dev answers from the connection's settings for those it keeps.
pub(crate) const CURRENT_SETTING: &str = "current_setting";

/// The one position an `ORDER BY` of `ARRAY(SELECT ...)`'s one column may name.
pub(crate) const FIRST_POSITION: &str = "1";

/// The position of a string's first character, where a cast to a bounded character type keeps its characters from.
pub(crate) const FIRST_CHARACTER: &str = "1";

/// The length of `character` and `char` written without one, as PostgreSQL reads them.
pub(crate) const DEFAULT_CHARACTER_LENGTH: u64 = 1;

/// The calls a cast to `varchar(n)` or `char(n)` is planned as: its first `n` characters, a `char(n)`'s without their trailing spaces, which PostgreSQL ignores in its comparisons and drops when it reads one as text, and padded to `n` with spaces where it is a column of the statement's outermost select, as PostgreSQL writes it.
pub(crate) const SUBSTR: &str = "substr";
pub(crate) const RTRIM: &str = "rtrim";
pub(crate) const RPAD: &str = "rpad";

/// The name PostgreSQL gives a column that is a cast to `character varying` of no named column or call.
pub(crate) const VARCHAR_NAME: &str = "varchar";

/// The type `sql_rewrites` casts an outermost column of a bounded character type to, its arguments that type's oid and modifier, which the type planner reads as text marked `CHARACTER_TYPE_KEY`, so the column is described as PostgreSQL describes it.
pub(crate) const CHARACTER_TYPE_MARKER: &str = "sqlmetric_character";

/// The type `padded_characters` casts a statement's refused cast to, its arguments the SQLSTATE and reason, which the type planner refuses the statement with.
pub(crate) const CHARACTER_REFUSAL_MARKER: &str = "sqlmetric_refused_character";

/// The field metadata naming the PostgreSQL type of a text column, as its oid and type modifier, `1042:7` for a `character(3)`.
pub(crate) const CHARACTER_TYPE_KEY: &str = "sqlmetric.character";

/// The longest `character` or `character varying` PostgreSQL 17 declares.
pub(crate) const MAX_CHARACTER_LENGTH: u64 = 10_485_760;

/// The name PostgreSQL gives a column it names by neither a column, a call nor a type.
pub(crate) const UNNAMED_COLUMN: &str = "?column?";

/// The catalog tables dev never holds a row of, as it has no row policies and publishes nothing, and the column and value by which `pg_constraint` reads the foreign keys it never holds either: a select reading rows only from them answers none (`empty_catalogs`), and a test fails should the recorded catalog ever hold one.
pub(crate) const EMPTY_CATALOG_TABLES: [&str; 4] = [
    "pg_policy",
    "pg_publication",
    "pg_publication_namespace",
    "pg_publication_rel",
];
pub(crate) const FOREIGN_KEYS: (&str, &str, &str) = ("pg_constraint", "contype", "f");

/// The function DataFusion answers `x = ANY(array)` with.
pub(crate) const ARRAY_CONTAINS: &str = "array_contains";

/// PostgreSQL's registers a client may write without parentheses that sqlparser reads as columns, and the call DataFusion answers each with.
pub(crate) const BARE_REGISTERS: [(&str, &str); 1] = [("current_schema", "current_schema")];

/// PostgreSQL's registers DataFusion knows under another name, and that name.
pub(crate) const RENAMED_REGISTERS: [(&str, &str); 3] = [
    ("current_user", "session_user"),
    ("user", "session_user"),
    ("current_catalog", "current_database"),
];

/// The registers sqlparser reads only without parentheses, so a call renamed to one keeps none.
pub(crate) const PARENTHESIS_LESS_REGISTERS: [&str; 4] =
    ["current_catalog", "current_user", "session_user", "user"];

/// The regex operators a client may call as `OPERATOR(pg_catalog.~)`, and the builtin operator DataFusion knows each as.
pub(crate) const REGEX_OPERATORS: [(&str, BinaryOperator); 4] = [
    ("~", BinaryOperator::PGRegexMatch),
    ("~*", BinaryOperator::PGRegexIMatch),
    ("!~", BinaryOperator::PGRegexNotMatch),
    ("!~*", BinaryOperator::PGRegexNotIMatch),
];

/// What a column selected beside a wildcard that also selects it is named with, before its name, since DataFusion refuses two columns of one name.
pub(crate) const DUPLICATE_ALIAS_PREFIX: &str = "__alias_";

/// The function clients read the server's version with, and the name PostgreSQL gives its column.
pub(crate) const VERSION: &str = "version";

/// The aggregate a correlated scalar subquery's column is taken through (`SingleValue`), the function the outer row reads its answer with (`SingleRow`), and PostgreSQL's message when the subquery returns more than one row.
pub(crate) const SINGLE_VALUE: &str = "sqlmetric_single_value";
pub(crate) const SINGLE_ROW: &str = "sqlmetric_single_row";
pub(crate) const TOO_MANY_SUBQUERY_ROWS: &str =
    "more than one row returned by a subquery used as an expression";

/// The function a reg cast passed to `format()` is answered with, refusing it, since dev holds reg types as oids where PostgreSQL's `format()` writes the name.
pub(crate) const FORMAT_REG_ARGUMENT: &str = "sqlmetric_format_reg_argument";

/// How PostgreSQL writes a boolean as text, as `format()` takes one.
pub(crate) const POSTGRES_TRUE: &str = "t";
pub(crate) const POSTGRES_FALSE: &str = "f";

/// The name a projection gives the mark that answers a correlated `EXISTS` it selects, numbered from 0 within the projection's input.
pub(crate) const EXISTS_MARK: &str = "__sqlmetric_exists_";

/// Why a subquery whose outer condition was moved out of its filter fails when more than one row meets its other conditions: dev cannot tell how many of them the moved condition keeps, so it cannot tell PostgreSQL's answer from its failure.
pub(crate) const MOVED_SUBQUERY_ROWS: &str = "sqlmetric dev cannot answer a scalar subquery that compares the outer row other than by equality when more than one row meets its other conditions; this statement is refused";

/// The schema the semantic views are listed in.
pub const SCHEMA: &str = "public";

/// The PostgreSQL version dev reports, that of the recorded catalog it answers, and the setting it is reported as at startup.
pub(crate) const SERVER_VERSION: &str = "17.12";
pub(crate) const SERVER_VERSION_SETTING: &str = "server_version";

/// What `version()` answers: PostgreSQL's form, with `SERVER_VERSION`, since clients such as SQLAlchemy refuse a server whose version they cannot read.
pub(crate) const VERSION_TEXT: &str = concat!(
    "PostgreSQL 17.12 (sqlmetric dev ",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// The settings `SHOW` and `current_setting` answer as PostgreSQL 17.12 does, which drivers read on connecting: the name asked, lowercased with its words joined by spaces, the column it is answered under, and the value.
pub(crate) const SHOW_SETTINGS: &[(&str, &str, &str)] = &[
    ("server_version", "server_version", SERVER_VERSION),
    ("server_version_num", "server_version_num", "170012"),
    ("client_encoding", "client_encoding", "UTF8"),
    ("block_size", "block_size", "8192"),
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

/// Where the time zone a connection set is kept in its metadata.
pub(crate) const TIME_ZONE_METADATA: &str = "timezone";

/// The `TimeZone` values naming UTC, lowercased, in which dev's `timestamp with time zone` answers are PostgreSQL's.
pub(crate) const UTC_ZONES: [&str; 18] = [
    "utc",
    "etc/utc",
    "uct",
    "etc/uct",
    "gmt",
    "etc/gmt",
    "gmt0",
    "etc/gmt0",
    "z",
    "zulu",
    "universal",
    "etc/universal",
    "greenwich",
    "+00",
    "+00:00",
    "0",
    "default",
    "local",
];

/// The `pg_*_is_visible` functions psql and SQLAlchemy call: every object they ask about is in `pg_catalog`, which is always on the search path.
pub(crate) const VISIBLE_IN_PG_CATALOG: [&str; 4] = [
    "pg_table_is_visible",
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
    "extract",
    "numeric",
    "sqlmetric_numeric_literal",
    "numeric_div",
    "sqlmetric_numeric_mul",
    "sqlmetric_nonzero",
    "sqlmetric_justify_hours",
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

/// PostgreSQL 17's `information_schema.columns`, with all its columns, over `pg_catalog`: each column of each relation, its type under the SQL standard's name in `data_type` and under PostgreSQL's in `udt_name`, and the sizes PostgreSQL reports for the types the views use. No column is an identity or generated, and none can be updated. `{database}` is the database's name.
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
CAST(NULL AS VARCHAR) AS interval_type, CAST(NULL AS INT) AS interval_precision, \
CAST(NULL AS VARCHAR) AS character_set_catalog, \
CAST(NULL AS VARCHAR) AS character_set_schema, CAST(NULL AS VARCHAR) AS character_set_name, \
CAST(NULL AS VARCHAR) AS collation_catalog, CAST(NULL AS VARCHAR) AS collation_schema, \
CAST(NULL AS VARCHAR) AS collation_name, CAST(NULL AS VARCHAR) AS domain_catalog, \
CAST(NULL AS VARCHAR) AS domain_schema, CAST(NULL AS VARCHAR) AS domain_name, \
'{database}' AS udt_catalog, tn.nspname AS udt_schema, t.typname AS udt_name, \
CAST(NULL AS VARCHAR) AS scope_catalog, CAST(NULL AS VARCHAR) AS scope_schema, \
CAST(NULL AS VARCHAR) AS scope_name, CAST(NULL AS INT) AS maximum_cardinality, \
CAST(a.attnum AS VARCHAR) AS dtd_identifier, 'NO' AS is_self_referencing, 'NO' AS is_identity, \
CAST(NULL AS VARCHAR) AS identity_generation, CAST(NULL AS VARCHAR) AS identity_start, \
CAST(NULL AS VARCHAR) AS identity_increment, CAST(NULL AS VARCHAR) AS identity_maximum, \
CAST(NULL AS VARCHAR) AS identity_minimum, 'NO' AS identity_cycle, 'NEVER' AS is_generated, \
CAST(NULL AS VARCHAR) AS generation_expression, 'NO' AS is_updatable \
FROM pg_catalog.pg_attribute a \
JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
JOIN pg_catalog.pg_namespace tn ON tn.oid = t.typnamespace \
WHERE a.attnum > 0 AND NOT a.attisdropped";

/// PostgreSQL 16's `information_schema.key_column_usage`, `table_constraints`, `referential_constraints` and `constraint_column_usage`, with their columns and no row. A semantic view has no key or constraint, so none is listed; the recorded `pg_constraint` holds only the keys of PostgreSQL's own catalogs, which these views leave out.
pub(crate) const INFORMATION_SCHEMA_KEY_COLUMN_USAGE: &str = "\
SELECT CAST(NULL AS VARCHAR) AS constraint_catalog, CAST(NULL AS VARCHAR) AS constraint_schema, \
CAST(NULL AS VARCHAR) AS constraint_name, CAST(NULL AS VARCHAR) AS table_catalog, \
CAST(NULL AS VARCHAR) AS table_schema, CAST(NULL AS VARCHAR) AS table_name, \
CAST(NULL AS VARCHAR) AS column_name, CAST(NULL AS INT) AS ordinal_position, \
CAST(NULL AS INT) AS position_in_unique_constraint WHERE false";
pub(crate) const INFORMATION_SCHEMA_TABLE_CONSTRAINTS: &str = "\
SELECT CAST(NULL AS VARCHAR) AS constraint_catalog, CAST(NULL AS VARCHAR) AS constraint_schema, \
CAST(NULL AS VARCHAR) AS constraint_name, CAST(NULL AS VARCHAR) AS table_catalog, \
CAST(NULL AS VARCHAR) AS table_schema, CAST(NULL AS VARCHAR) AS table_name, \
CAST(NULL AS VARCHAR) AS constraint_type, CAST(NULL AS VARCHAR) AS is_deferrable, \
CAST(NULL AS VARCHAR) AS initially_deferred, CAST(NULL AS VARCHAR) AS enforced, \
CAST(NULL AS VARCHAR) AS nulls_distinct WHERE false";
pub(crate) const INFORMATION_SCHEMA_REFERENTIAL_CONSTRAINTS: &str = "\
SELECT CAST(NULL AS VARCHAR) AS constraint_catalog, CAST(NULL AS VARCHAR) AS constraint_schema, \
CAST(NULL AS VARCHAR) AS constraint_name, CAST(NULL AS VARCHAR) AS unique_constraint_catalog, \
CAST(NULL AS VARCHAR) AS unique_constraint_schema, CAST(NULL AS VARCHAR) AS unique_constraint_name, \
CAST(NULL AS VARCHAR) AS match_option, CAST(NULL AS VARCHAR) AS update_rule, \
CAST(NULL AS VARCHAR) AS delete_rule WHERE false";
pub(crate) const INFORMATION_SCHEMA_CONSTRAINT_COLUMN_USAGE: &str = "\
SELECT CAST(NULL AS VARCHAR) AS table_catalog, CAST(NULL AS VARCHAR) AS table_schema, \
CAST(NULL AS VARCHAR) AS table_name, CAST(NULL AS VARCHAR) AS column_name, \
CAST(NULL AS VARCHAR) AS constraint_catalog, CAST(NULL AS VARCHAR) AS constraint_schema, \
CAST(NULL AS VARCHAR) AS constraint_name WHERE false";

/// `information_schema.tables`, which dev answers with DataFusion's rows and PostgreSQL 17's columns: DataFusion's four, the five PostgreSQL leaves NULL for a table that is not self-referencing or typed, `is_insertable_into` (`YES` for a `BASE TABLE`, `NO` otherwise), `is_typed` (`NO`) and `commit_action` (NULL, as for any table that is not temporary).
pub(crate) const TABLES: &str = "tables";
pub(crate) const DATAFUSION_TABLE_COLUMNS: [&str; 4] =
    ["table_catalog", "table_schema", "table_name", TABLE_TYPE];
pub(crate) const TABLE_TYPE: &str = "table_type";
pub(crate) const NULL_TABLE_COLUMNS: [&str; 5] = [
    "self_referencing_column_name",
    "reference_generation",
    "user_defined_type_catalog",
    "user_defined_type_schema",
    "user_defined_type_name",
];
pub(crate) const IS_INSERTABLE_INTO: &str = "is_insertable_into";
pub(crate) const IS_TYPED: &str = "is_typed";
pub(crate) const COMMIT_ACTION: &str = "commit_action";
pub(crate) const BASE_TABLE: &str = "BASE TABLE";
pub(crate) const YES: &str = "YES";
pub(crate) const NO: &str = "NO";

/// The `information_schema` views answered as PostgreSQL's rather than DataFusion's, by name, with PostgreSQL's columns.
pub(crate) const POSTGRES_INFORMATION_SCHEMA_VIEWS: [(&str, &str); 5] = [
    ("columns", INFORMATION_SCHEMA_COLUMNS),
    ("key_column_usage", INFORMATION_SCHEMA_KEY_COLUMN_USAGE),
    ("table_constraints", INFORMATION_SCHEMA_TABLE_CONSTRAINTS),
    (
        "referential_constraints",
        INFORMATION_SCHEMA_REFERENTIAL_CONSTRAINTS,
    ),
    (
        "constraint_column_usage",
        INFORMATION_SCHEMA_CONSTRAINT_COLUMN_USAGE,
    ),
];

/// The array and vector columns of the recorded `pg_catalog`, which it holds as the text PostgreSQL writes them as, such as `{1,20}` or `1 2`, as lists of their element type: attribute numbers are `int2`, oids the catalog's Int32, and the one-letter kinds of a `"char"` array, such as `stxkind`, text. Vectors, `int2vector` and `oidvector` columns such as `pg_index.indkey`, count from 0 in PostgreSQL where lists count from 1.
pub(crate) const CATALOG_ARRAY_COLUMNS: [CatalogArrayColumn; 14] = [
    CatalogArrayColumn {
        table: "pg_index",
        column: "indkey",
        element: DataType::Int16,
        vector: true,
    },
    CatalogArrayColumn {
        table: "pg_index",
        column: "indoption",
        element: DataType::Int16,
        vector: true,
    },
    CatalogArrayColumn {
        table: "pg_index",
        column: "indclass",
        element: DataType::Int32,
        vector: true,
    },
    CatalogArrayColumn {
        table: "pg_index",
        column: "indcollation",
        element: DataType::Int32,
        vector: true,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "conkey",
        element: DataType::Int16,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "confkey",
        element: DataType::Int16,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "confdelsetcols",
        element: DataType::Int16,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "conpfeqop",
        element: DataType::Int32,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "conppeqop",
        element: DataType::Int32,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "conffeqop",
        element: DataType::Int32,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_constraint",
        column: "conexclop",
        element: DataType::Int32,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_policy",
        column: "polroles",
        element: DataType::Int32,
        vector: false,
    },
    CatalogArrayColumn {
        table: "pg_publication_rel",
        column: "prattrs",
        element: DataType::Int16,
        vector: true,
    },
    CatalogArrayColumn {
        table: "pg_statistic_ext",
        column: "stxkind",
        element: DataType::Utf8,
        vector: false,
    },
];

/// The field metadata that marks a vector column, which is answered counting from 0.
pub(crate) const SUBSCRIPTS_FROM_ZERO: &str = "sqlmetric.subscripts_from_zero";

/// The function `PgCatalogWithArrays` reads those columns' text with.
pub(crate) const CATALOG_INTEGERS: &str = "sqlmetric_catalog_integers";

/// The types `format_type` writes by their SQL name rather than their `typname`, by oid, with `json`, a keyword it writes bare.
pub(crate) const SQL_TYPE_NAMES: [(i64, &str); 17] = [
    (16, "boolean"),
    (20, "bigint"),
    (21, "smallint"),
    (23, "integer"),
    (114, "json"),
    (700, "real"),
    (701, "double precision"),
    (1042, "character"),
    (1043, "character varying"),
    (1083, "time without time zone"),
    (1114, "timestamp without time zone"),
    (1184, "timestamp with time zone"),
    (1186, "interval"),
    (1266, "time with time zone"),
    (1560, "bit"),
    (1562, "bit varying"),
    (1700, "numeric"),
];

/// The function a name cast to `regtype` is looked up with: `to_regtype`, refusing a name no type has with `UNDEFINED_OBJECT`, as PostgreSQL refuses `'nosuch'::regtype`.
pub(crate) const REGTYPE_LOOKUP: &str = "sqlmetric_regtype";
pub(crate) const UNDEFINED_OBJECT: &str = "42704";

/// `float`, which PostgreSQL reads as `float4` up to `SINGLE_FLOAT_PRECISION` bits of precision, as `float(24)`, and as `float8` beyond.
pub(crate) const FLOAT: &str = "float";
pub(crate) const FLOAT4: &str = "float4";
pub(crate) const FLOAT8: &str = "float8";
pub(crate) const SINGLE_FLOAT_PRECISION: u8 = 24;

/// The most bits of precision PostgreSQL accepts in `float(p)`, as `float(53)`, read as `float8`.
pub(crate) const DOUBLE_FLOAT_PRECISION: u8 = 53;

/// The SQL spellings of a type that PostgreSQL's grammar reads as another `typname`, which a name cast to `regtype` or passed to `to_regtype` may use, as `'{int,int8}'::regtype[]` does.
pub(crate) const SQL_TYPE_ALIASES: [(&str, &str); 18] = [
    ("int", "int4"),
    ("integer", "int4"),
    ("smallint", "int2"),
    ("bigint", "int8"),
    ("real", "float4"),
    ("float", "float8"),
    ("double precision", "float8"),
    ("boolean", "bool"),
    ("decimal", "numeric"),
    ("dec", "numeric"),
    ("char", "bpchar"),
    ("character", "bpchar"),
    ("character varying", "varchar"),
    ("time without time zone", "time"),
    ("time with time zone", "timetz"),
    ("timestamp without time zone", "timestamp"),
    ("timestamp with time zone", "timestamptz"),
    ("bit varying", "varbit"),
];

/// The `typstorage` of a type stored inline, such as `int2vector`, which `format_type` writes by its name even when it has an element type.
pub(crate) const PLAIN_STORAGE: &str = "p";

/// The `funcformat` of a function call that is an implicit cast, which PostgreSQL deparses as the expression it casts.
pub(crate) const IMPLICIT_CAST: &str = "2";

/// The `prokind` of an aggregate function.
pub(crate) const AGGREGATE: &str = "a";

/// The `prokind` of a procedure, which has no result.
pub(crate) const PROCEDURE: &str = "p";

/// The `proargmodes` of an input, an output and a `TABLE` column, which `pg_get_function_arguments` leaves out.
pub(crate) const INPUT_MODE: &str = "i";
pub(crate) const OUTPUT_MODE: &str = "o";
pub(crate) const TABLE_MODE: &str = "t";

/// What `pg_get_function_arguments` writes before an argument of each mode.
pub(crate) const ARGUMENT_PREFIXES: [(&str, &str); 4] = [
    (INPUT_MODE, ""),
    (OUTPUT_MODE, "OUT "),
    ("b", "INOUT "),
    ("v", "VARIADIC "),
];

/// The oids of the types whose constants a recorded function's defaults hold.
pub(crate) const BOOL_OID: i64 = 16;
pub(crate) const INT8_OID: i64 = 20;
pub(crate) const INT2_OID: i64 = 21;
pub(crate) const INT4_OID: i64 = 23;
pub(crate) const TEXT_OID: i64 = 25;
pub(crate) const TEXT_ARRAY_OID: i64 = 1009;
pub(crate) const NUMERIC_OID: i64 = 1700;
pub(crate) const BPCHAR_OID: i64 = 1042;
pub(crate) const VARCHAR_OID: i64 = 1043;
pub(crate) const TIME_OID: i64 = 1083;
pub(crate) const TIMESTAMP_OID: i64 = 1114;
pub(crate) const TIMESTAMPTZ_OID: i64 = 1184;
pub(crate) const TIMETZ_OID: i64 = 1266;
pub(crate) const BIT_OID: i64 = 1560;
pub(crate) const VARBIT_OID: i64 = 1562;

/// The name PostgreSQL writes `character` by when given a type modifier of -1.
pub(crate) const BPCHAR_NAME: &str = "bpchar";

/// The name PostgreSQL writes `bit` by when given a type modifier of -1.
pub(crate) const QUOTED_BIT_NAME: &str = "\"bit\"";

/// The bytes of a variable-length value's header, which the type modifiers of `character`, `character varying` and `numeric` count.
pub(crate) const VARHDRSZ: i64 = 4;

/// How a `numeric` type modifier packs its precision, in its upper 16 bits, and its scale, in its lower 11 bits as a signed number, so a scale may be negative.
pub(crate) const NUMERIC_PRECISION_SHIFT: i64 = 16;
pub(crate) const NUMERIC_PRECISION_MASK: i64 = 0xffff;
pub(crate) const NUMERIC_SCALE_MASK: i64 = 0x7ff;
pub(crate) const NUMERIC_SCALE_SIGN: i64 = 0x400;

/// `interval`'s oid, and how its type modifier packs its fields, in bits 16 to 30, and its precision, in its lower 16 bits, each all ones when the type gives none.
pub(crate) const INTERVAL_OID: i64 = 1186;
pub(crate) const INTERVAL_RANGE_SHIFT: i64 = 16;
pub(crate) const INTERVAL_FULL_RANGE: i64 = 0x7fff;
pub(crate) const INTERVAL_FULL_PRECISION: i64 = 0xffff;

/// The fields an `interval` type modifier can name, by their bits, as `format_type` writes them after `interval`.
pub(crate) const INTERVAL_FIELDS: [(i64, &str); 13] = [
    (4, " year"),
    (2, " month"),
    (8, " day"),
    (1024, " hour"),
    (2048, " minute"),
    (4096, " second"),
    (6, " year to month"),
    (1032, " day to hour"),
    (3080, " day to minute"),
    (7176, " day to second"),
    (3072, " hour to minute"),
    (7168, " hour to second"),
    (6144, " minute to second"),
];

/// An array element PostgreSQL writes unquoted for NULL.
pub(crate) const NULL_ELEMENT: &str = "NULL";

/// The functions dev also answers over the arrays its catalog holds as PostgreSQL's text, such as `datacl`, which psql's `\l` measures and joins, and the dimension, written as text, that such an array has.
pub(crate) const ARRAY_TO_STRING: &str = "array_to_string";
pub(crate) const ARRAY_LENGTH: &str = "array_length";
pub(crate) const FIRST_DIMENSION: &str = "1";

/// How `format_type` writes the oid 0, no type, and an oid that is no type.
pub(crate) const NO_TYPE: &str = "-";
pub(crate) const UNKNOWN_TYPE: &str = "???";
pub(crate) const JSONB_OID: i64 = 3802;

/// The header of an empty `jsonb` object and array.
pub(crate) const JSONB_EMPTY_OBJECT: u32 = 0x2000_0000;
pub(crate) const JSONB_EMPTY_ARRAY: u32 = 0x4000_0000;

/// The bits of a numeric's header that give its format, and their value in the short format.
pub(crate) const NUMERIC_FORMAT_BITS: u16 = 0xC000;
pub(crate) const NUMERIC_SHORT: u16 = 0x8000;

/// The `aggkind` of an aggregate that is neither an ordered-set nor a hypothetical-set one.
pub(crate) const NORMAL_AGGREGATE: &str = "n";

/// PostgreSQL 17's keywords that are not unreserved, which `quote_identifier` quotes.
pub(crate) const QUOTED_KEYWORDS: [&str; 164] = [
    "all",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "asymmetric",
    "authorization",
    "between",
    "bigint",
    "binary",
    "bit",
    "boolean",
    "both",
    "case",
    "cast",
    "char",
    "character",
    "check",
    "coalesce",
    "collate",
    "collation",
    "column",
    "concurrently",
    "constraint",
    "create",
    "cross",
    "current_catalog",
    "current_date",
    "current_role",
    "current_schema",
    "current_time",
    "current_timestamp",
    "current_user",
    "dec",
    "decimal",
    "default",
    "deferrable",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "exists",
    "extract",
    "false",
    "fetch",
    "float",
    "for",
    "foreign",
    "freeze",
    "from",
    "full",
    "grant",
    "greatest",
    "group",
    "grouping",
    "having",
    "ilike",
    "in",
    "initially",
    "inner",
    "inout",
    "int",
    "integer",
    "intersect",
    "interval",
    "into",
    "is",
    "isnull",
    "join",
    "json",
    "json_array",
    "json_arrayagg",
    "json_exists",
    "json_object",
    "json_objectagg",
    "json_query",
    "json_scalar",
    "json_serialize",
    "json_table",
    "json_value",
    "lateral",
    "leading",
    "least",
    "left",
    "like",
    "limit",
    "localtime",
    "localtimestamp",
    "merge_action",
    "national",
    "natural",
    "nchar",
    "none",
    "normalize",
    "not",
    "notnull",
    "null",
    "nullif",
    "numeric",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "out",
    "outer",
    "overlaps",
    "overlay",
    "placing",
    "position",
    "precision",
    "primary",
    "real",
    "references",
    "returning",
    "right",
    "row",
    "select",
    "session_user",
    "setof",
    "similar",
    "smallint",
    "some",
    "substring",
    "symmetric",
    "system_user",
    "table",
    "tablesample",
    "then",
    "time",
    "timestamp",
    "to",
    "trailing",
    "treat",
    "trim",
    "true",
    "union",
    "unique",
    "user",
    "using",
    "values",
    "varchar",
    "variadic",
    "verbose",
    "when",
    "where",
    "window",
    "with",
    "xmlattributes",
    "xmlconcat",
    "xmlelement",
    "xmlexists",
    "xmlforest",
    "xmlnamespaces",
    "xmlparse",
    "xmlpi",
    "xmlroot",
    "xmlserialize",
    "xmltable",
];

/// The words PostgreSQL reads as `true` and as `false` where it expects a boolean, lowercased; it also reads any prefix of one word alone, such as `'t'` or `'of'`.
pub(crate) const BOOLEAN_TRUE_TEXTS: [&str; 4] = ["true", "yes", "on", "1"];
pub(crate) const BOOLEAN_FALSE_TEXTS: [&str; 4] = ["false", "no", "off", "0"];

/// PostgreSQL's type of its catalog's identifiers, which is answered as text.
pub(crate) const NAME_TYPE: &str = "name";

/// The functions answering a position in an array, which `VectorPosition` answers from 0 for a vector.
pub(crate) const VECTOR_POSITIONS: [&str; 3] = ["array_lower", "array_upper", ARRAY_POSITION];

/// The function answering where a value is in an array, whose optional third argument is a position to search from.
pub(crate) const ARRAY_POSITION: &str = "array_position";

/// The function answering the subscripts of an array, which PostgreSQL returns as rows.
pub(crate) const GENERATE_SUBSCRIPTS: &str = "generate_subscripts";

/// The functions PostgreSQL returns as rows in a `SELECT` list, where DataFusion answers one list, so `SetReturningRows` turns each list into rows.
pub(crate) const SET_RETURNING_FUNCTIONS: [&str; 2] = [GENERATE_SERIES, GENERATE_SUBSCRIPTS];

/// The function that returns a list's elements as rows.
pub(crate) const UNNEST: &str = "unnest";

/// The function answering a series of numbers or times, which PostgreSQL returns as rows.
pub(crate) const GENERATE_SERIES: &str = "generate_series";

/// Why a statement grouping or aggregating a set-returning function's rows is refused, where DataFusion would answer one list.
pub(crate) const GROUPED_SET_RETURNING: &str = "sqlmetric dev cannot group or aggregate a set-returning function's rows, such as generate_series's, in the same SELECT";

/// The name `SetReturningRows` gives the list of a set-returning function's call it turns into rows, followed by the call's position.
pub(crate) const SET_RETURNING_COLUMN: &str = "__sqlmetric_rows_";

/// The functions answering one of their arguments, so a vector when their first is one.
pub(crate) const VECTOR_CHOICES: [&str; 2] = ["coalesce", "nullif"];

/// The key a client's `statement_timeout` is kept under in its metadata, in milliseconds.
pub(crate) const STATEMENT_TIMEOUT_METADATA: &str = "statement_timeout_ms";

/// The setting a client bounds each statement's time with.
pub(crate) const STATEMENT_TIMEOUT_SETTING: &str = "statement_timeout";

/// The units a client may give a `statement_timeout` in, and their milliseconds; one without a unit is in milliseconds. `ms` comes before `s`, which it ends with.
pub(crate) const STATEMENT_TIMEOUT_UNITS: [(&str, u64); 3] =
    [("ms", 1), ("s", 1_000), ("min", 60_000)];

/// The settings a connection keeps, as a client sets them, and the name PostgreSQL reports each back under.
pub(crate) const PARAMETER_SETTINGS: [(&str, &str); 6] = [
    ("datestyle", "DateStyle"),
    ("bytea_output", "bytea_output"),
    ("intervalstyle", "IntervalStyle"),
    ("application_name", "application_name"),
    ("extra_float_digits", "extra_float_digits"),
    ("search_path", "search_path"),
];

/// The setting `SHOW` lists the catalogs under, and the column it answers with.
pub(crate) const CATALOGS_SETTING: &str = "catalogs";
pub(crate) const CATALOGS_COLUMN: &str = "Catalogs";

/// The column `SHOW` answers a setting dev does not know with, empty.
pub(crate) const UNSUPPORTED_SHOW_COLUMN: &str = "unsupported_show_statement";

/// What a prepared statement's placeholders start with, before their number.
pub(crate) const PARAMETER_PREFIX: char = '$';

/// PostgreSQL's SQLSTATEs for a cursor statement it cannot run: a syntax error, a cursor it does not hold, one it cannot read backward, and one opened on an empty query.
pub(crate) const SYNTAX_ERROR: &str = "42601";
pub(crate) const CURSOR_DOES_NOT_EXIST: &str = "34000";
pub(crate) const CURSOR_SCANS_FORWARD: &str = "42000";
pub(crate) const INTERNAL_ERROR: &str = "XX000";

/// PostgreSQL's SQLSTATEs for a statement the guard refuses: one using what dev does not support, and one comparing a number with text that reads as none.
pub(crate) const FEATURE_NOT_SUPPORTED: &str = "0A000";

/// What PostgreSQL writes after a timestamp before year 1, whose year it counts back from 1 BC.
pub(crate) const BEFORE_CHRIST: &str = " BC";

/// PostgreSQL's SQLSTATE for a statement past a limit the server keeps, `program_limit_exceeded`.
pub(crate) const PROGRAM_LIMIT_EXCEEDED: &str = "54000";

/// PostgreSQL's message for a series whose step is zero, which it refuses with `INVALID_PARAMETER_VALUE`.
pub(crate) const ZERO_STEP: &str = "step size cannot equal zero";

/// The most values the `generate_series` lists of one call may hold together, about 80 MB of integers: dev holds each list in memory before it returns its rows, where PostgreSQL streams them.
pub(crate) const MAX_SERIES_VALUES: u128 = 10_000_000;

/// The most digits of an integer literal a series' bounds are counted from, well within an `i128`; DataFusion refuses a longer one as no `bigint`.
pub(crate) const MAX_LITERAL_DIGITS: usize = 30;

/// The nanoseconds of a day, and the days of the shortest month, which a series counts a step's day and month as.
pub(crate) const NANOSECONDS_PER_DAY: i128 = 86_400_000_000_000;
pub(crate) const SHORTEST_MONTH_DAYS: i128 = 28;
pub(crate) const INVALID_TEXT_REPRESENTATION: &str = "22P02";

/// PostgreSQL's SQLSTATE and message for a statement sent in a failed transaction.
pub(crate) const IN_FAILED_TRANSACTION: &str = "25P02";
pub(crate) const FAILED_TRANSACTION_ABORTED: &str =
    "current transaction is aborted, commands ignored until end of transaction block";

/// The key a client's `extra_float_digits` is kept under in its metadata, as pgwire reads it.
pub(crate) const EXTRA_FLOAT_DIGITS_METADATA: &str = "extra_float_digits";

/// pgwire's and PostgreSQL's `extra_float_digits` for a client that sets none.
pub(crate) const DEFAULT_FLOAT_DIGITS: i8 = 1;

/// The least `extra_float_digits` with which PostgreSQL writes floats in their shortest exact form; below it, it rounds them.
pub(crate) const SHORTEST_FLOAT_DIGITS: i8 = 1;

/// The fewest significant digits PostgreSQL rounds a float to.
pub(crate) const LEAST_FLOAT_DIGITS: i32 = 1;

/// The decimal exponent below which PostgreSQL writes a float with an exponent.
pub(crate) const EXPONENT_BELOW: i32 = -4;

/// C's `DBL_DIG` and `FLT_DIG`: the significant digits PostgreSQL rounds a float8 and a float4 to with an `extra_float_digits` of 0, and the decimal exponents from which it writes their shortest forms with an exponent.
pub(crate) const DOUBLE_DIGITS: i32 = 15;
pub(crate) const SINGLE_DIGITS: i32 = 6;

/// The bytes of the length before each value of a `DataRow`.
pub(crate) const LENGTH_BYTES: usize = 4;

/// PostgreSQL's SQLSTATE and message for a statement that outlasted its `statement_timeout`.
pub(crate) const QUERY_CANCELED: &str = "57014";
pub(crate) const STATEMENT_TIMED_OUT: &str = "canceling statement due to statement timeout";

/// Finer than a day: truncating a day or coarser bucket of metric time to one of these leaves it unchanged.
pub(crate) const SUB_DAY_GRAINS: [&str; 5] =
    ["microsecond", "millisecond", "second", "minute", "hour"];

/// Each grain of metric time and the grains whose buckets each of its buckets lies within; weeks cross months and years.
pub(crate) const NESTED_GRAINS: [(&str, &[&str]); 5] = [
    ("day", &["day", "week", "month", "quarter", "year"]),
    ("week", &["week"]),
    ("month", &["month", "quarter", "year"]),
    ("quarter", &["quarter", "year"]),
    ("year", &["year"]),
];

/// The grain of metric time `EXTRACT(YEAR ...)` reads.
pub(crate) const YEAR_GRAIN: &str = "year";

/// DataFusion's name for `date_trunc`, which buckets a time to a grain.
pub(crate) const DATE_TRUNC: &str = "date_trunc";

/// DataFusion's name for `now()`, which `current_timestamp` also plans as.
pub(crate) const NOW: &str = "now";

/// The functions answering the time a transaction or statement started, or the clock's time, which dev answers for DataFusion: `current_date`, `current_time`, `transaction_timestamp`, `statement_timestamp` and `clock_timestamp`.
pub(crate) const CURRENT_DATE: &str = "current_date";
pub(crate) const CURRENT_TIME: &str = "current_time";
pub(crate) const TRANSACTION_TIMESTAMP: &str = "transaction_timestamp";
pub(crate) const STATEMENT_TIMESTAMP: &str = "statement_timestamp";
pub(crate) const CLOCK_TIMESTAMP: &str = "clock_timestamp";
/// `age`, whose one-argument form counts from today's midnight.
pub(crate) const AGE: &str = "age";

/// The metadata keys of a connection's transaction clock: the time its transaction started and the time its latest message arrived, in microseconds from 2000-01-01 UTC, and whether a `BEGIN` holds a transaction block open.
pub(crate) const TRANSACTION_START_METADATA: &str = "sqlmetric.transaction_start";
pub(crate) const STATEMENT_START_METADATA: &str = "sqlmetric.statement_start";
pub(crate) const TRANSACTION_BLOCK_METADATA: &str = "sqlmetric.transaction_block";

/// The microseconds from the Unix epoch to 2000-01-01, from which PostgreSQL counts a timestamp's.
pub(crate) const POSTGRES_EPOCH_MICROS: i64 = 946_684_800_000_000;

/// DataFusion's name for `date_part`, which `EXTRACT` plans as.
pub(crate) const DATE_PART: &str = "date_part";

/// The function `EXTRACT` is planned as: its `date_part`, the unit, and the value, so it answers PostgreSQL's `numeric`.
pub(crate) const EXTRACT: &str = "extract";

/// `to_char`'s template patterns for a date or a timestamp, each as PostgreSQL accepts it, in capitals or lower case and a month's or a day's name also with a capital first letter, longest first, so a pattern is matched before a shorter one it starts with.
pub(crate) const DATE_PATTERNS: &[(&str, DateField)] = &[
    ("SSSSS", DateField::SecondsOfDay),
    ("sssss", DateField::SecondsOfDay),
    ("Y,YYY", DateField::YearWithComma),
    ("y,yyy", DateField::YearWithComma),
    ("MONTH", DateField::MonthName(LetterCase::Upper)),
    ("Month", DateField::MonthName(LetterCase::Title)),
    ("month", DateField::MonthName(LetterCase::Lower)),
    ("HH24", DateField::Hour24),
    ("hh24", DateField::Hour24),
    ("HH12", DateField::Hour12),
    ("hh12", DateField::Hour12),
    ("SSSS", DateField::SecondsOfDay),
    ("ssss", DateField::SecondsOfDay),
    ("A.M.", DateField::Meridiem(LetterCase::Upper, true)),
    ("a.m.", DateField::Meridiem(LetterCase::Lower, true)),
    ("P.M.", DateField::Meridiem(LetterCase::Upper, true)),
    ("p.m.", DateField::Meridiem(LetterCase::Lower, true)),
    ("B.C.", DateField::Era(LetterCase::Upper, true)),
    ("b.c.", DateField::Era(LetterCase::Lower, true)),
    ("A.D.", DateField::Era(LetterCase::Upper, true)),
    ("a.d.", DateField::Era(LetterCase::Lower, true)),
    ("YYYY", DateField::Year(4)),
    ("yyyy", DateField::Year(4)),
    ("IYYY", DateField::IsoYear(4)),
    ("iyyy", DateField::IsoYear(4)),
    ("IDDD", DateField::IsoDayOfYear),
    ("iddd", DateField::IsoDayOfYear),
    ("MON", DateField::MonthAbbreviation(LetterCase::Upper)),
    ("Mon", DateField::MonthAbbreviation(LetterCase::Title)),
    ("mon", DateField::MonthAbbreviation(LetterCase::Lower)),
    ("DAY", DateField::DayName(LetterCase::Upper)),
    ("Day", DateField::DayName(LetterCase::Title)),
    ("day", DateField::DayName(LetterCase::Lower)),
    ("DDD", DateField::DayOfYear),
    ("ddd", DateField::DayOfYear),
    ("YYY", DateField::Year(3)),
    ("yyy", DateField::Year(3)),
    ("IYY", DateField::IsoYear(3)),
    ("iyy", DateField::IsoYear(3)),
    ("FF1", DateField::Fraction(1)),
    ("ff1", DateField::Fraction(1)),
    ("FF2", DateField::Fraction(2)),
    ("ff2", DateField::Fraction(2)),
    ("FF3", DateField::Fraction(3)),
    ("ff3", DateField::Fraction(3)),
    ("FF4", DateField::Fraction(4)),
    ("ff4", DateField::Fraction(4)),
    ("FF5", DateField::Fraction(5)),
    ("ff5", DateField::Fraction(5)),
    ("FF6", DateField::Fraction(6)),
    ("ff6", DateField::Fraction(6)),
    ("TZH", DateField::OffsetHours),
    ("tzh", DateField::OffsetHours),
    ("TZM", DateField::OffsetMinutes),
    ("tzm", DateField::OffsetMinutes),
    ("HH", DateField::Hour12),
    ("hh", DateField::Hour12),
    ("MI", DateField::Minute),
    ("mi", DateField::Minute),
    ("SS", DateField::Second),
    ("ss", DateField::Second),
    ("MS", DateField::Millisecond),
    ("ms", DateField::Millisecond),
    ("US", DateField::Microsecond),
    ("us", DateField::Microsecond),
    ("AM", DateField::Meridiem(LetterCase::Upper, false)),
    ("am", DateField::Meridiem(LetterCase::Lower, false)),
    ("PM", DateField::Meridiem(LetterCase::Upper, false)),
    ("pm", DateField::Meridiem(LetterCase::Lower, false)),
    ("BC", DateField::Era(LetterCase::Upper, false)),
    ("bc", DateField::Era(LetterCase::Lower, false)),
    ("AD", DateField::Era(LetterCase::Upper, false)),
    ("ad", DateField::Era(LetterCase::Lower, false)),
    ("YY", DateField::Year(2)),
    ("yy", DateField::Year(2)),
    ("IY", DateField::IsoYear(2)),
    ("iy", DateField::IsoYear(2)),
    ("MM", DateField::Month),
    ("mm", DateField::Month),
    ("RM", DateField::RomanMonth(LetterCase::Upper)),
    ("rm", DateField::RomanMonth(LetterCase::Lower)),
    ("DY", DateField::DayAbbreviation(LetterCase::Upper)),
    ("Dy", DateField::DayAbbreviation(LetterCase::Title)),
    ("dy", DateField::DayAbbreviation(LetterCase::Lower)),
    ("DD", DateField::DayOfMonth),
    ("dd", DateField::DayOfMonth),
    ("ID", DateField::IsoDayOfWeek),
    ("id", DateField::IsoDayOfWeek),
    ("WW", DateField::WeekOfYear),
    ("ww", DateField::WeekOfYear),
    ("IW", DateField::IsoWeek),
    ("iw", DateField::IsoWeek),
    ("CC", DateField::Century),
    ("cc", DateField::Century),
    ("TZ", DateField::Zone(LetterCase::Upper)),
    ("tz", DateField::Zone(LetterCase::Lower)),
    ("OF", DateField::Offset),
    ("of", DateField::Offset),
    ("Y", DateField::Year(1)),
    ("y", DateField::Year(1)),
    ("I", DateField::IsoYear(1)),
    ("i", DateField::IsoYear(1)),
    ("D", DateField::DayOfWeek),
    ("d", DateField::DayOfWeek),
    ("W", DateField::WeekOfMonth),
    ("w", DateField::WeekOfMonth),
    ("J", DateField::JulianDay),
    ("j", DateField::JulianDay),
    ("Q", DateField::Quarter),
    ("q", DateField::Quarter),
];

/// The prefix that makes the next `to_char` pattern drop its padding: leading zeros, and the spaces after a name.
pub(crate) const FILL_MODE: [&str; 2] = ["FM", "fm"];

/// `to_char` prefixes that change nothing it writes: exact matching, which only reading a date uses, and translation, since names are written in English.
pub(crate) const IGNORED_MODIFIERS: [&str; 4] = ["FX", "fx", "TM", "tm"];

/// The suffix that adds an ordinal ending to the number before it, in capitals or lower case.
pub(crate) const ORDINAL_SUFFIXES: [&str; 2] = ["TH", "th"];

/// The names of the months, from January.
pub(crate) const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The months in Roman numerals, from January.
pub(crate) const ROMAN_MONTHS: [&str; 12] = [
    "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII",
];

/// The names of the days of the week, from Sunday.
pub(crate) const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The width PostgreSQL pads a month's or a day's full name to.
pub(crate) const NAME_WIDTH: usize = 9;

/// The width PostgreSQL pads a month in Roman numerals to.
pub(crate) const ROMAN_WIDTH: usize = 4;

/// The Julian day of 1 January of year 1, the day before the first `num_days_from_ce` counts.
pub(crate) const JULIAN_DAY_BEFORE_CE: i64 = 1_721_425;

/// The quote that opens and closes text a `to_char` pattern writes as is.
pub(crate) const QUOTE: char = '"';

/// The character that makes a quote in a `to_char` pattern a literal one.
pub(crate) const BACKSLASH: char = '\\';

/// The lowercase letters whose simple uppercase mapping in Unicode differs from their first full one, the Greek letters with an iota below, each with that simple uppercase letter: Rust's `to_uppercase` writes these as two letters.
pub(crate) const SIMPLE_UPPERCASE: &[(char, char)] = &[
    ('\u{1F80}', '\u{1F88}'),
    ('\u{1F81}', '\u{1F89}'),
    ('\u{1F82}', '\u{1F8A}'),
    ('\u{1F83}', '\u{1F8B}'),
    ('\u{1F84}', '\u{1F8C}'),
    ('\u{1F85}', '\u{1F8D}'),
    ('\u{1F86}', '\u{1F8E}'),
    ('\u{1F87}', '\u{1F8F}'),
    ('\u{1F90}', '\u{1F98}'),
    ('\u{1F91}', '\u{1F99}'),
    ('\u{1F92}', '\u{1F9A}'),
    ('\u{1F93}', '\u{1F9B}'),
    ('\u{1F94}', '\u{1F9C}'),
    ('\u{1F95}', '\u{1F9D}'),
    ('\u{1F96}', '\u{1F9E}'),
    ('\u{1F97}', '\u{1F9F}'),
    ('\u{1FA0}', '\u{1FA8}'),
    ('\u{1FA1}', '\u{1FA9}'),
    ('\u{1FA2}', '\u{1FAA}'),
    ('\u{1FA3}', '\u{1FAB}'),
    ('\u{1FA4}', '\u{1FAC}'),
    ('\u{1FA5}', '\u{1FAD}'),
    ('\u{1FA6}', '\u{1FAE}'),
    ('\u{1FA7}', '\u{1FAF}'),
    ('\u{1FB3}', '\u{1FBC}'),
    ('\u{1FC3}', '\u{1FCC}'),
    ('\u{1FF3}', '\u{1FFC}'),
];

/// The capital letter whose simple lowercase mapping in Unicode differs from its full one, dotted capital I, with that lowercase letter: Rust's `to_lowercase` writes it as an i and a combining dot.
pub(crate) const SIMPLE_LOWERCASE: &[(char, char)] = &[('\u{130}', 'i')];

/// The hour from which `to_char` writes PM.
pub(crate) const NOON: u32 = 12;

/// The digits of a year `YYYY` writes, all of them: fewer patterns write its last digits.
pub(crate) const FULL_YEAR_DIGITS: u32 = 4;

/// Nanoseconds in a second.
pub(crate) const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// Microseconds in a second, PostgreSQL's finest time.
pub(crate) const MICROS_PER_SECOND: i64 = 1_000_000;
/// The microseconds in a day.
pub(crate) const MICROS_PER_DAY: i64 = 86_400_000_000;

/// Nanoseconds in a microsecond, the finest unit PostgreSQL writes an interval's time in.
pub(crate) const NANOS_PER_MICRO: i64 = 1_000;

/// The offset PostgreSQL writes after a `timestamp with time zone` in UTC.
pub(crate) const UTC_OFFSET_TEXT: &str = "+00";

/// The function a cast of a `timestamp`, `time` or `interval` to text is rewritten as, which writes it as PostgreSQL does.
pub(crate) const TEMPORAL_TEXT: &str = "sqlmetric_temporal_text";

/// Seconds in a minute.
pub(crate) const SECONDS_PER_MINUTE: i64 = 60;

/// Minutes in an hour.
pub(crate) const MINUTES_PER_HOUR: i64 = 60;

/// Hours in a day, also the last hour `make_timestamp` takes, at the end of the day.
pub(crate) const HOURS_PER_DAY: i64 = 24;

/// Months in a year.
pub(crate) const MONTHS_PER_YEAR: i64 = 12;

/// The last minute of an hour.
pub(crate) const MAX_MINUTE: i64 = 59;

/// The last second `make_timestamp` takes, a leap second rolling over into the next minute.
pub(crate) const MAX_SECOND: f64 = 60.0;

/// PostgreSQL's encodings, by their numbers, as `pg_encoding_to_char` names them.
pub(crate) const ENCODINGS: [&str; 42] = [
    "SQL_ASCII",
    "EUC_JP",
    "EUC_CN",
    "EUC_KR",
    "EUC_TW",
    "EUC_JIS_2004",
    "UTF8",
    "MULE_INTERNAL",
    "LATIN1",
    "LATIN2",
    "LATIN3",
    "LATIN4",
    "LATIN5",
    "LATIN6",
    "LATIN7",
    "LATIN8",
    "LATIN9",
    "LATIN10",
    "WIN1256",
    "WIN1258",
    "WIN866",
    "WIN874",
    "KOI8R",
    "WIN1251",
    "WIN1252",
    "ISO_8859_5",
    "ISO_8859_6",
    "ISO_8859_7",
    "ISO_8859_8",
    "WIN1250",
    "WIN1253",
    "WIN1254",
    "WIN1255",
    "WIN1257",
    "KOI8U",
    "SJIS",
    "BIG5",
    "GBK",
    "UHC",
    "GB18030",
    "JOHAB",
    "SHIFT_JIS_2004",
];

/// PostgreSQL's first date, 24 November 4714 BC, year -4713 counted astronomically.
pub(crate) const FIRST_JULIAN_DAY: chrono::NaiveDate =
    match chrono::NaiveDate::from_ymd_opt(-4713, 11, 24) {
        Some(date) => date,
        None => chrono::NaiveDate::MIN,
    };

/// PostgreSQL 17's catalog relations as `make pg-catalog-data` recorded them from a new database, each with its name: their columns, each with its PostgreSQL type, then their rows as text.
pub(crate) const RECORDED_CATALOG: [(&str, &str); 76] = [
    (
        "pg_aggregate",
        include_str!("pg_catalog/pg_aggregate.jsonl"),
    ),
    ("pg_am", include_str!("pg_catalog/pg_am.jsonl")),
    ("pg_amop", include_str!("pg_catalog/pg_amop.jsonl")),
    ("pg_amproc", include_str!("pg_catalog/pg_amproc.jsonl")),
    ("pg_attrdef", include_str!("pg_catalog/pg_attrdef.jsonl")),
    (
        "pg_attribute",
        include_str!("pg_catalog/pg_attribute.jsonl"),
    ),
    (
        "pg_auth_members",
        include_str!("pg_catalog/pg_auth_members.jsonl"),
    ),
    ("pg_authid", include_str!("pg_catalog/pg_authid.jsonl")),
    (
        "pg_available_extension_versions",
        include_str!("pg_catalog/pg_available_extension_versions.jsonl"),
    ),
    (
        "pg_available_extensions",
        include_str!("pg_catalog/pg_available_extensions.jsonl"),
    ),
    ("pg_cast", include_str!("pg_catalog/pg_cast.jsonl")),
    ("pg_class", include_str!("pg_catalog/pg_class.jsonl")),
    (
        "pg_collation",
        include_str!("pg_catalog/pg_collation.jsonl"),
    ),
    (
        "pg_constraint",
        include_str!("pg_catalog/pg_constraint.jsonl"),
    ),
    (
        "pg_conversion",
        include_str!("pg_catalog/pg_conversion.jsonl"),
    ),
    ("pg_database", include_str!("pg_catalog/pg_database.jsonl")),
    (
        "pg_db_role_setting",
        include_str!("pg_catalog/pg_db_role_setting.jsonl"),
    ),
    (
        "pg_default_acl",
        include_str!("pg_catalog/pg_default_acl.jsonl"),
    ),
    ("pg_depend", include_str!("pg_catalog/pg_depend.jsonl")),
    (
        "pg_description",
        include_str!("pg_catalog/pg_description.jsonl"),
    ),
    ("pg_enum", include_str!("pg_catalog/pg_enum.jsonl")),
    (
        "pg_event_trigger",
        include_str!("pg_catalog/pg_event_trigger.jsonl"),
    ),
    (
        "pg_extension",
        include_str!("pg_catalog/pg_extension.jsonl"),
    ),
    (
        "pg_foreign_data_wrapper",
        include_str!("pg_catalog/pg_foreign_data_wrapper.jsonl"),
    ),
    (
        "pg_foreign_server",
        include_str!("pg_catalog/pg_foreign_server.jsonl"),
    ),
    (
        "pg_foreign_table",
        include_str!("pg_catalog/pg_foreign_table.jsonl"),
    ),
    (
        "pg_get_keywords",
        include_str!("pg_catalog/pg_get_keywords.jsonl"),
    ),
    ("pg_index", include_str!("pg_catalog/pg_index.jsonl")),
    ("pg_inherits", include_str!("pg_catalog/pg_inherits.jsonl")),
    (
        "pg_init_privs",
        include_str!("pg_catalog/pg_init_privs.jsonl"),
    ),
    ("pg_language", include_str!("pg_catalog/pg_language.jsonl")),
    (
        "pg_largeobject",
        include_str!("pg_catalog/pg_largeobject.jsonl"),
    ),
    (
        "pg_largeobject_metadata",
        include_str!("pg_catalog/pg_largeobject_metadata.jsonl"),
    ),
    ("pg_locks", include_str!("pg_catalog/pg_locks.jsonl")),
    ("pg_matviews", include_str!("pg_catalog/pg_matviews.jsonl")),
    (
        "pg_namespace",
        include_str!("pg_catalog/pg_namespace.jsonl"),
    ),
    ("pg_opclass", include_str!("pg_catalog/pg_opclass.jsonl")),
    ("pg_operator", include_str!("pg_catalog/pg_operator.jsonl")),
    ("pg_opfamily", include_str!("pg_catalog/pg_opfamily.jsonl")),
    (
        "pg_partitioned_table",
        include_str!("pg_catalog/pg_partitioned_table.jsonl"),
    ),
    ("pg_policy", include_str!("pg_catalog/pg_policy.jsonl")),
    ("pg_proc", include_str!("pg_catalog/pg_proc.jsonl")),
    (
        "pg_publication",
        include_str!("pg_catalog/pg_publication.jsonl"),
    ),
    (
        "pg_publication_namespace",
        include_str!("pg_catalog/pg_publication_namespace.jsonl"),
    ),
    (
        "pg_publication_rel",
        include_str!("pg_catalog/pg_publication_rel.jsonl"),
    ),
    ("pg_range", include_str!("pg_catalog/pg_range.jsonl")),
    (
        "pg_replication_origin",
        include_str!("pg_catalog/pg_replication_origin.jsonl"),
    ),
    (
        "pg_replication_slots",
        include_str!("pg_catalog/pg_replication_slots.jsonl"),
    ),
    ("pg_rewrite", include_str!("pg_catalog/pg_rewrite.jsonl")),
    ("pg_roles", include_str!("pg_catalog/pg_roles.jsonl")),
    ("pg_seclabel", include_str!("pg_catalog/pg_seclabel.jsonl")),
    ("pg_sequence", include_str!("pg_catalog/pg_sequence.jsonl")),
    ("pg_settings", include_str!("pg_catalog/pg_settings.jsonl")),
    ("pg_shdepend", include_str!("pg_catalog/pg_shdepend.jsonl")),
    (
        "pg_shdescription",
        include_str!("pg_catalog/pg_shdescription.jsonl"),
    ),
    (
        "pg_shseclabel",
        include_str!("pg_catalog/pg_shseclabel.jsonl"),
    ),
    (
        "pg_stat_gssapi",
        include_str!("pg_catalog/pg_stat_gssapi.jsonl"),
    ),
    (
        "pg_stat_user_tables",
        include_str!("pg_catalog/pg_stat_user_tables.jsonl"),
    ),
    (
        "pg_statistic",
        include_str!("pg_catalog/pg_statistic.jsonl"),
    ),
    (
        "pg_statistic_ext",
        include_str!("pg_catalog/pg_statistic_ext.jsonl"),
    ),
    (
        "pg_statistic_ext_data",
        include_str!("pg_catalog/pg_statistic_ext_data.jsonl"),
    ),
    (
        "pg_subscription",
        include_str!("pg_catalog/pg_subscription.jsonl"),
    ),
    (
        "pg_subscription_rel",
        include_str!("pg_catalog/pg_subscription_rel.jsonl"),
    ),
    ("pg_tables", include_str!("pg_catalog/pg_tables.jsonl")),
    (
        "pg_tablespace",
        include_str!("pg_catalog/pg_tablespace.jsonl"),
    ),
    (
        "pg_timezone_abbrevs",
        include_str!("pg_catalog/pg_timezone_abbrevs.jsonl"),
    ),
    (
        "pg_timezone_names",
        include_str!("pg_catalog/pg_timezone_names.jsonl"),
    ),
    ("pg_trigger", include_str!("pg_catalog/pg_trigger.jsonl")),
    (
        "pg_ts_config",
        include_str!("pg_catalog/pg_ts_config.jsonl"),
    ),
    (
        "pg_ts_config_map",
        include_str!("pg_catalog/pg_ts_config_map.jsonl"),
    ),
    ("pg_ts_dict", include_str!("pg_catalog/pg_ts_dict.jsonl")),
    (
        "pg_ts_parser",
        include_str!("pg_catalog/pg_ts_parser.jsonl"),
    ),
    (
        "pg_ts_template",
        include_str!("pg_catalog/pg_ts_template.jsonl"),
    ),
    ("pg_type", include_str!("pg_catalog/pg_type.jsonl")),
    (
        "pg_user_mapping",
        include_str!("pg_catalog/pg_user_mapping.jsonl"),
    ),
    ("pg_views", include_str!("pg_catalog/pg_views.jsonl")),
];

/// The recorded relations that are functions returning rows, called rather than read.
pub(crate) const RECORDED_FUNCTIONS: [&str; 1] = ["pg_get_keywords"];

/// The first oid PostgreSQL gives an object a database creates; every recorded object's is smaller. `sqlmetric dev`'s database takes it, and each semantic view one after it, in the order of their names.
pub(crate) const FIRST_NORMAL_OID: u32 = 16384;

/// The recorded database whose row `sqlmetric dev`'s own database copies, with its oid and name.
pub(crate) const TEMPLATE_DATABASE: &str = "postgres";

/// The bootstrap superuser, who owns every object, with the oid and the name PostgreSQL gives it, as the recorded catalog names it.
pub(crate) const BOOTSTRAP_SUPERUSER_OID: u32 = 10;
pub(crate) const BOOTSTRAP_SUPERUSER: &str = "postgres";

/// The oid of `public`, the schema the semantic views are listed in, in every PostgreSQL database.
pub(crate) const PUBLIC_NAMESPACE_OID: u32 = 2200;

/// The oid of `pg_class`, which `pg_description` names the catalog of a relation's and a column's descriptions by.
pub(crate) const PG_CLASS_OID: u32 = 1259;

/// A boolean the recorded catalog holds as true, as PostgreSQL writes it in text.
pub(crate) const RECORDED_TRUE: &str = "true";

/// The `objsubid` of a description of an object itself, not of one of its columns.
pub(crate) const WHOLE_OBJECT: &str = "0";

/// The privilege functions clients ask before reading an object, which every client passes, signed in with every privilege.
pub(crate) const PRIVILEGE_FUNCTIONS: [&str; 4] = [
    "has_table_privilege",
    "has_schema_privilege",
    "has_database_privilege",
    "has_any_column_privilege",
];

/// The functions answering a relation's size or use, 0 for each, since no relation stores rows.
pub(crate) const ZERO_SIZE_FUNCTIONS: [&str; 3] = [
    "pg_relation_size",
    "pg_total_relation_size",
    "pg_stat_get_numscans",
];

/// The table functions answering a series of integers, which take PostgreSQL's 32-bit integer bounds.
pub(crate) const SERIES_FUNCTIONS: [&str; 2] = ["generate_series", "range"];

/// The process id `pg_backend_pid()` answers: one process serves every client.
pub(crate) const BACKEND_PID: i32 = 1;

/// The built-in types a query may name qualified with `pg_catalog`, such as `pg_catalog.int4`, with the type each is planned as.
pub(crate) const PG_CATALOG_TYPES: [(&str, DataType); 18] = [
    ("bool", DataType::Boolean),
    ("boolean", DataType::Boolean),
    ("int2", DataType::Int16),
    ("smallint", DataType::Int16),
    ("int4", DataType::Int32),
    ("integer", DataType::Int32),
    ("int", DataType::Int32),
    ("int8", DataType::Int64),
    ("bigint", DataType::Int64),
    ("float4", DataType::Float32),
    ("real", DataType::Float32),
    ("float8", DataType::Float64),
    ("text", DataType::Utf8),
    ("varchar", DataType::Utf8),
    ("bpchar", DataType::Utf8),
    ("char", DataType::Utf8),
    ("name", DataType::Utf8),
    ("bytea", DataType::Binary),
];

/// The domains of PostgreSQL's `information_schema`, which clients cast its columns to, as the types they are domains over: `cardinal_number` over `integer`, and `character_data`, `sql_identifier` and `yes_or_no` over text. Its `time_stamp`, a `timestamp(2) with time zone`, is refused, as dev holds no timestamp to hundredths of a second.
pub(crate) const INFORMATION_SCHEMA_TYPES: [(&str, DataType); 4] = [
    ("cardinal_number", DataType::Int32),
    ("character_data", DataType::Utf8),
    ("sql_identifier", DataType::Utf8),
    ("yes_or_no", DataType::Utf8),
];

/// The `information_schema` domain over `timestamp with time zone`.
pub(crate) const TIME_STAMP_DOMAIN: &str = "time_stamp";

/// The oid alias a function's oid is read as, and the one a plain oid is read as, which `::regproc` and `::oid` cast to.
pub(crate) const REGPROC: &str = "regproc";
pub(crate) const OID: &str = "oid";

/// How PostgreSQL writes a `regproc` of oid 0, no function.
pub(crate) const NO_FUNCTION: &str = "-";

/// The time zone the recorded catalog's timestamps are written in.
pub(crate) const UTC: &str = "UTC";

/// The oid alias types, which `pg_catalog` holds as oids and clients read as these types.
pub(crate) const OID_ALIASES: [&str; 12] = [
    "oid",
    "regproc",
    "regprocedure",
    "regoper",
    "regoperator",
    "regclass",
    "regtype",
    "regnamespace",
    "regrole",
    "regconfig",
    "regdictionary",
    "regcollation",
];

/// The precision and scale of the `Decimal256` dev holds a `numeric` quotient or average in: 40 places, leaving 36 integer digits.
pub(crate) const NUMERIC_PRECISION: u8 = 76;
pub(crate) const NUMERIC_SCALE: i8 = 40;

/// PostgreSQL's `NUMERIC_MIN_SIG_DIGITS`, the fewest significant digits `select_div_scale` gives a quotient, and `DEC_DIGITS`, the decimal digits in each of a `numeric`'s base-10000 digits.
pub(crate) const LEAST_DIVISION_DIGITS: i64 = 16;
pub(crate) const DECIMAL_DIGITS_PER_GROUP: i64 = 4;

/// PostgreSQL's SQLSTATEs for a division by zero and a number out of its type's range.
pub(crate) const DIVISION_BY_ZERO: &str = "22012";

/// PostgreSQL's SQLSTATE for an operator or function that takes no such arguments, such as `%` of a float.
pub(crate) const UNDEFINED_FUNCTION: &str = "42883";

/// The function dev reads text cast to a float with, as PostgreSQL reads it.
pub(crate) const FLOAT_TEXT: &str = "sqlmetric_float_text";

/// The operation a refusal names for a `numeric` division.
pub(crate) const DIVISION_OPERATION: &str = "division";

/// The function dev divides a float by, which refuses a divisor of zero.
pub(crate) const NONZERO: &str = "sqlmetric_nonzero";

/// The name PostgreSQL gives a `numeric` in its errors.
pub(crate) const NUMERIC_TYPE_NAME: &str = "numeric";

/// The function PostgreSQL takes a remainder with, `mod(a, b)`, which dev rewrites as `a % b`.
pub(crate) const MOD: &str = "mod";

/// PostgreSQL's SQLSTATE for a scalar subquery that gives more than one row.
pub(crate) const CARDINALITY_VIOLATION: &str = "21000";

/// PostgreSQL's SQLSTATE for a date or time whose fields are out of range, such as `2024-13-01`.
pub(crate) const DATETIME_FIELD_OVERFLOW: &str = "22008";

/// PostgreSQL's SQLSTATE for text that is no date or time.
pub(crate) const INVALID_DATETIME_FORMAT: &str = "22007";

/// DataFusion's error for a scalar subquery that gives more than one row.
pub(crate) const SCALAR_SUBQUERY_ROWS: &str = "Scalar subquery returned more than one row";

/// PostgreSQL's message for a scalar subquery that gives more than one row.
pub(crate) const SUBQUERY_ROWS_MESSAGE: &str =
    "more than one row returned by a subquery used as an expression";

/// The parts of arrow's error for text it cannot cast: `Cannot cast string '<text>' to value of <type> type`.
pub(crate) const CAST_TEXT_PREFIX: &str = "Cannot cast string '";
pub(crate) const CAST_TEXT_SEPARATOR: &str = "' to value of ";
pub(crate) const CAST_TEXT_SUFFIX: &str = " type";

/// The arrow types of PostgreSQL's integers, which refuse text holding only digits as out of their range.
pub(crate) const INTEGER_ARROW_TYPES: [&str; 3] = ["Int16", "Int32", "Int64"];

/// The arrow type of a `date`, which PostgreSQL refuses text as by whether it is written as one.
pub(crate) const DATE_ARROW_TYPE: &str = "Date32";

/// The dashes text written as a date has at least, as `2024-13-01` has.
pub(crate) const DATE_SEPARATORS: usize = 2;

/// The arrow types text is cast to, by the PostgreSQL type each is, as PostgreSQL names it in its refusal of text that is none.
pub(crate) const POSTGRES_CAST_TYPES: [(&str, &str); 6] = [
    ("Int16", "smallint"),
    ("Int32", "integer"),
    ("Int64", "bigint"),
    ("Float32", "real"),
    ("Float64", "double precision"),
    ("Date32", "date"),
];
pub(crate) const NUMERIC_VALUE_OUT_OF_RANGE: &str = "22003";

/// The units PostgreSQL's `EXTRACT` gives as a `numeric` that dev answers so: the rest, such as `julian`, are left to DataFusion's `date_part`. Seconds and milliseconds are read as the unit below, which holds their fraction.
pub(crate) const EXTRACT_UNITS: [&str; 24] = [
    "century",
    "day",
    "decade",
    "dow",
    "doy",
    "epoch",
    "hour",
    "isodow",
    "isoyear",
    "microsecond",
    "microseconds",
    "millennium",
    "millisecond",
    "milliseconds",
    "minute",
    "month",
    "quarter",
    "second",
    "seconds",
    "week",
    "year",
    "years",
    "months",
    "days",
];
pub(crate) const EXTRACT_MICROSECONDS: &str = "microsecond";

/// The places PostgreSQL's `EXTRACT` gives seconds, and an epoch of a timestamp, and milliseconds.
pub(crate) const EXTRACT_SECOND_PLACES: i8 = 6;
pub(crate) const EXTRACT_MILLISECOND_PLACES: i8 = 3;

/// The function a cast to an unconstrained `numeric` is rewritten as, which keeps the places of what it casts.
pub(crate) const NUMERIC_CAST: &str = "numeric";

/// The field metadata marking a cast the client wrote to a `numeric` with places, such as `::numeric(10,3)`, which keeps its declared scale where DataFusion's own casts to a union's type keep the scale of what they cast.
pub(crate) const DECLARED_NUMERIC_KEY: &str = "sqlmetric_declared_numeric";

/// The function giving the display scale PostgreSQL reads text or a float cast to `numeric` with.
pub(crate) const NUMERIC_INPUT_SCALE: &str = "sqlmetric_numeric_input_scale";

/// The function a cast of a literal to an unconstrained `numeric` is rewritten as, which takes the places the literal's value needs.
pub(crate) const NUMERIC_LITERAL: &str = "sqlmetric_numeric_literal";

/// The arguments of a `numeric_div` the client wrote: dividend and divisor.
pub(crate) const DIVISION_ARGS: usize = 2;

/// The arguments of a `numeric_div` reading its operands' display scales: dividend, divisor and both scales.
pub(crate) const SCALED_DIVISION_ARGS: usize = 4;

/// The arguments of an `avg` reading its input's display scale: the value and its scale.
pub(crate) const SCALED_AVG_ARGS: usize = 2;

/// The functions writing a `numeric` as text at its display scale: as a column a query answers, marked `NUMERIC_METADATA`, and as a cast to text.
pub(crate) const NUMERIC_TEXT: &str = "sqlmetric_numeric_text";
pub(crate) const NUMERIC_PLAIN_TEXT: &str = "sqlmetric_numeric_plain_text";

/// The metadata key marking a top-level column of `numeric` text, which dev's `numeric` encoder writes.
pub(crate) const NUMERIC_METADATA: &str = "sqlmetric.numeric";

/// The `typlen` of a type whose values have no fixed width, such as `numeric`.
pub(crate) const VARIABLE_TYPE_SIZE: i16 = -1;

/// What the names of the scale columns `NumericDisplay` adds start with.
pub(crate) const SCALE_COLUMN_PREFIX: &str = "__sqlmetric_scale_";

/// The functions and aggregates whose `numeric` answer PostgreSQL scales by their argument's display scale, as division's is; dev refuses them over a division's or an `avg`'s result.
pub(crate) const SCALE_DEPENDENT_FUNCTIONS: [&str; 11] = [
    "array_to_string",
    "avg",
    "concat",
    "concat_ws",
    "exp",
    "ln",
    "numeric_div",
    "pow",
    "power",
    "sqrt",
    "to_char",
];

/// How the guard names a cast to text, which writes a `numeric` with its display scale, in its refusal.
pub(crate) const TEXT_CAST: &str = "cast to text";

/// The name of `*` with a division's or an `avg`'s result as dev plans it.
pub(crate) const NUMERIC_MULTIPLICATION: &str = "sqlmetric_numeric_mul";

/// PostgreSQL's `NUMERIC_MAX_DISPLAY_SCALE`, the most places `select_div_scale` gives a quotient.
pub(crate) const MAX_DISPLAY_SCALE: i32 = 1000;

/// DataFusion's setting that reads a number written with a fraction, such as `1.50`, as a decimal with its places, as PostgreSQL reads it as a `numeric`, rather than as a float.
pub(crate) const PARSE_FLOAT_AS_DECIMAL: &str = "datafusion.sql_parser.parse_float_as_decimal";

/// The length a DataRow gives a NULL value.
pub(crate) const NULL_LENGTH: i32 = -1;

/// The most digits dev writes out a number with an exponent to, which a `Decimal256` holds; a longer one, such as `1e400`, is refused unless it is cast to a float.
pub(crate) const WRITTEN_OUT_DIGITS: usize = 76;

/// The prefixes PostgreSQL reads an integer written in another base after, by that base.
pub(crate) const RADIX_PREFIXES: [(&str, u32); 3] = [("0x", 16), ("0o", 8), ("0b", 2)];

/// The base numbers are written in without a prefix.
pub(crate) const DECIMAL_RADIX: u32 = 10;

/// The significant digits PostgreSQL keeps when it casts a `double precision` to `numeric`.
pub(crate) const DOUBLE_NUMERIC_DIGITS: usize = 15;

/// The most binary digits PostgreSQL gives a `float(p)` it reads as a `real`; a larger `p` is a `double precision`.
pub(crate) const REAL_PRECISION: u64 = 24;

/// The significant digits PostgreSQL keeps when it casts a `real` to `numeric`.
pub(crate) const SINGLE_NUMERIC_DIGITS: usize = 6;

/// The words PostgreSQL reads as a `numeric`'s NaN and infinities, which dev's decimals do not hold.
pub(crate) const NUMERIC_SPECIAL_VALUES: [&str; 3] = ["nan", "infinity", "inf"];

/// The bytes of a 256-bit integer, which a `Decimal256` holds its digits in.
pub(crate) const WIDE_BYTES: usize = 32;

/// The names of `numeric` division and `avg` as dev plans them.
pub(crate) const NUMERIC_DIVISION: &str = "numeric_div";
pub(crate) const AVG: &str = "avg";

/// The functions and aggregates whose `numeric` display scale `NumericScales` traces from their arguments': `abs`, `round` and `trunc`, and `sum`, `min` and `max`.
pub(crate) const ABS: &str = "abs";
pub(crate) const ROUND: &str = "round";
pub(crate) const TRUNC: &str = "trunc";
pub(crate) const SUM: &str = "sum";
pub(crate) const MIN: &str = "min";
pub(crate) const MAX: &str = "max";

/// The digits of the largest unsigned 64-bit integer, which a decimal holding one needs.
pub(crate) const UNSIGNED_DIGITS: u8 = 20;

/// `information_schema._pg_expandarray`, the set-returning function Metabase and QuickSight read index keys with, and the function `ExpandArrays` answers it with, its rows as a list.
pub(crate) const EXPAND_ARRAY: &str = "_pg_expandarray";
pub(crate) const EXPAND_ARRAY_ROWS: &str = "sqlmetric_pg_expandarray_rows";

/// The prefix of the columns `ExpandArrays` unnests, one per distinct `_pg_expandarray` call in a select list.
pub(crate) const EXPANDED_COLUMN: &str = "__sqlmetric_expanded_";

/// DataFusion's function reading a field of a struct, which `(row).field` is written as.
pub(crate) const GET_FIELD: &str = "get_field";

/// `information_schema._pg_numeric_precision`, which reads a numeric type's precision from its oid and modifier.
pub(crate) const NUMERIC_PRECISION_FUNCTION: &str = "_pg_numeric_precision";

/// `information_schema._pg_numeric_scale` and `_pg_datetime_precision`, which read a type's scale and its seconds' places from its oid and modifier.
pub(crate) const NUMERIC_SCALE_FUNCTION: &str = "_pg_numeric_scale";
pub(crate) const DATETIME_PRECISION_FUNCTION: &str = "_pg_datetime_precision";

/// The oids of `smallint`, `integer` and `bigint`.
pub(crate) const INTEGER_TYPE_OIDS: [i64; 3] = [21, 23, 20];

/// The oids of `date` and `interval`.
pub(crate) const DATE_TYPE_OID: i64 = 1082;
pub(crate) const INTERVAL_TYPE_OID: i64 = 1186;

/// The oids of `time`, `timestamp`, `timestamptz` and `timetz`.
pub(crate) const TIME_TYPE_OIDS: [i64; 4] = [1083, 1114, 1184, 1266];

/// The low bits of an interval's modifier holding its seconds' places, all set when it declares none.
pub(crate) const INTERVAL_PRECISION_MASK: i64 = 0xffff;

/// The places PostgreSQL gives a time's seconds when it declares none.
pub(crate) const DEFAULT_SECOND_PLACES: i64 = 6;

/// The modifier of a type declared without one, as an unconstrained `numeric`.
pub(crate) const NO_TYPE_MODIFIER: i64 = -1;

/// The binary precision `_pg_numeric_precision` gives the integer and float types, by oid: `smallint`, `integer`, `bigint`, `real` and `double precision`.
pub(crate) const NUMBER_TYPE_BITS: [(i64, i64); 5] =
    [(21, 16), (23, 32), (20, 64), (700, 24), (701, 53)];

/// `information_schema._pg_truetypid(attribute.*, type.*)` and `_pg_truetypmod`, a column's type and modifier with a domain read as the type it is over, which sqlmetric dev writes as a `CASE` over the two rows' columns.
pub(crate) const TRUE_TYPE_ID: &str = "_pg_truetypid";
pub(crate) const TRUE_TYPE_MODIFIER: &str = "_pg_truetypmod";

/// The `pg_type.typtype` of a domain.
pub(crate) const DOMAIN_TYPE_TYPE: &str = "d";

/// PostgreSQL's `format`, which Metabase writes a column's type and its table's name with.
pub(crate) const FORMAT: &str = "format";
/// The prefixes of every column of `pg_class` but `oid`, and of `pg_namespace`'s: a per-row `regclass` lookup reads those tables, so an operand naming one of these unqualified is not looked up.
pub(crate) const REGCLASS_LOOKUP_COLUMN_PREFIXES: [&str; 2] = ["rel", "nsp"];
/// The functions whose answer is text whatever their arguments are, so a cast of a call to one of them to `regclass` names a relation, where a cast of a column may be an oid.
pub(crate) const TEXT_FUNCTIONS: [&str; 4] = [FORMAT, "quote_ident", "concat", "concat_ws"];

/// The specifiers `format` takes an argument for: text, an identifier and a literal.
pub(crate) const FORMAT_SPECIFIERS: [char; 3] = ['s', 'I', 'L'];

/// PostgreSQL's SQLSTATE for an argument a function cannot take, such as a `format` string ending in `%`.
pub(crate) const INVALID_PARAMETER_VALUE: &str = "22023";

/// PostgreSQL's SQLSTATE for a NULL where none is allowed, such as `format('%I', NULL)`.
pub(crate) const NULL_VALUE_NOT_ALLOWED: &str = "22004";
/// A message that breaks the protocol, such as a Bind with another number of parameters than its statement reads.
pub(crate) const PROTOCOL_VIOLATION: &str = "08P01";
/// PostgreSQL's SQLSTATE for a date, time or timestamp past its range, `... out of range`.
pub(crate) const DATETIME_VALUE_OUT_OF_RANGE: &str = "22008";
/// The finite dates, in days from 2000-01-01, `date_recv` takes: those `date_in` reads, from 4714-11-24 BC to 5874897 AD. Beside them it takes the extremes of `i32`, `-infinity` and `infinity`.
pub(crate) const BINARY_DATES: std::ops::Range<i32> = -2_451_545..2_145_031_949;
/// The times, in microseconds from midnight, `time_recv` takes, 24:00:00 included.
pub(crate) const BINARY_TIMES: std::ops::RangeInclusive<i64> = 0..=86_400_000_000;
/// The finite timestamps, in microseconds from 2000-01-01, `timestamp_recv` and `timestamptz_recv` take: from 4714-11-24 BC to 294277 AD. Beside them they take the extremes of `i64`, `-infinity` and `infinity`.
pub(crate) const BINARY_TIMESTAMPS: std::ops::Range<i64> =
    -211_813_488_000_000_000..9_223_371_331_200_000_000;
/// A `$n` a statement reads that nothing binds, as in a simple query.
pub(crate) const UNDEFINED_PARAMETER: &str = "42P02";

/// PostgreSQL's SQLSTATE for an argument of the wrong type, as a `CASE` condition that returns a set.
pub(crate) const DATATYPE_MISMATCH: &str = "42804";
