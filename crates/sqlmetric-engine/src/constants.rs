//! PostgreSQL 17's SQLSTATEs and limits the engine answers with.

use crate::values::models::{ArrayType, CatalogType, PgType};

/// A number too large or small for its type.
pub(crate) const NUMERIC_VALUE_OUT_OF_RANGE: &str = "22003";
/// A division or remainder by zero.
pub(crate) const DIVISION_BY_ZERO: &str = "22012";
/// Text a type's input function does not read.
pub(crate) const INVALID_TEXT_REPRESENTATION: &str = "22P02";
/// A logarithm of zero or a negative number.
pub(crate) const INVALID_ARGUMENT_FOR_LOG: &str = "2201E";
/// A power PostgreSQL does not define, such as a negative number to a fractional power.
pub(crate) const INVALID_ARGUMENT_FOR_POWER: &str = "2201F";
/// An argument outside what a function takes, such as a negative factorial.
pub(crate) const INVALID_PARAMETER_VALUE: &str = "22023";
/// `information_schema`'s functions over a whole `pg_attribute` row and a whole `pg_type` row answering the column's type and modifier, the base type's for a domain.
pub(crate) const TRUE_TYPE_ID: &str = "_pg_truetypid";
pub(crate) const TRUE_TYPE_MODIFIER: &str = "_pg_truetypmod";
/// The catalog tables whose whole rows `TRUE_TYPE_ID` and `TRUE_TYPE_MODIFIER` take.
pub(crate) const PG_ATTRIBUTE: &str = "pg_attribute";
pub(crate) const PG_TYPE: &str = "pg_type";
/// The `procost` PostgreSQL gives a function written in SQL, which it costs at that many calls where it does not inline the function.
pub(crate) const SQL_FUNCTION_CALLS: u32 = 100;
/// A value a domain's check refuses.
pub(crate) const CHECK_VIOLATION: &str = "23514";
/// The values `information_schema.yes_or_no` holds, as its check lists them.
pub(crate) const YES_OR_NO: [&str; 2] = ["YES", "NO"];

/// A parameter whose type nothing in the statement decides.
pub(crate) const INDETERMINATE_DATATYPE: &str = "42P18";
/// What PostgreSQL itself refuses, such as converting NaN to an integer.
pub(crate) const FEATURE_NOT_SUPPORTED: &str = "0A000";
/// The refusal of a statement reading `information_schema`'s domains that calls `pg_typeof` or answers an array, whose types PostgreSQL 17 names by the domain where dev holds its base type.
pub(crate) const DOMAIN_TYPE_REFUSAL: &str = "sqlmetric dev holds information_schema's domains, such as cardinal_number, as their base types, which pg_typeof and an array's type name in their place; this statement is refused";
/// The functions and operator whose `numeric` forms PostgreSQL 17 computes to digits the engine does not match, which the engine refuses, as `numeric_math_refusal` writes the refusal.
pub const NUMERIC_MATH_FUNCTIONS: [&str; 8] =
    ["sqrt", "exp", "ln", "log", "log10", "power", "pow", "^"];

/// The operator and function whose every PostgreSQL 17 form the engine's catalog lists, so a call over number types none of them takes is refused with 42883, as PostgreSQL refuses `double precision % double precision`.
pub(crate) const COMPLETE_NUMBER_FORMS: [&str; 2] = ["%", "log"];

/// The refusal of a statement other than a query that only reads rows, such as `CREATE TABLE ... AS`, `SELECT ... INTO` or `COPY`.
pub(crate) const NOT_A_QUERY: &str =
    "sqlmetric dev answers only queries over semantic views; this statement is refused";
/// The fewest items of an `IN` list that read no column PostgreSQL compares as one `= ANY` of an array.
pub(crate) const IN_ARRAY_ITEMS: usize = 2;
/// The dimension a semantic view names to offer metric time, listed once per grain, as `metric_time__month`.
pub(crate) const METRIC_TIME: &str = "metric_time";
/// The time grains a view lists metric time at, finest first.
pub(crate) const TIME_GRAINS: [&str; 5] = ["day", "week", "month", "quarter", "year"];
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

/// The fewest significant digits a `numeric` division or root answers with.
pub(crate) const NUMERIC_MIN_SIG_DIGITS: i64 = 16;
/// The most places a `numeric` is written with.
pub(crate) const NUMERIC_MAX_DISPLAY_SCALE: u32 = 16_383;
/// The decimal digits in each base-10000 digit PostgreSQL holds a `numeric` in.
pub(crate) const DEC_DIGITS: i64 = 4;
/// The most significant digits a `numeric(p, s)` type modifier allows.
pub(crate) const NUMERIC_MAX_PRECISION: i32 = 1_000;

/// The longest `character` or `character varying` PostgreSQL 17 declares.
pub(crate) const MAX_CHARACTER_LENGTH: u64 = 10_485_760;
/// The added offset in a `numeric(p, s)` type modifier, `((p << 16) | s) + 4`.
pub(crate) const VARHDRSZ: i32 = 4;
/// The significant digits `float8` is written with when cast to `numeric`, as `DBL_DIG`.
pub(crate) const FLOAT8_DIGITS: usize = 15;
/// The significant digits `float4` is written with when cast to `numeric`, as `FLT_DIG`.
pub(crate) const FLOAT4_DIGITS: usize = 6;
/// Branches of `CASE` and its kin whose types cannot be matched.
pub(crate) const DATATYPE_MISMATCH: &str = "42804";
/// A function or operator no signature of which takes the arguments' types.
pub(crate) const UNDEFINED_FUNCTION: &str = "42883";
/// An error PostgreSQL reports as a fault of its own, not of the statement.
pub(crate) const INTERNAL_ERROR: &str = "XX000";
/// The operands of a binary operator.
pub(crate) const BINARY_OPERANDS: usize = 2;
/// The function `GREATEST` names; `LEAST` is the other extreme.
pub(crate) const GREATEST: &str = "greatest";

