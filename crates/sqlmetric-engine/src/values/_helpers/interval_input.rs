//! Text read as an `interval`, as PostgreSQL 17's `ParseDateTime` splits it and `DecodeInterval` reads its `postgres` form: fields read from the right, a unit word naming the field of the number before it, a number without one counting seconds or, left of a time or an hour, days, each unit at most once, `h:mm[:ss[.f]]` times, `ago` last, and `infinity` alone. A form PostgreSQL would read as ISO 8601 or as `years-months` is left to the fallback.

use crate::constants::{
    DAYS_PER_MONTH, MONTHS_PER_YEAR, USECS_PER_DAY, USECS_PER_HOUR, USECS_PER_MINUTE, USECS_PER_SEC,
};
use crate::values::_helpers::datetime_input::Unread;
use crate::values::models::Interval;

/// The most fields `ParseDateTime` splits text into, and the most characters the engine reads before leaving the text to the fallback.
const MAX_FIELDS: usize = 25;
const MAX_TEXT: usize = 200;
/// The characters PostgreSQL compares of a unit word.
const TOKEN_LENGTH: usize = 10;

/// A field of the text, as `ParseDateTime` classes it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Field {
    Number(String),
    Time(String),
    Signed(String),
    Word(String),
}

/// The field a number adds to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Micros,
    Millis,
    Seconds,
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
    Years,
    Decades,
    Centuries,
    Millennia,
    Invalid,
}

/// The unit words of PostgreSQL's `deltatktbl`, compared on their first ten characters.
const UNITS: [(&str, Unit); 58] = [
    ("c", Unit::Centuries),
    ("cent", Unit::Centuries),
    ("centuries", Unit::Centuries),
    ("century", Unit::Centuries),
    ("d", Unit::Days),
    ("day", Unit::Days),
    ("days", Unit::Days),
    ("dec", Unit::Decades),
    ("decade", Unit::Decades),
    ("decades", Unit::Decades),
    ("decs", Unit::Decades),
    ("h", Unit::Hours),
    ("hour", Unit::Hours),
    ("hours", Unit::Hours),
    ("hr", Unit::Hours),
    ("hrs", Unit::Hours),
    ("m", Unit::Minutes),
    ("microsecon", Unit::Micros),
    ("mil", Unit::Millennia),
    ("millennia", Unit::Millennia),
    ("millennium", Unit::Millennia),
    ("millisecon", Unit::Millis),
    ("mils", Unit::Millennia),
    ("min", Unit::Minutes),
    ("mins", Unit::Minutes),
    ("minute", Unit::Minutes),
    ("minutes", Unit::Minutes),
    ("mon", Unit::Months),
    ("mons", Unit::Months),
    ("month", Unit::Months),
    ("months", Unit::Months),
    ("ms", Unit::Millis),
    ("msec", Unit::Millis),
    ("mseconds", Unit::Millis),
    ("msecs", Unit::Millis),
    ("qtr", Unit::Invalid),
    ("quarter", Unit::Invalid),
    ("s", Unit::Seconds),
    ("sec", Unit::Seconds),
    ("second", Unit::Seconds),
    ("seconds", Unit::Seconds),
    ("secs", Unit::Seconds),
    ("timezone", Unit::Invalid),
    ("timezone_h", Unit::Invalid),
    ("timezone_m", Unit::Invalid),
    ("us", Unit::Micros),
    ("usec", Unit::Micros),
    ("useconds", Unit::Micros),
    ("usecs", Unit::Micros),
    ("w", Unit::Weeks),
    ("week", Unit::Weeks),
    ("weeks", Unit::Weeks),
    ("y", Unit::Years),
    ("year", Unit::Years),
    ("years", Unit::Years),
    ("yr", Unit::Years),
    ("yrs", Unit::Years),
    ("ago", Unit::Invalid),
];

