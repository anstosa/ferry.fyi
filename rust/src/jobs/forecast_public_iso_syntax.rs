//! Parse the installed Luxon ISO grammar without consulting a clock or timezone database.

use super::forecast_historical_candidates::ForecastLocalDate;

/// Retain the zone syntax selected by Luxon's ordered ISO extractors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PublicForecastIsoZone<'a> {
    Local,
    FixedMinutes(i32),
    Named(&'a str),
}

/// Retain the calendar and time fields needed by the public forecast date comparison.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PublicForecastIso<'a> {
    pub date: Option<ForecastLocalDate>,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millisecond: u16,
    pub zone: PublicForecastIsoZone<'a>,
}

#[derive(Clone, Copy)]
struct ParsedTime<'a> {
    hour: u8,
    minute: u8,
    second: u8,
    millisecond: u16,
    zone: PublicForecastIsoZone<'a>,
}

enum Attempt<T> {
    NoMatch,
    Invalid,
    Valid(T),
}

/// Match installed Luxon DateTime.fromISO syntax before runtime zone projection.
pub(super) fn parse_public_forecast_iso(input: &str) -> Option<PublicForecastIso<'_>> {
    // Luxon tests calendar, week, ordinal, then time-only grammars in this order
    match parse_calendar(input) {
        Attempt::Valid(value) => return Some(value),
        Attempt::Invalid => return None,
        Attempt::NoMatch => {}
    }
    match parse_week(input) {
        Attempt::Valid(value) => return Some(value),
        Attempt::Invalid => return None,
        Attempt::NoMatch => {}
    }
    match parse_ordinal(input) {
        Attempt::Valid(value) => return Some(value),
        Attempt::Invalid => return None,
        Attempt::NoMatch => {}
    }
    match parse_time_only(input) {
        Attempt::Valid(value) => Some(value),
        Attempt::Invalid | Attempt::NoMatch => None,
    }
}

/// Return the proleptic-Gregorian day scalar shared with runtime zone projection.
pub(super) fn public_iso_unix_day(date: ForecastLocalDate) -> i64 {
    unix_day(date.year(), date.month(), date.day())
}

/// Parse a Gregorian year with optional month, day and T time extension.
fn parse_calendar(input: &str) -> Attempt<PublicForecastIso<'_>> {
    let bytes = input.as_bytes();
    let Some((year, mut cursor)) = parse_iso_year(bytes) else {
        return Attempt::NoMatch;
    };
    let mut month = 1;
    let mut day = 1;
    // greedily capture the optional month exactly as the source regular expression does
    if let Some((value, next)) = parse_optional_two_digits(bytes, cursor) {
        month = value;
        cursor = next;
        // the day group exists only after the month group matched
        if let Some((value, next)) = parse_optional_two_digits(bytes, cursor) {
            day = value;
            cursor = next;
        }
    }
    let time = match parse_date_tail(input, cursor) {
        Attempt::Valid(value) => value,
        Attempt::Invalid => return Attempt::Invalid,
        Attempt::NoMatch => return Attempt::NoMatch,
    };
    let Some(date) = ForecastLocalDate::new(year, month, day) else {
        return Attempt::Invalid;
    };
    finish(Some(date), time)
}

/// Parse an ISO week year, week number and optional weekday.
fn parse_week(input: &str) -> Attempt<PublicForecastIso<'_>> {
    let bytes = input.as_bytes();
    let Some(year) = decimal_i32(bytes, 0, 4) else {
        return Attempt::NoMatch;
    };
    let mut cursor = 4;
    // the week marker admits exactly one optional separator
    if bytes.get(cursor) == Some(&b'-') {
        cursor += 1;
    }
    // require the uppercase week marker
    if bytes.get(cursor) != Some(&b'W') {
        return Attempt::NoMatch;
    }
    cursor += 1;
    let Some(week) = decimal_u8(bytes, cursor, 2) else {
        return Attempt::NoMatch;
    };
    cursor += 2;
    let weekday_start = cursor + usize::from(bytes.get(cursor) == Some(&b'-'));
    // retain absence because zero-valued week fields trigger gregorian defaults in javascript
    let weekday = if bytes.get(weekday_start).is_some_and(u8::is_ascii_digit) {
        cursor = weekday_start + 1;
        Some(bytes[weekday_start] - b'0')
    } else {
        None
    };
    let time = match parse_date_tail(input, cursor) {
        Attempt::Valid(value) => value,
        Attempt::Invalid => return Attempt::Invalid,
        Attempt::NoMatch => return Attempt::NoMatch,
    };
    // all-zero week fields are falsy and therefore use luxon's current gregorian date
    if year == 0 && week == 0 && weekday.unwrap_or(0) == 0 {
        return finish(None, time);
    }
    let weekday = weekday.unwrap_or(1);
    let Some(date) = iso_week_date(year, week, weekday) else {
        return Attempt::Invalid;
    };
    finish(Some(date), time)
}