/// The function that names its argument's type.
pub(crate) const PG_TYPEOF: &str = "pg_typeof";
/// The text of a `boolean` true and false of one digit, which PostgreSQL's input function reads besides its words.
pub(crate) const TRUE_DIGIT: &str = "1";
pub(crate) const FALSE_DIGIT: &str = "0";

/// The characters C's `isspace` takes as white space in the C locale.
pub(crate) const C_SPACES: [char; 6] = [' ', '\t', '\n', '\u{b}', '\u{c}', '\r'];

/// The most bytes a `name` holds: `NAMEDATALEN` less its terminator.
pub(crate) const NAME_BYTES: usize = 63;
/// A float's zero and one, against which PostgreSQL's float functions test their arguments and answers.
pub(crate) const FLOAT_ZERO: f64 = 0.0;
pub(crate) const FLOAT_ONE: f64 = 1.0;
/// The most integer digits a `numeric` holds: PostgreSQL's largest base-10000 weight, 32767, gives 32768 groups of 4.
pub(crate) const NUMERIC_MAX_INTEGER_DIGITS: u64 = 131_072;
/// The fewest places `round` and `trunc` take, as PostgreSQL clamps them: one digit beyond the largest weight.
pub(crate) const ROUND_PLACES_MIN: i64 = -131_073;
/// The decimal digits in each base-10000 digit of PostgreSQL's binary `numeric`.
pub(crate) const NUMERIC_GROUP_DIGITS: usize = 4;
/// The bytes of a binary `numeric`'s header: its digit count, weight, sign and display scale.
pub(crate) const NUMERIC_HEADER_BYTES: usize = 8;
/// The sign words of a binary `numeric`.
pub(crate) const NUMERIC_POSITIVE: u16 = 0x0000;
pub(crate) const NUMERIC_NEGATIVE: u16 = 0x4000;
/// The sign words PostgreSQL's binary `numeric` gives NaN and the infinities, which have no digits, by the text it writes them as.
pub(crate) const NUMERIC_SPECIAL_SIGNS: [(&[u8], u16); 3] = [
    (b"NaN", 0xC000),
    (b"Infinity", 0xD000),
    (b"-Infinity", 0xF000),
];
/// The `extra_float_digits` from which PostgreSQL writes a float in its shortest exact form; below it, it rounds it.
pub(crate) const SHORTEST_FLOAT_DIGITS: i8 = 1;
/// The fewest significant digits PostgreSQL rounds a float to.
pub(crate) const LEAST_FLOAT_DIGITS: i32 = 1;
/// The decimal exponent below which PostgreSQL writes a float with an exponent.
pub(crate) const EXPONENT_BELOW: i32 = -4;
/// C's `DBL_DIG` and `FLT_DIG`: the significant digits PostgreSQL rounds a float8 and a float4 to with an `extra_float_digits` of 0, and the decimal exponents from which it writes their shortest forms with an exponent.
pub(crate) const DOUBLE_DIGITS: i32 = 15;
pub(crate) const SINGLE_DIGITS: i32 = 6;
/// The Julian day of 2000-01-01, from which PostgreSQL counts a `date`'s days and a timestamp's microseconds.
pub(crate) const POSTGRES_EPOCH_JDATE: i64 = 2_451_545;
/// A date or time PostgreSQL's input functions do not read.
pub(crate) const INVALID_DATETIME_FORMAT: &str = "22007";
/// A date or time field outside its range, or a date or timestamp outside its type's.
pub(crate) const DATETIME_FIELD_OVERFLOW: &str = "22008";
/// An interval outside its type's range.
pub(crate) const INTERVAL_FIELD_OVERFLOW: &str = "22015";
/// The microseconds in a second, a minute, an hour and a day.
pub(crate) const USECS_PER_SEC: i64 = 1_000_000;

/// The IANA names of zones that are UTC at every instant, as `chrono_tz` names them.
pub(crate) const UTC_ZONE_NAMES: [&str; 16] = [
    "UTC",
    "Etc/UTC",
    "UCT",
    "Etc/UCT",
    "GMT",
    "Etc/GMT",
    "GMT0",
    "Etc/GMT0",
    "GMT+0",
    "Etc/GMT+0",
    "GMT-0",
    "Etc/GMT-0",
    "Zulu",
    "Etc/Zulu",
    "Universal",
    "Etc/Universal",
];
pub(crate) const USECS_PER_MINUTE: i64 = 60_000_000;
pub(crate) const USECS_PER_HOUR: i64 = 3_600_000_000;
pub(crate) const USECS_PER_DAY: i64 = 86_400_000_000;
/// The seconds in a minute and an hour.
pub(crate) const SECS_PER_MINUTE: i64 = 60;
pub(crate) const SECS_PER_HOUR: i64 = 3_600;
/// The months in a year, and the days PostgreSQL counts in a month and the hours in a day when it converts between an interval's fields.
pub(crate) const MONTHS_PER_YEAR: i64 = 12;
pub(crate) const DAYS_PER_MONTH: i64 = 30;
pub(crate) const HOURS_PER_DAY: i64 = 24;
/// The Julian day after the last `date`, 5874897-12-31.
pub(crate) const DATE_END_JULIAN: i64 = 2_147_483_494;
/// The first timestamp, 4714-11-24 BC 00:00:00, and the one after the last, in microseconds from 2000-01-01.
pub(crate) const MIN_TIMESTAMP: i64 = -211_813_488_000_000_000;
pub(crate) const END_TIMESTAMP: i64 = 9_223_371_331_200_000_000;
/// The current date and time functions SQL writes as keywords, without parentheses.
pub(crate) const KEYWORD_FUNCTIONS: [&str; 5] = [
    "current_date",
    "current_time",
    "current_timestamp",
    "localtime",
    "localtimestamp",
];
/// The session registers SQL writes as keywords, without parentheses, and the catalog function each reads, as PostgreSQL 17 answers `current_user` with `session_user`'s value in a session that sets no role.
pub(crate) const REGISTER_FUNCTIONS: [(&str, &str); 6] = [
    ("current_user", "session_user"),
    ("current_role", "session_user"),
    ("session_user", "session_user"),
    ("user", "session_user"),
    ("current_catalog", "current_database"),
    ("current_schema", "current_schema"),
];
/// `make_interval` and its parameters' names, in order.
pub(crate) const MAKE_INTERVAL: &str = "make_interval";
pub(crate) const MAKE_INTERVAL_PARAMETERS: [&str; 7] =
    ["years", "months", "weeks", "days", "hours", "mins", "secs"];