/// The bits of PostgreSQL's field mask each unit sets.
const MICROS_BIT: u32 = 1;
const MILLIS_BIT: u32 = 1 << 1;
const SECONDS_BIT: u32 = 1 << 2;
const MINUTES_BIT: u32 = 1 << 3;
const HOURS_BIT: u32 = 1 << 4;
const DAYS_BIT: u32 = 1 << 5;
const WEEKS_BIT: u32 = 1 << 6;
const MONTHS_BIT: u32 = 1 << 7;
const YEARS_BIT: u32 = 1 << 8;
const DECADES_BIT: u32 = 1 << 9;
const CENTURIES_BIT: u32 = 1 << 10;
const MILLENNIA_BIT: u32 = 1 << 11;
const ALL_SECONDS: u32 = MICROS_BIT | MILLIS_BIT | SECONDS_BIT;
const TIME_BITS: u32 = HOURS_BIT | MINUTES_BIT | ALL_SECONDS;
const DATE_BITS: u32 = YEARS_BIT | MONTHS_BIT | DAYS_BIT;

/// The fields an interval builds up as PostgreSQL's `pg_itm_in` holds them.
#[derive(Default)]
struct Parts {
    micros: i64,
    days: i32,
    months: i32,
    years: i32,
}

/// The infinite intervals.
const INFINITY: Interval = Interval {
    months: i32::MAX,
    days: i32::MAX,
    micros: i64::MAX,
};
const NEGATIVE_INFINITY: Interval = Interval {
    months: i32::MIN,
    days: i32::MIN,
    micros: i64::MIN,
};

/// `text` read as an `interval`.
pub(crate) fn interval_fields(text: &str) -> Result<Interval, Unread> {
    if text.len() > MAX_TEXT {
        return Err(Unread::Unsupported);
    }
    match fields(text).and_then(|fields| decode(&fields)) {
        Err(Unread::Syntax) if text.starts_with('P') => Err(Unread::Unsupported),
        result => result,
    }
}

/// `text` split as `ParseDateTime` splits it.
fn fields(text: &str) -> Result<Vec<Field>, Unread> {
    let chars: Vec<char> = text.chars().collect();
    let mut fields: Vec<Field> = Vec::new();
    let mut at: usize = 0;
    let take = |at: &mut usize, keep: &dyn Fn(char) -> bool| {
        let start: usize = *at;
        while *at < chars.len() && keep(chars[*at]) {
            *at += 1;
        }
        chars[start..*at]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase()
    };
    while at < chars.len() {
        let c: char = chars[at];
        if c.is_ascii_digit() {
            let digits: String = take(&mut at, &|c| c.is_ascii_digit());
            match chars.get(at).copied() {
                Some(':') => {
                    let rest: String =
                        take(&mut at, &|c| c.is_ascii_digit() || c == ':' || c == '.');
                    fields.push(Field::Time(digits + &rest));
                }
                Some('.') if chars.get(at + 1).is_none_or(|c| c.is_ascii_digit()) => {
                    at += 1;
                    let fraction: String = take(&mut at, &|c| c.is_ascii_digit());
                    if matches!(chars.get(at), Some('.')) {
                        return Err(Unread::Unsupported);
                    }
                    fields.push(Field::Number(format!("{digits}.{fraction}")));
                }
                Some('-' | '/' | '.') => return Err(Unread::Unsupported),
                _ => fields.push(Field::Number(digits)),
            }
        } else if c == '.' {
            at += 1;
            let fraction: String = take(&mut at, &|c| c.is_ascii_digit());
            fields.push(Field::Number(format!("0.{fraction}")));
        } else if c.is_ascii_alphabetic() {
            let word: String = take(&mut at, &|c| c.is_ascii_alphabetic());
            if chars
                .get(at)
                .is_some_and(|c| matches!(c, '-' | '/' | '.' | '+') || c.is_ascii_digit())
            {
                return Err(Unread::Unsupported);
            }
            fields.push(Field::Word(word));
        } else if c.is_whitespace() {
            at += 1;
        } else if c == '+' || c == '-' {
            at += 1;
            while at < chars.len() && chars[at].is_whitespace() {
                at += 1;
            }
            match chars.get(at) {
                Some(next) if next.is_ascii_digit() => {
                    let rest: String = take(&mut at, &|c| {
                        c.is_ascii_digit() || c == ':' || c == '.' || c == '-'
                    });
                    fields.push(Field::Signed(format!("{c}{rest}")));
                }
                Some(next) if next.is_ascii_alphabetic() => {
                    let rest: String = take(&mut at, &|c| c.is_ascii_alphabetic());
                    fields.push(Field::Word(format!("{c}{rest}")));
                }
                _ => return Err(Unread::Syntax),
            }
        } else if c.is_ascii_punctuation() {
            at += 1;
        } else {
            return Err(Unread::Syntax);
        }
    }
    match fields.len() > MAX_FIELDS {
        true => Err(Unread::Syntax),
        false => Ok(fields),
    }
}

