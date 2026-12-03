//! Replay independently computed timezone offsets and sports-window cases.

use ospi_school_window::{OffsetSource, Zone, Zoned};
use sports_schedule::{Action, Job, Key};
use sports_schedule_window::resolve;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 256 * 1024;
const MAX_INTERVALS: usize = 1_024;
const MAX_CASES: usize = 128;
const FIRST_MS: i64 = -157_766_400_000;
const LAST_MS: i64 = 2_082_758_400_000;
const ZONES: [&str; 3] = [
    "America/Los_Angeles",
    "America/New_York",
    "Pacific/Kiritimati",
];
type ReplayResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy)]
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
    // resolve a named instant from one exact half-open fixture interval
    fn offset_seconds(&self, zone: &str, instant_ms: i64) -> Option<i32> {
        let intervals = self.intervals.get(zone)?;
        let index = intervals.partition_point(|interval| interval.start_ms <= instant_ms);
        let interval = index
            .checked_sub(1)
            .and_then(|index| intervals.get(index))?;
        (instant_ms < interval.end_ms).then_some(interval.offset_seconds)
    }
}

// parse one canonical signed decimal spelling
fn signed<T>(field: &str, description: &'static str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    let value = field.parse::<T>().map_err(|_| description)?;
    // reject aliases such as leading zeroes and explicit plus signs
    if field != value.to_string() {
        return Err(description.into());
    }
    Ok(value)
}

// admit only the three zones backed by the independent offset section
fn named_zone(field: &str) -> bool {
    ZONES.contains(&field)
}

// parse one named zone or canonical fixed-offset spelling
fn zone(field: &str) -> ReplayResult<Zone<'_>> {
    // fixed offsets use a marker outside the named-zone vocabulary
    if let Some(seconds) = field.strip_prefix('#') {
        let seconds = signed::<i32>(seconds, "invalid fixed offset")?;
        if !(-86_400..=86_400).contains(&seconds) || seconds % 60 != 0 {
            return Err("fixed offset exceeds timezone or precision bound".into());
        }
        return Ok(Zone::FixedSeconds(seconds));
    }
    if !named_zone(field) {
        return Err("unknown named zone".into());
    }
    Ok(Zone::Named(field))
}

// parse one optional instant-zone pair without partial absence
fn optional_zoned<'a>(millis: &'a str, zone_name: &'a str) -> ReplayResult<Option<Zoned<'a>>> {
    // two dashes are the only absent representation
    if millis == "-" && zone_name == "-" {
        return Ok(None);
    }
    if millis == "-" || zone_name == "-" {
        return Err("partial zoned instant".into());
    }
    Ok(Some(Zoned {
        millis: signed(millis, "invalid zoned instant")?,
        zone: zone(zone_name)?,
    }))
}

// insert one interval while proving ordered complete zone coverage
fn insert_interval<'a>(
    fixture: &mut Fixture<'a>,
    zone_name: &'a str,
    interval: Interval,
) -> ReplayResult<()> {
    // bound retained rows and exclude undeclared zone blocks
    if !named_zone(zone_name) || fixture.count == MAX_INTERVALS {
        return Err("unknown zone or excessive offset rows".into());
    }
    if interval.start_ms.rem_euclid(1_000) != 0
        || interval.end_ms.rem_euclid(1_000) != 0
        || interval.start_ms >= interval.end_ms
        || !(-86_400..=86_400).contains(&interval.offset_seconds)
    {
        return Err("invalid offset interval".into());
    }
    let intervals = fixture.intervals.entry(zone_name).or_default();
    // each zone starts at the exact retained fixture boundary
    if intervals.is_empty() && interval.start_ms != FIRST_MS {
        return Err("offset fixture starts outside pinned boundary".into());
    }
    // later rows must represent a real contiguous transition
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

// parse the complete offset header through the exact cases marker
fn fixture<'a>(records: &mut impl Iterator<Item = &'a str>) -> ReplayResult<Fixture<'a>> {
    let mut fixture = Fixture::default();
    let mut expected_zone = 0usize;
    let mut saw_marker = false;
    // consume exactly one ordered block per declared zone
    for record in records.by_ref() {
        let fields: Vec<_> = record.split('\t').collect();
        if fields.as_slice() == ["CASES"] {
            saw_marker = true;
            break;
        }
        let ["OFFSET", zone_name, start, end, offset] = fields.as_slice() else {
            return Err("invalid offset framing".into());
        };
        if expected_zone >= ZONES.len() || *zone_name != ZONES[expected_zone] {
            return Err("offset zones are out of order".into());
        }
        let interval = Interval {
            start_ms: signed(start, "invalid offset start")?,
            end_ms: signed(end, "invalid offset end")?,
            offset_seconds: signed(offset, "invalid zone offset")?,
        };
        insert_interval(&mut fixture, zone_name, interval)?;
        // the pinned end closes only the current zone block
        if interval.end_ms == LAST_MS {
            expected_zone += 1;
        } else if interval.end_ms > LAST_MS {
            return Err("offset fixture exceeds pinned boundary".into());
        }
    }
    // every zone must cover the same complete retained interval
    if !saw_marker || expected_zone != ZONES.len() {
        return Err("incomplete offset fixture".into());
    }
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

// validate one bounded fixture identity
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

