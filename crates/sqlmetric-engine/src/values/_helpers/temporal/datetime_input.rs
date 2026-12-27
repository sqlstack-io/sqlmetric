//! Text read as the fields of a date, a time and a time zone, as PostgreSQL 17's `ParseDateTime` and `DecodeDateTime` read it for the ISO and all-number forms, month names, `am` and `pm`, `BC`, zone offsets, abbreviations and names, and the special words. A form the engine does not read is told apart from one PostgreSQL refuses, so the caller can refuse it as unsupported.

use crate::constants::{
    AD, AM, BC, CONCATENATED_DATE_DIGITS, CONCATENATED_YEAR_DIGITS, DATE_WORDS, HALF_DAY_HOURS,
    HOURS_PER_DAY, MAX_ZONE_OFFSET_SECONDS, MINUTES_PER_HOUR, OFFSET_HOUR_DIGITS,
    OFFSET_HOUR_MINUTE_DIGITS, PM, SECS_PER_HOUR, SECS_PER_MINUTE, SHORT_YEAR_DIGITS,
    USECS_PER_HOUR, USECS_PER_MINUTE, USECS_PER_SEC, ZONE_ABBREVIATIONS, ZONE_NAMING_ABBREVIATIONS,
};
use crate::values::_helpers::temporal::zones::{named_zone, zone_name_known};
use crate::values::main::month_days::month_days;
use crate::values::models::Zone;

/// Why text is not read as a date or time: PostgreSQL refuses its syntax (22007), a field's range (22008, or 22015 for an interval), or the value's range (22008), or it is a form the engine does not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    Syntax,
    FieldRange,
    OutOfRange,
    Unsupported,
}

/// A special word PostgreSQL reads as a date or time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Special {
    Infinity,
    NegativeInfinity,
    Epoch,
    Now,
    Today,
    Tomorrow,
    Yesterday,
    Allballs,
}

/// The fields text gives: a date as year (0 for 1 BC), month and day; a time in microseconds from midnight; a time zone; or a special word alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    pub date: Option<(i64, i64, i64)>,
    pub time: Option<i64>,
    pub zone: Option<Zone>,
    pub special: Option<Special>,
}

/// A field of the text, as `ParseDateTime` splits it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Number(String),
    Date(String),
    Time(String),
    Word(String),
    Offset(String),
}

/// The special words and what they read as.
const SPECIALS: [(&str, Special); 9] = [
    ("infinity", Special::Infinity),
    ("+infinity", Special::Infinity),
    ("-infinity", Special::NegativeInfinity),
    ("epoch", Special::Epoch),
    ("now", Special::Now),
    ("today", Special::Today),
    ("tomorrow", Special::Tomorrow),
    ("yesterday", Special::Yesterday),
    ("allballs", Special::Allballs),
];

/// `text`'s fields; a date in the text of a `time` (`time_only`) is refused.
pub(crate) fn datetime_fields(text: &str, time_only: bool) -> Result<Fields, Unread> {
    let tokens: Vec<Token> = tokens(&text.to_ascii_lowercase())?;
    let mut fields: Fields = Fields::default();
    let mut half: Option<bool> = None;
    let mut before_christ: Option<bool> = None;
    for token in tokens {
        match token {
            Token::Date(_) if time_only => return Err(Unread::Unsupported),
            Token::Number(_) if time_only => return Err(Unread::Unsupported),
            Token::Date(date) => {
                fields.date = set(fields.date, numeric_date(&date)?)?;
            }
            Token::Number(number)
                if number.len() == CONCATENATED_DATE_DIGITS && fields.date.is_none() =>
            {
                let (year, rest) = number.split_at(CONCATENATED_YEAR_DIGITS);
                let (month, day) = rest.split_at(2);
                fields.date = set(fields.date, (whole(year)?, whole(month)?, whole(day)?))?;
            }
            Token::Number(_) => return Err(Unread::Unsupported),
            Token::Time(time) => fields.time = set(fields.time, clock(&time)?)?,
            Token::Offset(_) if fields.date.is_none() && fields.time.is_none() => {
                return Err(Unread::Unsupported);
            }
            Token::Offset(offset) => {
                fields.zone = set(fields.zone, Zone::Fixed(offset_seconds(&offset)?))?
            }
            Token::Word(word) => {
                if let Some((_, special)) = SPECIALS.iter().find(|(name, _)| *name == word) {
                    fields.special = set(fields.special, *special)?;
                } else if word == AM || word == PM {
                    half = set(half, word == PM)?;
                } else if word == BC || word == AD {
                    before_christ = set(before_christ, word == BC)?;
                } else if !known_word(&word) {
                    return Err(Unread::Syntax);
                } else if fields.date.is_none() {
                    return Err(Unread::Unsupported);
                } else if let Some((_, offset)) =
                    ZONE_ABBREVIATIONS.iter().find(|(name, _)| *name == word)
                {
                    fields.zone = set(fields.zone, Zone::Fixed(*offset))?;
                } else if let Some(zone) = named_zone(&word) {
                    fields.zone = set(fields.zone, Zone::Named(zone))?;
                } else {
                    return Err(Unread::Unsupported);
                }
            }
        }
    }
    if fields.special.is_some() {
        let alone: Fields = Fields {
            special: fields.special,
            ..Fields::default()
        };
        return match fields == alone && half.is_none() && before_christ.is_none() {
            true => Ok(fields),
            false => Err(Unread::Unsupported),
        };
    }
    if let Some(pm) = half {
        let time: i64 = fields.time.ok_or(Unread::Syntax)?;
        let hour: i64 = time / USECS_PER_HOUR;
        if hour > HALF_DAY_HOURS {
            return Err(Unread::FieldRange);
        }
        let rest: i64 = time % USECS_PER_HOUR;
        let hour: i64 = match (pm, hour == HALF_DAY_HOURS) {
            (true, false) => hour + HALF_DAY_HOURS,
            (false, true) => 0,
            _ => hour,
        };
        fields.time = Some(hour * USECS_PER_HOUR + rest);
    }
    if let Some((year, month, day)) = fields.date {
        if year <= 0 {
            return Err(Unread::FieldRange);
        }
        let year: i64 = match before_christ {
            Some(true) => 1 - year,
            _ => year,
        };
        if !(1..=12).contains(&month) || day < 1 || day > month_days(year, month) {
            return Err(Unread::FieldRange);
        }
        fields.date = Some((year, month, day));
    } else if before_christ.is_some() {
        return Err(Unread::Syntax);
    }
    Ok(fields)
}

