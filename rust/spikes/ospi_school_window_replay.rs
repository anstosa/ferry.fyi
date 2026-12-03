//! Replay independently computed timezone and school-window witnesses.

use ospi_school_breaks::Date;
use ospi_school_job::PacificCalendar;
use ospi_school_window::{Calendar, OffsetSource, Zone, Zoned};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 256 * 1024;
const MAX_INTERVALS: usize = 1_024;
const MAX_CASES: usize = 128;
const MAX_YEARS: usize = 128;
const FIRST_MS: i64 = -157_766_400_000;
const LAST_MS: i64 = 2_082_758_400_000;
const ZONES: [&str; 3] = [
    "America/Los_Angeles",
    "America/New_York",
    "Pacific/Kiritimati",
];
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Interval {
    start_ms: i64,
    end_ms: i64,
    offset_seconds: i32,
}

#[derive(Default)]
struct Fixture<'a> {
    intervals: BTreeMap<&'a str, Vec<Interval>>,
    count: usize,
}

impl OffsetSource for Fixture<'_> {
    // resolve only a named instant covered by one exact fixture interval
    fn offset_seconds(&self, zone: &str, instant_ms: i64) -> Option<i32> {
        let intervals = self.intervals.get(zone)?;
        let index = intervals.partition_point(|interval| interval.start_ms <= instant_ms);
        let interval = index
            .checked_sub(1)
            .and_then(|index| intervals.get(index))?;
        // preserve half-open interval ends at every transition
        (instant_ms < interval.end_ms).then_some(interval.offset_seconds)
    }
}

#[derive(Default, Debug, Eq, PartialEq)]
struct Counts {
    windows: usize,
    shifts: usize,
    days: usize,
}

// parse a signed decimal only when its spelling is canonical
fn signed<T>(field: &str, description: &'static str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    let value = field.parse::<T>().map_err(|_| description)?;
    // reject signs and leading zeroes that alias another row
    if field != value.to_string() {
        return Err(description.into());
    }
    Ok(value)
}

// validate one bounded inert case identity
fn label(field: &str) -> bool {
    !field.is_empty()
        && field.len() <= 64
        && field
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && field
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

// validate one proleptic gregorian date independently of the candidate
fn date(year: i32, month: u8, day: u8) -> ReplayResult<Date> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u8::from(leap),
        _ => return Err("invalid calendar date".into()),
    };
    // reject rollover spellings rather than normalizing them
    if !(1..=last).contains(&day) {
        return Err("invalid calendar date".into());
    }
    Ok(Date { year, month, day })
}

// admit only the three independent named-zone projections
fn named_zone(field: &str) -> bool {
    ZONES.contains(&field)
}

// parse a named zone or one canonical fixed-offset spelling
fn zone(field: &str) -> ReplayResult<Zone<'_>> {
    // fixed offsets use a leading marker outside the named-zone vocabulary
    if let Some(seconds) = field.strip_prefix('#') {
        let seconds = signed::<i32>(seconds, "invalid fixed offset")?;
        // timezone offsets are bounded more tightly than an arbitrary duration
        if !(-86_400..=86_400).contains(&seconds) || seconds % 60 != 0 {
            return Err("fixed offset exceeds timezone or precision bound".into());
        }
        return Ok(Zone::FixedSeconds(seconds));
    }
    // named rows must be backed by the independent fixture section
    if !named_zone(field) {
        return Err("unknown named zone".into());
    }
    Ok(Zone::Named(field))
}

// parse a nullable instant-zone pair without permitting partial nulls
fn optional_zoned<'a>(millis: &'a str, zone_name: &'a str) -> ReplayResult<Option<Zoned<'a>>> {
    // a dash in both fields is the sole absent spelling
    if millis == "-" && zone_name == "-" {
        return Ok(None);
    }
    // reject a half-specified pair before parsing either payload
    if millis == "-" || zone_name == "-" {
        return Err("partial zoned instant".into());
    }
    Ok(Some(Zoned {
        millis: signed(millis, "invalid zoned instant")?,
        zone: zone(zone_name)?,
    }))
}

