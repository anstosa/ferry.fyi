//! Decode the HTTP validator date formats without hiding unclassified Node inputs.

const DAY_MS: i64 = 86_400_000;
const CLIP_MS: i64 = 8_640_000_000_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderDate {
    /// No timestamp is consumed by the current conditional policy.
    Ignored,
    UtcMillis(i64),
    /// Interpret these normalized wall-clock fields in the frozen Node timezone.
    LocalWallTime {
        naive_epoch_ms: i64,
    },
    /// Do not collapse additional legacy V8 syntax into an ignored condition.
    Unclassified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateDecodeError {
    LocalTimeUnavailable,
    Unclassified,
}

impl HeaderDate {
    /// Resolves a decoded timestamp without implicitly assuming UTC for local forms.
    pub fn resolve(
        self,
        local_to_utc: impl FnOnce(i64) -> Option<i64>,
    ) -> Result<Option<i64>, DateDecodeError> {
        match self {
            Self::Ignored => Ok(None),
            Self::UtcMillis(millis) => Ok(Some(millis)),
            Self::LocalWallTime { naive_epoch_ms } => local_to_utc(naive_epoch_ms)
                .map(|resolved| inside_clip(resolved).then_some(resolved))
                .ok_or(DateDecodeError::LocalTimeUnavailable),
            Self::Unclassified => Err(DateDecodeError::Unclassified),
        }
    }
}

#[derive(Clone, Copy)]
struct Civil {
    year: i32,
    month: u32,
    day: u32,
}

#[derive(Clone, Copy, Default)]
struct Clock {
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
}

/// Parses standard wire dates and the admitted Node ISO/legacy validator forms.
pub fn parse_header_date(value: Option<&str>) -> HeaderDate {
    // an absent or whitespace-only field is ignored by Date.parse
    let Some(value) = value.filter(|value| !value.trim_matches(js_space).is_empty()) else {
        return HeaderDate::Ignored;
    };
    // canonical named dates need not scan for an ISO datetime separator
    if value
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-'))
        && let Some(date) = parse_iso(value)
    {
        return date;
    }
    // the current date parser cannot form a calendar without a numeric token
    if !value.bytes().any(|byte| byte.is_ascii_digit()) {
        return HeaderDate::Ignored;
    }
    parse_legacy(strip_legacy_comment_suffix(value.trim_matches(js_space)))
        .unwrap_or(HeaderDate::Unclassified)
}

/// Recognizes ISO dates with their distinct date-only UTC default.
fn parse_iso(value: &str) -> Option<HeaderDate> {
    let (date, time) = value
        .split_once(['T', 't'])
        .map_or((value, None), |(date, time)| (date, Some(time)));
    let civil = iso_civil(date)?;
    // the date-only ISO parser chooses UTC even if the current server is not UTC
    let Some(time) = time else {
        // rejected ISO fields can still be reinterpreted as a legacy numeric calendar
        return valid_date_fields(civil).then(|| finish(civil, Clock::default(), Some(0)));
    };
    let (time, timezone) = if let Some(time) = time.strip_suffix(['Z', 'z']) {
        (time, Some(0))
    } else if let Some(sign) = time.find(['-', '+']) {
        let offset = &time[sign..];
        let Some(minutes) = numeric_offset(offset, true) else {
            return Some(HeaderDate::Ignored);
        };
        (&time[..sign], Some(minutes))
    } else {
        (time, None)
    };
    let clock = parse_clock(time, true);
    // an invalid clock in a recognized ISO datetime cannot fall through as a legacy date
    Some(clock.map_or(HeaderDate::Ignored, |clock| finish(civil, clock, timezone)))
}

/// Parses the accepted ISO year, optional month, and optional day.
fn iso_civil(date: &str) -> Option<Civil> {
    let extended = date.starts_with(['-', '+']);
    let width = if extended { 7 } else { 4 };
    let (head, tail) = date.split_at_checked(width)?;
    let year = if extended {
        let magnitude = digits(&head[1..], 6, 6)? as i32;
        // negative zero is not an ISO year; leave possible legacy parsing open
        if head.starts_with('-') {
            if magnitude == 0 {
                return None;
            }
            -magnitude
        } else {
            magnitude
        }
    } else {
        digits(head, 4, 4)? as i32
    };
    let (month, day) = if tail.is_empty() {
        (1, 1)
    } else {
        let stripped = tail.strip_prefix('-')?;
        let (month, day) = stripped
            .split_once('-')
            .map_or((stripped, None), |(month, day)| (month, Some(day)));
        (
            digits(month, 2, 2)?,
            match day {
                Some(day) => digits(day, 2, 2)?,
                None => 1,
            },
        )
    };
    Some(Civil { year, month, day })
}

/// Recognizes HTTP's named-month layouts and Node's explicit-zone extensions.
fn parse_legacy(value: &str) -> Option<HeaderDate> {
    let mut fields = value.split_ascii_whitespace();
    let first = fields.next()?;
    let unknown_prefix = first.strip_suffix(',').is_some_and(|word| {
        !word.is_empty()
            && word.bytes().all(|byte| byte.is_ascii_alphabetic())
            && month(word).is_none()
    });
    // Node doesn't verify the leading weekday token against the calendar
    let first = if weekday(first) || unknown_prefix {
        fields.next()?
    } else {
        first
    };
    // a day followed by a named month is not a complete one-number calendar
    let numeric = legacy_numeric_civil(first).or_else(|| {
        fields
            .clone()
            .next()
            .is_none_or(|field| field.contains(':') || legacy_zone(field).is_some())
            .then(|| legacy_single_date(first))
            .flatten()
    });
    // a numeric calendar with a space separated clock uses legacy local defaults
    if let Some(civil) = numeric {
        let time = take_clock(&mut fields);
        let (clock, timezone) = legacy_clock_and_zone(time, fields)?;
        return Some(finish(civil, clock, timezone));
    }
    let (second_number, month, first_number, time) = if let Some(named_month) = month(first) {
        let number = digits(fields.next()?.trim_end_matches(','), 1, 4)?;
        let next = fields.next()?;
        // asctime places the clock before the year
        if next.contains(':') {
            (fields.next()?, named_month, number, Some(next))
        } else {
            (next, named_month, number, take_clock(&mut fields))
        }
    } else if let Some((day, rest)) = first.split_once('-') {
        let (name, year) = rest.split_once('-')?;
        (
            year,
            month(name)?,
            digits(day, 1, 4)?,
            take_clock(&mut fields),
        )
    } else {
        let number = digits(first, 1, 4)?;
        let named_month = month(fields.next()?)?;
        (fields.next()?, named_month, number, take_clock(&mut fields))
    };
    let second_number = digits(second_number, 1, 4)?;
    // a numeric component outside the day domain is the year for named months
    let (year, day) = if (1..=31).contains(&first_number) {
        (second_number as i32, first_number)
    } else {
        (first_number as i32, second_number)
    };
    let year = match year {
        0..=49 => 2000 + year,
        50..=99 => 1900 + year,
        _ => year,
    };
    let (clock, timezone) = legacy_clock_and_zone(time, fields)?;
    Some(finish(Civil { year, month, day }, clock, timezone))
}

/// Handles comments at the end of the legacy wire grammar, not inside ISO datetimes.
fn strip_legacy_comment_suffix(value: &str) -> &str {
    // most named dates have no parenthetical suffix
    let Some(first) = value.find('(') else {
        return value;
    };
    let mut depth = 0_u32;
    // strip a suffix only when all text outside parentheses is whitespace
    for ch in value[first..].chars() {
        match ch {
            '(' => depth = depth.saturating_add(1),
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 && !js_space(ch) => return value,
            _ => {}
        }
    }
    value[..first].trim_end_matches(js_space)
}

/// Retains the current parser's short local month/year conventions.
fn legacy_single_date(value: &str) -> Option<Civil> {
    let number = digits(value, 1, 6)?;
    let (year, month) = match number {
        0 => (2000, 1),
        1..=31 => (2001, number),
        32..=49 => (2000 + number, 1),
        50..=99 => (1900 + number, 1),
        _ => (number, 1),
    };
    Some(Civil {
        year: year as i32,
        month,
        day: 1,
    })
}

/// Parses a complete numeric calendar, including the current local short-date forms.
fn legacy_numeric_civil(value: &str) -> Option<Civil> {
    let mut fields = value.split(['-', '/']);
    let first = fields.next()?;
    let second = fields.next()?;
    let third = fields.next()?;
    // exact separator consistency keeps unclassified lexical forms out of this path
    if fields.next().is_some() || (value.contains('/') && value.contains('-')) {
        return None;
    }
    let first_number = digits(first, 1, 4)?;
    let second = digits(second, 1, 2)?;
    let third = digits(third, 1, 4)?;
    let (year, month, day) = if !(1..=31).contains(&first_number) {
        (first_number, second, third)
    } else {
        (third, first_number, second)
    };
    let year = match year as i32 {
        value @ 0..=49 => 2000 + value,
        value @ 50..=99 => 1900 + value,
        value => value,
    };
    Some(Civil { year, month, day })
}

/// Reads an optional legacy clock and a single explicit or attached timezone.
fn legacy_clock_and_zone(
    time: Option<&str>,
    mut fields: std::str::SplitAsciiWhitespace<'_>,
) -> Option<(Clock, Option<i32>)> {
    let (clock, attached_zone) = match time {
        Some(time) => {
            let (time, zone) = if let Some(time) = time.strip_suffix(['Z', 'z']) {
                (time, Some(0))
            } else if let Some(index) = time.find(['-', '+']) {
                (&time[..index], Some(numeric_offset(&time[index..], false)?))
            } else {
                (time, None)
            };
            (parse_clock(time, false)?, zone)
        }
        None => (Clock::default(), None),
    };
    let timezone = match (attached_zone, fields.next()) {
        (Some(_), Some(_)) => return None,
        (timezone, None) => timezone,
        // a bare signed offset without a clock has separate legacy parsing rules
        (None, Some(zone)) if time.is_none() && zone.starts_with(['+', '-']) => return None,
        (None, Some(zone)) => Some(legacy_zone(zone)?),
    };
    // reject extra fields as unclassified rather than picking a permissive spelling
    if fields.next().is_some() {
        return None;
    }
    Some((clock, timezone))
}

/// Checks the next field without consuming a timezone or year.
fn take_clock<'a>(fields: &mut std::str::SplitAsciiWhitespace<'a>) -> Option<&'a str> {
    // the original standard forms allow seconds to be omitted under the Node parser
    if fields
        .clone()
        .next()
        .is_some_and(|field| field.contains(':'))
    {
        fields.next()
    } else {
        None
    }
}