/// `value` put in `slot`, refused as a syntax error when it already holds one.
fn set<T>(slot: Option<T>, value: T) -> Result<Option<T>, Unread> {
    match slot {
        Some(_) => Err(Unread::Syntax),
        None => Ok(Some(value)),
    }
}

/// Decimal digits as a number.
fn whole(digits: &str) -> Result<i64, Unread> {
    match !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        true => digits.parse::<i64>().map_err(|_| Unread::FieldRange),
        false => Err(Unread::Syntax),
    }
}

/// `text` split into fields as `ParseDateTime` splits it: numbers, dates of numbers or month names joined by `-`, `/` or `.`, times of `:`-joined numbers, words, and signed zone offsets.
fn tokens(text: &str) -> Result<Vec<Token>, Unread> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut at: usize = 0;
    let take = |at: &mut usize, keep: &dyn Fn(char) -> bool| {
        let start: usize = *at;
        while *at < chars.len() && keep(chars[*at]) {
            *at += 1;
        }
        chars[start..*at].iter().collect::<String>()
    };
    while at < chars.len() {
        let c: char = chars[at];
        let next: Option<char> = chars.get(at + 1).copied();
        if c.is_whitespace() || c == ',' {
            at += 1;
        } else if c.is_ascii_digit() {
            let digits: String = take(&mut at, &|c| c.is_ascii_digit());
            match chars.get(at).copied() {
                Some(':') => {
                    let rest: String =
                        take(&mut at, &|c| c.is_ascii_digit() || c == ':' || c == '.');
                    tokens.push(Token::Time(digits + &rest));
                }
                Some(separator @ ('-' | '/' | '.')) => {
                    let rest: String = take(&mut at, &|c| {
                        c.is_ascii_digit() || c.is_ascii_alphabetic() || c == separator
                    });
                    let mut date: String = digits + &rest;
                    if let Some(split) = iso_t(&date) {
                        at -= date.len() - split;
                        date.truncate(split);
                    }
                    let clock_after: bool = chars.get(at) == Some(&':');
                    match clock_after || (separator == '.' && date.matches('.').count() == 1) {
                        true => return Err(Unread::Unsupported),
                        false => tokens.push(Token::Date(date)),
                    }
                }
                Some(letter) if letter.is_ascii_alphabetic() && letter != 't' => {
                    return Err(Unread::Unsupported);
                }
                _ => tokens.push(Token::Number(digits)),
            }
        } else if (c == '+' || c == '-') && next.is_some_and(|n| n.is_ascii_digit()) {
            at += 1;
            let rest: String = take(&mut at, &|c| c.is_ascii_digit() || c == ':' || c == '.');
            tokens.push(Token::Offset(format!("{c}{rest}")));
        } else if c.is_ascii_alphabetic() || ((c == '+' || c == '-') && next.is_some()) {
            at += 1;
            let rest: String = take(&mut at, &|c| c.is_ascii_alphabetic());
            let mut word: String = format!("{c}{rest}");
            if chars.get(at) == Some(&'/') || chars.get(at) == Some(&'_') {
                word += &take(&mut at, &|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '-')
                });
            }
            let joined: bool = chars
                .get(at)
                .is_some_and(|c| matches!(c, '-' | '.' | '+') || c.is_ascii_digit());
            match word.as_str() {
                "t" if next.is_some_and(|n| n.is_ascii_digit()) => {}
                _ if joined => return Err(Unread::Unsupported),
                _ => tokens.push(Token::Word(word)),
            }
        } else {
            return Err(Unread::Syntax);
        }
    }
    Ok(tokens)
}

