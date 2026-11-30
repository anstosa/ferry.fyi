//! P3 static validator generation and explicitly scoped raw-date preparation.

const MAX_SAFE_SIZE: u64 = (1_u64 << 53) - 1;
const DAY_MS: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const LONG_WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

#[derive(Debug, Eq, PartialEq)]
pub struct StaticValidators {
    pub etag: String,
    pub last_modified: String,
    /// What the installed sender observes from parsing the emitted HTTP date.
    pub conditional_millis: i64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum OutsideStatScope {
    Size,
    Mtime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateInput {
    Missing,
    Parsed(i64),
    /// Neither rejected nor accepted as a date by this spike.
    Unverified,
}

// count complete proleptic gregorian years starting with year zero
const fn days_before_year(year: i64) -> i64 {
    year * 365 + (year + 3) / 4 - (year + 99) / 100 + (year + 399) / 400
}

const EPOCH_DAYS: i64 = days_before_year(1970);

// apply the civil calendar lengths independently of an HTTP weekday token
fn month_length(year: i64, month: usize) -> i64 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        0 | 2 | 4 | 6 | 7 | 9 | 11 => 31,
        1 if leap => 29,
        1 => 28,
        _ => 30,
    }
}

// turn a verified civil date into its UTC millisecond value
fn civil_millis(year: i64, month: usize, date: i64, time_ms: i64) -> Option<i64> {
    // leave engine-specific rollover and leap seconds unverified
    if date < 1 || date > month_length(year, month) {
        return None;
    }
    let before: i64 = (0..month).map(|m| month_length(year, m)).sum();
    Some((days_before_year(year) + before + date - 1 - EPOCH_DAYS) * DAY_MS + time_ms)
}

// preserve the installed engine's legacy mapping even for padded low years
fn legacy_year(year: i64) -> i64 {
    match year {
        0..=49 => year + 2000,
        50..=99 => year + 1900,
        _ => year,
    }
}

// parse fixed-width ascii numbers; callers supply only short fields
fn decimal(bytes: &[u8]) -> Option<i64> {
    bytes.iter().try_fold(0, |value, &byte| {
        byte.is_ascii_digit()
            .then(|| value * 10 + i64::from(byte - b'0'))
    })
}

// convert the observed decimal time without rollover guesses
fn time_ms(bytes: &[u8]) -> Option<i64> {
    // all three verified forms provide exactly hour, minute, and second
    if bytes.len() != 8 || bytes[2] != b':' || bytes[5] != b':' {
        return None;
    }
    let hour = decimal(&bytes[..2])?;
    let minute = decimal(&bytes[3..5])?;
    let second = decimal(&bytes[6..8])?;
    (hour < 24 && minute < 60 && second < 60).then_some((hour * 3600 + minute * 60 + second) * 1000)
}

// parse the canonical IMF-fixdate shape
fn imf(bytes: &[u8]) -> Option<i64> {
    // require literal separators and a nonlocal timezone
    if bytes.len() != 29
        || &bytes[3..5] != b", "
        || bytes[7] != b' '
        || bytes[11] != b' '
        || bytes[16] != b' '
        || &bytes[25..] != b" GMT"
        || !WEEKDAYS.iter().any(|name| name.as_bytes() == &bytes[..3])
    {
        return None;
    }
    let year = legacy_year(decimal(&bytes[12..16])?);
    let month = MONTHS
        .iter()
        .position(|name| name.as_bytes() == &bytes[8..11])?;
    civil_millis(
        year,
        month,
        decimal(&bytes[5..7])?,
        time_ms(&bytes[17..25])?,
    )
}

// parse the timezone-qualified obsolete form with the installed engine's year rule
fn rfc850(value: &str) -> Option<i64> {
    let (weekday, tail) = value.split_once(", ")?;
    let bytes = tail.as_bytes();
    // never derive an implicit local timezone
    if !LONG_WEEKDAYS.contains(&weekday)
        || bytes.len() != 22
        || bytes[2] != b'-'
        || bytes[6] != b'-'
        || bytes[9] != b' '
        || &bytes[18..] != b" GMT"
    {
        return None;
    }
    let year = legacy_year(decimal(&bytes[7..9])?);
    let month = MONTHS
        .iter()
        .position(|name| name.as_bytes() == &bytes[3..6])?;
    civil_millis(year, month, decimal(&bytes[..2])?, time_ms(&bytes[10..18])?)
}

// retain the tested explicit-UTC ISO extension without a legacy year bias
fn iso_utc(value: &str) -> Option<i64> {
    let bytes = value.strip_suffix('Z')?.as_bytes();
    // seconds are mandatory and only one to three fractional digits are considered
    if bytes.len() < 19
        || bytes.len() > 23
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
    {
        return None;
    }
    let year = decimal(&bytes[..4])?;
    let month = (decimal(&bytes[5..7])? - 1).try_into().ok()?;
    // reject out-of-range months before indexing
    if month >= MONTHS.len() {
        return None;
    }
    let extra = match bytes.get(19..) {
        Some([]) => 0,
        Some([b'.', fraction @ ..]) if !fraction.is_empty() => {
            decimal(fraction)? * [100, 10, 1][fraction.len() - 1]
        }
        _ => return None,
    };
    civil_millis(
        year,
        month,
        decimal(&bytes[8..10])?,
        time_ms(&bytes[11..19])? + extra,
    )
}

/// Classify only the verified UTC forms, leaving all other raw input unresolved.
pub fn prepare_date(raw: Option<&str>) -> DateInput {
    let Some(raw) = raw.filter(|value| !value.is_empty()) else {
        return DateInput::Missing;
    };
    imf(raw.as_bytes())
        .or_else(|| rfc850(raw))
        .or_else(|| iso_utc(raw))
        .map_or(DateInput::Unverified, DateInput::Parsed)
}

/// Generate both validators using the canonical original file's prepared stat.
pub fn generate(size: u64, mtime_ms: i64) -> Result<StaticValidators, OutsideStatScope> {
    // preserve the original proof's numeric domain for file sizes
    if size > MAX_SAFE_SIZE {
        return Err(OutsideStatScope::Size);
    }
    let since_epoch = mtime_ms.div_euclid(DAY_MS);
    let absolute = since_epoch + EPOCH_DAYS;
    // hold rather than inventing behavior for years outside the verified output format
    if !(0..days_before_year(10000)).contains(&absolute) {
        return Err(OutsideStatScope::Mtime);
    }
    let mut year = absolute * 400 / 146_097;
    // locate the civil year near its 400-year-cycle estimate
    while absolute < days_before_year(year) {
        year -= 1;
    }
    while absolute >= days_before_year(year + 1) {
        year += 1;
    }
    let mut date = absolute - days_before_year(year);
    let mut month = 0;
    // decode the day within the year without any calendar lookup allocation
    while date >= month_length(year, month) {
        date -= month_length(year, month);
        month += 1;
    }
    date += 1;
    let seconds = mtime_ms.rem_euclid(DAY_MS) / 1000;
    let weekday = WEEKDAYS[(since_epoch + 4).rem_euclid(7) as usize];
    let last_modified = format!(
        "{weekday}, {date:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        MONTHS[month],
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
    );
    let sign = if mtime_ms < 0 { "-" } else { "" };
    let etag = format!("W/\"{size:x}-{sign}{:x}\"", mtime_ms.unsigned_abs());
    let Some(conditional_millis) = civil_millis(legacy_year(year), month, date, seconds * 1000)
    else {
        return Err(OutsideStatScope::Mtime);
    };
    Ok(StaticValidators {
        etag,
        last_modified,
        conditional_millis,
    })
}
