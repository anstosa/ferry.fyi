//! Pure school-year selection over an already collected successful OSPI response.
//! Fetching, interval filtering, midnight timestamps, and persistence live outside this boundary.

use html_ingress_utf8::{self as ingress, HtmlByteSource};
use html_native_formatter as formatter;
use html_nowrap_layout::{Mode, ecma_space};
use std::collections::HashMap;
use std::fmt;

// only admit school years with all of august through the following july representable
const MIN_COMPLETE_YEAR: i32 = -271_821;
const MAX_COMPLETE_YEAR: i32 = 275_759;
const MONTH_OFFSETS: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub ingress: ingress::DecodeLimits,
    pub formatter: formatter::Limits,
    pub matches: usize,
    pub unique_ranges: usize,
}

#[derive(Debug)]
pub enum Error {
    Ingress(ingress::DecodeError),
    Formatter(formatter::Error),
    InvalidYear,
    MatchLimit,
    UniqueRangeLimit,
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

// use proleptic gregorian leap years for the reference's local calendar dates
fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

impl Date {
    // reject a date rather than normalizing it into the next month
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        let last_day = Self::month_length(year, month)?;
        (1..=last_day)
            .contains(&day)
            .then_some(Self { year, month, day })
    }

    // share the validated month length with the calendar planner
    pub fn month_length(year: i32, month: u8) -> Option<u8> {
        match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
            4 | 6 | 9 | 11 => Some(30),
            2 => Some(28 + u8::from(leap(year))),
            _ => None,
        }
    }

    // expose the checked civil day index starting from january 1 of year 1
    pub fn civil_ordinal(self) -> Option<i64> {
        Self::new(self.year, self.month, self.day).map(Self::ordinal)
    }

    // count local calendar days instead of dividing elapsed timestamps by 24 hours
    fn ordinal(self) -> i64 {
        let prior_year = i64::from(self.year) - 1;
        365 * prior_year + prior_year.div_euclid(4) - prior_year.div_euclid(100)
            + prior_year.div_euclid(400)
            + i64::from(MONTH_OFFSETS[usize::from(self.month) - 1])
            + i64::from(self.month > 2 && leap(self.year))
            + i64::from(self.day)
            - 1
    }
}

impl fmt::Display for Date {
    // format the pinned luxon iso date spelling including expanded years
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // four unsigned digits are used for the ordinary year interval
        if (0..=9999).contains(&self.year) {
            write!(f, "{:04}", self.year)?;
        } else {
            let sign = if self.year < 0 { '-' } else { '+' };
            write!(f, "{sign}{:06}", self.year.unsigned_abs())?;
        }
        write!(f, "-{:02}-{:02}", self.month, self.day)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Winter,
    MidWinter,
    Spring,
}