/// Matches the seven actual HTTP weekday names case-insensitively.
fn weekday(token: &str) -> bool {
    let token = token.trim_end_matches(',');
    [
        "Sun",
        "Mon",
        "Tue",
        "Wed",
        "Thu",
        "Fri",
        "Sat",
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ]
    .iter()
    .any(|weekday| token.eq_ignore_ascii_case(weekday))
}

/// Resolves named months using the server's observed three-letter matching rule.
fn month(token: &str) -> Option<u32> {
    // alphabetic suffixes may be expanded names; punctuation is not a month character
    if !token.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let start = token.get(..3)?;
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|name| start.eq_ignore_ascii_case(name))
    .map(|index| index as u32 + 1)
}

/// Parses a clock with explicit width and precision matching the selected grammar.
fn parse_clock(value: &str, strict: bool) -> Option<Clock> {
    let min = if strict { 2 } else { 1 };
    let (hour, minute_and_rest) = value.split_once(':')?;
    let (minute, seconds) = minute_and_rest
        .split_once(':')
        .map_or((minute_and_rest, None), |(minute, seconds)| {
            (minute, Some(seconds))
        });
    let (second, millis) = if let Some(seconds) = seconds {
        let (whole, fraction) = seconds
            .split_once('.')
            .map_or((seconds, None), |(whole, fraction)| (whole, Some(fraction)));
        let second = digits(whole, min, 2)?;
        // an oversized bare legacy seconds token does not set seconds in Node
        if !strict && second > 59 {
            return fraction.is_none().then_some(Clock {
                hour: digits(hour, min, 2)?,
                minute: digits(minute, min, 2)?,
                ..Clock::default()
            });
        }
        (
            second,
            match fraction {
                Some(fraction) => parse_fraction(fraction)?,
                None => 0,
            },
        )
    } else {
        (0, 0)
    };
    Some(Clock {
        hour: digits(hour, min, 2)?,
        minute: digits(minute, min, 2)?,
        second,
        millis,
    })
}

