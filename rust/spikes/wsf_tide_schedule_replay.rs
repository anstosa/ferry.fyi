//! Replay bounded WSF tide service-day filters and cancellation merge plans.

use ospi_school_window::OffsetSource;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;
use wsf_tide_schedule::{Origin, Sailing, filter, plan_merge, route_allowed};

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 65_536;
const MAX_CASES: usize = 512;
const MAX_ROWS_PER_CASE: usize = 4_096;
const MAX_TOTAL_ROWS: usize = 32_768;
const MAX_TEXT_BYTES: usize = 4_096;
const EXPECTED_INTERVALS: usize = 289;
const FIRST_MS: i64 = -157_766_400_000;
const LAST_MS: i64 = 2_082_758_400_000;
const ZONES: [&str; 3] = [
    "America/Los_Angeles",
    "America/New_York",
    "Pacific/Kiritimati",
];

type ReplayResult<T> = Result<T, String>;

#[derive(Clone, Copy)]
struct Interval {
    start_ms: i64,
    end_ms: i64,
    offset_seconds: i32,
}

#[derive(Default)]
struct OffsetFixture<'a> {
    intervals: BTreeMap<&'a str, Vec<Interval>>,
    count: usize,
}

impl OffsetSource for OffsetFixture<'_> {
    // resolve an instant only from one retained half-open interval
    fn offset_seconds(&self, zone: &str, instant_ms: i64) -> Option<i32> {
        let intervals = self.intervals.get(zone)?;
        let index = intervals.partition_point(|interval| interval.start_ms <= instant_ms);
        let interval = index
            .checked_sub(1)
            .and_then(|index| intervals.get(index))?;
        (instant_ms < interval.end_ms).then_some(interval.offset_seconds)
    }
}

struct Cursor<'a> {
    records: Vec<&'a str>,
    next: usize,
}

impl<'a> Cursor<'a> {
    // consume one complete physical record and retain its line number
    fn fields(&mut self) -> ReplayResult<(usize, Vec<&'a str>)> {
        let record = self
            .records
            .get(self.next)
            .copied()
            .ok_or_else(|| "truncated witness".to_owned())?;
        let line = self.next + 1;
        self.next += 1;
        Ok((line, record.split('\t').collect()))
    }

    // report whether all framed records have been consumed
    fn exhausted(&self) -> bool {
        self.next == self.records.len()
    }
}

struct OwnedSailing {
    departure_id: String,
    arrival_id: String,
    epoch_seconds: i64,
}

struct FilterCase {
    name: String,
    date: String,
    departure_id: String,
    arrival_id: String,
    rows: Vec<OwnedSailing>,
    expected_fetches: Option<usize>,
    expected_kept: Vec<usize>,
}

struct ExpectedOperation {
    cancellation: usize,
    inserts: bool,
}

#[derive(Clone, Copy)]
enum ExpectedOrigin {
    Existing(usize),
    Synthetic(usize),
}

struct ExpectedSlot {
    origin: ExpectedOrigin,
    last_cancellation: Option<usize>,
}

struct MergeCase {
    name: String,
    slots: Vec<f64>,
    cancellations: Vec<f64>,
    operations: Vec<ExpectedOperation>,
    results: Vec<ExpectedSlot>,
    assertions_started: bool,
}

enum Case {
    Filter(FilterCase),
    Merge(MergeCase),
}

#[derive(Default)]
struct Counts {
    filters: usize,
    fetched: usize,
    kept: usize,
    merges: usize,
    input_slots: usize,
    output_slots: usize,
    cancellations: usize,
}

// attach a bounded line number without reflecting witness contents
fn at(line: usize, message: &str) -> String {
    format!("line {line}: {message}")
}

// parse one canonical signed decimal spelling
fn signed<T>(line: usize, field: &str, message: &str) -> ReplayResult<T>
where
    T: std::str::FromStr + ToString,
{
    let value = field.parse::<T>().map_err(|_| at(line, message))?;
    // reject aliases such as leading zeroes and explicit plus signs
    if field != value.to_string() {
        return Err(at(line, message));
    }
    Ok(value)
}