/// The names PostgreSQL's `format_type_be` gives the date and time types in its refusals.
pub(crate) const DATE_TYPE: &str = "date";
pub(crate) const TIME_TYPE: &str = "time without time zone";
pub(crate) const TIMESTAMP_TYPE: &str = "timestamp without time zone";
pub(crate) const TIMESTAMPTZ_TYPE: &str = "timestamp with time zone";
pub(crate) const INTERVAL_TYPE: &str = "interval";
/// The ISO week from which a date may belong to the next year's first week.
pub(crate) const LATE_ISO_WEEK: i64 = 52;
/// The bytes of a name PostgreSQL keeps, `NAMEDATALEN` less one, and the bytes of a date or time token it compares, `TOKMAXLEN`.
pub(crate) const UNIT_NAME_BYTES: usize = 63;
pub(crate) const UNIT_TOKEN_BYTES: usize = 10;
/// The days from 2000-01-01 back to 1970-01-01, the Unix epoch.
pub(crate) const UNIX_EPOCH_DAYS: i64 = -10_957;
/// The most digits of a year PostgreSQL reads as a year of 1970 to 2069 rather than as given.
pub(crate) const SHORT_YEAR_DIGITS: usize = 2;
/// The digits of a date written as one number, `YYYYMMDD`, and of the year in it.
pub(crate) const CONCATENATED_DATE_DIGITS: usize = 8;
pub(crate) const CONCATENATED_YEAR_DIGITS: usize = 4;
/// The hours of a 12-hour clock, which `am` and `pm` read.
pub(crate) const HALF_DAY_HOURS: i64 = 12;
/// The largest offset PostgreSQL reads in a time zone written as one, 15:59:59.
pub(crate) const MAX_ZONE_OFFSET_SECONDS: i64 = 57_599;
/// The fixed time zone abbreviations of PostgreSQL 17's `Default` set, in lower case, with their offsets in seconds east of UTC; the set's abbreviations that name a zone instead are left out.
pub(crate) const ZONE_ABBREVIATIONS: [(&str, i32); 145] = [
    ("acdt", 37800),
    ("acsst", 37800),
    ("acst", 34200),
    ("act", -18000),
    ("acwst", 31500),
    ("adt", -10800),
    ("aedt", 39600),
    ("aesst", 39600),
    ("aest", 36000),
    ("aft", 16200),
    ("akdt", -28800),
    ("akst", -32400),
    ("almst", 25200),
    ("almt", 21600),
    ("amt", -14400),
    ("ast", -14400),
    ("awsst", 32400),
    ("awst", 28800),
    ("azost", 0),
    ("azot", -3600),
    ("bdst", 7200),
    ("bdt", 21600),
    ("bnt", 28800),
    ("bort", 28800),
    ("bot", -14400),
    ("bra", -10800),
    ("brst", -7200),
    ("brt", -10800),
    ("bst", 3600),
    ("btt", 21600),
    ("cadt", 37800),
    ("cast", 34200),
    ("cct", 28800),
    ("cdt", -18000),
    ("cest", 7200),
    ("cet", 3600),
    ("cetdst", 7200),
    ("chadt", 49500),
    ("chast", 45900),
    ("chut", 36000),
    ("clst", -10800),
    ("cot", -18000),
    ("cst", -21600),
    ("cxt", 25200),
    ("ddut", 36000),
    ("eat", 10800),
    ("edt", -14400),
    ("eest", 10800),
    ("eet", 7200),
    ("eetdst", 10800),
    ("egst", 0),
    ("egt", -3600),
    ("est", -18000),
    ("fet", 10800),
    ("fjst", 46800),
    ("fjt", 43200),
    ("fnst", -3600),
    ("fnt", -7200),
    ("galt", -21600),
    ("gamt", -32400),
    ("gft", -10800),
    ("gilt", 43200),
    ("gmt", 0),
    ("hkt", 28800),
    ("hst", -36000),
    ("ict", 25200),
    ("idt", 10800),
    ("irt", 12600),
    ("ist", 7200),
    ("jayt", 32400),
    ("jst", 32400),
    ("kdt", 36000),
    ("kgst", 21600),
    ("kst", 32400),
    ("lhst", 37800),
    ("ligt", 36000),
    ("mart", -34200),
    ("mdt", -21600),
    ("mest", 7200),
    ("mesz", 7200),
    ("met", 3600),
    ("metdst", 7200),
    ("mez", 3600),
    ("mht", 43200),
    ("mmt", 23400),
    ("mpt", 36000),
    ("msd", 14400),
    ("mst", -25200),
    ("must", 18000),
    ("mut", 14400),
    ("mvt", 18000),
    ("myt", 28800),
    ("ndt", -9000),
    ("nft", -12600),
    ("npt", 20700),
    ("nst", -12600),
    ("nzdt", 46800),
    ("nzst", 43200),
    ("nzt", 43200),
    ("pdt", -25200),
    ("pet", -18000),
    ("pgt", 36000),
    ("pht", 28800),
    ("pkst", 21600),
    ("pkt", 18000),
    ("pmdt", -7200),
    ("pmst", -10800),
    ("pont", 39600),
    ("pst", -28800),
    ("pwt", 32400),
    ("pyst", -10800),
    ("ret", 14400),
    ("sadt", 37800),
    ("sast", 7200),
    ("sct", 14400),
    ("taht", -36000),
    ("tft", 18000),
    ("tjt", 18000),
    ("tot", 46800),
    ("trut", 36000),
    ("tvt", 43200),
    ("uct", 0),
    ("ulast", 32400),
    ("ut", 0),
    ("utc", 0),
    ("uyst", -7200),
    ("uyt", -10800),
    ("uzst", 21600),
    ("uzt", 18000),
    ("vut", 39600),
    ("wadt", 28800),
    ("wakt", 43200),
    ("wast", 25200),
    ("wat", 3600),
    ("wdt", 32400),
    ("wet", 0),
    ("wetdst", 3600),
    ("wft", 43200),
    ("wgst", -7200),
    ("wgt", -10800),
    ("xjt", 21600),
    ("yapt", 36000),
    ("yekst", 21600),
    ("z", 0),
    ("zulu", 0),
];
/// The microseconds in a millisecond, the minutes in an hour and the days in a week.
pub(crate) const USECS_PER_MILLI: i64 = 1_000;
pub(crate) const MINUTES_PER_HOUR: i64 = 60;
pub(crate) const DAYS_PER_WEEK: i32 = 7;
/// The years in a decade, a century and a millennium.
pub(crate) const YEARS_PER_DECADE: i32 = 10;
pub(crate) const YEARS_PER_CENTURY: i32 = 100;
pub(crate) const YEARS_PER_MILLENNIUM: i32 = 1_000;
/// The fraction past which PostgreSQL rounds a carried fraction of a microsecond away from zero.
pub(crate) const ROUNDING_HALF: f64 = 0.5;
/// The month a Julian day count starts its year after, as `date2j` counts.
pub(crate) const FEBRUARY: i64 = 2;
/// The zone names tzdata 2024b made links to other zones, which PostgreSQL 17's data still defines by their old rules.
pub(crate) const REDEFINED_ZONES: [&str; 11] = [
    "CET", "CST6CDT", "EET", "EST", "EST5EDT", "HST", "MET", "MST", "MST7MDT", "PST8PDT", "WET",
];
/// The fewest letters of a POSIX time zone's name.
pub(crate) const MIN_ZONE_NAME_LETTERS: usize = 3;
/// The digits of a zone offset written as hours, and as hours and minutes.
pub(crate) const OFFSET_HOUR_DIGITS: usize = 2;
pub(crate) const OFFSET_HOUR_MINUTE_DIGITS: usize = 4;
/// The words that mark a 12-hour clock's half of the day and a year's era.
pub(crate) const AM: &str = "am";
pub(crate) const PM: &str = "pm";
pub(crate) const BC: &str = "bc";
pub(crate) const AD: &str = "ad";
/// The other words of PostgreSQL 17's `datetktbl`, which its date and time input reads beside the special words, `am`, `pm`, `ad` and `bc`: months, weekdays, ISO field markers and `dst`.
pub(crate) const DATE_WORDS: [&str; 60] = [
    "apr",
    "april",
    "at",
    "aug",
    "august",
    "d",
    "dec",
    "december",
    "dow",
    "doy",
    "dst",
    "feb",
    "february",
    "fri",
    "friday",
    "h",
    "isodow",
    "isoyear",
    "j",
    "jan",
    "january",
    "jd",
    "jul",
    "julian",
    "july",
    "jun",
    "june",
    "m",
    "mar",
    "march",
    "may",
    "mm",
    "mon",
    "monday",
    "nov",
    "november",
    "oct",
    "october",
    "on",
    "s",
    "sat",
    "saturday",
    "sep",
    "sept",
    "september",
    "sun",
    "sunday",
    "t",
    "thu",
    "thur",
    "thurs",
    "thursday",
    "tue",
    "tues",
    "tuesday",
    "wed",
    "wednesday",
    "weds",
    "y",
    "allballs",
];
/// The abbreviations of PostgreSQL 17's `Default` set that name a zone, whose offset depends on the date, in lower case.
pub(crate) const ZONE_NAMING_ABBREVIATIONS: [&str; 50] = [
    "amst", "anast", "anat", "arst", "art", "azst", "azt", "ckt", "clt", "davt", "easst", "east",
    "fkst", "fkt", "gest", "get", "gyt", "iot", "irkst", "irkt", "kgt", "kost", "krast", "krat",
    "lhdt", "lint", "lkt", "magst", "magt", "mawt", "msk", "novst", "novt", "nut", "omsst", "omst",
    "petst", "pett", "pyt", "sgt", "tkt", "tmt", "ulat", "vet", "vlast", "vlat", "volt", "yakst",
    "yakt", "yekt",
];
/// The years after which chrono-tz's data no longer gives a zone's rules; a later year is read as the year of this span with the same calendar, as PostgreSQL extends a zone's last rule.
pub(crate) const RULE_YEARS: std::ops::RangeInclusive<i64> = 2062..=2089;
/// The seconds in a day, as `interval_mul` carries them, and the precision its `TSROUND` rounds to.
pub(crate) const SECS_PER_DAY_FLOAT: f64 = 86_400.0;
pub(crate) const TS_PRECISION: f64 = 1_000_000.0;
/// The largest precision PostgreSQL's `time` and `timestamp` types take without a warning that it reduced it, `MAX_TIME_PRECISION`.
pub(crate) const MAX_TIME_PRECISION: u32 = 6;
/// The fractional digits of `information_schema.time_stamp`, a `timestamp(2) with time zone`.
pub(crate) const TIME_STAMP_PRECISION: i32 = 2;
/// The name of `time with time zone` in PostgreSQL's catalog.
pub(crate) const TIMETZ: &str = "timetz";
/// The category letter of PostgreSQL's string types, which an untyped argument is read as first.
pub(crate) const STRING_CATEGORY: char = 'S';
/// The operators and functions the engine computes that PostgreSQL 17 also defines over types the engine lacks, as `pg_proc` and `pg_operator` list them: an untyped argument the operator rule does not settle refuses such a call, since those forms take part in resolving it.
pub(crate) const OTHER_TYPE_FORMS: [&str; 16] = [
    "#", "&", "*", "+", "-", "/", "<", "<<", "<=", "<>", "=", ">", ">=", ">>", "trunc", "|",
];
/// The operators whose prefix form alone PostgreSQL 17 also defines over types the engine lacks: `~` is bitwise not over `inet`, `macaddr` and `bit` too, while `a ~ b` matches a regular expression over string types only.
pub(crate) const PREFIX_OTHER_TYPE_FORMS: [&str; 1] = ["~"];