/// The fields read from the right, as `DecodeInterval` reads them.
fn decode(fields: &[Field]) -> Result<Interval, Unread> {
    let mut parts: Parts = Parts::default();
    let mut mask: u32 = 0;
    let mut unit: Option<Unit> = None;
    let mut unit_pending: bool = false;
    let mut ago: bool = false;
    let mut infinite: Option<Interval> = None;
    let last: usize = fields.len().saturating_sub(1);
    for (index, field) in fields.iter().enumerate().rev() {
        let bits: u32 = match field {
            Field::Time(time) => {
                parts.micros = clock(time)?;
                unit = Some(Unit::Days);
                unit_pending = false;
                TIME_BITS
            }
            Field::Signed(signed) if signed.contains(':') && clock(&signed[1..]).is_ok() => {
                let micros: i64 = clock(&signed[1..])?;
                parts.micros = match signed.starts_with('-') {
                    true => -micros,
                    false => micros,
                };
                unit = Some(Unit::Days);
                unit_pending = false;
                TIME_BITS
            }
            Field::Number(number) | Field::Signed(number) => {
                if number[1..].contains('-') {
                    return Err(Unread::Unsupported);
                }
                let (whole, fraction): (i64, f64) = signed_number(number)?;
                let applied: Unit = unit.unwrap_or(Unit::Seconds);
                let bits: u32 = add(&mut parts, whole, fraction, applied)?;
                if applied == Unit::Hours {
                    unit = Some(Unit::Days);
                } else {
                    unit = Some(applied);
                }
                unit_pending = false;
                bits
            }
            Field::Word(word) => {
                if unit_pending {
                    return Err(Unread::Syntax);
                }
                let key: &str = &word[..word.len().min(TOKEN_LENGTH)];
                match (key, UNITS.iter().find(|(name, _)| *name == key)) {
                    ("ago", _) => {
                        if index != last {
                            return Err(Unread::Syntax);
                        }
                        ago = true;
                        unit = Some(Unit::Invalid);
                        0
                    }
                    ("infinity" | "-infinity", _) => {
                        if index != last {
                            return Err(Unread::Syntax);
                        }
                        infinite = Some(match key {
                            "infinity" => INFINITY,
                            _ => NEGATIVE_INFINITY,
                        });
                        DATE_BITS | TIME_BITS
                    }
                    (_, Some((_, found))) => {
                        unit = Some(*found);
                        unit_pending = true;
                        0
                    }
                    ("at" | "on" | "mm" | "j" | "+infinity", None) => {
                        return Err(Unread::Unsupported);
                    }
                    _ => return Err(Unread::Syntax),
                }
            }
        };
        if bits & mask != 0 {
            return Err(Unread::Syntax);
        }
        mask |= bits;
    }
    if mask == 0 || unit_pending {
        return Err(Unread::Syntax);
    }
    if ago {
        parts.micros = parts.micros.checked_neg().ok_or(Unread::FieldRange)?;
        parts.days = parts.days.checked_neg().ok_or(Unread::FieldRange)?;
        parts.months = parts.months.checked_neg().ok_or(Unread::FieldRange)?;
        parts.years = parts.years.checked_neg().ok_or(Unread::FieldRange)?;
    }
    if let Some(infinite) = infinite {
        return Ok(infinite);
    }
    let months: i64 = i64::from(parts.years) * MONTHS_PER_YEAR + i64::from(parts.months);
    let interval: Interval = Interval {
        months: i32::try_from(months).map_err(|_| Unread::OutOfRange)?,
        days: parts.days,
        micros: parts.micros,
    };
    match interval == INFINITY || interval == NEGATIVE_INFINITY {
        true => Err(Unread::Unsupported),
        false => Ok(interval),
    }
}