// parse one canonical unsigned decimal spelling
fn unsigned(line: usize, field: &str, message: &str) -> ReplayResult<usize> {
    // admit decimal digits only before integer conversion
    if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(at(line, message));
    }
    signed(line, field, message)
}

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// decode one bounded canonical lowercase hexadecimal utf8 field
fn text(line: usize, field: &str) -> ReplayResult<String> {
    let hex = field.as_bytes();
    // bound every decoded allocation and reject incomplete byte pairs
    if hex.len() > MAX_TEXT_BYTES * 2 || !hex.len().is_multiple_of(2) {
        return Err(at(line, "invalid hexadecimal field length"));
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    // reject uppercase or non-hexadecimal evidence instead of normalizing it
    for pair in hex.chunks_exact(2) {
        let high = nibble(pair[0]).ok_or_else(|| at(line, "invalid lowercase hex"))?;
        let low = nibble(pair[1]).ok_or_else(|| at(line, "invalid lowercase hex"))?;
        bytes.push(high << 4 | low);
    }
    String::from_utf8(bytes).map_err(|_| at(line, "hexadecimal field is not utf8"))
}

// decode one exact binary64 bit pattern
fn binary64(line: usize, field: &str) -> ReplayResult<f64> {
    // all values including nan retain their exact oracle bits
    if field.len() != 16 || !field.bytes().all(|byte| nibble(byte).is_some()) {
        return Err(at(line, "invalid binary64 field"));
    }
    let bits = u64::from_str_radix(field, 16).map_err(|_| at(line, "invalid binary64 field"))?;
    Ok(f64::from_bits(bits))
}

// validate one unique bounded diagnostic case label
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

// admit only offset zones emitted by the pinned independent generator
fn named_zone(zone: &str) -> bool {
    ZONES.contains(&zone)
}

// insert one interval while proving complete ordered coverage
fn insert_interval<'a>(
    fixture: &mut OffsetFixture<'a>,
    zone: &'a str,
    interval: Interval,
) -> ReplayResult<()> {
    // reject unknown zones and any row beyond the exact generated count
    if !named_zone(zone) || fixture.count == EXPECTED_INTERVALS {
        return Err("unknown zone or excessive offset rows".into());
    }
    // retain only whole-second, ordered, timezone-sized intervals
    if interval.start_ms.rem_euclid(1_000) != 0
        || interval.end_ms.rem_euclid(1_000) != 0
        || interval.start_ms >= interval.end_ms
        || !(-86_400..=86_400).contains(&interval.offset_seconds)
    {
        return Err("invalid offset interval".into());
    }
    let intervals = fixture.intervals.entry(zone).or_default();
    // every zone must start at the pinned fixture boundary
    if intervals.is_empty() && interval.start_ms != FIRST_MS {
        return Err("offset fixture starts outside pinned boundary".into());
    }
    // later rows must be contiguous real transitions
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

// consume the exact independent offset prefix through its cases marker
fn offsets<'a>(cursor: &mut Cursor<'a>) -> ReplayResult<OffsetFixture<'a>> {
    let mut fixture = OffsetFixture::default();
    let mut expected_zone = 0usize;
    let mut saw_marker = false;
    // accept one ordered complete block for each emitted timezone
    while !cursor.exhausted() {
        let (line, fields) = cursor.fields()?;
        // the exact marker ends timezone evidence
        if fields.as_slice() == ["CASES"] {
            saw_marker = true;
            break;
        }
        let ["OFFSET", zone, start, end, seconds] = fields.as_slice() else {
            return Err(at(line, "invalid offset framing"));
        };
        // preserve the generator's exact zone block order
        if expected_zone >= ZONES.len() || *zone != ZONES[expected_zone] {
            return Err(at(line, "offset zones are out of order"));
        }
        let interval = Interval {
            start_ms: signed(line, start, "invalid offset start")?,
            end_ms: signed(line, end, "invalid offset end")?,
            offset_seconds: signed(line, seconds, "invalid zone offset")?,
        };
        insert_interval(&mut fixture, zone, interval).map_err(|error| at(line, &error))?;
        // only the pinned end closes the active zone block
        if interval.end_ms == LAST_MS {
            expected_zone += 1;
        } else if interval.end_ms > LAST_MS {
            return Err(at(line, "offset fixture exceeds pinned boundary"));
        }
    }
    // reject truncated, extra, or partially covered timezone evidence
    if !saw_marker || expected_zone != ZONES.len() || fixture.count != EXPECTED_INTERVALS {
        return Err("incomplete offset fixture".into());
    }
    // prove every named lookup has the same complete retained tail
    if ZONES.iter().any(|zone| {
        fixture
            .intervals
            .get(zone)
            .and_then(|intervals| intervals.last())
            .is_none_or(|interval| interval.end_ms != LAST_MS)
    }) {
        return Err("offset fixture coverage drifted".into());
    }
    Ok(fixture)
}