/// Truncates arbitrary decimal fractional precision to whole milliseconds.
fn parse_fraction(value: &str) -> Option<u32> {
    // every digit is checked even though only three contribute to the timestamp
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut millis = 0;
    // zero-pad a short fraction on the right
    for index in 0..3 {
        millis = millis * 10
            + value
                .as_bytes()
                .get(index)
                .map_or(0, |byte| u32::from(byte - b'0'));
    }
    Some(millis)
}

/// Resolves case-insensitive named legacy zones and offsets.
fn legacy_zone(zone: &str) -> Option<i32> {
    // legacy abbreviations are fixed offsets, not dynamic timezone names
    for (name, offset) in [
        ("UT", 0),
        ("UTC", 0),
        ("GMT", 0),
        ("Z", 0),
        ("EST", -300),
        ("EDT", -240),
        ("CST", -360),
        ("CDT", -300),
        ("MST", -420),
        ("MDT", -360),
        ("PST", -480),
        ("PDT", -420),
    ] {
        if zone.eq_ignore_ascii_case(name) {
            return Some(offset);
        }
    }
    let numeric = match zone.get(..3) {
        Some(prefix)
            if prefix.eq_ignore_ascii_case("GMT") || prefix.eq_ignore_ascii_case("UTC") =>
        {
            &zone[3..]
        }
        _ => zone,
    };
    numeric_offset(numeric, false)
}