// parse an exact sorted distinct list of selected school-year starts
fn years(field: &str) -> ReplayResult<Vec<i32>> {
    // a dash is the sole empty-list spelling
    if field == "-" {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    // retain input order so the candidate projection can be compared exactly
    for component in field.split(',') {
        let year = signed(component, "invalid school-year list")?;
        // selection is sorted distinct and bounded before another allocation
        if result.last().is_some_and(|prior| *prior >= year) || result.len() == MAX_YEARS {
            return Err("invalid or excessive school-year list".into());
        }
        result.push(year);
    }
    Ok(result)
}

// insert one ordered interval while preserving exact coverage invariants
fn insert_interval<'a>(
    fixture: &mut Fixture<'a>,
    zone_name: &'a str,
    interval: Interval,
) -> ReplayResult<()> {
    // reject undeclared zones and the global retained-row cap
    if !named_zone(zone_name) || fixture.count == MAX_INTERVALS {
        return Err("unknown zone or excessive offset rows".into());
    }
    // reject subsecond transitions, empty spans and implausible offsets
    if interval.start_ms.rem_euclid(1000) != 0
        || interval.end_ms.rem_euclid(1000) != 0
        || interval.start_ms >= interval.end_ms
        || !(-86_400..=86_400).contains(&interval.offset_seconds)
    {
        return Err("invalid offset interval".into());
    }
    let intervals = fixture.intervals.entry(zone_name).or_default();
    // every zone starts at the same pinned fixture boundary
    if intervals.is_empty() && interval.start_ms != FIRST_MS {
        return Err("offset fixture starts outside pinned boundary".into());
    }
    // later rows must be contiguous transitions and cannot retain one offset
    if let Some(previous) = intervals.last()
        && (previous.end_ms != interval.start_ms
            || previous.offset_seconds == interval.offset_seconds)
    {
        return Err("noncontiguous or redundant offset interval".into());
    }
    intervals.push(interval);
    fixture.count += 1;
    Ok(())
}

// parse the complete independent offset section through its cases marker
fn fixture<'a>(records: &mut impl Iterator<Item = &'a str>) -> ReplayResult<Fixture<'a>> {
    let mut fixture = Fixture::default();
    let mut saw_marker = false;
    let mut expected_zone = 0usize;
    // offset rows are one ordered header section terminated by the marker
    for record in records.by_ref() {
        let fields: Vec<_> = record.split('\t').collect();
        // stop only on the exact singleton marker
        if fields.as_slice() == ["CASES"] {
            saw_marker = true;
            break;
        }
        let ["OFFSET", zone_name, start, end, offset] = fields.as_slice() else {
            return Err("invalid offset framing".into());
        };
        // zone blocks occur exactly once and in the documented fixture order
        if expected_zone >= ZONES.len() || *zone_name != ZONES[expected_zone] {
            return Err("offset zones are out of order".into());
        }
        let interval = Interval {
            start_ms: signed(start, "invalid offset start")?,
            end_ms: signed(end, "invalid offset end")?,
            offset_seconds: signed(offset, "invalid zone offset")?,
        };
        insert_interval(&mut fixture, zone_name, interval)?;
        // a pinned end closes the current zone and advances the order
        if interval.end_ms == LAST_MS {
            expected_zone += 1;
        } else if interval.end_ms > LAST_MS {
            return Err("offset fixture exceeds pinned boundary".into());
        }
    }
    // all three zones must cover the same exact bounded interval
    if !saw_marker || expected_zone != ZONES.len() {
        return Err("incomplete offset fixture".into());
    }
    // the final-row checks above imply coverage, but retain an explicit drift check
    if ZONES.iter().any(|zone_name| {
        fixture
            .intervals
            .get(zone_name)
            .and_then(|intervals| intervals.last())
            .is_none_or(|interval| interval.end_ms != LAST_MS)
    }) {
        return Err("offset fixture coverage drifted".into());
    }
    Ok(fixture)
}