// parse one exact comma-separated retained-index vector
fn kept_indices(line: usize, field: &str) -> ReplayResult<Vec<usize>> {
    // a dash is the only empty-vector spelling
    if field == "-" {
        return Ok(Vec::new());
    }
    let parts: Vec<_> = field.split(',').collect();
    // empty components cannot alias a retained index
    if parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
        return Err(at(line, "invalid retained index list"));
    }
    let mut kept = Vec::with_capacity(parts.len());
    // preserve oracle order while rejecting aliases and duplicates
    for part in parts {
        let index = unsigned(line, part, "invalid retained index")?;
        // one source row can be retained at most once
        if kept.contains(&index) {
            return Err(at(line, "duplicate retained index"));
        }
        kept.push(index);
    }
    Ok(kept)
}

// open one service-day filter case
fn open_filter(line: usize, fields: &[&str]) -> ReplayResult<Case> {
    let ["F", name, date, departure, arrival] = fields else {
        return Err(at(line, "invalid filter record"));
    };
    // labels remain bounded diagnostic identities only
    if !valid_name(name) {
        return Err(at(line, "invalid filter label"));
    }
    Ok(Case::Filter(FilterCase {
        name: (*name).to_owned(),
        date: text(line, date)?,
        departure_id: text(line, departure)?,
        arrival_id: text(line, arrival)?,
        rows: Vec::new(),
        expected_fetches: None,
        expected_kept: Vec::new(),
    }))
}

// open one cancellation merge case
fn open_merge(line: usize, fields: &[&str]) -> ReplayResult<Case> {
    let ["M", name] = fields else {
        return Err(at(line, "invalid merge record"));
    };
    // labels remain bounded diagnostic identities only
    if !valid_name(name) {
        return Err(at(line, "invalid merge label"));
    }
    Ok(Case::Merge(MergeCase {
        name: (*name).to_owned(),
        slots: Vec::new(),
        cancellations: Vec::new(),
        operations: Vec::new(),
        results: Vec::new(),
        assertions_started: false,
    }))
}

// append one fetched sailing before the filter assertion
fn append_sailing(case: &mut FilterCase, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["T", departure, arrival, epoch] = fields else {
        return Err(at(line, "invalid sailing record"));
    };
    // one filter case cannot bypass the candidate row bound
    if case.expected_fetches.is_some() || case.rows.len() == MAX_ROWS_PER_CASE {
        return Err(at(line, "sailing after assertion or excessive sailings"));
    }
    case.rows.push(OwnedSailing {
        departure_id: text(line, departure)?,
        arrival_id: text(line, arrival)?,
        epoch_seconds: signed(line, epoch, "invalid sailing epoch")?,
    });
    Ok(())
}

// retain the one exact Node filter observation
fn append_query(case: &mut FilterCase, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["Q", fetches, kept] = fields else {
        return Err(at(line, "invalid filter result record"));
    };
    // each filter case has exactly one terminal observation
    if case.expected_fetches.is_some() {
        return Err(at(line, "duplicate filter result"));
    }
    let fetches = unsigned(line, fetches, "invalid fetch count")?;
    // this API performs either no request or exactly one request
    if fetches > 1 {
        return Err(at(line, "invalid fetch count"));
    }
    let kept = kept_indices(line, kept)?;
    // all retained indices must name one fetched input row
    if kept.iter().any(|index| *index >= case.rows.len()) {
        return Err(at(line, "retained index is out of range"));
    }
    case.expected_fetches = Some(fetches);
    case.expected_kept = kept;
    Ok(())
}

