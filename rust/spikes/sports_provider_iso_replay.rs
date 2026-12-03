//! Replay pinned Luxon ISO inputs against the Rust provider-date decoder.

use ospi_school_window::{OffsetSource, Zone};
use sports_provider_iso::{Error as DecodeError, Lookup, decode};
use sports_schedule::Start;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 256 * 1024;
const MAX_INTERVALS: usize = 1_024;
const MAX_CASES: usize = 256;
const MAX_INPUT_BYTES: usize = 4 * 1024;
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
    // resolve one instant from its complete half-open timezone interval
    fn offset_seconds(&self, zone: &str, instant_ms: i64) -> Option<i32> {
        let intervals = self.intervals.get(zone)?;
        let index = intervals.partition_point(|interval| interval.start_ms <= instant_ms);
        let interval = index
            .checked_sub(1)
            .and_then(|index| intervals.get(index))?;
        (instant_ms < interval.end_ms).then_some(interval.offset_seconds)
    }
}

impl Lookup for Fixture<'_> {
    // classify only names declared by the witness adapter contract
    fn named_zone<'a>(&self, name: &'a str) -> Result<Option<Zone<'a>>, DecodeError> {
        match name {
            "America/Los_Angeles" | "America/New_York" | "Pacific/Kiritimati" => {
                Ok(Some(Zone::Named(name)))
            }
            "UTC" => Ok(Some(Zone::FixedSeconds(0))),
            "Mars/Olympus" => Ok(None),
            _ => Err(DecodeError::UnknownZone),
        }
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

// admit only offset blocks backed by pinned timezone files
fn named_zone(field: &str) -> bool {
    ZONES.contains(&field)
}

// insert one interval while proving ordered complete zone coverage
fn insert_interval<'a>(
    fixture: &mut Fixture<'a>,
    zone_name: &'a str,
    interval: Interval,
) -> ReplayResult<()> {
    // bound retained intervals before allocating a new row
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
    // each declared zone must begin at the pinned retained boundary
    if intervals.is_empty() && interval.start_ms != FIRST_MS {
        return Err("offset fixture starts outside pinned boundary".into());
    }
    // subsequent rows must represent real contiguous transitions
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

// parse the exact independent offset prefix through the cases marker
fn fixture<'a>(records: &mut impl Iterator<Item = &'a str>) -> ReplayResult<Fixture<'a>> {
    let mut fixture = Fixture::default();
    let mut expected_zone = 0usize;
    let mut saw_marker = false;
    // consume exactly one complete ordered block per declared timezone
    for record in records.by_ref() {
        let fields: Vec<_> = record.split('\t').collect();
        // end the independent offset section at one exact marker
        if fields.as_slice() == ["CASES"] {
            saw_marker = true;
            break;
        }
        let ["OFFSET", zone_name, start, end, offset] = fields.as_slice() else {
            return Err("invalid offset framing".into());
        };
        // keep the three timezone blocks in their pinned order
        if expected_zone >= ZONES.len() || *zone_name != ZONES[expected_zone] {
            return Err("offset zones are out of order".into());
        }
        let interval = Interval {
            start_ms: signed(start, "invalid offset start")?,
            end_ms: signed(end, "invalid offset end")?,
            offset_seconds: signed(offset, "invalid zone offset")?,
        };
        insert_interval(&mut fixture, zone_name, interval)?;
        // the retained final instant closes only the current zone block
        if interval.end_ms == LAST_MS {
            expected_zone += 1;
        } else if interval.end_ms > LAST_MS {
            return Err("offset fixture exceeds pinned boundary".into());
        }
    }
    // reject a truncated or partially covered timezone fixture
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

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> ReplayResult<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid input encoding".into()),
    }
}

