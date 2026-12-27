//! The operators and functions the engine computes, as PostgreSQL 17's `pg_operator` and `pg_proc` define them for its types. A name the engine computes only some forms of is listed whole, the others as `None`, so resolution picks what PostgreSQL picks and the statement is refused when that is a form the engine lacks.

use crate::bind::models::{Op, Signature};
use crate::values::models::CatalogType;
use crate::values::models::PgType::{
    self, Bool, Bpchar, Char, Date, Float4, Float8, Int2, Int4, Int8, Interval, Name, Numeric, Oid,
    Text, Time, Timestamp, TimestampTz,
};

/// The integer argument pairs with an operator of their own for `+ - * /` and comparisons, and the type each answers.
const INTEGER_PAIRS: [(PgType, PgType, PgType); 9] = [
    (Int2, Int2, Int2),
    (Int2, Int4, Int4),
    (Int4, Int2, Int4),
    (Int4, Int4, Int4),
    (Int2, Int8, Int8),
    (Int8, Int2, Int8),
    (Int4, Int8, Int8),
    (Int8, Int4, Int8),
    (Int8, Int8, Int8),
];

/// The float argument pairs with an operator of their own, and the type each answers.
const FLOAT_PAIRS: [(PgType, PgType, PgType); 4] = [
    (Float4, Float4, Float4),
    (Float4, Float8, Float8),
    (Float8, Float4, Float8),
    (Float8, Float8, Float8),
];

/// The types with a unary minus, `abs` and `@`.
const SIGNED: [PgType; 6] = [Int2, Int4, Int8, Float4, Float8, Numeric];

/// The date and time types, each compared with its own operators.
const TEMPORALS: [PgType; 5] = [Date, Time, Timestamp, TimestampTz, Interval];

/// The pairs of different date and timestamp types PostgreSQL compares with operators of their own.
const TEMPORAL_CROSS_PAIRS: [(PgType, PgType); 6] = [
    (Date, Timestamp),
    (Date, TimestampTz),
    (Timestamp, Date),
    (Timestamp, TimestampTz),
    (TimestampTz, Date),
    (TimestampTz, Timestamp),
];

/// The `+` forms over dates, times, timestamps and intervals: their argument types and what each answers.
const TEMPORAL_ADDITIONS: [(PgType, PgType, PgType); 13] = [
    (Date, Int4, Date),
    (Int4, Date, Date),
    (Date, Interval, Timestamp),
    (Interval, Date, Timestamp),
    (Date, Time, Timestamp),
    (Time, Date, Timestamp),
    (Timestamp, Interval, Timestamp),
    (Interval, Timestamp, Timestamp),
    (TimestampTz, Interval, TimestampTz),
    (Interval, TimestampTz, TimestampTz),
    (Time, Interval, Time),
    (Interval, Time, Time),
    (Interval, Interval, Interval),
];

/// The `-` forms over dates, times, timestamps and intervals.
const TEMPORAL_SUBTRACTIONS: [(PgType, PgType, PgType); 10] = [
    (Date, Int4, Date),
    (Date, Date, Int4),
    (Date, Interval, Timestamp),
    (Timestamp, Interval, Timestamp),
    (TimestampTz, Interval, TimestampTz),
    (Timestamp, Timestamp, Interval),
    (TimestampTz, TimestampTz, Interval),
    (Time, Interval, Time),
    (Time, Time, Interval),
    (Interval, Interval, Interval),
];

/// The integer types, each with its own bit operators.
const INTEGERS: [PgType; 3] = [Int2, Int4, Int8];

/// The form of `_name` taking `args` and answering `result`, with whether the engine computes it, as `op`.
fn signature(_name: &str, args: Vec<PgType>, result: PgType, op: Option<Op>) -> (Signature, bool) {
    (
        Signature {
            args,
            result,
            op: op.unwrap_or(Op::Identity),
        },
        op.is_some(),
    )
}

