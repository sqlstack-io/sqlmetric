//! Fixed names and addresses.

/// The only address `sqlmetric dev` listens on: it signs no one in, so it serves this machine only.
pub const DEV_HOST: &str = "127.0.0.1";

/// Why `sqlmetric dev` refuses an address to listen on: it signs no one in, so it listens on `DEV_HOST` only.
pub const DEV_ADDRESS_REFUSED: &str = "sqlmetric dev needs no sign-in and listens only on 127.0.0.1, at --port; to answer other machines, run sqlmetric serve --http ADDRESS:PORT --tokens FILE, which signs each caller in";

/// The host names `sqlmetric dev` answers a request for, in its `Host` header and in its `Origin` when it has one, so a page a browser loads from elsewhere cannot reach it: loopback names only, each with or without a port.
pub(crate) const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Why `sqlmetric dev` refuses a request whose `Host` or `Origin` is not a loopback name.
pub(crate) const NOT_LOOPBACK: &str = "sqlmetric dev answers only requests whose Host, and Origin when there is one, are local: 127.0.0.1, localhost or [::1]";

/// The description `tools/list` gives `query_metrics`, for the model that calls it: what it accepts, one worked example, and what it does not take.
pub(crate) const QUERY_METRICS_DESCRIPTION: &str = "Answer one semantic SQL query over a semantic view you may read; returns its columns and up to 1000 rows, each value as text, in ORDER BY's order and then sorted by their values. Write SELECT <metrics and dimensions> FROM <view> [WHERE <condition on dimensions>] [GROUP BY <the selected dimensions>] [ORDER BY <selected names or positions> [DESC]] [LIMIT <rows>], naming each metric and dimension exactly as describe_view lists it, double-quoted or not. Each metric is already aggregated at the grain of the dimensions you select, so select a metric by its name alone, never inside SUM, COUNT or another aggregate. GROUP BY lists exactly the selected dimensions, by name, by position or as ALL; leave it out when you select only metrics. WHERE filters by dimensions with comparisons, IN, BETWEEN, LIKE, IS NULL, AND, OR and NOT, a date written as DATE '2024-01-01'. Example, for a view sales that describe_view lists with the dimensions orders.channel and metric_time__month and the metric orders.revenue: SELECT orders.channel, orders.revenue FROM sales WHERE metric_time__month >= DATE '2024-01-01' GROUP BY 1. Not taken, and refused with the reason: an aggregate or other expression in the select list, a join, a subquery in FROM, HAVING, DISTINCT, OFFSET, WITH, or more than one statement.";

/// How long the server waits before accepting again after a connection could not be accepted, so it does not spin while, say, no file descriptor is left.
pub(crate) const ACCEPT_RETRY: std::time::Duration = std::time::Duration::from_millis(100);

/// The database name clients see, as `current_database()`.
pub const DATABASE: &str = "sqlmetric";

/// The schema of the SQL standard's catalog views, which clients query by name but which is not listed among the database's schemas.
pub(crate) const INFORMATION_SCHEMA: &str = "information_schema";

/// The prefix of each recorded `information_schema` view's name, which is its schema's and a point.
pub(crate) const INFORMATION_SCHEMA_PREFIX: &str = "information_schema.";

/// The relations of `pg_catalog` that list the semantic views: each view, as a table of `public`, in `pg_class` and `pg_tables`, and each of its columns in `pg_attribute`.
pub(crate) const VIEW_LISTINGS: [&str; 5] = [
    "pg_class",
    "pg_attribute",
    "pg_tables",
    "information_schema.tables",
    "information_schema.columns",
];

/// PostgreSQL's own catalog schema, which the recorded catalog answers.
pub(crate) const PG_CATALOG: &str = "pg_catalog";

pub(crate) const TIME_ZONE_SETTING: &str = "timezone";

/// The list setting whose quoted names keep their quotes, as PostgreSQL shows `"$user"`, and the prefix a setting the client gave on connecting is kept under, for `RESET` to restore.
pub(crate) const SEARCH_PATH_SETTING: &str = "search_path";
/// PostgreSQL 17's default `search_path`, as `SHOW` writes it.
pub(crate) const DEFAULT_SEARCH_PATH: &str = "\"$user\", public";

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