/// Reads the offset minutes without multiplying unchecked user values.
fn numeric_offset(text: &str, strict: bool) -> Option<i32> {
    let (sign, digits_text) = match text.as_bytes().first() {
        Some(b'+') => (1, &text[1..]),
        Some(b'-') => (-1, &text[1..]),
        _ => return None,
    };
    let (hour, minute) = if let Some((hour, minute)) = digits_text.split_once(':') {
        (
            digits(hour, if strict { 2 } else { 1 }, 2)?,
            digits(minute, 2, 2)?,
        )
    } else if digits_text.len() == 4 {
        (
            digits(digits_text.get(..2)?, 2, 2)?,
            digits(digits_text.get(2..)?, 2, 2)?,
        )
    } else if !strict {
        (digits(digits_text, 1, 2)?, 0)
    } else {
        return None;
    };
    (hour <= 23 && minute <= 59).then_some(sign * (hour as i32 * 60 + minute as i32))
}

/// Parses fixed-width ASCII digits, keeping byte indexing off Unicode boundaries.
fn digits(value: &str, min: usize, max: usize) -> Option<u32> {
    // each caller has a short field that bounds checked decimal accumulation
    if !(min..=max).contains(&value.len()) {
        return None;
    }
    value.bytes().try_fold(0_u32, |number, byte| {
        // refuse punctuation and signs without a second scan
        if !byte.is_ascii_digit() {
            return None;
        }
        number.checked_mul(10)?.checked_add(u32::from(byte - b'0'))
    })
}

/// Composes a proleptic Gregorian instant with the same rollover and time clipping.
fn finish(civil: Civil, clock: Clock, offset_minutes: Option<i32>) -> HeaderDate {
    // normalized days may roll across the end of a month as Date.parse does
    if !valid_date_fields(civil) {
        return HeaderDate::Ignored;
    }
    // the 24th hour is legal only when every less significant field is zero
    if clock.hour > 24
        || clock.minute >= 60
        || clock.second >= 60
        || (clock.hour == 24 && (clock.minute != 0 || clock.second != 0 || clock.millis != 0))
    {
        return HeaderDate::Ignored;
    }
    let naive_epoch_ms = (days_before_year(civil.year) - days_before_year(1970)
        + i64::from(days_before_month(civil.year, civil.month) + civil.day - 1))
        * DAY_MS
        + i64::from(
            clock.hour * 3_600_000 + clock.minute * 60_000 + clock.second * 1_000 + clock.millis,
        );
    // only explicitly zoned and ISO date-only values resolve without local timezone input
    let Some(offset) = offset_minutes else {
        return HeaderDate::LocalWallTime { naive_epoch_ms };
    };
    let utc = naive_epoch_ms - i64::from(offset) * 60_000;
    if inside_clip(utc) {
        HeaderDate::UtcMillis(utc)
    } else {
        HeaderDate::Ignored
    }
}

/// Checks numeric calendar ranges before Gregorian rollover.
fn valid_date_fields(civil: Civil) -> bool {
    (1..=12).contains(&civil.month) && (1..=31).contains(&civil.day)
}

