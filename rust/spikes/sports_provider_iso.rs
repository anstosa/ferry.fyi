//! Decode sports provider date strings at the current Luxon compatibility boundary.

use ospi_school_breaks::Date;
use ospi_school_window::{
    DATE_CLIP_MS, Error as CalendarError, OffsetSource, Zone, Zoned, civil_date_at,
    date_from_ordinal, resolve_wall,
};
use sports_schedule::Start;

const PACIFIC: Zone<'static> = Zone::Named("America/Los_Angeles");
const DAY_MS: i64 = 86_400_000;
// the longest accepted lexeme includes three 256-byte zone components
const MAX_ISO_BYTES: usize = 850;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Calendar(CalendarError),
    UnknownZone,
    ReferenceClock,
}

pub trait Lookup: OffsetSource {
    // distinguish an unsupported name from unavailable zone information
    fn named_zone<'a>(&self, name: &'a str) -> Result<Option<Zone<'a>>, Error>;
}

#[derive(Clone, Copy)]
enum Day {
    Calendar { year: i32, month: u8, day: u8 },
    Ordinal { year: i32, day: u32 },
    Week { year: i32, week: u32, weekday: u32 },
    Current,
}

#[derive(Clone, Copy, Default)]
enum ZoneSpec<'a> {
    #[default]
    Pacific,
    Fixed(i32),
    Named(&'a str),
}

#[derive(Clone, Copy, Default)]
struct Clock<'a> {
    hour: u32,
    minute: u32,
    second: u32,
    fraction: Option<&'a str>,
    zone: ZoneSpec<'a>,
}

// read exactly one ascii digit run and leave all separators to the caller
fn digits(input: &mut &str, length: usize) -> Option<u32> {
    let (head, rest) = input.split_at_checked(length)?;
    // reject partial digit sequences without consuming the input
    if !head.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = head.parse().ok()?;
    *input = rest;
    Some(value)
}

// recognize the date branch's year grammar before checking its range
fn year(input: &mut &str, expanded: bool) -> Option<i32> {
    match input.as_bytes().first().copied() {
        Some(sign @ (b'+' | b'-')) if expanded => {
            *input = &input[1..];
            let value = i32::try_from(digits(input, 6)?).ok()?;
            Some(if sign == b'-' { -value } else { value })
        }
        _ => i32::try_from(digits(input, 4)?).ok(),
    }
}

// read exactly two digits with the grammar's optional dash or colon
fn delimited_pair(input: &mut &str, delimiter: char) -> Option<u8> {
    *input = input.strip_prefix(delimiter).unwrap_or(input);
    u8::try_from(digits(input, 2)?).ok()
}

// match the supported calendar shapes before alternative ISO date branches
fn calendar(mut input: &str) -> Option<Day> {
    let year = year(&mut input, true)?;
    let month = if input.is_empty() {
        1
    } else {
        delimited_pair(&mut input, '-')?
    };
    let day = if input.is_empty() {
        1
    } else {
        delimited_pair(&mut input, '-')?
    };
    input
        .is_empty()
        .then_some(Day::Calendar { year, month, day })
}

// match a basic or extended ISO week date
fn week(mut input: &str) -> Option<Day> {
    let year = year(&mut input, false)?;
    input = input
        .strip_prefix("-W")
        .or_else(|| input.strip_prefix('W'))?;
    let week = digits(&mut input, 2)?;
    let weekday = if input.is_empty() {
        None
    } else {
        input = input.strip_prefix('-').unwrap_or(input);
        Some(digits(&mut input, 1)?)
    };
    // luxon uses the current date when every week field is zero or absent
    if year == 0 && week == 0 && weekday.unwrap_or(0) == 0 && input.is_empty() {
        return Some(Day::Current);
    }
    input.is_empty().then_some(Day::Week {
        year,
        week,
        weekday: weekday.unwrap_or(1),
    })
}

// match a basic or extended ordinal date
fn ordinal(mut input: &str) -> Option<Day> {
    let year = year(&mut input, false)?;
    input = input.strip_prefix('-').unwrap_or(input);
    let day = digits(&mut input, 3)?;
    input.is_empty().then_some(Day::Ordinal { year, day })
}

// identify an optional clock field without consuming a zone sign
fn next_clock_field(input: &str) -> bool {
    matches!(input.as_bytes().first().copied(), Some(b':' | b'0'..=b'9'))
}