/// A number as `strtoi64` and `ParseFraction` read it: its whole part, and its fraction with the number's sign.
fn signed_number(number: &str) -> Result<(i64, f64), Unread> {
    let negative: bool = number.starts_with('-');
    let unsigned: &str = number.trim_start_matches(['+', '-']);
    let (whole, fraction): (&str, Option<&str>) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    if !whole.bytes().all(|b| b.is_ascii_digit())
        || fraction.is_some_and(|fraction| !fraction.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(Unread::Syntax);
    }
    let whole: i64 = match whole.is_empty() {
        true => 0,
        false => whole.parse::<i64>().map_err(|_| Unread::FieldRange)?,
    };
    let fraction: f64 = match fraction {
        Some(fraction) if !fraction.is_empty() => format!("0.{fraction}")
            .parse::<f64>()
            .map_err(|_| Unread::Syntax)?,
        _ => 0.0,
    };
    Ok(match negative {
        true => (-whole, -fraction),
        false => (whole, fraction),
    })
}

/// A fraction of `scale` microseconds added to `parts`, rounded as `AdjustFractMicroseconds` rounds it: past a half away from zero.
fn add_fraction_micros(parts: &mut Parts, fraction: f64, scale: i64) -> Result<(), Unread> {
    if fraction == 0.0 {
        return Ok(());
    }
    let scaled: f64 = fraction * scale as f64;
    let mut micros: i64 = scaled as i64;
    let rest: f64 = scaled - micros as f64;
    if rest > 0.5 {
        micros += 1;
    } else if rest < -0.5 {
        micros -= 1;
    }
    parts.micros = parts.micros.checked_add(micros).ok_or(Unread::FieldRange)?;
    Ok(())
}

/// A fraction of `scale` days added to `parts`, its whole days to the days and the rest to the microseconds, as `AdjustFractDays` adds it.
fn add_fraction_days(parts: &mut Parts, fraction: f64, scale: i64) -> Result<(), Unread> {
    if fraction == 0.0 {
        return Ok(());
    }
    let days: f64 = fraction * scale as f64;
    let whole: i32 = days as i32;
    parts.days = parts.days.checked_add(whole).ok_or(Unread::FieldRange)?;
    add_fraction_micros(parts, days - f64::from(whole), USECS_PER_DAY)
}