/// Parse an ISO ordinal date and optional time extension.
fn parse_ordinal(input: &str) -> Attempt<PublicForecastIso<'_>> {
    let bytes = input.as_bytes();
    let Some(year) = decimal_i32(bytes, 0, 4) else {
        return Attempt::NoMatch;
    };
    let mut cursor = 4;
    // ordinal syntax permits one optional separator
    if bytes.get(cursor) == Some(&b'-') {
        cursor += 1;
    }
    let Some(ordinal) = decimal_u16(bytes, cursor, 3) else {
        return Attempt::NoMatch;
    };
    cursor += 3;
    let time = match parse_date_tail(input, cursor) {
        Attempt::Valid(value) => value,
        Attempt::Invalid => return Attempt::Invalid,
        Attempt::NoMatch => return Attempt::NoMatch,
    };
    let Some(date) = ordinal_date(year, ordinal) else {
        return Attempt::Invalid;
    };
    finish(Some(date), time)
}

/// Parse the final Luxon alternative, whose absent date is supplied by its runtime clock.
fn parse_time_only(input: &str) -> Attempt<PublicForecastIso<'_>> {
    match parse_time(input, 0) {
        Attempt::Valid(time) => finish(None, time),
        Attempt::Invalid => Attempt::Invalid,
        Attempt::NoMatch => Attempt::NoMatch,
    }
}

/// Parse an absent or explicitly introduced calendar time.
fn parse_date_tail(input: &str, cursor: usize) -> Attempt<ParsedTime<'_>> {
    // omitted time fields default to midnight once the whole date was consumed
    if cursor == input.len() {
        return Attempt::Valid(ParsedTime {
            hour: 0,
            minute: 0,
            second: 0,
            millisecond: 0,
            zone: PublicForecastIsoZone::Local,
        });
    }
    // calendar times require the source separator
    if matches!(input.as_bytes().get(cursor), Some(b'T' | b't')) {
        return parse_time(input, cursor + 1);
    }
    Attempt::NoMatch
}

/// Parse Luxon's compact or colon-delimited time and extended zone syntax.
fn parse_time(input: &str, start: usize) -> Attempt<ParsedTime<'_>> {
    let bytes = input.as_bytes();
    let Some(hour) = decimal_u8(bytes, start, 2) else {
        return Attempt::NoMatch;
    };
    let mut cursor = start + 2;
    let mut minute = 0;
    let mut second = 0;
    let mut millisecond = 0;
    // minutes are optional but greedily consumed when their group begins
    if let Some((value, next)) = parse_optional_time_two_digits(bytes, cursor) {
        minute = value;
        cursor = next;
        // seconds can only occur after minutes
        if let Some((value, next)) = parse_optional_time_two_digits(bytes, cursor) {
            second = value;
            cursor = next;
            // a fraction can only occur after seconds and retains up to 30 digits
            if matches!(bytes.get(cursor), Some(b'.' | b',')) {
                cursor += 1;
                let fraction_start = cursor;
                while cursor < bytes.len()
                    && bytes[cursor].is_ascii_digit()
                    && cursor - fraction_start < 30
                {
                    cursor += 1;
                }
                // reject an introduced empty fraction
                if cursor == fraction_start {
                    return Attempt::NoMatch;
                }
                let Some(value) = fraction_milliseconds(&bytes[fraction_start..cursor]) else {
                    return Attempt::Invalid;
                };
                millisecond = value;
            }
        }
    }
    let Some((zone, cursor)) = parse_zone(input, cursor) else {
        return Attempt::NoMatch;
    };
    // reject any input outside the matched zone
    if cursor != bytes.len() {
        return Attempt::NoMatch;
    }
    // Luxon permits only exact end-of-day midnight at hour 24
    if minute > 59
        || second > 59
        || hour > 24
        || (hour == 24 && (minute != 0 || second != 0 || millisecond != 0))
    {
        return Attempt::Invalid;
    }
    Attempt::Valid(ParsedTime {
        hour,
        minute,
        second,
        millisecond,
        zone,
    })
}

