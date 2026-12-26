//! A date and time template read into its patterns and literal characters, as PostgreSQL 17's `parse_format` reads it.

use crate::values::models::{Action, Case, Key, LiteralKind, Node};

/// PostgreSQL's `DCH_keywords`, in its order: a template takes the first one it starts with.
const KEYWORDS: &[(&str, Key)] = &[
    (
        "A.D.",
        Key::Era {
            periods: true,
            lower: false,
        },
    ),
    (
        "A.M.",
        Key::Meridiem {
            periods: true,
            lower: false,
        },
    ),
    (
        "AD",
        Key::Era {
            periods: false,
            lower: false,
        },
    ),
    (
        "AM",
        Key::Meridiem {
            periods: false,
            lower: false,
        },
    ),
    (
        "B.C.",
        Key::Era {
            periods: true,
            lower: false,
        },
    ),
    (
        "BC",
        Key::Era {
            periods: false,
            lower: false,
        },
    ),
    ("CC", Key::Century),
    ("DAY", Key::DayName(Case::Upper)),
    ("DDD", Key::DayOfYear),
    ("DD", Key::DayOfMonth),
    ("DY", Key::DayAbbreviation(Case::Upper)),
    ("Day", Key::DayName(Case::Title)),
    ("Dy", Key::DayAbbreviation(Case::Title)),
    ("D", Key::WeekDay),
    ("FF1", Key::Fraction(1)),
    ("FF2", Key::Fraction(2)),
    ("FF3", Key::Fraction(3)),
    ("FF4", Key::Fraction(4)),
    ("FF5", Key::Fraction(5)),
    ("FF6", Key::Fraction(6)),
    ("FX", Key::Exact),
    ("HH24", Key::Hour24),
    ("HH12", Key::Hour12),
    ("HH", Key::Hour12),
    ("IDDD", Key::IsoDayOfYear),
    ("ID", Key::IsoWeekDay),
    ("IW", Key::IsoWeek),
    ("IYYY", Key::IsoYear(4)),
    ("IYY", Key::IsoYear(3)),
    ("IY", Key::IsoYear(2)),
    ("I", Key::IsoYear(1)),
    ("J", Key::Julian),
    ("MI", Key::Minute),
    ("MM", Key::Month),
    ("MONTH", Key::MonthName(Case::Upper)),
    ("MON", Key::MonthAbbreviation(Case::Upper)),
    ("MS", Key::Millisecond),
    ("Month", Key::MonthName(Case::Title)),
    ("Mon", Key::MonthAbbreviation(Case::Title)),
    ("OF", Key::Offset),
    (
        "P.M.",
        Key::Meridiem {
            periods: true,
            lower: false,
        },
    ),
    (
        "PM",
        Key::Meridiem {
            periods: false,
            lower: false,
        },
    ),
    ("Q", Key::Quarter),
    ("RM", Key::RomanMonth { lower: false }),
    ("SSSSS", Key::SecondsOfDay),
    ("SSSS", Key::SecondsOfDay),
    ("SS", Key::Second),
    ("TZH", Key::OffsetHours),
    ("TZM", Key::OffsetMinutes),
    ("TZ", Key::ZoneName { lower: false }),
    ("US", Key::Microsecond),
    ("WW", Key::WeekOfYear),
    ("W", Key::WeekOfMonth),
    ("Y,YYY", Key::YearWithComma),
    ("YYYY", Key::Year(4)),
    ("YYY", Key::Year(3)),
    ("YY", Key::Year(2)),
    ("Y", Key::Year(1)),
    (
        "a.d.",
        Key::Era {
            periods: true,
            lower: true,
        },
    ),
    (
        "a.m.",
        Key::Meridiem {
            periods: true,
            lower: true,
        },
    ),
    (
        "ad",
        Key::Era {
            periods: false,
            lower: true,
        },
    ),
    (
        "am",
        Key::Meridiem {
            periods: false,
            lower: true,
        },
    ),
    (
        "b.c.",
        Key::Era {
            periods: true,
            lower: true,
        },
    ),
    (
        "bc",
        Key::Era {
            periods: false,
            lower: true,
        },
    ),
    ("cc", Key::Century),
    ("day", Key::DayName(Case::Lower)),
    ("ddd", Key::DayOfYear),
    ("dd", Key::DayOfMonth),
    ("dy", Key::DayAbbreviation(Case::Lower)),
    ("d", Key::WeekDay),
    ("ff1", Key::Fraction(1)),
    ("ff2", Key::Fraction(2)),
    ("ff3", Key::Fraction(3)),
    ("ff4", Key::Fraction(4)),
    ("ff5", Key::Fraction(5)),
    ("ff6", Key::Fraction(6)),
    ("fx", Key::Exact),
    ("hh24", Key::Hour24),
    ("hh12", Key::Hour12),
    ("hh", Key::Hour12),
    ("iddd", Key::IsoDayOfYear),
    ("id", Key::IsoWeekDay),
    ("iw", Key::IsoWeek),
    ("iyyy", Key::IsoYear(4)),
    ("iyy", Key::IsoYear(3)),
    ("iy", Key::IsoYear(2)),
    ("i", Key::IsoYear(1)),
    ("j", Key::Julian),
    ("mi", Key::Minute),
    ("mm", Key::Month),
    ("month", Key::MonthName(Case::Lower)),
    ("mon", Key::MonthAbbreviation(Case::Lower)),
    ("ms", Key::Millisecond),
    ("of", Key::Offset),
    (
        "p.m.",
        Key::Meridiem {
            periods: true,
            lower: true,
        },
    ),
    (
        "pm",
        Key::Meridiem {
            periods: false,
            lower: true,
        },
    ),
    ("q", Key::Quarter),
    ("rm", Key::RomanMonth { lower: true }),
    ("sssss", Key::SecondsOfDay),
    ("ssss", Key::SecondsOfDay),
    ("ss", Key::Second),
    ("tzh", Key::OffsetHours),
    ("tzm", Key::OffsetMinutes),
    ("tz", Key::ZoneName { lower: true }),
    ("us", Key::Microsecond),
    ("ww", Key::WeekOfYear),
    ("w", Key::WeekOfMonth),
    ("y,yyy", Key::YearWithComma),
    ("yyyy", Key::Year(4)),
    ("yyy", Key::Year(3)),
    ("yy", Key::Year(2)),
    ("y", Key::Year(1)),
];