/// Counts Gregorian days preceding a civil year relative to a common origin.
fn days_before_year(year: i32) -> i64 {
    let previous = i64::from(year) - 1;
    previous * 365 + previous.div_euclid(4) - previous.div_euclid(100) + previous.div_euclid(400)
}

/// Counts days before a known month using the same Gregorian leap rule.
fn days_before_month(year: i32, month: u32) -> u32 {
    const MONTHS: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    MONTHS[(month - 1) as usize] + u32::from(month > 2 && leap)
}

/// Matches the finite Date boundary after applying a timezone.
fn inside_clip(value: i64) -> bool {
    (-CLIP_MS..=CLIP_MS).contains(&value)
}

/// Emits the current Node sender's GMT Last-Modified value from validated file time.
pub fn format_last_modified(millis: i64) -> Option<String> {
    // a nonrepresentable stat timestamp cannot produce a usable validator
    if !inside_clip(millis) {
        return None;
    }
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let day_from_epoch = millis.div_euclid(DAY_MS);
    let second = millis.rem_euclid(DAY_MS) / 1_000;
    let mut absolute = day_from_epoch + days_before_year(1970);
    // decompose from the first year of a Gregorian cycle without a per-year search
    let mut year = absolute.div_euclid(146_097) * 400 + 1;
    absolute = absolute.rem_euclid(146_097);
    let centuries = (absolute / 36_524).min(3);
    year += centuries * 100;
    absolute -= centuries * 36_524;
    let groups_of_four = absolute / 1_461;
    year += groups_of_four * 4;
    absolute -= groups_of_four * 1_461;
    let years = (absolute / 365).min(3);
    year += years;
    let ordinal = (absolute - years * 365) as u32;
    let year = year as i32;
    let month = (1..=12)
        .rev()
        .find(|&month| days_before_month(year, month) <= ordinal)
        .expect("every ordinal has a preceding month");
    let date = ordinal - days_before_month(year, month) + 1;
    let name = WEEKDAYS[(day_from_epoch + 4).rem_euclid(7) as usize];
    let month = MONTHS[(month - 1) as usize];
    let sign = if year < 0 { "-" } else { "" };
    let magnitude = year.unsigned_abs();
    let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
    Some(format!(
        "{name}, {date:02} {month} {sign}{magnitude:04} {hour:02}:{minute:02}:{second:02} GMT"
    ))
}

/// Matches ECMAScript trimming for all-whitespace and legacy dates.
fn js_space(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{0085}') || ch == '\u{feff}'
}

#[cfg(test)]
mod tests {
    use super::*;

    // only explicit named timezone resolution may fill timezone-less legacy values
    #[test]
    fn does_not_assume_utc_for_an_asctime_or_local_iso_header() {
        for input in ["Thu Jan  1 00:00:00 1970", "1970-01-01T00:00:00"] {
            let decoded = parse_header_date(Some(input));
            assert_eq!(decoded, HeaderDate::LocalWallTime { naive_epoch_ms: 0 });
            assert_eq!(
                decoded.resolve(|_| None),
                Err(DateDecodeError::LocalTimeUnavailable)
            );
            assert_eq!(
                decoded.resolve(|naive| Some(naive + 3_600_000)),
                Ok(Some(3_600_000))
            );
        }
        assert_eq!(
            parse_header_date(Some("1970-01-01")).resolve(|_| panic!("utc default")),
            Ok(Some(0))
        );
    }

    // a known V8-only spelling cannot turn into a decision to ignore the validator
    #[test]
    fn extra_legacy_input_stops_at_the_compatibility_boundary() {
        let decoded = parse_header_date(Some("Wed, 21 Oct 2015 07:28:60.5 GMT"));
        assert_eq!(decoded, HeaderDate::Unclassified);
        assert_eq!(
            decoded.resolve(|_| None),
            Err(DateDecodeError::Unclassified)
        );
    }

    // floor milliseconds before the epoch and retain exact year padding
    #[test]
    fn formats_emitted_gmt_validators() {
        assert_eq!(
            format_last_modified(-1).as_deref(),
            Some("Wed, 31 Dec 1969 23:59:59 GMT")
        );
        assert_eq!(
            format_last_modified(CLIP_MS).as_deref(),
            Some("Sat, 13 Sep 275760 00:00:00 GMT")
        );
        assert_eq!(format_last_modified(CLIP_MS + 1), None);
    }
}