/// Parse an optional fixed offset followed by an optional named zone.
fn parse_zone(input: &str, mut cursor: usize) -> Option<(PublicForecastIsoZone<'_>, usize)> {
    let bytes = input.as_bytes();
    let mut zone = PublicForecastIsoZone::Local;
    // the fixed-offset extractor runs before the named-zone extractor
    if matches!(bytes.get(cursor), Some(b'Z' | b'z')) {
        zone = PublicForecastIsoZone::FixedMinutes(0);
        cursor += 1;
    } else if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
        let negative = bytes[cursor] == b'-';
        cursor += 1;
        let hour = decimal_i32(bytes, cursor, 2)?;
        cursor += 2;
        let mut minute = 0;
        // consume colon-delimited offset minutes
        if bytes.get(cursor) == Some(&b':') {
            cursor += 1;
            minute = decimal_i32(bytes, cursor, 2)?;
            cursor += 2;
        } else if let Some(value) = decimal_i32(bytes, cursor, 2) {
            // consume compact offset minutes
            minute = value;
            cursor += 2;
        }
        let total = hour * 60 + minute;
        // preserve the fixed offset sign
        let total = match negative {
            true => -total,
            false => total,
        };
        zone = PublicForecastIsoZone::FixedMinutes(total);
    }
    // Luxon's later non-null IANA extractor overrides a preceding numeric offset
    if bytes.get(cursor) == Some(&b'[') {
        let name_start = cursor + 1;
        let close = input[name_start..].find(']')? + name_start;
        let name = &input[name_start..close];
        // reject names outside the installed parser grammar
        if !valid_iana_syntax(name) {
            return None;
        }
        zone = PublicForecastIsoZone::Named(name);
        cursor = close + 1;
    }
    Some((zone, cursor))
}

/// Match the bounded character grammar used before Luxon asks its zone runtime.
fn valid_iana_syntax(value: &str) -> bool {
    let mut segments = value.split('/');
    let Some(first) = segments.next() else {
        return false;
    };
    let first = first.strip_suffix(':').unwrap_or(first);
    // require one valid base segment
    if !valid_zone_segment(first, false) {
        return false;
    }
    let second = segments.next();
    let third = segments.next();
    // permit no more than two nested segments
    if segments.next().is_some() {
        return false;
    }
    // a colon is accepted only immediately before an actual slash
    if value.contains(':') && !value.contains(":/") {
        return false;
    }
    [second, third]
        .into_iter()
        .flatten()
        .all(|segment| valid_zone_segment(segment, true))
}

/// Validate one bounded IANA grammar segment without consulting the installed tzdb.
fn valid_zone_segment(value: &str, digits: bool) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.bytes().all(|byte| {
            byte.is_ascii_alphabetic()
                || (digits && byte.is_ascii_digit())
                || matches!(byte, b'_' | b'+' | b'-')
        })
}

/// Parse Luxon's signed-six-digit or unsigned-four-digit ISO year.
fn parse_iso_year(bytes: &[u8]) -> Option<(i32, usize)> {
    // signed years contain exactly six decimal digits
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        let magnitude = decimal_i32(bytes, 1, 6)?;
        // preserve the explicit year sign
        let year = match bytes[0] {
            b'-' => -magnitude,
            _ => magnitude,
        };
        return Some((year, 7));
    }
    decimal_i32(bytes, 0, 4).map(|year| (year, 4))
}

/// Greedily parse an optional two-digit calendar group with its own optional hyphen.
fn parse_optional_two_digits(bytes: &[u8], cursor: usize) -> Option<(u8, usize)> {
    let separated = bytes.get(cursor) == Some(&b'-');
    let start = cursor + usize::from(separated);
    decimal_u8(bytes, start, 2).map(|value| (value, start + 2))
}

/// Greedily parse an optional two-digit time group with its own optional colon.
fn parse_optional_time_two_digits(bytes: &[u8], cursor: usize) -> Option<(u8, usize)> {
    let separated = bytes.get(cursor) == Some(&b':');
    let start = cursor + usize::from(separated);
    decimal_u8(bytes, start, 2).map(|value| (value, start + 2))
}

/// Convert one valid ISO week coordinate to its Gregorian date.
fn iso_week_date(year: i32, week: u8, weekday: u8) -> Option<ForecastLocalDate> {
    // reject coordinates outside the iso week year
    if !(1..=7).contains(&weekday) || week == 0 || week > weeks_in_iso_year(year) {
        return None;
    }
    let jan4_weekday = iso_weekday(year, 1, 4);
    let mut ordinal = i32::from(week) * 7 + i32::from(weekday) - i32::from(jan4_weekday) - 3;
    let mut target_year = year;
    // a first-week coordinate can belong to the previous Gregorian year
    if ordinal < 1 {
        target_year -= 1;
        ordinal += i32::from(days_in_year(target_year));
    } else if ordinal > i32::from(days_in_year(year)) {
        ordinal -= i32::from(days_in_year(year));
        target_year += 1;
    }
    ordinal_date(target_year, ordinal as u16)
}