// match the bracketed zone name grammar without asking the system to recognize it
fn zone_name(input: &str) -> bool {
    let mut parts = input.split('/');
    let first = parts.next().unwrap_or_default();
    let prefix = first.strip_suffix(':').unwrap_or(first);
    let base = |byte: u8| byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'+' | b'-');
    // keep the first component's distinct character set
    if !(1..=256).contains(&prefix.len()) || !prefix.bytes().all(base) {
        return false;
    }
    let mut count = 0;
    // allow up to two additional components and reject empty ones
    for part in parts {
        count += 1;
        // keep the full input within the reference grammar's bounds
        if count > 2
            || !(1..=256).contains(&part.len())
            || !part.bytes().all(|byte| base(byte) || byte.is_ascii_digit())
        {
            return false;
        }
    }
    first == prefix || count != 0
}

// parse a fixed offset and let a following bracketed zone take precedence
fn clock_zone(mut input: &str) -> Option<ZoneSpec<'_>> {
    let zone = match input.as_bytes().first().copied() {
        Some(b'Z' | b'z') => {
            input = &input[1..];
            ZoneSpec::Fixed(0)
        }
        Some(sign @ (b'+' | b'-')) => {
            input = &input[1..];
            let hours = i32::try_from(digits(&mut input, 2)?).ok()?;
            let minutes = if next_clock_field(input) {
                i32::from(delimited_pair(&mut input, ':')?)
            } else {
                0
            };
            let magnitude = (hours * 60 + minutes) * 60;
            ZoneSpec::Fixed(if sign == b'-' { -magnitude } else { magnitude })
        }
        _ => ZoneSpec::Pacific,
    };
    // a fully consumed bracket supersedes any earlier offset, as in Luxon
    if let Some(name) = input
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
    {
        return zone_name(name).then_some(ZoneSpec::Named(name));
    }
    input.is_empty().then_some(zone)
}

// parse a clock and optional zone, preserving lexical versus range errors
fn clock(mut input: &str) -> Option<Clock<'_>> {
    let hour = digits(&mut input, 2)?;
    let mut minute = 0;
    let mut second = 0;
    let mut fraction = None;
    // seconds and fractional seconds require the preceding clock fields
    if next_clock_field(input) {
        minute = u32::from(delimited_pair(&mut input, ':')?);
        // accept the next exact seconds pair without swallowing a zone
        if next_clock_field(input) {
            second = u32::from(delimited_pair(&mut input, ':')?);
            // both decimal separators are admitted by the pinned grammar
            if let Some(tail) = input.strip_prefix(['.', ',']) {
                let count = tail.bytes().take_while(u8::is_ascii_digit).count();
                // enforce the exact one-to-thirty-digit syntax before rounding
                if !(1..=30).contains(&count) {
                    return None;
                }
                fraction = Some(&tail[..count]);
                input = &tail[count..];
            }
        }
    }
    Some(Clock {
        hour,
        minute,
        second,
        fraction,
        zone: clock_zone(input)?,
    })
}

// choose the first syntactically matching Luxon family without semantic fallback
fn lex(input: &str) -> Option<(Day, Clock<'_>)> {
    let parsed_date = match input.find(['T', 't']) {
        Some(index) => clock(&input[index + 1..]).map(|clock| (&input[..index], clock)),
        None => Some((input, Clock::default())),
    };
    // prioritize date shapes over ambiguous compact time-only forms
    if let Some((prefix, clock)) = parsed_date
        && let Some(day) = calendar(prefix)
            .or_else(|| week(prefix))
            .or_else(|| ordinal(prefix))
    {
        return Some((day, clock));
    }
    clock(input).map(|clock| (Day::Current, clock))
}

// preserve Luxon's double-rounding and flooring of fractional milliseconds
fn fractional_ms(digits: &str) -> Option<u32> {
    let mut literal = [0; 32];
    literal[..2].copy_from_slice(b"0.");
    literal[2..2 + digits.len()].copy_from_slice(digits.as_bytes());
    let text = std::str::from_utf8(&literal[..2 + digits.len()]).ok()?;
    let scaled = text.parse::<f64>().ok()? * 1000.0;
    Some(scaled.floor() as u32)
}

impl Clock<'_> {
    // admit 24:00 only when all smaller fields are exactly zero
    fn millis(self) -> Option<i64> {
        let fraction = match self.fraction {
            Some(digits) => fractional_ms(digits)?,
            None => 0,
        };
        // keep overflowing fractions and leap seconds invalid without normalize-through
        if self.minute > 59 || self.second > 59 || fraction > 999 {
            return None;
        }
        let within_hour = (self.minute * 60 + self.second) * 1000 + fraction;
        // handle the sole rollover hour separately from out-of-range hours
        if self.hour > 23 && (self.hour != 24 || within_hour != 0) {
            return None;
        }
        Some(i64::from(self.hour * 3_600_000 + within_hour))
    }
}