/// Every form of the operator or function `name` PostgreSQL 17 defines over the engine's types, each with whether the engine computes it.
pub(crate) fn catalog(name: &str) -> Vec<(Signature, bool)> {
    let pairs = |symbol: &'static str, op: Op, numeric: bool| -> Vec<(Signature, bool)> {
        INTEGER_PAIRS
            .iter()
            .chain(FLOAT_PAIRS.iter())
            .map(|&(left, right, result)| signature(symbol, vec![left, right], result, Some(op)))
            .chain(numeric.then(|| signature(symbol, vec![Numeric, Numeric], Numeric, Some(op))))
            .collect()
    };
    let compare = |symbol: &'static str, op: Op| -> Vec<(Signature, bool)> {
        INTEGER_PAIRS
            .iter()
            .chain(FLOAT_PAIRS.iter())
            .map(|&(left, right, _)| signature(symbol, vec![left, right], Bool, Some(op)))
            .chain([
                signature(symbol, vec![Numeric, Numeric], Bool, Some(op)),
                signature(symbol, vec![Bool, Bool], Bool, Some(op)),
                signature(symbol, vec![Text, Text], Bool, Some(op)),
                signature(symbol, vec![Name, Name], Bool, Some(op)),
                signature(symbol, vec![Name, Text], Bool, Some(op)),
                signature(symbol, vec![Text, Name], Bool, Some(op)),
                signature(symbol, vec![Oid, Oid], Bool, Some(op)),
                signature(symbol, vec![Char, Char], Bool, Some(op)),
                signature(symbol, vec![Bpchar, Bpchar], Bool, Some(op)),
            ])
            .chain(
                TEMPORALS
                    .iter()
                    .map(|&each| signature(symbol, vec![each, each], Bool, Some(op))),
            )
            .chain(
                TEMPORAL_CROSS_PAIRS
                    .iter()
                    .map(|&(left, right)| signature(symbol, vec![left, right], Bool, Some(op))),
            )
            .collect()
    };
    let temporal = |symbol: &'static str, forms: &[(PgType, PgType, PgType)], op: Op| {
        forms
            .iter()
            .map(|&(left, right, result)| signature(symbol, vec![left, right], result, Some(op)))
            .collect::<Vec<_>>()
    };
    let unary = |symbol: &'static str, types: &[PgType], op: Op| -> Vec<(Signature, bool)> {
        types
            .iter()
            .map(|&each| signature(symbol, vec![each], each, Some(op)))
            .collect()
    };
    let same_pair = |symbol: &'static str, types: &[PgType], op: Op| -> Vec<(Signature, bool)> {
        types
            .iter()
            .map(|&each| signature(symbol, vec![each, each], each, Some(op)))
            .collect()
    };
    let float_numeric =
        |symbol: &'static str, op: Op, numeric: Option<Op>| -> Vec<(Signature, bool)> {
            vec![
                signature(symbol, vec![Float8], Float8, Some(op)),
                signature(symbol, vec![Numeric], Numeric, numeric),
            ]
        };
    match name {
        "+" => [
            pairs("+", Op::Add, true),
            temporal("+", &TEMPORAL_ADDITIONS, Op::Add),
        ]
        .concat(),
        "-" => [
            pairs("-", Op::Subtract, true),
            temporal("-", &TEMPORAL_SUBTRACTIONS, Op::Subtract),
        ]
        .concat(),
        "*" => [
            pairs("*", Op::Multiply, true),
            temporal(
                "*",
                &[(Interval, Float8, Interval), (Float8, Interval, Interval)],
                Op::Multiply,
            ),
        ]
        .concat(),
        "/" => [
            pairs("/", Op::Divide, true),
            temporal("/", &[(Interval, Float8, Interval)], Op::Divide),
        ]
        .concat(),
        "%" => same_pair("%", &[Int2, Int4, Int8, Numeric], Op::Remainder),
        "^" => vec![
            signature("^", vec![Float8, Float8], Float8, Some(Op::Power)),
            signature("^", vec![Numeric, Numeric], Numeric, None),
        ],
        "unary -" => [
            unary("-", &SIGNED, Op::Negate),
            unary("-", &[Interval], Op::Negate),
        ]
        .concat(),
        "unary +" => unary("+", &SIGNED, Op::Identity),
        "@" => unary("@", &SIGNED, Op::Abs),
        "|/" => vec![signature("|/", vec![Float8], Float8, Some(Op::Sqrt))],
        "||/" => vec![signature("||/", vec![Float8], Float8, Some(Op::Cbrt))],
        "&" => same_pair("&", &INTEGERS, Op::BitAnd),
        "|" => same_pair("|", &INTEGERS, Op::BitOr),
        "#" => same_pair("#", &INTEGERS, Op::BitXor),
        "~" => [
            unary("~", &INTEGERS, Op::BitNot),
            regex_forms("~", Op::RegexMatch),
        ]
        .concat(),
        "~*" => regex_forms("~*", Op::RegexIMatch),
        "<<" | ">>" => {
            let op: Op = match name {
                "<<" => Op::ShiftLeft,
                _ => Op::ShiftRight,
            };
            let symbol: &'static str = match name {
                "<<" => "<<",
                _ => ">>",
            };
            INTEGERS
                .iter()
                .map(|&each| signature(symbol, vec![each, Int4], each, Some(op)))
                .collect()
        }
        "=" => compare("=", Op::Equal),
        "<>" => compare("<>", Op::NotEqual),
        "<" => compare("<", Op::Less),
        "<=" => compare("<=", Op::LessEqual),
        ">" => compare(">", Op::Greater),
        ">=" => compare(">=", Op::GreaterEqual),
        "abs" => unary("abs", &SIGNED, Op::Abs),
        "sign" => vec![
            signature("sign", vec![Float8], Float8, Some(Op::Sign)),
            signature("sign", vec![Numeric], Numeric, Some(Op::Sign)),
        ],
        "round" => vec![
            signature("round", vec![Float8], Float8, Some(Op::Round)),
            signature("round", vec![Numeric], Numeric, Some(Op::Round)),
            signature("round", vec![Numeric, Int4], Numeric, Some(Op::RoundTo)),
        ],
        "trunc" => vec![
            signature("trunc", vec![Float8], Float8, Some(Op::Truncate)),
            signature("trunc", vec![Numeric], Numeric, Some(Op::Truncate)),
            signature("trunc", vec![Numeric, Int4], Numeric, Some(Op::TruncateTo)),
        ],
        "ceil" | "ceiling" => float_numeric("ceil", Op::Ceil, Some(Op::Ceil)),
        "floor" => float_numeric("floor", Op::Floor, Some(Op::Floor)),
        "mod" => same_pair("mod", &[Int2, Int4, Int8, Numeric], Op::Remainder),
        "div" => vec![signature(
            "div",
            vec![Numeric, Numeric],
            Numeric,
            Some(Op::IntegerDivide),
        )],
        "gcd" => same_pair("gcd", &[Int4, Int8, Numeric], Op::Gcd),
        "lcm" => same_pair("lcm", &[Int4, Int8, Numeric], Op::Lcm),
        "factorial" => vec![signature(
            "factorial",
            vec![Int8],
            Numeric,
            Some(Op::Factorial),
        )],
        "sqrt" => float_numeric("sqrt", Op::Sqrt, None),
        "cbrt" => vec![signature("cbrt", vec![Float8], Float8, Some(Op::Cbrt))],
        "exp" => float_numeric("exp", Op::Exp, None),
        "ln" => float_numeric("ln", Op::Ln, None),
        "log10" => float_numeric("log10", Op::Log10, None),
        "log" => vec![
            signature("log", vec![Float8], Float8, Some(Op::Log10)),
            signature("log", vec![Numeric], Numeric, None),
            signature("log", vec![Numeric, Numeric], Numeric, None),
        ],
        "power" | "pow" => vec![
            signature("power", vec![Float8, Float8], Float8, Some(Op::Power)),
            signature("power", vec![Numeric, Numeric], Numeric, None),
        ],
        "date_trunc" => vec![
            signature(
                "date_trunc",
                vec![Text, Timestamp],
                Timestamp,
                Some(Op::DateTrunc),
            ),
            signature(
                "date_trunc",
                vec![Text, TimestampTz],
                TimestampTz,
                Some(Op::DateTrunc),
            ),
            signature(
                "date_trunc",
                vec![Text, Interval],
                Interval,
                Some(Op::DateTrunc),
            ),
            signature(
                "date_trunc",
                vec![Text, TimestampTz, Text],
                TimestampTz,
                None,
            ),
        ],
        "generate_series" => {
            let series = |args: Vec<PgType>, result: PgType| {
                signature("generate_series", args, result, Some(Op::GenerateSeries))
            };
            vec![
                series(vec![Int4, Int4], Int4),
                series(vec![Int4, Int4, Int4], Int4),
                series(vec![Int8, Int8], Int8),
                series(vec![Int8, Int8, Int8], Int8),
                series(vec![Numeric, Numeric], Numeric),
                series(vec![Numeric, Numeric, Numeric], Numeric),
                series(vec![Timestamp, Timestamp, Interval], Timestamp),
                series(vec![TimestampTz, TimestampTz, Interval], TimestampTz),
                signature(
                    "generate_series",
                    vec![TimestampTz, TimestampTz, Interval, Text],
                    TimestampTz,
                    None,
                ),
            ]
        }
        "date_part" => parts("date_part", Float8, Op::DatePart),
        "extract" => parts("extract", Numeric, Op::Extract),
        "now" | "current_timestamp" | "transaction_timestamp" => {
            vec![signature("now", Vec::new(), TimestampTz, Some(Op::Now))]
        }
        "statement_timestamp" => vec![signature(
            "statement_timestamp",
            Vec::new(),
            TimestampTz,
            Some(Op::StatementTimestamp),
        )],
        "clock_timestamp" => vec![signature(
            "clock_timestamp",
            Vec::new(),
            TimestampTz,
            Some(Op::ClockTimestamp),
        )],
        "current_date" => vec![signature(
            "current_date",
            Vec::new(),
            Date,
            Some(Op::CurrentDate),
        )],
        "localtimestamp" => vec![signature(
            "localtimestamp",
            Vec::new(),
            Timestamp,
            Some(Op::LocalTimestamp),
        )],
        "timezone" => vec![
            signature(
                "timezone",
                vec![Text, Timestamp],
                TimestampTz,
                Some(Op::AtTimeZone),
            ),
            signature(
                "timezone",
                vec![Text, TimestampTz],
                Timestamp,
                Some(Op::AtTimeZone),
            ),
            signature(
                "timezone",
                vec![Interval, Timestamp],
                TimestampTz,
                Some(Op::AtTimeZone),
            ),
            signature(
                "timezone",
                vec![Interval, TimestampTz],
                Timestamp,
                Some(Op::AtTimeZone),
            ),
        ],
        "age" => vec![
            signature("age", vec![Timestamp, Timestamp], Interval, Some(Op::Age)),
            signature(
                "age",
                vec![TimestampTz, TimestampTz],
                Interval,
                Some(Op::Age),
            ),
            signature("age", vec![Timestamp], Interval, Some(Op::Age)),
            signature("age", vec![TimestampTz], Interval, Some(Op::Age)),
        ],
        "justify_hours" => unary("justify_hours", &[Interval], Op::JustifyHours),
        "justify_days" => unary("justify_days", &[Interval], Op::JustifyDays),
        "justify_interval" => unary("justify_interval", &[Interval], Op::JustifyInterval),
        "isfinite" => [Date, Timestamp, TimestampTz, Interval]
            .iter()
            .map(|&each| signature("isfinite", vec![each], Bool, Some(Op::IsFinite)))
            .collect(),
        "make_date" => vec![signature(
            "make_date",
            vec![Int4; 3],
            Date,
            Some(Op::MakeDate),
        )],
        "make_time" => vec![signature(
            "make_time",
            vec![Int4, Int4, Float8],
            Time,
            Some(Op::MakeTime),
        )],
        "make_timestamp" => vec![signature(
            "make_timestamp",
            [vec![Int4; 5], vec![Float8]].concat(),
            Timestamp,
            Some(Op::MakeTimestamp),
        )],
        "make_timestamptz" => vec![
            signature(
                "make_timestamptz",
                [vec![Int4; 5], vec![Float8]].concat(),
                TimestampTz,
                Some(Op::MakeTimestampTz),
            ),
            signature(
                "make_timestamptz",
                [vec![Int4; 5], vec![Float8, Text]].concat(),
                TimestampTz,
                None,
            ),
        ],
        "make_interval" => vec![signature(
            "make_interval",
            [vec![Int4; 6], vec![Float8]].concat(),
            Interval,
            Some(Op::MakeInterval),
        )],
        "to_timestamp" => vec![
            signature(
                "to_timestamp",
                vec![Float8],
                TimestampTz,
                Some(Op::ToTimestamp),
            ),
            signature(
                "to_timestamp",
                vec![Text, Text],
                TimestampTz,
                Some(Op::ToTimestampText),
            ),
        ],
        "to_char" => vec![
            signature("to_char", vec![Timestamp, Text], Text, Some(Op::ToChar)),
            signature("to_char", vec![TimestampTz, Text], Text, Some(Op::ToChar)),
            signature("to_char", vec![Interval, Text], Text, None),
            signature("to_char", vec![Int4, Text], Text, None),
            signature("to_char", vec![Int8, Text], Text, None),
            signature("to_char", vec![Float4, Text], Text, None),
            signature("to_char", vec![Float8, Text], Text, None),
            signature("to_char", vec![Numeric, Text], Text, None),
        ],
        "to_date" => vec![signature(
            "to_date",
            vec![Text, Text],
            Date,
            Some(Op::ToDate),
        )],
        "||" => vec![signature(
            "||",
            vec![Text, Text],
            Text,
            Some(Op::TextConcat),
        )],
        "length" | "char_length" | "character_length" => {
            vec![signature("length", vec![Text], Int4, Some(Op::Length))]
        }
        "octet_length" => vec![
            signature("octet_length", vec![Text], Int4, Some(Op::OctetLength)),
            signature("octet_length", vec![Bpchar], Int4, Some(Op::OctetLength)),
        ],
        "upper" => vec![signature("upper", vec![Text], Text, Some(Op::Upper))],
        "lower" => vec![signature("lower", vec![Text], Text, Some(Op::Lower))],
        "initcap" => vec![signature("initcap", vec![Text], Text, Some(Op::Initcap))],
        "reverse" => vec![signature("reverse", vec![Text], Text, Some(Op::Reverse))],
        "md5" => vec![signature("md5", vec![Text], Text, Some(Op::Md5))],
        "substring" => vec![
            signature("substring", vec![Text, Int4], Text, Some(Op::Substring)),
            signature(
                "substring",
                vec![Text, Int4, Int4],
                Text,
                Some(Op::Substring),
            ),
            signature("substring", vec![Text, Text], Text, None),
            signature("substring", vec![Text, Text, Text], Text, None),
        ],
        "substr" => vec![
            signature("substr", vec![Text, Int4], Text, Some(Op::Substring)),
            signature("substr", vec![Text, Int4, Int4], Text, Some(Op::Substring)),
        ],
        "position" | "strpos" => vec![signature(
            "strpos",
            vec![Text, Text],
            Int4,
            Some(Op::Position),
        )],
        "replace" => vec![signature(
            "replace",
            vec![Text, Text, Text],
            Text,
            Some(Op::Replace),
        )],
        "left" => vec![signature("left", vec![Text, Int4], Text, Some(Op::Left))],
        "right" => vec![signature("right", vec![Text, Int4], Text, Some(Op::Right))],
        "lpad" => vec![
            signature("lpad", vec![Text, Int4], Text, Some(Op::Lpad)),
            signature("lpad", vec![Text, Int4, Text], Text, Some(Op::Lpad)),
        ],
        "rpad" => vec![
            signature("rpad", vec![Text, Int4], Text, Some(Op::Rpad)),
            signature("rpad", vec![Text, Int4, Text], Text, Some(Op::Rpad)),
        ],
        "btrim" => vec![
            signature("btrim", vec![Text], Text, Some(Op::Btrim)),
            signature("btrim", vec![Text, Text], Text, Some(Op::Btrim)),
        ],
        "ltrim" => vec![
            signature("ltrim", vec![Text], Text, Some(Op::Ltrim)),
            signature("ltrim", vec![Text, Text], Text, Some(Op::Ltrim)),
        ],
        "rtrim" => vec![
            signature("rtrim", vec![Text], Text, Some(Op::Rtrim)),
            signature("rtrim", vec![Text, Text], Text, Some(Op::Rtrim)),
        ],
        "split_part" => vec![signature(
            "split_part",
            vec![Text, Text, Int4],
            Text,
            Some(Op::SplitPart),
        )],
        "repeat" => vec![signature(
            "repeat",
            vec![Text, Int4],
            Text,
            Some(Op::Repeat),
        )],
        "ascii" => vec![signature("ascii", vec![Text], Int4, Some(Op::Ascii))],
        "chr" => vec![signature("chr", vec![Int4], Text, Some(Op::Chr))],
        "to_hex" => vec![
            signature("to_hex", vec![Int4], Text, Some(Op::ToHex)),
            signature("to_hex", vec![Int8], Text, Some(Op::ToHex)),
        ],
        "quote_literal" => vec![signature(
            "quote_literal",
            vec![Text],
            Text,
            Some(Op::QuoteLiteral),
        )],
        "quote_nullable" => vec![signature(
            "quote_nullable",
            vec![Text],
            Text,
            Some(Op::QuoteNullable),
        )],
        "starts_with" => vec![signature(
            "starts_with",
            vec![Text, Text],
            Bool,
            Some(Op::StartsWith),
        )],
        "~~" | "~~*" | "!~~" | "!~~*" => {
            let (symbol, op): (&'static str, Option<Op>) = match name {
                "~~" => ("~~", Some(Op::Like)),
                "~~*" => ("~~*", Some(Op::ILike)),
                "!~~" => ("!~~", None),
                _ => ("!~~*", None),
            };
            vec![
                signature(symbol, vec![Text, Text], Bool, op),
                signature(symbol, vec![Name, Text], Bool, op),
                signature(symbol, vec![Bpchar, Text], Bool, op),
            ]
        }
        "similar_to_escape" => vec![
            signature(
                "similar_to_escape",
                vec![Text],
                Text,
                Some(Op::SimilarToEscape),
            ),
            signature(
                "similar_to_escape",
                vec![Text, Text],
                Text,
                Some(Op::SimilarToEscape),
            ),
        ],
        "like_escape" => vec![signature(
            "like_escape",
            vec![Text, Text],
            Text,
            Some(Op::LikeEscape),
        )],
        "localtime" => vec![signature(
            "localtime",
            Vec::new(),
            Time,
            Some(Op::LocalTime),
        )],
        "current_time" => vec![signature(
            "current_time",
            Vec::new(),
            PgType::Catalog(CatalogType::TimeTz),
            Some(Op::CurrentTime),
        )],
        _ => Vec::new(),
    }
}

/// The forms of the regular-expression match `symbol` computed by `op`: over `text` and `name`; over `character`, which PostgreSQL matches with its padding, refused as unsupported.
fn regex_forms(symbol: &'static str, op: Op) -> Vec<(Signature, bool)> {
    vec![
        signature(symbol, vec![Text, Text], Bool, Some(op)),
        signature(symbol, vec![Name, Text], Bool, Some(op)),
        signature(symbol, vec![Bpchar, Text], Bool, None),
    ]
}

/// The forms of `date_part` or `extract` over each date and time type, answering `result`.
fn parts(name: &'static str, result: PgType, op: Op) -> Vec<(Signature, bool)> {
    TEMPORALS
        .iter()
        .map(|&each| signature(name, vec![Text, each], result, Some(op)))
        .collect()
}