// append one merge input before any oracle result rows
fn append_merge_input(
    case: &mut MergeCase,
    line: usize,
    fields: &[&str],
    cancellation: bool,
) -> ReplayResult<()> {
    let expected = if cancellation { "C" } else { "S" };
    let [kind, value] = fields else {
        return Err(at(line, "invalid merge input record"));
    };
    // preserve record identity and freeze input once assertions start
    if *kind != expected || case.assertions_started {
        return Err(at(line, "invalid or late merge input"));
    }
    let target = if cancellation {
        &mut case.cancellations
    } else {
        &mut case.slots
    };
    // each input collection has an independent candidate bound
    if target.len() == MAX_ROWS_PER_CASE {
        return Err(at(line, "excessive merge inputs"));
    }
    target.push(binary64(line, value)?);
    Ok(())
}

// append one expected merge invocation in its observed order
fn append_operation(case: &mut MergeCase, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["O", cancellation, operation] = fields else {
        return Err(at(line, "invalid merge operation record"));
    };
    case.assertions_started = true;
    // operations precede results and retain the exact cancellation sequence
    if !case.results.is_empty()
        || case.operations.len() >= case.cancellations.len()
        || unsigned(line, cancellation, "invalid cancellation index")? != case.operations.len()
    {
        return Err(at(line, "invalid merge operation sequence"));
    }
    let inserts = match *operation {
        "insert" => true,
        "update" => false,
        _ => return Err(at(line, "invalid merge operation")),
    };
    case.operations.push(ExpectedOperation {
        cancellation: case.operations.len(),
        inserts,
    });
    Ok(())
}

// append one expected final map slot in sorted output order
fn append_slot(case: &mut MergeCase, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["R", kind, index, last] = fields else {
        return Err(at(line, "invalid merge result record"));
    };
    case.assertions_started = true;
    // the final map cannot exceed the combined bounded inputs
    if case.results.len() == MAX_ROWS_PER_CASE * 2 {
        return Err(at(line, "excessive merge results"));
    }
    let index = unsigned(line, index, "invalid slot origin index")?;
    let origin = match *kind {
        "existing" => ExpectedOrigin::Existing(index),
        "synthetic" => ExpectedOrigin::Synthetic(index),
        _ => return Err(at(line, "invalid slot origin")),
    };
    let last_cancellation = if *last == "-" {
        None
    } else {
        Some(unsigned(line, last, "invalid last cancellation index")?)
    };
    case.results.push(ExpectedSlot {
        origin,
        last_cancellation,
    });
    Ok(())
}

// close one filter case by invoking the candidate on owned replay inputs
fn close_filter(
    case: FilterCase,
    offsets: &OffsetFixture<'_>,
    counts: &mut Counts,
) -> ReplayResult<()> {
    let expected_fetches = case
        .expected_fetches
        .ok_or_else(|| format!("{}: missing filter result", case.name))?;
    let rows: Vec<_> = case
        .rows
        .iter()
        .map(|row| Sailing {
            departure_id: &row.departure_id,
            arrival_id: &row.arrival_id,
            epoch_seconds: row.epoch_seconds,
        })
        .collect();
    let actual_fetches = usize::from(route_allowed(&case.departure_id, &case.arrival_id));
    // route gating is observable independently of retained rows
    if actual_fetches != expected_fetches {
        return Err(format!("{}: fetch count differs", case.name));
    }
    let actual = filter(
        offsets,
        &case.date,
        &case.departure_id,
        &case.arrival_id,
        &rows,
        MAX_ROWS_PER_CASE,
    )
    .map_err(|_| format!("{}: service-day filter failed", case.name))?;
    // exact retained source indices prove both membership and order
    if actual != case.expected_kept {
        return Err(format!("{}: retained sailing indices differ", case.name));
    }
    counts.filters += 1;
    counts.fetched += actual_fetches;
    counts.kept += actual.len();
    Ok(())
}