// compare one resolved sports window and the first derived provider request
fn window(fields: &[&str], offsets: &Fixture<'_>) -> ReplayResult<()> {
    let [
        "window",
        case_label,
        now_ms,
        from_ms,
        from_zone,
        to_ms,
        to_zone,
        expected_from_ms,
        expected_from_year,
        expected_from_date,
        expected_to_ms,
        expected_to_year,
        expected_to_date,
        expected_url,
    ] = fields
    else {
        return Err("invalid window record".into());
    };
    let prepared = resolve(
        offsets,
        signed(now_ms, "invalid window clock")?,
        optional_zoned(from_ms, from_zone)?,
        optional_zoned(to_ms, to_zone)?,
    )
    .map_err(|_| format!("{case_label}: window resolution failed"))?;
    let actual = prepared.window();
    // compare all resolved values before testing a downstream use
    if actual.from_ms != signed(expected_from_ms, "invalid expected start")?
        || actual.from_year != signed(expected_from_year, "invalid expected start year")?
        || actual.from_date != *expected_from_date
        || actual.to_ms != signed(expected_to_ms, "invalid expected end")?
        || actual.to_year != signed(expected_to_year, "invalid expected end year")?
        || actual.to_date != *expected_to_date
    {
        return Err(format!("{case_label}: window projection differs").into());
    }
    let mut job = Job::new(actual, 64);
    let Action::Request { key, url, accept } = job.poll() else {
        return Err(format!("{case_label}: missing initial MLB request").into());
    };
    // the resolved date strings must flow unchanged into URLSearchParams order
    if key != Key::Mlb || accept != "application/json" || url != *expected_url {
        return Err(format!("{case_label}: initial MLB request differs").into());
    }
    Ok(())
}

// replay a strictly framed offset header and nonempty case corpus
fn replay(input: &str) -> ReplayResult<usize> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    if body.ends_with('\n') {
        return Err("empty trailing record".into());
    }
    let mut records = body.split('\n');
    let offsets = fixture(&mut records)?;
    let mut labels = HashSet::new();
    let mut count = 0usize;
    // every remaining record is one self-contained comparison case
    for record in records {
        let fields: Vec<_> = record.split('\t').collect();
        let Some(case_label) = fields.get(1).copied() else {
            return Err("invalid case record".into());
        };
        if count == MAX_CASES || !label(case_label) || !labels.insert(case_label) {
            return Err("invalid, duplicate, or excessive case label".into());
        }
        window(&fields, &offsets)?;
        count += 1;
    }
    // an empty matrix cannot establish the default or explicit boundary
    if count == 0 {
        return Err("empty sports-window witness".into());
    }
    Ok(count)
}

// read one bounded UTF-8 witness before replaying it
fn run() -> ReplayResult<usize> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| "witness read failed")?;
    if input.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    replay(std::str::from_utf8(&input).map_err(|_| "witness is not UTF-8")?)
}

// print only aggregate synthetic coverage after an exact comparison
fn main() -> ExitCode {
    match run() {
        Ok(count) => {
            println!("matched {count} sports schedule windows and MLB URLs");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sports-window replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // build the minimum complete offset header without involving a candidate
    fn offsets() -> String {
        ZONES
            .iter()
            .map(|zone_name| format!("OFFSET\t{zone_name}\t{FIRST_MS}\t{LAST_MS}\t0\n"))
            .collect::<String>()
            + "CASES\n"
    }

    #[test]
    // reject a discontinuity before the candidate can consume its offsets
    fn rejects_offset_gap() {
        let mut input = offsets();
        input = input.replacen(&FIRST_MS.to_string(), "0", 1);
        input
            .push_str("window\tcase\t0\t-\t-\t-\t-\t0\t1970\t1970-01-01\t0\t1970\t1970-01-01\tx\n");
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "offset fixture starts outside pinned boundary"
        );
    }

    #[test]
    // reject partial explicit endpoints before resolving the window
    fn rejects_partial_endpoint() {
        let mut input = offsets();
        input.push_str(
            "window\tpartial\t0\t-\t#0\t-\t-\t0\t1970\t1970-01-01\t0\t1970\t1970-01-01\tx\n",
        );
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "partial zoned instant"
        );
    }

    #[test]
    // reject duplicate labels before they alias coverage evidence
    fn rejects_duplicate_label() {
        let mut input = offsets();
        let record = concat!(
            "window\tsame\t0\t-\t-\t-\t-\t-2678400000\t1969\t1969-12-01",
            "\t31536000000\t1971\t1971-01-01",
            "\thttps://statsapi.mlb.com/api/v1/schedule?endDate=1971-01-01",
            "&sportId=1&startDate=1969-12-01&teamId=136\n"
        );
        input.push_str(record);
        input.push_str(record);
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "invalid, duplicate, or excessive case label"
        );
    }

    #[test]
    // reject a provider URL not derived from the resolved endpoint dates
    fn rejects_mutated_url() {
        let mut input = offsets();
        input.push_str(concat!(
            "window\turl\t0\t-\t-\t-\t-\t-2678400000\t1969\t1969-12-01",
            "\t31536000000\t1971\t1971-01-01",
            "\thttps://statsapi.mlb.com/api/v1/schedule?endDate=1971-01-01",
            "&sportId=1&startDate=1969-12-02&teamId=136\n"
        ));
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "url: initial MLB request differs"
        );
    }
}