/// Count ISO weeks using the weekday of the first Gregorian day.
fn weeks_in_iso_year(year: i32) -> u8 {
    let jan1 = iso_weekday(year, 1, 1);
    // thursday starts and leap-year wednesdays produce week 53
    if jan1 == 4 || (jan1 == 3 && leap_year(year)) {
        53
    } else {
        52
    }
}

/// Convert one valid ordinal coordinate to its Gregorian date.
fn ordinal_date(year: i32, ordinal: u16) -> Option<ForecastLocalDate> {
    // reject coordinates outside this year
    if ordinal == 0 || ordinal > days_in_year(year) {
        return None;
    }
    let mut remaining = ordinal;
    // at most eleven completed months precede the target month
    for month in 1..=12 {
        let days = days_in_month(year, month);
        // return within the first containing month
        if remaining <= u16::from(days) {
            return ForecastLocalDate::new(year, month, remaining as u8);
        }
        remaining -= u16::from(days);
    }
    None
}

/// Calculate one proleptic-Gregorian ISO weekday without host calendar APIs.
fn iso_weekday(year: i32, month: u8, day: u8) -> u8 {
    (unix_day(year, month, day) + 3).rem_euclid(7) as u8 + 1
}

/// Calculate one proleptic-Gregorian day relative to the Unix epoch.
fn unix_day(year: i32, month: u8, day: u8) -> i64 {
    let mut adjusted_year = i64::from(year);
    let adjusted_month = i64::from(month);
    // move January and February to the end of the previous arithmetic year
    if month < 3 {
        adjusted_year -= 1;
    }
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    // rotate march to the arithmetic year origin
    let shifted_month = adjusted_month
        + match month > 2 {
            true => -3,
            false => 9,
        };
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Return the proleptic-Gregorian year length.
const fn days_in_year(year: i32) -> u16 {
    match leap_year(year) {
        true => 366,
        false => 365,
    }
}

/// Return the checked month length for an already bounded month.
const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        2 if leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Apply the proleptic-Gregorian leap-year rule.
const fn leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Convert the fractional second prefix to Luxon's floored millisecond field.
fn fraction_milliseconds(fraction: &[u8]) -> Option<u16> {
    let mut decimal = [0_u8; 32];
    decimal[0] = b'0';
    decimal[1] = b'.';
    decimal[2..2 + fraction.len()].copy_from_slice(fraction);
    let text = std::str::from_utf8(&decimal[..2 + fraction.len()]).ok()?;
    let value = (text.parse::<f64>().ok()? * 1_000.0).floor();
    // binary rounding can produce 1000 for a source fraction near one
    if !(0.0..=999.0).contains(&value) {
        return None;
    }
    Some(value as u16)
}

/// Parse one fixed-width unsigned decimal into u8.
fn decimal_u8(bytes: &[u8], start: usize, width: usize) -> Option<u8> {
    decimal_i32(bytes, start, width).and_then(|value| u8::try_from(value).ok())
}

/// Parse one fixed-width unsigned decimal into u16.
fn decimal_u16(bytes: &[u8], start: usize, width: usize) -> Option<u16> {
    decimal_i32(bytes, start, width).and_then(|value| u16::try_from(value).ok())
}

/// Parse one fixed-width unsigned decimal into i32.
fn decimal_i32(bytes: &[u8], start: usize, width: usize) -> Option<i32> {
    let end = start.checked_add(width)?;
    let digits = bytes.get(start..end)?;
    // require every position to be decimal ascii
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut value = 0_i32;
    // each grammar field is at most six decimal digits
    for digit in digits {
        value = value * 10 + i32::from(*digit - b'0');
    }
    Some(value)
}

/// Attach a valid time to an optional parsed calendar date.
fn finish(date: Option<ForecastLocalDate>, time: ParsedTime<'_>) -> Attempt<PublicForecastIso<'_>> {
    Attempt::Valid(PublicForecastIso {
        date,
        hour: time.hour,
        minute: time.minute,
        second: time.second,
        millisecond: time.millisecond,
        zone: time.zone,
    })
}

#[cfg(test)]
#[path = "forecast_public_iso_syntax_tests.rs"]
mod tests;