// compare one public candidate origin without importing oracle state
fn same_origin(expected: ExpectedOrigin, actual: Origin) -> bool {
    match (expected, actual) {
        (ExpectedOrigin::Existing(expected), Origin::Existing(actual))
        | (ExpectedOrigin::Synthetic(expected), Origin::Synthetic(actual)) => expected == actual,
        (ExpectedOrigin::Existing(_), Origin::Synthetic(_))
        | (ExpectedOrigin::Synthetic(_), Origin::Existing(_)) => false,
    }
}

// close one merge case by invoking the candidate after the oracle is drained
fn close_merge(case: MergeCase, counts: &mut Counts) -> ReplayResult<()> {
    let input_count = case
        .slots
        .len()
        .checked_add(case.cancellations.len())
        .ok_or_else(|| format!("{}: excessive merge inputs", case.name))?;
    // the candidate limit counts all merge inputs, including duplicates
    if input_count > MAX_ROWS_PER_CASE {
        return Err(format!("{}: excessive merge inputs", case.name));
    }
    // every input cancellation must have one observable invocation record
    if case.operations.len() != case.cancellations.len() {
        return Err(format!("{}: merge operation count differs", case.name));
    }
    // oracle provenance must point into the corresponding input collections
    if case.results.iter().any(|slot| {
        let origin_valid = match slot.origin {
            ExpectedOrigin::Existing(index) => index < case.slots.len(),
            ExpectedOrigin::Synthetic(index) => index < case.cancellations.len(),
        };
        !origin_valid
            || slot
                .last_cancellation
                .is_some_and(|index| index >= case.cancellations.len())
    }) {
        return Err(format!("{}: invalid merged slot provenance", case.name));
    }
    let actual = plan_merge(&case.slots, &case.cancellations, MAX_ROWS_PER_CASE)
        .map_err(|_| format!("{}: merge plan failed", case.name))?;
    // compare operation cardinality before inspecting its exact prefix
    if actual.operations.len() != case.operations.len() {
        return Err(format!("{}: merge operation count differs", case.name));
    }
    // preserve one operation per cancellation in invocation order
    for (index, (expected, actual)) in case.operations.iter().zip(&actual.operations).enumerate() {
        if expected.cancellation != actual.cancellation || expected.inserts != actual.inserts {
            return Err(format!("{}: merge operation {} differs", case.name, index));
        }
    }
    // compare final slot cardinality before inspecting its exact prefix
    if actual.slots.len() != case.results.len() {
        return Err(format!("{}: merged slot count differs", case.name));
    }
    // preserve stable numeric map order and all retained provenance
    for (index, (expected, actual)) in case.results.iter().zip(&actual.slots).enumerate() {
        if !same_origin(expected.origin, actual.origin)
            || expected.last_cancellation != actual.last_cancellation
        {
            return Err(format!("{}: merged slot {} differs", case.name, index));
        }
    }
    counts.merges += 1;
    counts.input_slots += case.slots.len();
    counts.output_slots += actual.slots.len();
    counts.cancellations += case.cancellations.len();
    Ok(())
}

// close one exactly typed active case
fn close_case(case: Case, offsets: &OffsetFixture<'_>, counts: &mut Counts) -> ReplayResult<()> {
    match case {
        Case::Filter(case) => close_filter(case, offsets, counts),
        Case::Merge(case) => close_merge(case, counts),
    }
}

// parse a strict newline-delimited cursor before allocating case state
fn cursor(input: &str) -> ReplayResult<Cursor<'_>> {
    let body = input
        .strip_suffix('\n')
        .ok_or_else(|| "missing final terminator".to_owned())?;
    let records: Vec<_> = body.split('\n').collect();
    // reject empty, carriage-return, or excessive physical records
    if body.is_empty()
        || records.len() > MAX_WITNESS_LINES
        || records
            .iter()
            .any(|record| record.is_empty() || record.contains('\r'))
    {
        return Err("invalid or excessive witness records".into());
    }
    Ok(Cursor { records, next: 0 })
}