/// `age`, which PostgreSQL 17 also defines over `xid`, so a lone untyped argument matches two forms and is refused with 42725.
pub(crate) const AGE: &str = "age";
/// PostgreSQL's SQLSTATE for a call that matches several functions, `function ... is not unique`.
pub(crate) const AMBIGUOUS_FUNCTION: &str = "42725";

/// PostgreSQL's SQLSTATEs for a negative `LIMIT` and `OFFSET`.
pub(crate) const INVALID_LIMIT: &str = "2201W";
pub(crate) const INVALID_OFFSET: &str = "2201X";
/// PostgreSQL's SQLSTATE for an `ORDER BY` or `DISTINCT ON` that does not name a column it may, and for too many column aliases.
pub(crate) const INVALID_COLUMN_REFERENCE: &str = "42P10";
/// PostgreSQL's SQLSTATE for `VALUES` rows or set operation branches of different widths.
pub(crate) const SYNTAX_ERROR: &str = "42601";
/// PostgreSQL's SQLSTATE for a column name that more than one column answers to.
pub(crate) const AMBIGUOUS_COLUMN: &str = "42702";

/// SQLSTATE `duplicate_column`: a column a `USING` list names twice.
pub(crate) const DUPLICATE_COLUMN: &str = "42701";

/// SQLSTATE `undefined_column`: a column a `USING` list names that a side does not have.
pub(crate) const UNDEFINED_COLUMN: &str = "42703";