// compare one complete default-or-explicit window projection
fn window(fields: &[&str], fixture: &Fixture<'_>) -> ReplayResult<()> {
    let [
        "WINDOW",
        label,
        now_ms,
        from_ms,
        from_zone,
        to_ms,
        to_zone,
        expected_from_ms,
        expected_to_ms,
        expected_years,
    ] = fields
    else {
        return Err("invalid window record".into());
    };
    let calendar = Calendar::new(fixture, signed(now_ms, "invalid window clock")?)
        .map_err(|_| format!("{label}: calendar construction failed"))?;
    let expected_years = years(expected_years)?;
    let actual = calendar
        .resolve(
            optional_zoned(from_ms, from_zone)?,
            optional_zoned(to_ms, to_zone)?,
            MAX_YEARS,
        )
        .map_err(|_| format!("{label}: window resolution failed"))?;
    // compare the exact public window and ordered year projection
    if actual.window.from_ms != signed(expected_from_ms, "invalid expected window start")?
        || actual.window.to_ms != signed(expected_to_ms, "invalid expected window end")?
        || actual.years != expected_years
    {
        return Err(format!("{label}: window projection differs").into());
    }
    Ok(())
}

// compare one complete calendar-year shift projection
fn shift(fields: &[&str], fixture: &Fixture<'_>) -> ReplayResult<()> {
    let ["SHIFT", label, input_ms, zone_name, delta, expected_ms] = fields else {
        return Err("invalid shift record".into());
    };
    let input_ms = signed(input_ms, "invalid shift instant")?;
    let calendar = Calendar::new(fixture, input_ms)
        .map_err(|_| format!("{label}: calendar construction failed"))?;
    let actual = calendar
        .shift_years(
            Zoned {
                millis: input_ms,
                zone: zone(zone_name)?,
            },
            signed(delta, "invalid year delta")?,
        )
        .map_err(|_| format!("{label}: year shift failed"))?;
    // compare one exact epoch-millisecond result
    if actual != signed(expected_ms, "invalid expected shift")? {
        return Err(format!("{label}: shifted instant differs").into());
    }
    Ok(())
}

// compare one exact Pacific local-day projection
fn day(fields: &[&str], fixture: &Fixture<'_>) -> ReplayResult<()> {
    let ["DAY", label, now_ms, year, month, day, start_ms, end_ms] = fields else {
        return Err("invalid day record".into());
    };
    let calendar = Calendar::new(fixture, signed(now_ms, "invalid day clock")?)
        .map_err(|_| format!("{label}: calendar construction failed"))?;
    let date = date(
        signed(year, "invalid day year")?,
        signed(month, "invalid day month")?,
        signed(day, "invalid day number")?,
    )?;
    let actual = calendar
        .day(date)
        .ok_or_else(|| format!("{label}: Pacific day resolution failed"))?;
    // compare the inclusive day bounds consumed by the school job
    if actual.start_ms != signed(start_ms, "invalid expected day start")?
        || actual.end_ms != signed(end_ms, "invalid expected day end")?
    {
        return Err(format!("{label}: Pacific day differs").into());
    }
    Ok(())
}