// replay the offset prefix and every complete schedule case
fn replay(input: &str) -> ReplayResult<Counts> {
    let mut cursor = cursor(input)?;
    let offsets = offsets(&mut cursor)?;
    let mut counts = Counts::default();
    let mut total_rows = 0usize;
    let mut names = HashSet::new();
    let mut active: Option<Case> = None;
    // consume every strict record without accepting mixed or trailing state
    while !cursor.exhausted() {
        let (line, fields) = cursor.fields()?;
        let kind = fields
            .first()
            .copied()
            .ok_or_else(|| at(line, "missing record kind"))?;
        match kind {
            "F" | "M" => {
                // cases cannot nest or bypass aggregate ceilings
                if active.is_some() || counts.filters + counts.merges == MAX_CASES {
                    return Err(at(line, "nested or excessive case"));
                }
                let opened = if kind == "F" {
                    open_filter(line, &fields)?
                } else {
                    open_merge(line, &fields)?
                };
                let name = match &opened {
                    Case::Filter(case) => &case.name,
                    Case::Merge(case) => &case.name,
                };
                // duplicate labels cannot alias coverage evidence
                if !names.insert(name.clone()) {
                    return Err(at(line, "duplicate case label"));
                }
                active = Some(opened);
            }
            "T" => {
                let Some(Case::Filter(case)) = active.as_mut() else {
                    return Err(at(line, "sailing outside filter case"));
                };
                append_sailing(case, line, &fields)?;
                total_rows += 1;
            }
            "Q" => {
                let Some(Case::Filter(case)) = active.as_mut() else {
                    return Err(at(line, "filter result outside filter case"));
                };
                append_query(case, line, &fields)?;
            }
            "S" | "C" => {
                let Some(Case::Merge(case)) = active.as_mut() else {
                    return Err(at(line, "merge input outside merge case"));
                };
                append_merge_input(case, line, &fields, kind == "C")?;
                total_rows += 1;
            }
            "O" => {
                let Some(Case::Merge(case)) = active.as_mut() else {
                    return Err(at(line, "operation outside merge case"));
                };
                append_operation(case, line, &fields)?;
                total_rows += 1;
            }
            "R" => {
                let Some(Case::Merge(case)) = active.as_mut() else {
                    return Err(at(line, "result outside merge case"));
                };
                append_slot(case, line, &fields)?;
                total_rows += 1;
            }
            "Z" => {
                // the terminator contains no hidden suffix fields
                if fields.as_slice() != ["Z"] {
                    return Err(at(line, "invalid case terminator"));
                }
                let closed = active
                    .take()
                    .ok_or_else(|| at(line, "terminator outside case"))?;
                close_case(closed, &offsets, &mut counts)?;
            }
            _ => return Err(at(line, "unknown record kind")),
        }
        // aggregate retained work cannot reset at case boundaries
        if total_rows > MAX_TOTAL_ROWS {
            return Err(at(line, "excessive aggregate case rows"));
        }
    }
    // a complete corpus has no unterminated or empty case set
    if active.is_some() || counts.filters + counts.merges == 0 {
        return Err("unterminated or empty tide schedule witness".into());
    }
    Ok(counts)
}

// read one bounded utf8 tape before parsing any fixture records
fn input() -> ReplayResult<String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "witness read failed".to_owned())?;
    // distinguish a complete maximum-sized witness from a truncated overflow
    if bytes.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    String::from_utf8(bytes).map_err(|_| "witness is not utf8".to_owned())
}

// print only aggregate synthetic coverage after an exact comparison
fn main() -> ExitCode {
    match input().and_then(|input| replay(&input)) {
        Ok(counts) => {
            println!(
                "matched {} WSF tide service filters, {} fetches, {} kept sailings, {} merge plans, {} input slots, {} output slots and {} cancellations",
                counts.filters,
                counts.fetched,
                counts.kept,
                counts.merges,
                counts.input_slots,
                counts.output_slots,
                counts.cancellations
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("WSF tide schedule replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // reject framing aliases while retaining exact binary64 payload bits
    fn parses_strict_scalar_fields() {
        assert_eq!(text(1, "61").unwrap(), "a");
        assert!(text(1, "6A").is_err());
        assert_eq!(binary64(1, "8000000000000000").unwrap().to_bits(), 1 << 63);
        assert!(binary64(1, "nan").is_err());
        assert!(unsigned(1, "01", "bad").is_err());
    }

    #[test]
    // reject gaps before any candidate timezone lookup can observe them
    fn rejects_offset_gap() {
        let mut fixture = OffsetFixture::default();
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
    }
}