/// The `pg_*_is_visible` functions psql and SQLAlchemy call, each with the catalog it reads and that catalog's name and namespace columns, and the column besides the name that tells objects of one name apart when the search path finds one: a function's argument types, a collation's encoding.
pub(crate) const VISIBILITY_CATALOGS: [(&str, &str, [&str; 3]); 4] = [
    (
        "pg_table_is_visible",
        "pg_class",
        ["relname", "relnamespace", "relname"],
    ),
    (
        "pg_type_is_visible",
        "pg_type",
        ["typname", "typnamespace", "typname"],
    ),
    (
        "pg_function_is_visible",
        "pg_proc",
        ["proname", "pronamespace", "proargtypes"],
    ),
    (
        "pg_collation_is_visible",
        "pg_collation",
        ["collname", "collnamespace", "collencoding"],
    ),
];
/// The collation function, whose third column is an encoding: a collation is found only when it is the database's encoding, `UTF8`, or any encoding, -1.
pub(crate) const COLLATION_VISIBILITY: &str = "pg_collation_is_visible";
pub(crate) const USABLE_COLLATION_ENCODINGS: [i32; 2] = [-1, 6];
/// The search path entry naming the session user's schema, and the prefix of a session's temporary schema, which holds no object in dev.
pub(crate) const USER_SCHEMA_ENTRY: &str = "$user";
pub(crate) const TEMPORARY_SCHEMA_PREFIX: &str = "pg_temp";

/// The protocol steps a query log line names: a simple query, and an extended query's parse and execute.
pub(crate) const SIMPLE_PROTOCOL: &str = "simple";
pub(crate) const PARSE_PROTOCOL: &str = "parse";
pub(crate) const EXECUTE_PROTOCOL: &str = "execute";

/// How long ago the target must have last changed for an answer read from it to be kept: longer than the coarsest file clock tick, so a write in the same tick as the read is never hidden.
pub(crate) const SETTLE_TIME: std::time::Duration = std::time::Duration::from_secs(2);

/// The time grains a view lists metric time at, finest first.
pub(crate) const TIME_GRAINS: [&str; 5] = ["day", "week", "month", "quarter", "year"];

/// The dimension a view names to offer metric time, listed once per grain.
pub(crate) const METRIC_TIME: &str = "metric_time";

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

pub(crate) const UNDEFINED_OBJECT: &str = "42704";

/// The `typstorage` of a type stored inline, such as `int2vector`, which `format_type` writes by its name even when it has an element type.
pub(crate) const PLAIN_STORAGE: &str = "p";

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

/// How `format_type` writes the oid 0, no type, and an oid that is no type.
pub(crate) const NO_TYPE: &str = "-";
pub(crate) const UNKNOWN_TYPE: &str = "???";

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

/// The key a client's `statement_timeout` is kept under in its metadata, in milliseconds.
pub(crate) const STATEMENT_TIMEOUT_METADATA: &str = "statement_timeout_ms";

/// The setting a client bounds each statement's time with.
pub(crate) const STATEMENT_TIMEOUT_SETTING: &str = "statement_timeout";

/// The units a client may give a `statement_timeout` in, and their milliseconds, as PostgreSQL's time units list them; one without a unit is in milliseconds. `SHOW` writes it in the largest of them, but `us`, that divides it.
pub(crate) const STATEMENT_TIMEOUT_UNITS: [(&str, f64); 6] = [
    ("us", 0.001),
    ("ms", 1.0),
    ("s", 1_000.0),
    ("min", 60_000.0),
    ("h", 3_600_000.0),
    ("d", 86_400_000.0),
];

/// The largest `statement_timeout`, in milliseconds, PostgreSQL's `integer` setting holds.
pub(crate) const MAX_STATEMENT_TIMEOUT: f64 = 2_147_483_647.0;

/// The radixes C's `strtol` reads an integer in with base 0, by its prefix, and the prefix of hex.
pub(crate) const HEX_PREFIX: &str = "0x";
/// The space C's `isspace` reads that Rust's ASCII whitespace leaves out.
pub(crate) const VERTICAL_TAB: char = '\x0b';
pub(crate) const HEX_RADIX: u32 = 16;
pub(crate) const OCTAL_RADIX: u32 = 8;
pub(crate) const DECIMAL_RADIX: u32 = 10;

/// The least `statement_timeout` PostgreSQL accepts, in milliseconds: none.
pub(crate) const MIN_STATEMENT_TIMEOUT: f64 = 0.0;

/// The scale of one millisecond in `STATEMENT_TIMEOUT_UNITS`, the least unit `SHOW` writes a `statement_timeout` in.
pub(crate) const MILLISECOND_SCALE: f64 = 1.0;