/// PostgreSQL's SQLSTATE for a qualifier no relation in scope answers to, and a relation name no relation has.
pub(crate) const UNDEFINED_TABLE: &str = "42P01";

/// SQLSTATE `cannot_coerce`: a cast PostgreSQL has no form of.
pub(crate) const CANNOT_COERCE: &str = "42846";

/// SQLSTATE `invalid_name`: a reg type's name that is no dotted list of identifiers.
pub(crate) const INVALID_NAME: &str = "42602";

/// SQLSTATE `invalid_schema_name`: a schema name no schema has.
pub(crate) const INVALID_SCHEMA_NAME: &str = "3F000";

/// The text a reg type reads as, and writes, oid 0, which names no object.
pub(crate) const NO_OBJECT: &str = "-";

/// The statement a type name is read from, as PostgreSQL's `parseTypeString` reads one: this one with its type replaced by the name.
pub(crate) const TYPE_NAME_TEMPLATE: &str = "SELECT NULL::int4";

/// The names a query may read that are no column of a relation's list: PostgreSQL's system columns, and the SQL keywords it reads as functions where a column could stand, which the engine refuses as unsupported rather than as missing columns.
pub(crate) const UNLISTED_COLUMN_NAMES: [&str; 12] = [
    "ctid",
    "xmin",
    "xmax",
    "cmin",
    "cmax",
    "tableoid",
    "current_user",
    "session_user",
    "user",
    "current_role",
    "current_catalog",
    "current_schema",
];

/// PostgreSQL's SQLSTATE for a result past a limit it sets, such as `requested length too large`.
pub(crate) const PROGRAM_LIMIT_EXCEEDED: &str = "54000";

/// PostgreSQL's SQLSTATE for a statement too deeply nested to compute, `stack depth limit exceeded`.
pub(crate) const STATEMENT_TOO_COMPLEX: &str = "54001";
/// PostgreSQL's SQLSTATE for a regular expression it cannot read.
pub(crate) const INVALID_REGULAR_EXPRESSION: &str = "2201B";
/// The most compiled regular expressions a thread keeps before it forgets them all.
pub(crate) const MAX_CACHED_PATTERNS: usize = 256;

/// PostgreSQL's SQLSTATE for a negative `substring` length.
pub(crate) const SUBSTRING_ERROR: &str = "22011";

/// PostgreSQL's SQLSTATE for a bad `LIKE` escape.
pub(crate) const INVALID_ESCAPE_SEQUENCE: &str = "22025";