// choose the first monday of an ISO week year
fn first_iso_monday(year: i32) -> Option<i64> {
    let january_fourth = Date::new(year, 1, 4)?.civil_ordinal()?;
    Some(january_fourth - january_fourth.rem_euclid(7))
}

// validate date fields and convert all date forms to the same civil day
fn civil(
    source: &impl Lookup,
    day: Day,
    zone: Zone<'_>,
    now_ms: i64,
) -> Result<Option<Date>, CalendarError> {
    Ok(match day {
        Day::Calendar { year, month, day } => Date::new(year, month, day),
        Day::Ordinal { year, day } => {
            let jan = Date::new(year, 1, 1)
                .and_then(Date::civil_ordinal)
                .ok_or(CalendarError::DateLimit)?;
            let next = Date::new(year + 1, 1, 1)
                .and_then(Date::civil_ordinal)
                .ok_or(CalendarError::DateLimit)?;
            // an ordinal that crosses the next year is malformed
            if day == 0 || i64::from(day) > next - jan {
                return Ok(None);
            }
            Some(date_from_ordinal(jan + i64::from(day) - 1)?)
        }
        Day::Week {
            year,
            week,
            weekday,
        } => {
            let first = first_iso_monday(year).ok_or(CalendarError::DateLimit)?;
            let next = first_iso_monday(year + 1).ok_or(CalendarError::DateLimit)?;
            // reject week 53 in years that end after only 52 ISO weeks
            if week == 0 || i64::from(week) > (next - first) / 7 || !(1..=7).contains(&weekday) {
                return Ok(None);
            }
            Some(date_from_ordinal(
                first + i64::from(week - 1) * 7 + i64::from(weekday - 1),
            )?)
        }
        Day::Current => Some(civil_date_at(
            source,
            Zoned {
                millis: now_ms,
                zone,
            },
        )?),
    })
}

// resolve a lexed provider value and require its final Pacific projection
fn timestamp(
    source: &impl Lookup,
    now_ms: i64,
    day: Day,
    clock: Clock<'_>,
) -> Result<Option<i64>, Error> {
    // validate clock ranges without consulting any external zone registry
    let Some(mut clock_ms) = clock.millis() else {
        return Ok(None);
    };
    // a broken injected clock is not an invalid provider timestamp
    if now_ms.unsigned_abs() > DATE_CLIP_MS {
        return Err(Error::ReferenceClock);
    }
    let zone = match clock.zone {
        ZoneSpec::Pacific => PACIFIC,
        ZoneSpec::Fixed(seconds) => Zone::FixedSeconds(seconds),
        ZoneSpec::Named(name) => {
            // a known unsupported name is invalid, whereas an unknown adapter state is an error
            let Some(zone) = source.named_zone(name)? else {
                return Ok(None);
            };
            zone
        }
    };
    let Some(date) = civil(source, day, zone, now_ms).map_err(Error::Calendar)? else {
        return Ok(None);
    };
    // Date.UTC treats years 0–99 as 19xx; Luxon's year repair resets a midnight rollover
    if (0..100).contains(&date.year) && clock_ms == DAY_MS {
        clock_ms = 0;
    }
    let millis = resolve_wall(source, zone, date, clock_ms, now_ms).map_err(Error::Calendar)?;
    // the TypeScript call always returns the instant expressed in Seattle
    if zone != PACIFIC {
        civil_date_at(
            source,
            Zoned {
                millis,
                zone: PACIFIC,
            },
        )
        .map_err(Error::Calendar)?;
    }
    Ok(Some(millis))
}

// distinguish a malformed provider timestamp from missing timezone data
pub fn decode(source: &impl Lookup, now_ms: i64, input: &str) -> Result<Start, Error> {
    // valid reference lexemes use only bounded ascii syntax
    if input.len() > MAX_ISO_BYTES || !input.is_ascii() {
        return Ok(Start::Invalid);
    }
    // lex before attempting wall-time or timezone resolution
    let Some((day, clock)) = lex(input) else {
        return Ok(Start::Invalid);
    };
    match timestamp(source, now_ms, day, clock) {
        Ok(Some(millis)) => Ok(Start::Millis(millis)),
        Ok(None) | Err(Error::Calendar(CalendarError::DateLimit)) => Ok(Start::Invalid),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "sports_provider_iso_tests.rs"]
mod tests;