/// PostgreSQL's hint for a `statement_timeout` with a unit it does not read.
pub(crate) const TIME_UNITS_HINT: &str =
    "Valid units for this parameter are \"us\", \"ms\", \"s\", \"min\", \"h\", and \"d\".";

/// The name PostgreSQL reports the `DateStyle` back under.
pub(crate) const DATESTYLE_PARAMETER: &str = "DateStyle";

/// The `DateStyle` PostgreSQL 17 starts a session with, and `DEFAULT` sets.
pub(crate) const DEFAULT_DATE_STYLE: &str = "ISO, MDY";

/// The words of a `DateStyle`, in lower case, as `check_datestyle` reads them: each output style with the name PostgreSQL shows it by, and each field order with its name; `german` also orders fields day first unless the value orders them.
pub(crate) const DATE_STYLES: [(&str, &str); 4] = [
    ("iso", "ISO"),
    ("sql", "SQL"),
    ("postgres", "Postgres"),
    ("german", "German"),
];
pub(crate) const DATE_ORDERS: [(&str, &str); 4] = [
    ("ymd", "YMD"),
    ("dmy", "DMY"),
    ("mdy", "MDY"),
    ("us", "MDY"),
];

/// The prefixes of the `DateStyle` words `check_datestyle` reads as day first and month first, such as `european` and `noneuropean`, and the month-first order.
pub(crate) const EURO_PREFIX: &str = "euro";
pub(crate) const NONEURO_PREFIX: &str = "noneuro";
pub(crate) const MONTH_FIRST_ORDER: &str = "MDY";

/// SQLSTATE 22023 and 42601, which PostgreSQL raises for a setting's invalid value, and for a startup option without one.
pub(crate) const INVALID_PARAMETER_VALUE: &str = "22023";
pub(crate) const SYNTAX_ERROR: &str = "42601";

/// The severity PostgreSQL raises a startup option's refusal with, ending the connection.
pub(crate) const FATAL: &str = "FATAL";

/// PostgreSQL's hint for a `statement_timeout` past an `integer`.
pub(crate) const INTEGER_RANGE_HINT: &str = "Value exceeds integer range.";

/// The `DateStyle` word that orders fields day first unless the value orders them, the field order it sets, and the word that restores the default style and order.
pub(crate) const GERMAN_DATE_STYLE: &str = "german";
pub(crate) const DAY_FIRST_ORDER: &str = "DMY";
pub(crate) const DEFAULT_WORD: &str = "default";

/// The key a connection's prepared statements' names are kept under in its metadata, each ended by `STATEMENT_NAME_END`, a character no name holds, for `DEALLOCATE ALL` to drop them.
pub(crate) const STATEMENT_NAMES_METADATA: &str = "sqlmetric.statements";
pub(crate) const STATEMENT_NAME_END: char = '\0';

/// PostgreSQL's SQLSTATE for a prepared statement that does not exist.
pub(crate) const INVALID_SQL_STATEMENT_NAME: &str = "26000";

/// The command tags PostgreSQL ends a `DEALLOCATE` and a `DEALLOCATE ALL` with.
pub(crate) const DEALLOCATE_TAG: &str = "DEALLOCATE";
pub(crate) const DEALLOCATE_ALL_TAG: &str = "DEALLOCATE ALL";

/// The target word of `DISCARD ALL`, as `SessionStatement::Discard` keeps it, and the command tag PostgreSQL ends it with.
pub(crate) const DISCARD_ALL_TARGET: &str = "ALL";
pub(crate) const DISCARD_ALL_TAG: &str = "DISCARD ALL";

/// PostgreSQL's code and message for `DISCARD ALL` inside a transaction block, explicit or the implicit one of a simple query of several statements.
pub(crate) const ACTIVE_SQL_TRANSACTION: &str = "25001";
pub(crate) const DISCARD_ALL_IN_BLOCK: &str = "DISCARD ALL cannot run inside a transaction block";

/// PostgreSQL 17's message, with code `ACTIVE_SQL_TRANSACTION`, for `DISCARD ALL` executed after another statement of the same extended-protocol pipeline, before its `Sync`.
pub(crate) const DISCARD_ALL_IN_PIPELINE: &str = "DISCARD ALL cannot be executed within a pipeline";

/// The key a connection's metadata holds while an extended-protocol `Execute` has run since its last `Sync`, as PostgreSQL 17's `XACT_FLAGS_PIPELINING` marks it.
pub(crate) const PIPELINING_METADATA: &str = "sqlmetric.pipelining";

/// The command tag PostgreSQL ends a `SHOW`'s answer with.
pub(crate) const SHOW_TAG: &str = "SHOW";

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