/// The most bytes PostgreSQL allocates at once, its `MaxAllocSize`, and the header every `text` value carries.
pub(crate) const MAX_ALLOC_SIZE: i64 = 0x3fff_ffff;
pub(crate) const TEXT_HEADER_BYTES: i64 = 4;

/// The most bytes a character takes in UTF-8, the encoding PostgreSQL's database uses.
pub(crate) const UTF8_MAX_BYTES: i64 = 4;

/// The most `%` wildcards a `LIKE` pattern the engine matches may hold; the matcher recurses once per wildcard.
pub(crate) const MAX_LIKE_WILDCARDS: usize = 1_000;

/// The comparison operators, which PostgreSQL resolves over two untyped arguments, or a `character varying` and an untyped one, as `text` ones: `text` is the string category's preferred type, the category is the one its rules choose for an untyped argument, and `character varying` has no comparison of its own, reaching `text`'s implicitly.
pub(crate) const COMPARISON_OPERATORS: [&str; 6] = ["=", "<>", "<", "<=", ">", ">="];

/// The types a recorded column can be read as, by the name `format_type` writes.
pub(crate) const READ_TYPES: [PgType; 32] = [
    PgType::Bool,
    PgType::Int2,
    PgType::Int4,
    PgType::Int8,
    PgType::Float4,
    PgType::Float8,
    PgType::Numeric,
    PgType::Text,
    PgType::Varchar,
    PgType::Name,
    PgType::Oid,
    PgType::Char,
    PgType::Date,
    PgType::Time,
    PgType::Timestamp,
    PgType::TimestampTz,
    PgType::Interval,
    PgType::Catalog(CatalogType::Bytea),
    PgType::Int2Vector,
    PgType::Catalog(CatalogType::RegProc),
    PgType::Catalog(CatalogType::Xid),
    PgType::OidVector,
    PgType::Catalog(CatalogType::PgNodeTree),
    PgType::Array(&PgType::Char),
    PgType::Array(&PgType::Name),
    PgType::Array(&PgType::Int2),
    PgType::Array(&PgType::Text),
    PgType::Array(&PgType::Float4),
    PgType::Array(&PgType::Oid),
    PgType::Catalog(CatalogType::AclitemArray),
    PgType::Catalog(CatalogType::PgLsn),
    PgType::Catalog(CatalogType::AnyArray),
];

/// SQLSTATE `array_subscript_error`: arrays of mismatched dimensions stacked into one.
pub(crate) const ARRAY_SUBSCRIPT_ERROR: &str = "2202E";
/// SQLSTATE 22000, `data_exception`: PostgreSQL's code for adding an element to an array of more than one dimension.
pub(crate) const DATA_EXCEPTION: &str = "22000";
/// The most relations a join holds while every pair it forms is one PostgreSQL forms too: past it, PostgreSQL may derive a join condition through a third relation.
pub(crate) const PAIRWISE_JOIN_RELATIONS: usize = 2;

/// The most dimensions an array may have, PostgreSQL's `MAXDIM`.
pub(crate) const ARRAY_MAX_DIMENSIONS: usize = 6;

/// The array types of the element types the engine computes with, as PostgreSQL 17's `pg_type` records them.
pub(crate) const ARRAY_TYPES: &[ArrayType] = &[
    ArrayType {
        element: PgType::Bool,
        oid: 1000,
        name: "boolean[]",
        typname: "_bool",
    },
    ArrayType {
        element: PgType::Int2,
        oid: 1005,
        name: "smallint[]",
        typname: "_int2",
    },
    ArrayType {
        element: PgType::Int4,
        oid: 1007,
        name: "integer[]",
        typname: "_int4",
    },
    ArrayType {
        element: PgType::Int8,
        oid: 1016,
        name: "bigint[]",
        typname: "_int8",
    },
    ArrayType {
        element: PgType::Float4,
        oid: 1021,
        name: "real[]",
        typname: "_float4",
    },
    ArrayType {
        element: PgType::Float8,
        oid: 1022,
        name: "double precision[]",
        typname: "_float8",
    },
    ArrayType {
        element: PgType::Numeric,
        oid: 1231,
        name: "numeric[]",
        typname: "_numeric",
    },
    ArrayType {
        element: PgType::Text,
        oid: 1009,
        name: "text[]",
        typname: "_text",
    },
    ArrayType {
        element: PgType::Varchar,
        oid: 1015,
        name: "character varying[]",
        typname: "_varchar",
    },
    ArrayType {
        element: PgType::Bpchar,
        oid: 1014,
        name: "character[]",
        typname: "_bpchar",
    },
    ArrayType {
        element: PgType::Name,
        oid: 1003,
        name: "name[]",
        typname: "_name",
    },
    ArrayType {
        element: PgType::Oid,
        oid: 1028,
        name: "oid[]",
        typname: "_oid",
    },
    ArrayType {
        element: PgType::Char,
        oid: 1002,
        name: "\"char\"[]",
        typname: "_char",
    },
    ArrayType {
        element: PgType::Date,
        oid: 1182,
        name: "date[]",
        typname: "_date",
    },
    ArrayType {
        element: PgType::Time,
        oid: 1183,
        name: "time without time zone[]",
        typname: "_time",
    },
    ArrayType {
        element: PgType::Timestamp,
        oid: 1115,
        name: "timestamp without time zone[]",
        typname: "_timestamp",
    },
    ArrayType {
        element: PgType::TimestampTz,
        oid: 1185,
        name: "timestamp with time zone[]",
        typname: "_timestamptz",
    },
    ArrayType {
        element: PgType::Interval,
        oid: 1187,
        name: "interval[]",
        typname: "_interval",
    },
    ArrayType {
        element: PgType::Catalog(CatalogType::RegProc),
        oid: 1008,
        name: "regproc[]",
        typname: "_regproc",
    },
    ArrayType {
        element: PgType::Catalog(CatalogType::RegProcedure),
        oid: 2207,
        name: "regprocedure[]",
        typname: "_regprocedure",
    },
    ArrayType {
        element: PgType::Catalog(CatalogType::RegType),
        oid: 2211,
        name: "regtype[]",
        typname: "_regtype",
    },
    ArrayType {
        element: PgType::Catalog(CatalogType::RegClass),
        oid: 2210,
        name: "regclass[]",
        typname: "_regclass",
    },
    ArrayType {
        element: PgType::Catalog(CatalogType::RegNamespace),
        oid: 4090,
        name: "regnamespace[]",
        typname: "_regnamespace",
    },
];