impl Kind {
    // retain the existing demand event source label spellings
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Winter => "winter",
            Self::MidWinter => "mid-winter",
            Self::Spring => "spring",
        }
    }

    // index the three possible winner slots without an additional map
    fn slot(self) -> usize {
        match self {
            Self::Winter => 0,
            Self::MidWinter => 1,
            Self::Spring => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Source {
    Ospi,
    Generated,
}

impl Source {
    // retain existing keys used by the later caller, not a new persistent contract
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ospi => "ospi-school-breaks",
            Self::Generated => "generated-school-breaks",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct BreakRange {
    pub kind: Kind,
    pub source: Source,
    pub start: Date,
    pub end: Date,
}

#[derive(Debug, Eq, PartialEq)]
pub struct SchoolYear {
    pub ranges: Vec<BreakRange>,
    pub official_count: usize,
}

#[derive(Clone, Copy)]
struct NumericDate {
    month: u8,
    day: u8,
    year: u16,
}

impl NumericDate {
    // infer omitted and zero years from the august school-year boundary
    fn resolve(self, start_year: i32) -> Option<Date> {
        let year = match self.year {
            0 => start_year + i32::from(self.month < 8),
            1..=99 => i32::from(self.year) + 2000,
            _ => i32::from(self.year),
        };
        Date::new(year, self.month, self.day)
    }
}

// read a greedy run of at most the pattern's digit width
fn digits(bytes: &[u8], start: usize, max: usize) -> (u16, usize) {
    let mut cursor = start;
    let mut value = 0;
    // the four-digit maximum fits in u16
    while cursor - start < max && bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
        value = value * 10 + u16::from(bytes[cursor] - b'0');
        cursor += 1;
    }
    (value, cursor)
}

// match one greedy date capture without adding unrequested word boundaries
fn capture(bytes: &[u8], start: usize) -> Option<(NumericDate, usize)> {
    let (month, slash) = digits(bytes, start, 2);
    // narrowing a digit run cannot recover a missing literal slash
    if slash == start || bytes.get(slash) != Some(&b'/') {
        return None;
    }
    let (day, mut end) = digits(bytes, slash + 1, 2);
    // both month and day need at least one digit
    if end == slash + 1 {
        return None;
    }
    let mut year = 0;
    // the slash and year are optional together, and a one-digit year is not consumed
    if bytes.get(end) == Some(&b'/') {
        let (explicit, suffix) = digits(bytes, end + 1, 4);
        if suffix - (end + 1) >= 2 {
            year = explicit;
            end = suffix;
        }
    }
    Some((
        NumericDate {
            month: month as u8,
            day: day as u8,
            year,
        },
        end,
    ))
}

// consume the exact ecmascript regex whitespace set after an ascii capture boundary
fn spaces(text: &str, start: usize) -> usize {
    text[start..]
        .char_indices()
        .find(|&(_, ch)| !ecma_space(ch))
        .map_or(text.len(), |(relative, _)| start + relative)
}

// recognize the two date captures at one possible unanchored start offset
fn range_at(text: &str, start: usize) -> Option<(NumericDate, NumericDate, usize)> {
    let bytes = text.as_bytes();
    let (left, next) = capture(bytes, start)?;
    let dash = spaces(text, next);
    // only a plain hyphen separates the captures in the existing pattern
    if bytes.get(dash) != Some(&b'-') {
        return None;
    }
    let (right, end) = capture(bytes, spaces(text, dash + 1))?;
    Some((left, right, end))
}

// preserve classification priority and inclusive local-calendar duration
fn classify(left: NumericDate, right: NumericDate, start_year: i32) -> Option<BreakRange> {
    let start = left.resolve(start_year)?;
    let end = right.resolve(start_year)?;
    // never count invalid or reversed calendar ranges
    if end < start {
        return None;
    }
    let duration = end.ordinal() - start.ordinal() + 1;
    let kind = match (start.month, end.month) {
        (12, _) | (_, 1) => Kind::Winter,
        (2, _) if duration <= 7 => Kind::MidWinter,
        (3 | 4, _) if duration <= 14 => Kind::Spring,
        _ => return None,
    };
    Some(BreakRange {
        source: Source::Ospi,
        kind,
        start,
        end,
    })
}

#[derive(Clone, Copy)]
struct Count {
    times: usize,
    first: usize,
}

// collect matches like global matchall and select the most common distinct range per kind
fn official(
    text: &str,
    start_year: i32,
    mut matches: usize,
    unique_ranges: usize,
) -> Result<Vec<BreakRange>, Error> {
    let mut counts = HashMap::<BreakRange, Count>::new();
    let mut first_kind = [usize::MAX; 3];
    let mut cursor = 0;
    // every candidate at a digit boundary is eligible, including inside longer digit runs
    while let Some(relative) = text.as_bytes()[cursor..]
        .iter()
        .position(u8::is_ascii_digit)
    {
        let at = cursor + relative;
        let Some((left, right, end)) = range_at(text, at) else {
            cursor = at + 1;
            continue;
        };
        // consume all syntactic matches even if the parsed dates will be rejected
        cursor = end;
        matches = matches.checked_sub(1).ok_or(Error::MatchLimit)?;
        let Some(range) = classify(left, right, start_year) else {
            continue;
        };
        // retain first distinct occurrence on repeated rows
        if let Some(count) = counts.get_mut(&range) {
            count.times += 1;
            continue;
        }
        let first = counts.len();
        if first == unique_ranges {
            return Err(Error::UniqueRangeLimit);
        }
        counts.try_reserve(1).map_err(|_| Error::Allocation)?;
        let slot = range.kind.slot();
        first_kind[slot] = first_kind[slot].min(first);
        counts.insert(range, Count { times: 1, first });
    }

    let mut best = [None::<(BreakRange, Count)>; 3];
    // counts are unordered here, so compare the original insertion ordinal on each tie
    for (range, count) in counts {
        let slot = &mut best[range.kind.slot()];
        if slot.is_none_or(|(_, prior)| {
            count.times > prior.times || (count.times == prior.times && count.first < prior.first)
        }) {
            *slot = Some((range, count));
        }
    }
    let mut selected = Vec::new();
    selected
        .try_reserve_exact(best.iter().flatten().count())
        .map_err(|_| Error::Allocation)?;
    // use kind insertion order for equal start dates, even when a later row wins
    selected.extend(best.into_iter().flatten().map(|(range, _)| range));
    selected.sort_unstable_by_key(|range| (range.start, first_kind[range.kind.slot()]));
    Ok(selected)
}

// generate the current three civil range defaults when no official range is recognized
fn generated(start_year: i32) -> Result<Vec<BreakRange>, Error> {
    let next = start_year + 1;
    let february_first = Date {
        year: next,
        month: 2,
        day: 1,
    };
    // ordinal zero is a monday, so the third monday is 15 to 21 february
    let day = 15 + ((7 - february_first.ordinal().rem_euclid(7)) % 7) as u8;
    let mut ranges = Vec::new();
    ranges.try_reserve_exact(3).map_err(|_| Error::Allocation)?;
    ranges.extend([
        BreakRange {
            start: Date {
                year: start_year,
                month: 12,
                day: 22,
            },
            end: Date {
                year: next,
                month: 1,
                day: 2,
            },
            kind: Kind::Winter,
            source: Source::Generated,
        },
        BreakRange {
            start: Date {
                year: next,
                month: 2,
                day,
            },
            end: Date {
                year: next,
                month: 2,
                day: day + 4,
            },
            kind: Kind::MidWinter,
            source: Source::Generated,
        },
        BreakRange {
            start: Date {
                year: next,
                month: 4,
                day: 6,
            },
            end: Date {
                year: next,
                month: 4,
                day: 10,
            },
            kind: Kind::Spring,
            source: Source::Generated,
        },
    ]);
    Ok(ranges)
}

// convert collected successful response bytes and select ranges without any external effects
pub fn plan_year(bytes: &[u8], start_year: i32, limits: Limits) -> Result<SchoolYear, Error> {
    // dates outside the representable complete school-year interval are not planned
    if !complete_year(start_year) {
        return Err(Error::InvalidYear);
    }
    // release owned utf-8 repair before scanning and counting formatted dates
    let text = {
        let html = ingress::decode(bytes, HtmlByteSource::FetchBodyText, limits.ingress)
            .map_err(Error::Ingress)?;
        formatter::format(&html, Mode::Collapse, limits.formatter).map_err(Error::Formatter)?
    };
    let ranges = official(&text, start_year, limits.matches, limits.unique_ranges)?;
    let official_count = ranges.len();
    // only a wholly empty result uses generated dates; do not fill individual absent kinds
    let ranges = if official_count == 0 {
        generated(start_year)?
    } else {
        ranges
    };
    Ok(SchoolYear {
        ranges,
        official_count,
    })
}

// expose the prerequisite shared by successful and unsuccessful status paths
pub fn complete_year(start_year: i32) -> bool {
    (MIN_COMPLETE_YEAR..=MAX_COMPLETE_YEAR).contains(&start_year)
}

// a non-successful HTTP status does not decode or inspect its response body
pub fn generated_year(start_year: i32) -> Result<SchoolYear, Error> {
    // keep the exact calendar admission used by the parsed selection path
    if !complete_year(start_year) {
        return Err(Error::InvalidYear);
    }
    Ok(SchoolYear {
        ranges: generated(start_year)?,
        official_count: 0,
    })
}

#[cfg(test)]
#[path = "ospi_school_breaks_tests.rs"]
mod tests;
