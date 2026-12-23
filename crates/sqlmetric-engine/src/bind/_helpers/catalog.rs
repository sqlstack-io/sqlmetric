//! The operators and functions the engine computes, as PostgreSQL 17's `pg_operator` and `pg_proc` define them for its types. A name the engine computes only some forms of is listed whole, the others as `None`, so resolution picks what PostgreSQL picks and the statement falls back when that is a form the engine lacks.

use crate::bind::models::{Op, Signature};
use crate::values::models::PgType::{self, Bool, Float4, Float8, Int2, Int4, Int8, Numeric, Text};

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
                signature(symbol, vec![Text, Text], Bool, None),
            ])
            .collect()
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
        "+" => pairs("+", Op::Add, true),
        "-" => pairs("-", Op::Subtract, true),
        "*" => pairs("*", Op::Multiply, true),
        "/" => pairs("/", Op::Divide, true),
        "%" => same_pair("%", &[Int2, Int4, Int8, Numeric], Op::Remainder),
        "^" => vec![
            signature("^", vec![Float8, Float8], Float8, Some(Op::Power)),
            signature("^", vec![Numeric, Numeric], Numeric, None),
        ],
        "unary -" => unary("-", &SIGNED, Op::Negate),
        "unary +" => unary("+", &SIGNED, Op::Identity),
        "@" => unary("@", &SIGNED, Op::Abs),
        "|/" => vec![signature("|/", vec![Float8], Float8, Some(Op::Sqrt))],
        "||/" => vec![signature("||/", vec![Float8], Float8, Some(Op::Cbrt))],
        "&" => same_pair("&", &INTEGERS, Op::BitAnd),
        "|" => same_pair("|", &INTEGERS, Op::BitOr),
        "#" => same_pair("#", &INTEGERS, Op::BitXor),
        "~" => unary("~", &INTEGERS, Op::BitNot),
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
        _ => Vec::new(),
    }
}