/// The bytes of the `0x` that starts a hex `oid`.
pub(crate) const HEX_PREFIX_BYTES: usize = 2;

/// The lowest `"char"` byte `charout` writes as `\` and three octal digits: the first with its high bit set.
pub(crate) const HIGH_BIT_BYTE: u8 = 0x80;

/// The most rows a cross product may form when some relation in it is read by no join condition; a larger one is refused, since the engine collects every answer row before sending it.
pub(crate) const MAX_PRODUCT_ROWS: usize = 100_000;

/// The most pairs of rows a join tests as it runs when no hash keys pick them; one that tests more is refused, since each pair costs a test and the engine cannot cancel a running statement.
pub(crate) const MAX_JOINED_PAIRS: usize = 10_000_000;

/// Why a statement is refused when a join tests more than `MAX_JOINED_PAIRS` pairs as it runs.
pub(crate) const TOO_MANY_JOINED_PAIRS: &str =
    "sqlmetric dev tests at most 10000000 pairs of rows in a join; this statement tests more";

/// PostgreSQL's SQLSTATE for a recursive query of a form it does not run, such as one whose recursive term aggregates over it.
pub(crate) const INVALID_RECURSION: &str = "42P19";

/// The most rows a recursive query answers; one answering more is refused with 54000, since the engine collects every answer row before sending it, where PostgreSQL would run until stopped.
pub(crate) const MAX_RECURSIVE_ROWS: usize = 100_000;

/// Why a statement is refused when a recursive query in it answers more than `MAX_RECURSIVE_ROWS` rows.
pub(crate) const TOO_MANY_RECURSIVE_ROWS: &str =
    "sqlmetric dev answers a recursive query of at most 100000 rows; this statement's answers more";

/// Why a read of a recursive query's work table outside its recursive term is refused; the binder never plans one.
pub(crate) const UNANSWERED_STATEMENT: &str =
    "a recursive query's work table is read only by its recursive term";

/// Why a statement is refused when a join forms more than `MAX_PRODUCT_ROWS` rows as it runs.
pub(crate) const TOO_MANY_JOINED_ROWS: &str =
    "sqlmetric dev answers a join of at most 100000 rows; this statement joins more";

/// The fewest constants an `IN` list holds for PostgreSQL to hash it, as `MIN_ARRAY_SIZE_FOR_HASHED_SAOP` sets.
pub(crate) const MIN_HASHED_IN_ITEMS: u32 = 9;

/// SQLSTATE `grouping_error`: an aggregate where PostgreSQL allows none, one nested in another, or a column a grouped query reads outside its `GROUP BY` and its aggregates.
pub(crate) const GROUPING_ERROR: &str = "42803";

/// SQLSTATE `cardinality_violation`: a scalar subquery with more than one row.
pub(crate) const CARDINALITY_VIOLATION: &str = "21000";

/// SQLSTATE `windowing_error`: a window function where PostgreSQL allows none, one nested in another, or a window clause it cannot plan.
pub(crate) const WINDOWING_ERROR: &str = "42P20";

/// SQLSTATE `undefined_object`: a window name no `WINDOW` clause defines.
pub(crate) const UNDEFINED_OBJECT: &str = "42704";

/// SQLSTATE `invalid_argument_for_ntile_function`: an `ntile` bucket count below one.
pub(crate) const INVALID_ARGUMENT_FOR_NTILE: &str = "22014";

/// SQLSTATE `invalid_argument_for_nth_value_function`: an `nth_value` position below one.
pub(crate) const INVALID_ARGUMENT_FOR_NTH_VALUE: &str = "22016";

/// SQLSTATE `invalid_preceding_or_following_size`: a negative frame offset.
pub(crate) const INVALID_PRECEDING_OR_FOLLOWING_SIZE: &str = "22013";

/// SQLSTATE `null_value_not_allowed`: a NULL frame offset.
pub(crate) const NULL_VALUE_NOT_ALLOWED: &str = "22004";
/// The function building a `json` object of alternating keys and values.
pub(crate) const JSON_BUILD_OBJECT: &str = "json_build_object";
/// The first character JSON writes as it is; those below are control characters a JSON string escapes.
pub(crate) const FIRST_PRINTABLE: u32 = 0x20;

/// The clause name `GROUP BY` refuses aggregates and window functions with.
pub(crate) const GROUP_BY_CLAUSE: &str = "GROUP BY";

/// The set-returning function the engine reads in `FROM`.
pub(crate) const GENERATE_SERIES: &str = "generate_series";

/// The suffix SQLBabel adds to a `FROM` function's name for `WITH ORDINALITY`.
pub(crate) const WITH_ORDINALITY: &str = " with ordinality";

/// The name PostgreSQL gives the position column `WITH ORDINALITY` adds.
pub(crate) const ORDINALITY: &str = "ordinality";