pub(crate) const CURSOR_DOES_NOT_EXIST: &str = "34000";
pub(crate) const CURSOR_SCANS_FORWARD: &str = "42000";
pub(crate) const INTERNAL_ERROR: &str = "XX000";

/// PostgreSQL's SQLSTATEs for a statement the guard refuses: one using what dev does not support, and one comparing a number with text that reads as none.
pub(crate) const FEATURE_NOT_SUPPORTED: &str = "0A000";

/// The refusal of a cursor whose query writes a float as text, whose digits PostgreSQL computes with the `extra_float_digits` of each `FETCH`, where dev computes the cursor's rows when it declares it.
pub(crate) const FLOAT_TEXT_CURSOR: &str = "sqlmetric dev cannot declare a cursor whose query writes a float as text; this statement is refused";

/// Why `pg_get_expr` refuses an expression tree: no relation dev holds has one, so only the recorded catalog's own could reach it, and dev does not decompile them.
pub(crate) const UNREAD_EXPRESSION: &str =
    "sqlmetric dev does not decompile the expression trees of PostgreSQL's own catalog";

/// Why `ROLLBACK TO SAVEPOINT` is refused in a failed transaction: pgwire keeps a failed transaction failed until it ends, so it cannot return to a savepoint. `Transactions` refuses the other statements of a failed transaction first.
pub(crate) const FAILED_TRANSACTION: &str = "sqlmetric dev cannot return a failed transaction to a savepoint; roll back the whole transaction";

/// PostgreSQL's SQLSTATE for a savepoint statement or `SET LOCAL` outside a transaction block, and for a savepoint that does not exist.
pub(crate) const NO_ACTIVE_TRANSACTION: &str = "25P01";
pub(crate) const INVALID_SAVEPOINT: &str = "3B001";

/// PostgreSQL's warning for a `SET LOCAL` outside a transaction block, which changes nothing.
pub(crate) const SET_LOCAL_OUTSIDE_BLOCK: &str = "SET LOCAL can only be used in transaction blocks";

/// The metadata key a connection's setting frames are kept under, as JSON (`setting_frames`).
pub(crate) const SETTING_FRAMES_METADATA: &str = "sqlmetric.setting_frames";

/// The startup parameter holding command-line options, such as `-c search_path=x`, the switch that sets a setting in it, and the prefix of the long form, `--search-path=x`.
pub(crate) const OPTIONS_PARAMETER: &str = "options";
pub(crate) const SETTING_SWITCH: &str = "-c";
pub(crate) const LONG_SETTING_PREFIX: &str = "--";
/// How PostgreSQL names a `-c` setting in its refusal, before the setting.
pub(crate) const SHORT_SWITCH_NAMED: &str = "-c ";

/// PostgreSQL's SQLSTATE and message for a statement sent in a failed transaction.
pub(crate) const IN_FAILED_TRANSACTION: &str = "25P02";
pub(crate) const FAILED_TRANSACTION_ABORTED: &str =
    "current transaction is aborted, commands ignored until end of transaction block";

/// The key a client's `extra_float_digits` is kept under in its metadata, as pgwire reads it.
pub(crate) const EXTRA_FLOAT_DIGITS_METADATA: &str = "extra_float_digits";

/// pgwire's and PostgreSQL's `extra_float_digits` for a client that sets none.
pub(crate) const DEFAULT_FLOAT_DIGITS: i8 = 1;

/// The bytes of the length before each value of a `DataRow`.
pub(crate) const LENGTH_BYTES: usize = 4;

/// PostgreSQL's SQLSTATE and message for a statement that outlasted its `statement_timeout`.
pub(crate) const QUERY_CANCELED: &str = "57014";
pub(crate) const STATEMENT_TIMED_OUT: &str = "canceling statement due to statement timeout";

/// The metadata keys of a connection's transaction clock: the time its transaction started and the time its latest message arrived, in microseconds from 2000-01-01 UTC, and whether a `BEGIN` holds a transaction block open.
pub(crate) const TRANSACTION_START_METADATA: &str = "sqlmetric.transaction_start";
pub(crate) const STATEMENT_START_METADATA: &str = "sqlmetric.statement_start";
pub(crate) const TRANSACTION_BLOCK_METADATA: &str = "sqlmetric.transaction_block";

/// The microseconds from the Unix epoch to 2000-01-01, from which PostgreSQL counts a timestamp's.
pub(crate) const POSTGRES_EPOCH_MICROS: i64 = 946_684_800_000_000;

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