// parse and replay one strictly framed offset plus multi-case witness
fn replay(input: &str) -> ReplayResult<Counts> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    // an extra newline would create an illegal empty trailing record
    if body.ends_with('\n') {
        return Err("empty trailing record".into());
    }
    let mut records = body.split('\n');
    let fixture = fixture(&mut records)?;
    let mut labels = HashSet::new();
    let mut counts = Counts::default();
    // each remaining record is one self-contained comparison case
    for record in records {
        let fields: Vec<_> = record.split('\t').collect();
        let Some(case_label) = fields.get(1).copied() else {
            return Err("invalid case record".into());
        };
        let total = counts.windows + counts.shifts + counts.days;
        // case identities are globally unique and corpus size is bounded
        if total == MAX_CASES || !label(case_label) || !labels.insert(case_label) {
            return Err("invalid, duplicate, or excessive case label".into());
        }
        // dispatch only the three closed witness row kinds
        match fields.first().copied() {
            Some("WINDOW") => {
                window(&fields, &fixture)?;
                counts.windows += 1;
            }
            Some("SHIFT") => {
                shift(&fields, &fixture)?;
                counts.shifts += 1;
            }
            Some("DAY") => {
                day(&fields, &fixture)?;
                counts.days += 1;
            }
            _ => return Err("unknown case record".into()),
        }
    }
    // each behavior family needs independent positive evidence
    if counts.windows == 0 || counts.shifts == 0 || counts.days == 0 {
        return Err("incomplete school-window witness".into());
    }
    Ok(counts)
}

// read capped UTF-8 framing and return aggregate comparison counts only
fn run() -> ReplayResult<Counts> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| "witness read failed")?;
    // the overflow byte distinguishes complete evidence from a truncated prefix
    if input.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    replay(std::str::from_utf8(&input).map_err(|_| "witness is not UTF-8")?)
}

// retain a distinct nonzero status for malformed evidence or mismatches
fn main() -> ExitCode {
    // no failure path prints fixture rows, instants, zones or expected years
    match run() {
        Ok(counts) => {
            println!(
                "matched {} OSPI school windows, {} year shifts and {} Pacific days",
                counts.windows, counts.shifts, counts.days
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // build one complete minimal fixture without involving the candidate
    fn complete_fixture() -> Fixture<'static> {
        let mut fixture = Fixture::default();
        // insert one full interval per pinned zone
        for zone_name in ZONES {
            insert_interval(
                &mut fixture,
                zone_name,
                Interval {
                    start_ms: FIRST_MS,
                    end_ms: LAST_MS,
                    offset_seconds: 0,
                },
            )
            .unwrap();
        }
        fixture
    }

    #[test]
    // exact lookup observes both half-open boundaries
    fn offset_lookup_is_half_open() {
        let fixture = complete_fixture();
        assert_eq!(
            fixture.offset_seconds("America/Los_Angeles", FIRST_MS),
            Some(0)
        );
        assert_eq!(
            fixture.offset_seconds("America/Los_Angeles", LAST_MS - 1),
            Some(0)
        );
        assert_eq!(fixture.offset_seconds("America/Los_Angeles", LAST_MS), None);
    }

    #[test]
    // aliases are rejected before they can alter replay semantics
    fn canonical_fields_reject_aliases() {
        assert!(signed::<i64>("01", "bad").is_err());
        assert!(signed::<i64>("+1", "bad").is_err());
        assert!(!label("Upper"));
        assert!(optional_zoned("-", "America/Los_Angeles").is_err());
        assert!(zone("#1").is_err());
        assert!(zone("#60").is_ok());
    }

    #[test]
    // interval insertion rejects gaps and redundant adjacent rows
    fn interval_sequence_requires_real_transitions() {
        let mut fixture = Fixture::default();
        insert_interval(
            &mut fixture,
            ZONES[0],
            Interval {
                start_ms: FIRST_MS,
                end_ms: 0,
                offset_seconds: -28_800,
            },
        )
        .unwrap();
        assert!(
            insert_interval(
                &mut fixture,
                ZONES[0],
                Interval {
                    start_ms: 1_000,
                    end_ms: LAST_MS,
                    offset_seconds: -25_200,
                },
            )
            .is_err()
        );
        assert!(
            insert_interval(
                &mut fixture,
                ZONES[0],
                Interval {
                    start_ms: 0,
                    end_ms: LAST_MS,
                    offset_seconds: -28_800,
                },
            )
            .is_err()
        );
    }
}