/// `whole` and `fraction` of `unit` added to `parts`, as `DecodeInterval`'s `Adjust*` calls add them; the field mask bits the unit sets.
fn add(parts: &mut Parts, whole: i64, fraction: f64, unit: Unit) -> Result<u32, Unread> {
    let int = |value: i64| i32::try_from(value).map_err(|_| Unread::FieldRange);
    let micros = |parts: &mut Parts, scale: i64| -> Result<(), Unread> {
        let added: i64 = whole.checked_mul(scale).ok_or(Unread::FieldRange)?;
        parts.micros = parts.micros.checked_add(added).ok_or(Unread::FieldRange)?;
        add_fraction_micros(parts, fraction, scale)
    };
    let years = |parts: &mut Parts, scale: i32| -> Result<(), Unread> {
        let added: i32 = int(whole)?.checked_mul(scale).ok_or(Unread::FieldRange)?;
        parts.years = parts.years.checked_add(added).ok_or(Unread::FieldRange)?;
        if fraction != 0.0 {
            let extra: i32 =
                (fraction * f64::from(scale) * MONTHS_PER_YEAR as f64).round_ties_even() as i32;
            parts.months = parts.months.checked_add(extra).ok_or(Unread::FieldRange)?;
        }
        Ok(())
    };
    match unit {
        Unit::Micros => micros(parts, 1).map(|()| MICROS_BIT),
        Unit::Millis => micros(parts, 1_000).map(|()| MILLIS_BIT),
        Unit::Seconds => micros(parts, USECS_PER_SEC).map(|()| match fraction == 0.0 {
            true => SECONDS_BIT,
            false => ALL_SECONDS,
        }),
        Unit::Minutes => micros(parts, USECS_PER_MINUTE).map(|()| MINUTES_BIT),
        Unit::Hours => micros(parts, USECS_PER_HOUR).map(|()| HOURS_BIT),
        Unit::Days => {
            parts.days = parts
                .days
                .checked_add(int(whole)?)
                .ok_or(Unread::FieldRange)?;
            add_fraction_micros(parts, fraction, USECS_PER_DAY).map(|()| DAYS_BIT)
        }
        Unit::Weeks => {
            let days: i32 = int(whole)?.checked_mul(7).ok_or(Unread::FieldRange)?;
            parts.days = parts.days.checked_add(days).ok_or(Unread::FieldRange)?;
            add_fraction_days(parts, fraction, 7).map(|()| WEEKS_BIT)
        }
        Unit::Months => {
            parts.months = parts
                .months
                .checked_add(int(whole)?)
                .ok_or(Unread::FieldRange)?;
            add_fraction_days(parts, fraction, DAYS_PER_MONTH).map(|()| MONTHS_BIT)
        }
        Unit::Years => years(parts, 1).map(|()| YEARS_BIT),
        Unit::Decades => years(parts, 10).map(|()| DECADES_BIT),
        Unit::Centuries => years(parts, 100).map(|()| CENTURIES_BIT),
        Unit::Millennia => years(parts, 1_000).map(|()| MILLENNIA_BIT),
        Unit::Invalid => Err(Unread::Syntax),
    }
}

/// A time as `DecodeTime` reads it for an interval, in microseconds: `h:mm`, `h:mm:ss[.f]`, or `mm:ss.f`; minutes past 59, seconds past 60 or a fraction outside a second are out of range.
fn clock(time: &str) -> Result<i64, Unread> {
    let integer = |part: &str| -> Result<i64, Unread> {
        match part.is_empty() {
            true => Ok(0),
            false if part.bytes().all(|b| b.is_ascii_digit()) => {
                part.parse::<i64>().map_err(|_| Unread::FieldRange)
            }
            false => Err(Unread::Syntax),
        }
    };
    let fraction = |part: &str| -> Result<i64, Unread> {
        match part.is_empty() {
            true => Ok(0),
            false if part.bytes().all(|b| b.is_ascii_digit()) => Ok((format!("0.{part}")
                .parse::<f64>()
                .map_err(|_| Unread::Syntax)?
                * USECS_PER_SEC as f64)
                .round_ties_even()
                as i64),
            false => Err(Unread::Syntax),
        }
    };
    let parts: Vec<&str> = time.split(':').collect();
    let (hours, minutes, seconds, micros): (i64, i64, i64, i64) = match parts.as_slice() {
        [hours, minutes] => match minutes.split_once('.') {
            Some((seconds, part)) => (0, integer(hours)?, integer(seconds)?, fraction(part)?),
            None => (integer(hours)?, integer(minutes)?, 0, 0),
        },
        [hours, minutes, seconds] => {
            let (seconds, part): (&str, &str) = seconds.split_once('.').unwrap_or((seconds, ""));
            (
                integer(hours)?,
                integer(minutes)?,
                integer(seconds)?,
                fraction(part)?,
            )
        }
        _ => return Err(Unread::Syntax),
    };
    if hours > i64::from(i32::MAX) || minutes > 59 || seconds > 60 || micros > USECS_PER_SEC {
        return Err(Unread::FieldRange);
    }
    Ok(hours * USECS_PER_HOUR + minutes * USECS_PER_MINUTE + seconds * USECS_PER_SEC + micros)
}