/// PostgreSQL 17's catalog relations as `make pg-catalog-data` recorded them from a new database, each with its name: their columns, each with its PostgreSQL type, then their rows as text.
pub(crate) const RECORDED_CATALOG: [(&str, &str); 85] = [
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
    (
        "information_schema.character_sets",
        include_str!("pg_catalog/information_schema.character_sets.jsonl"),
    ),
    (
        "information_schema.columns",
        include_str!("pg_catalog/information_schema.columns.jsonl"),
    ),
    (
        "information_schema.constraint_column_usage",
        include_str!("pg_catalog/information_schema.constraint_column_usage.jsonl"),
    ),
    (
        "information_schema.key_column_usage",
        include_str!("pg_catalog/information_schema.key_column_usage.jsonl"),
    ),
    (
        "information_schema.referential_constraints",
        include_str!("pg_catalog/information_schema.referential_constraints.jsonl"),
    ),
    (
        "information_schema.schemata",
        include_str!("pg_catalog/information_schema.schemata.jsonl"),
    ),
    (
        "information_schema.table_constraints",
        include_str!("pg_catalog/information_schema.table_constraints.jsonl"),
    ),
    (
        "information_schema.tables",
        include_str!("pg_catalog/information_schema.tables.jsonl"),
    ),
    (
        "information_schema.views",
        include_str!("pg_catalog/information_schema.views.jsonl"),
    ),
];

/// The recorded relations that are functions returning rows, called rather than read.
pub(crate) const RECORDED_FUNCTIONS: [&str; 1] = ["pg_get_keywords"];

/// The first oid PostgreSQL gives an object a database creates; every recorded object's is smaller. `sqlmetric dev`'s database takes it, and each semantic view one after it, in the order of their names.
pub(crate) const FIRST_NORMAL_OID: u32 = 16384;

/// The recorded database whose row `sqlmetric dev`'s own database copies, with its oid and name.
pub(crate) const TEMPLATE_DATABASE: &str = "postgres";

/// The database the recorded catalog was recorded in, which PostgreSQL names in `information_schema`'s `*_catalog` columns.
pub(crate) const RECORDED_DATABASE: &str = "template1";

/// The ending of the `information_schema` columns that name a database, such as `table_catalog`.
pub(crate) const CATALOG_COLUMN_SUFFIX: &str = "_catalog";

/// `schemata`'s column naming the database, the one such column without `CATALOG_COLUMN_SUFFIX`.
pub(crate) const CATALOG_NAME: &str = "catalog_name";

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

/// The functions answering a relation's use, 0 for each, since no relation is scanned.
pub(crate) const ZERO_SIZE_FUNCTIONS: [&str; 1] = ["pg_stat_get_numscans"];