/// The prefixes a pattern may start with, `FM` filling and `TM` translating; one at most applies to the pattern after it, and one before no pattern is dropped.
const PREFIXES: [(&str, bool); 4] = [("FM", true), ("fm", true), ("TM", false), ("tm", false)];

/// The suffixes a pattern may end with: `TH` and `th` an ordinal ending, `SP` nothing.
const SUFFIXES: [(&str, Option<Case>); 3] = [
    ("TH", Some(Case::Upper)),
    ("th", Some(Case::Lower)),
    ("SP", None),
];

/// Whether `c` is a space as C's `isspace` reads one byte.
pub(crate) fn c_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\u{b}' | '\u{c}' | '\r')
}

/// `template`'s patterns and literal characters: outside double quotes a backslash before a quote writes the quote, and inside them a backslash writes the character after it.
pub(crate) fn template_input(template: &str) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut rest: &str = template;
    while !rest.is_empty() {
        let mut fill: bool = false;
        let mut translated: bool = false;
        if let Some((prefix, filled)) = PREFIXES.iter().find(|(prefix, _)| rest.starts_with(prefix))
        {
            fill = *filled;
            translated = !*filled;
            rest = &rest[prefix.len()..];
        }
        if let Some((name, key)) = KEYWORDS.iter().find(|(name, _)| rest.starts_with(name)) {
            rest = &rest[name.len()..];
            let suffix: Option<&(&str, Option<Case>)> =
                SUFFIXES.iter().find(|(suffix, _)| rest.starts_with(suffix));
            let ordinal: Option<Case> = suffix.and_then(|(_, ordinal)| *ordinal);
            rest = &rest[suffix.map_or(0, |(suffix, _)| suffix.len())..];
            nodes.push(Node::Action(Action {
                key: *key,
                name,
                fill,
                translated,
                ordinal,
            }));
            continue;
        }
        if let Some(quoted) = rest.strip_prefix('"') {
            let (literals, after) = quoted_nodes(quoted);
            nodes.extend(literals);
            rest = after;
            continue;
        }
        if rest.starts_with("\\\"") {
            rest = &rest[1..];
        }
        let mut characters = rest.chars();
        let Some(character) = characters.next() else {
            break;
        };
        let kind: LiteralKind = match character {
            c if c.is_ascii_graphic() && !c.is_ascii_alphanumeric() => LiteralKind::Separator,
            c if c_space(c) => LiteralKind::Space,
            _ => LiteralKind::Character,
        };
        nodes.push(Node::Literal(character, kind));
        rest = characters.as_str();
    }
    nodes
}

/// The characters of a double-quoted string, `quoted` after its opening quote, and what follows its closing quote.
fn quoted_nodes(quoted: &str) -> (Vec<Node>, &str) {
    let mut nodes: Vec<Node> = Vec::new();
    let mut characters = quoted.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if character == '"' {
            return (nodes, &quoted[index + 1..]);
        }
        let written: char = match (character, characters.peek()) {
            ('\\', Some((_, escaped))) => {
                let escaped: char = *escaped;
                characters.next();
                escaped
            }
            _ => character,
        };
        nodes.push(Node::Literal(written, LiteralKind::Character));
    }
    (nodes, "")
}

/// Whether the pattern `key` reads digits, as `DCH_keywords`' `is_digit` marks it.
pub(crate) fn key_reads_digits(key: Key) -> bool {
    !matches!(
        key,
        Key::Meridiem { .. }
            | Key::Era { .. }
            | Key::DayName(_)
            | Key::DayAbbreviation(_)
            | Key::Exact
            | Key::MonthName(_)
            | Key::MonthAbbreviation(_)
            | Key::Offset
            | Key::RomanMonth { .. }
            | Key::OffsetHours
            | Key::ZoneName { .. }
    )
}