// decode one bounded canonical UTF-8 provider date
fn text(field: &str) -> ReplayResult<String> {
    // reject odd or oversized encodings before allocating the decoded input
    if field.len() > MAX_INPUT_BYTES * 2 || !field.len().is_multiple_of(2) {
        return Err("invalid or excessive input encoding".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<ReplayResult<Vec<_>>>()?;
    Ok(String::from_utf8(bytes).map_err(|_| "invalid input UTF-8")?)
}

// validate one bounded inert case name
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

// compare one exact Luxon ISO result without exposing its input on failure
fn iso(fields: &[&str], offsets: &Fixture<'_>) -> ReplayResult<()> {
    let ["iso", case_label, now_ms, encoded, expected] = fields else {
        return Err("invalid ISO record".into());
    };
    let input = text(encoded)?;
    let actual = decode(offsets, signed(now_ms, "invalid ISO clock")?, &input)
        .map_err(|_| format!("{case_label}: decoder error"))?;
    // invalid Luxon values are a normal typed provider value, not a fixture error
    match (actual, *expected) {
        (Start::Invalid, "invalid") => Ok(()),
        (Start::Millis(actual), expected)
            if actual == signed::<i64>(expected, "invalid expected instant")? =>
        {
            Ok(())
        }
        _ => Err(format!("{case_label}: ISO result differs").into()),
    }
}

// replay one strict offset header followed by a nonempty ISO corpus
fn replay(input: &str) -> ReplayResult<usize> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    // prohibit an empty record before the required final terminator
    if body.ends_with('\n') {
        return Err("empty trailing record".into());
    }
    let mut records = body.split('\n');
    let offsets = fixture(&mut records)?;
    let mut labels = HashSet::new();
    let mut count = 0usize;
    // every remaining row is one self-contained date comparison
    for record in records {
        let fields: Vec<_> = record.split('\t').collect();
        let Some(case_label) = fields.get(1).copied() else {
            return Err("invalid case record".into());
        };
        // enforce one bounded identity per replay case
        if count == MAX_CASES || !label(case_label) || !labels.insert(case_label) {
            return Err("invalid, duplicate, or excessive case label".into());
        }
        iso(&fields, &offsets)?;
        count += 1;
    }
    // an empty witness cannot establish provider-date behavior
    if count == 0 {
        return Err("empty ISO witness".into());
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
    // distinguish a complete maximum-size input from a truncated overflow
    if input.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    replay(std::str::from_utf8(&input).map_err(|_| "witness is not UTF-8")?)
}

// print only aggregate synthetic coverage after an exact comparison
fn main() -> ExitCode {
    match run() {
        Ok(count) => {
            println!("matched {count} sports provider ISO inputs");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sports ISO replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // construct the minimum complete offset prefix without candidate behavior
    fn offsets() -> String {
        ZONES
            .iter()
            .map(|zone_name| format!("OFFSET\t{zone_name}\t{FIRST_MS}\t{LAST_MS}\t0\n"))
            .collect::<String>()
            + "CASES\n"
    }

    #[test]
    // reject a discontinuity before it can alter a named-zone result
    fn rejects_offset_gap() {
        let mut input = offsets().replacen(&FIRST_MS.to_string(), "0", 1);
        input.push_str("iso\tcase\t0\t5a\t0\n");
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "offset fixture starts outside pinned boundary"
        );
    }

    #[test]
    // reject malformed hexadecimal before invoking the date decoder
    fn rejects_input_alias() {
        let mut input = offsets();
        input.push_str("iso\thex\t0\t4G\tinvalid\n");
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "invalid input encoding"
        );
    }

    #[test]
    // reject duplicate labels before they alias coverage evidence
    fn rejects_duplicate_label() {
        let mut input = offsets();
        input.push_str("iso\tsame\t0\t6e6f742d69736f\tinvalid\n");
        input.push_str("iso\tsame\t0\t6e6f742d69736f\tinvalid\n");
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "invalid, duplicate, or excessive case label"
        );
    }

    #[test]
    // reject a mutated expected instant against a fixed-offset input
    fn rejects_mutated_result() {
        let mut input = offsets();
        input.push_str("iso\tmutated\t0\t313937302d30312d30315430303a30303a30305a\t1\n");
        assert_eq!(
            replay(&input).unwrap_err().to_string(),
            "mutated: ISO result differs"
        );
    }
}