/// Where an ISO `T` between a date and its time starts in `date`, as in `2024-01-08t12:00`.
fn iso_t(date: &str) -> Option<usize> {
    let split: usize = date.find('t')?;
    date[split + 1..]
        .starts_with(|c: char| c.is_ascii_digit())
        .then_some(split)
}

/// A date of three numbers joined by `-`, its year first with more than two digits, as `DecodeDate` reads it whatever the `DateStyle`; another form is refused.
fn numeric_date(date: &str) -> Result<(i64, i64, i64), Unread> {
    let parts: Vec<&str> = date.split('-').collect();
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    match parts.as_slice() {
        [year, month, day]
            if year.len() > SHORT_YEAR_DIGITS
                && numeric(year)
                && numeric(month)
                && numeric(day) =>
        {
            Ok((whole(year)?, whole(month)?, whole(day)?))
        }
        _ => Err(Unread::Unsupported),
    }
}

/// A time of day, `h:mm[:ss[.fraction]]`, in microseconds from midnight: a leap second and 24:00:00 are read, the fraction rounded to microseconds as PostgreSQL's `rint` rounds it; anything past 24:00:00 is out of range.
fn clock(time: &str) -> Result<i64, Unread> {
    let parts: Vec<&str> = time.split(':').collect();
    let (hour, minute, second): (&str, &str, &str) = match parts.as_slice() {
        [hour, minute] => (hour, minute, "0"),
        [hour, minute, second] => (hour, minute, second),
        _ => return Err(Unread::Syntax),
    };
    let (seconds, fraction): (&str, &str) = second.split_once('.').unwrap_or((second, ""));
    if minute.contains('.') || seconds.is_empty() {
        return Err(Unread::Syntax);
    }
    let (hour, minute, seconds): (i64, i64, i64) = (whole(hour)?, whole(minute)?, whole(seconds)?);
    let micros: i64 = match fraction.is_empty() {
        true => 0,
        false => {
            let value: f64 = format!("0.{fraction}")
                .parse::<f64>()
                .map_err(|_| Unread::Syntax)?;
            (value * USECS_PER_SEC as f64).round_ties_even() as i64
        }
    };
    let total: i64 =
        hour * USECS_PER_HOUR + minute * USECS_PER_MINUTE + seconds * USECS_PER_SEC + micros;
    match hour <= HOURS_PER_DAY
        && minute < MINUTES_PER_HOUR
        && seconds <= SECS_PER_MINUTE
        && total <= HOURS_PER_DAY * USECS_PER_HOUR
    {
        true => Ok(total),
        false => Err(Unread::FieldRange),
    }
}

/// A signed zone offset, `±hh`, `±hhmm`, `±hh:mm` or `±hh:mm:ss`, in seconds east of UTC.
fn offset_seconds(offset: &str) -> Result<i32, Unread> {
    let (sign, digits): (i64, &str) = match offset.split_at(1) {
        ("-", rest) => (-1, rest),
        (_, rest) => (1, rest),
    };
    let parts: Vec<&str> = digits.split(':').collect();
    let (hours, minutes, seconds): (i64, i64, i64) = match parts.as_slice() {
        [all] if all.len() <= OFFSET_HOUR_DIGITS => (whole(all)?, 0, 0),
        [all] if all.len() == OFFSET_HOUR_MINUTE_DIGITS => (
            whole(&all[..OFFSET_HOUR_DIGITS])?,
            whole(&all[OFFSET_HOUR_DIGITS..])?,
            0,
        ),
        [hours, minutes] => (whole(hours)?, whole(minutes)?, 0),
        [hours, minutes, seconds] => (whole(hours)?, whole(minutes)?, whole(seconds)?),
        _ => return Err(Unread::Unsupported),
    };
    let total: i64 = hours * SECS_PER_HOUR + minutes * SECS_PER_MINUTE + seconds;
    match minutes < MINUTES_PER_HOUR
        && seconds < SECS_PER_MINUTE
        && total <= MAX_ZONE_OFFSET_SECONDS
    {
        true => i32::try_from(sign * total).map_err(|_| Unread::Unsupported),
        false => Err(Unread::Unsupported),
    }
}

/// Whether PostgreSQL's date and time input reads `word` as some field, as its `DecodeTimezoneAbbrev`, `DecodeSpecial` and time zone name lookup do; it refuses the syntax of any other word made of letters alone. A word with other characters may be a time zone name PostgreSQL refuses otherwise, so it counts as known.
fn known_word(word: &str) -> bool {
    !word.bytes().all(|b| b.is_ascii_alphabetic())
        || DATE_WORDS.contains(&word)
        || ZONE_NAMING_ABBREVIATIONS.contains(&word)
        || ZONE_ABBREVIATIONS.iter().any(|(name, _)| *name == word)
        || zone_name_known(word)
}