/// The catalogs whose objects `pg_catalog.pg_description` describes, with each one's oid in PostgreSQL, which `classoid` names: `obj_description(oid, catalog)` reads the description of `oid` in `catalog`.
pub(crate) const DESCRIBED_CATALOGS: [(&str, i64); 14] = [
    ("pg_class", 1259),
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

/// The process id `pg_backend_pid()` answers: one process serves every client.
pub(crate) const BACKEND_PID: i32 = 1;

/// The address family an `inet`'s send form writes for an IPv4 address, PostgreSQL's `PGSQL_AF_INET`.
pub(crate) const PGSQL_AF_INET: u8 = 2;

/// The bits of an IPv4 address, the mask of one host.
pub(crate) const IPV4_HOST_BITS: u8 = 32;

/// How PostgreSQL writes a `regproc` of oid 0, no function.
pub(crate) const NO_FUNCTION: &str = "-";

/// The `typlen` of a type whose values have no fixed width, such as `numeric`.
pub(crate) const VARIABLE_TYPE_SIZE: i16 = -1;

/// The length a DataRow gives a NULL value.
pub(crate) const NULL_LENGTH: i32 = -1;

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
/// The catalog functions dev answers from its own `pg_class`: whether a publication may hold a relation, which psql's `\d` calls, and a relation's size, which psql's `\dt+` and BI tools' table listings call.
pub(crate) const PUBLISHABLE_FUNCTION: &str = "pg_relation_is_publishable";
pub(crate) const SIZE_FUNCTIONS: [&str; 3] = [
    "pg_table_size",
    "pg_relation_size",
    "pg_total_relation_size",
];
/// Why the size of a catalog relation is refused: dev holds no copy of its storage.
pub(crate) const UNKNOWN_CATALOG_SIZE: &str =
    "sqlmetric dev does not know the size of PostgreSQL's catalog relations";
/// How many calls PostgreSQL 17's planner costs a call of a catalog function at, its `procost`: one for a built-in function, 100 for a SQL function such as `obj_description`.
pub(crate) const CATALOG_FUNCTION_CALLS: u32 = 1;
pub(crate) const SQL_FUNCTION_CALLS: u32 = 100;
/// The catalog functions psql's `\df` calls for a function's result and its arguments, which dev writes from the recorded `pg_proc`.
pub(crate) const FUNCTION_RESULT: &str = "pg_get_function_result";
pub(crate) const FUNCTION_ARGUMENTS: &str = "pg_get_function_arguments";
/// The `prokind` of an aggregate function.
pub(crate) const AGGREGATE: &str = "a";
/// The `prokind` of a procedure, which has no result.
pub(crate) const PROCEDURE: &str = "p";
/// The `aggkind` of an aggregate that is neither an ordered-set nor a hypothetical-set one.
pub(crate) const NORMAL_AGGREGATE: &str = "n";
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
/// An array element PostgreSQL writes unquoted for NULL.
pub(crate) const NULL_ELEMENT: &str = "NULL";
/// The `funcformat` of a function call that is an implicit cast, which PostgreSQL deparses as the expression it casts.
pub(crate) const IMPLICIT_CAST: &str = "2";
/// The oids of the types whose constants a recorded function's defaults hold.
pub(crate) const BOOL_OID: i64 = 16;
pub(crate) const INT2_OID: i64 = 21;
pub(crate) const INT4_OID: i64 = 23;
pub(crate) const INT8_OID: i64 = 20;
pub(crate) const TEXT_OID: i64 = 25;
pub(crate) const TEXT_ARRAY_OID: i64 = 1009;
pub(crate) const JSONB_OID: i64 = 3802;
/// The header of an empty `jsonb` object and array.
pub(crate) const JSONB_EMPTY_OBJECT: u32 = 0x2000_0000;
pub(crate) const JSONB_EMPTY_ARRAY: u32 = 0x4000_0000;
/// The bits of a numeric's header that give its format, and their value in the short format.
pub(crate) const NUMERIC_FORMAT_BITS: u16 = 0xC000;
pub(crate) const NUMERIC_SHORT: u16 = 0x8000;

/// The tokens file's table of callers, each under the SHA-256 of its token.
pub(crate) const TOKENS_TABLE: &str = "tokens";

/// A caller's name in the tokens file.
pub(crate) const NAME_KEY: &str = "name";

/// A caller's context table in the tokens file.
pub(crate) const CONTEXT_KEY: &str = "context";

/// How many hex digits a SHA-256 is written with.
pub(crate) const SHA256_HEX_DIGITS: usize = 64;

/// The SQLSTATE of a connection refused before its password is asked for: `invalid_authorization_specification`, as PostgreSQL answers a client `pg_hba.conf` turns away.
pub(crate) const INVALID_AUTHORIZATION: &str = "28000";

/// The message a client that connects without TLS to a server with TLS is refused with.
pub(crate) const TLS_REQUIRED: &str =
    "sqlmetric serve accepts only TLS connections; connect with sslmode=require";

/// The ALPN protocol a client negotiating TLS directly, as PostgreSQL 17's `sslnegotiation=direct` does, asks for.
pub(crate) const POSTGRESQL_ALPN: &[u8] = b"postgresql";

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

/// How many `query_metrics` calls may run at once; one more is refused with 53300.
pub(crate) const MAX_RUNNING_QUERIES: usize = 4;

/// How many contexts of callers signed in by access token keep their catalog; the one built longest ago is dropped for a new one.
pub(crate) const MAX_CONTEXT_CATALOGS: usize = 64;

/// Why `sqlmetric serve` refuses a tokens file with an `[oauth]` table but no `--http`, whose access tokens nothing would read.
pub const OAUTH_WITHOUT_HTTP: &str =
    "its [oauth] table signs in MCP clients only; pass --http to answer them";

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

/// The most batches of rows a warehouse read computes ahead of the engine reading them: it waits while this many are queued unread.
pub(crate) const STREAMED_BATCHES: usize = 2;
/// The most rows the engine computes ahead of the client reading them: it waits while this many are queued unsent.
pub(crate) const STREAMED_ROWS: usize = 1024;
/// How often a warehouse read checks whether its statement was cancelled, to interrupt DuckDB's query.
pub(crate) const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(10);