/// The schema PostgreSQL's built-in functions live in.
pub(crate) const PG_CATALOG: &str = "pg_catalog";

/// The most values the engine computes for one `generate_series`, which it holds in memory; more stop the statement with 54000 before the server runs out of memory, as dev's statement guard stops a series of literal bounds.
pub(crate) const MAX_SERIES_VALUES: usize = 10_000_000;

/// The set-returning function that reads each element of an array.
pub(crate) const UNNEST: &str = "unnest";

/// The set-returning function that reads the subscripts of an array's dimension.
pub(crate) const GENERATE_SUBSCRIPTS: &str = "generate_subscripts";

/// The schema of PostgreSQL's SQL-standard catalog views and their helper functions.
pub(crate) const INFORMATION_SCHEMA: &str = "information_schema";

/// The `information_schema` function that expands an array into records of its elements and their positions.
pub(crate) const PG_EXPANDARRAY: &str = "_pg_expandarray";

/// The name a `ROW(...)` constructor is parsed as a call of.
pub(crate) const ROW_CONSTRUCTOR: &str = "row";

/// The name `ARRAY(subquery)` reads as: a function call over its subquery.
pub(crate) const ARRAY_SUBQUERY: &str = "array";

/// The construct PostgreSQL names when an `ARRAY[...]` constructor's elements have no common type.
pub(crate) const ARRAY_CONTEXT: &str = "ARRAY";

/// The clause name binding refuses aggregates in while it binds a function's arguments in `FROM`.
pub(crate) const FUNCTIONS_IN_FROM: &str = "functions in FROM";

/// How the clause names of a window frame's offsets start, as `window ROWS`.
pub(crate) const WINDOW_FRAME_PREFIX: &str = "window ";

/// The construct PostgreSQL names when it refuses a set-returning call in a window frame's offset.
pub(crate) const WINDOW_DEFINITIONS: &str = "window definitions";

/// The kind SQLBabel's PostgreSQL parser gives `BEGIN`.
pub(crate) const BEGIN_KIND: &str = "BEGIN";

/// The kind SQLBabel's PostgreSQL parser gives `START TRANSACTION`.
pub(crate) const START_TRANSACTION_KIND: &str = "START TRANSACTION";

/// The kind SQLBabel's PostgreSQL parser gives `COMMIT` and `END`.
pub(crate) const COMMIT_KIND: &str = "COMMIT";

/// The kind SQLBabel's PostgreSQL parser gives `ROLLBACK` and `ABORT`.
pub(crate) const ROLLBACK_KIND: &str = "ROLLBACK";

/// The kind SQLBabel's PostgreSQL parser gives `SAVEPOINT`.
pub(crate) const SAVEPOINT_KIND: &str = "SAVEPOINT";

/// The kind SQLBabel's PostgreSQL parser gives `RELEASE`.
pub(crate) const RELEASE_KIND: &str = "RELEASE";

/// The kind SQLBabel's PostgreSQL parser gives `ROLLBACK TO`.
pub(crate) const ROLLBACK_TO_KIND: &str = "ROLLBACK TO";

/// The kind SQLBabel's PostgreSQL parser gives `SHOW`.
pub(crate) const SHOW_KIND: &str = "SHOW";

/// The kind SQLBabel's PostgreSQL parser gives `SET` and `RESET`, and the form of a plain `SET`.
pub(crate) const SET_KIND: &str = "SET";

/// The kind SQLBabel's PostgreSQL parser gives `DECLARE ... CURSOR`.
pub(crate) const DECLARE_CURSOR_KIND: &str = "DECLARE CURSOR";

/// The kind SQLBabel's PostgreSQL parser gives `FETCH`.
pub(crate) const FETCH_KIND: &str = "FETCH";

/// The kind SQLBabel's PostgreSQL parser gives `CLOSE`.
pub(crate) const CLOSE_KIND: &str = "CLOSE";
pub(crate) const DEALLOCATE_KIND: &str = "DEALLOCATE";

/// The kind SQLBabel's PostgreSQL parser gives `DISCARD`.
pub(crate) const DISCARD_KIND: &str = "DISCARD";

/// The word SQLBabel's PostgreSQL parser keeps for ALL in a cursor statement.
pub(crate) const ALL_WORD: &str = "ALL";

/// The word SQLBabel's PostgreSQL parser keeps for BINARY in a cursor statement.
pub(crate) const BINARY_WORD: &str = "BINARY";

/// The word SQLBabel's PostgreSQL parser keeps for FORWARD in a cursor statement.
pub(crate) const FORWARD_WORD: &str = "FORWARD";

/// The form SQLBabel's PostgreSQL parser gives `SET TRANSACTION` in a `SET`'s operands.
pub(crate) const SET_TRANSACTION_FORM: &str = "SET TRANSACTION";

/// The form SQLBabel's PostgreSQL parser gives `SET SESSION CHARACTERISTICS` in a `SET`'s operands.
pub(crate) const SET_SESSION_CHARACTERISTICS_FORM: &str = "SET SESSION CHARACTERISTICS";

/// The form SQLBabel's PostgreSQL parser gives `SET DEFAULT` in a `SET`'s operands.
pub(crate) const SET_DEFAULT_FORM: &str = "SET DEFAULT";

/// The form SQLBabel's PostgreSQL parser gives `RESET` in a `SET`'s operands.
pub(crate) const RESET_FORM: &str = "RESET";

/// The number of window steps a statement may compute when its row limit decides which failing rows its window step reaches: one, the step the limit reads row by row.
pub(crate) const ONE_WINDOW_STEP: usize = 1;
