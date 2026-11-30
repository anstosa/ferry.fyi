//! Replay bounded slot projections against independently observed WSF tide merges.

use ospi_school_window::{OffsetSource, Zone};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;
use wsf_tide_schedule::Origin;
use wsf_tide_slot::{Cancellation, Input, Route, Vessel, VesselChoice, project};

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 65_536;
const MAX_CASES: usize = 512;
const MAX_ROWS_PER_CASE: usize = 4_096;
const MAX_TOTAL_ROWS: usize = 65_536;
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

struct OwnedVessel {
    id: String,
    name: String,
    vehicle_capacity: f64,
}

struct OwnedRoute {
    terminal_ids: Vec<String>,
    crossing_minutes: Option<f64>,
}

struct OwnedCancellation {
    time: f64,
    departure_id: String,
    arrival_id: String,
    vessel_id: Option<String>,
    vessel_name: Option<String>,
    position: Option<f64>,
}

enum ExpectedVessel {
    Registry(usize),
    Synthetic {
        id: String,
        name: String,
        abbreviation: String,
    },
}

struct ExpectedAction {
    cancellation: usize,
    vessel: ExpectedVessel,
    capacity: f64,
    departure_id: String,
    arrival_id: String,
    time: f64,
}

#[derive(Clone, Copy)]
enum ExpectedOrigin {
    Existing(usize),
    Synthetic(usize),
}

#[derive(Clone, Copy)]
enum ExpectedFloat {
    Bits(u64),
    Nan,
}

struct ExpectedInsert {
    arrival_time: Option<f64>,
    has_passed: bool,
    mate_id: String,
    position: Option<ExpectedFloat>,
    wuid: [u8; 9],
}

struct ExpectedSlot {
    origin: ExpectedOrigin,
    last_cancellation: Option<usize>,
    metadata: Option<ExpectedInsert>,
}

struct Case {
    name: String,
    zone: Zone<'static>,
    now_ms: i64,
    terminal_id: String,
    mate_id: String,
    vessels: Vec<OwnedVessel>,
    routes: Vec<OwnedRoute>,
    slots: Vec<f64>,
    cancellations: Vec<OwnedCancellation>,
    actions: Vec<ExpectedAction>,
    results: Vec<ExpectedSlot>,
    assertions_started: bool,
}

#[derive(Default)]
struct Counts {
    cases: usize,
    vessels: usize,
    routes: usize,
    input_slots: usize,
    cancellations: usize,
    actions: usize,
    output_slots: usize,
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

// decode the dash sentinel without conflating it with an empty string
fn optional_text(line: usize, field: &str) -> ReplayResult<Option<String>> {
    // a dash is the only absent representation
    if field == "-" {
        return Ok(None);
    }
    text(line, field).map(Some)
}

// decode one exact binary64 bit pattern
fn binary64(line: usize, field: &str) -> ReplayResult<f64> {
    // retain exact bits rather than parsing a lossy decimal spelling
    if field.len() != 16 || !field.bytes().all(|byte| nibble(byte).is_some()) {
        return Err(at(line, "invalid binary64 field"));
    }
    let bits = u64::from_str_radix(field, 16).map_err(|_| at(line, "invalid binary64 field"))?;
    Ok(f64::from_bits(bits))
}

// decode an optional exact float or the explicit nan comparison category
fn optional_float(line: usize, field: &str) -> ReplayResult<Option<ExpectedFloat>> {
    match field {
        "-" => Ok(None),
        "nan" => Ok(Some(ExpectedFloat::Nan)),
        _ => {
            let value = binary64(line, field)?;
            // nan has one explicit category spelling on this wire
            if value.is_nan() {
                return Err(at(line, "nan position must use category spelling"));
            }
            Ok(Some(ExpectedFloat::Bits(value.to_bits())))
        }
    }
}

// compare a retained binary64 value without normalizing zero or infinity
fn same_float(expected: f64, actual: f64) -> bool {
    expected.to_bits() == actual.to_bits()
}

// compare one optional output float while treating javascript nan as one category
fn same_optional_float(expected: Option<ExpectedFloat>, actual: Option<f64>) -> bool {
    match (expected, actual) {
        (None, None) => true,
        (Some(ExpectedFloat::Nan), Some(actual)) => actual.is_nan(),
        (Some(ExpectedFloat::Bits(expected)), Some(actual)) => expected == actual.to_bits(),
        (None, Some(_)) | (Some(_), None) => false,
    }
}

// compare two optional finite output fields with exact binary64 identity
fn same_optional_bits(expected: Option<f64>, actual: Option<f64>) -> bool {
    match (expected, actual) {
        (None, None) => true,
        (Some(expected), Some(actual)) => same_float(expected, actual),
        (None, Some(_)) | (Some(_), None) => false,
    }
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

// map one case zone label without retaining an untrusted lifetime
fn case_zone(line: usize, field: &str) -> ReplayResult<Zone<'static>> {
    match field {
        "UTC" => Ok(Zone::FixedSeconds(0)),
        "America/Los_Angeles" => Ok(Zone::Named(ZONES[0])),
        "America/New_York" => Ok(Zone::Named(ZONES[1])),
        "Pacific/Kiritimati" => Ok(Zone::Named(ZONES[2])),
        _ => Err(at(line, "unknown case zone")),
    }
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

// open one slot projection case
fn open_case(line: usize, fields: &[&str]) -> ReplayResult<Case> {
    let ["D", name, zone, now_ms, terminal_id, mate_id] = fields else {
        return Err(at(line, "invalid case record"));
    };
    // labels remain bounded diagnostic identities only
    if !valid_name(name) {
        return Err(at(line, "invalid case label"));
    }
    Ok(Case {
        name: (*name).to_owned(),
        zone: case_zone(line, zone)?,
        now_ms: signed(line, now_ms, "invalid current instant")?,
        terminal_id: text(line, terminal_id)?,
        mate_id: text(line, mate_id)?,
        vessels: Vec::new(),
        routes: Vec::new(),
        slots: Vec::new(),
        cancellations: Vec::new(),
        actions: Vec::new(),
        results: Vec::new(),
        assertions_started: false,
    })
}

// require case inputs to precede every expected projection row
fn require_input_phase(case: &Case, line: usize) -> ReplayResult<()> {
    // result rows freeze all candidate inputs
    if case.assertions_started {
        return Err(at(line, "input record after result row"));
    }
    Ok(())
}

// append one registry vessel in values enumeration order
fn append_vessel(case: &mut Case, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["V", id, name, capacity] = fields else {
        return Err(at(line, "invalid vessel record"));
    };
    require_input_phase(case, line)?;
    // prevent one case from bypassing the per-collection bound
    if case.vessels.len() == MAX_ROWS_PER_CASE {
        return Err(at(line, "excessive vessels"));
    }
    case.vessels.push(OwnedVessel {
        id: text(line, id)?,
        name: text(line, name)?,
        vehicle_capacity: binary64(line, capacity)?,
    });
    Ok(())
}

// decode one route terminal list with a distinct empty-list sentinel
fn terminal_ids(line: usize, field: &str) -> ReplayResult<Vec<String>> {
    // a dash is the only zero-terminal representation
    if field == "-" {
        return Ok(Vec::new());
    }
    let parts: Vec<_> = field.split(',').collect();
    // each retained component may be an intentional empty string
    if parts.len() > MAX_ROWS_PER_CASE {
        return Err(at(line, "excessive route terminals"));
    }
    parts.into_iter().map(|part| text(line, part)).collect()
}

// append one route candidate in values enumeration order
fn append_route(case: &mut Case, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["G", terminals, minutes] = fields else {
        return Err(at(line, "invalid route record"));
    };
    require_input_phase(case, line)?;
    // prevent one case from bypassing the per-collection bound
    if case.routes.len() == MAX_ROWS_PER_CASE {
        return Err(at(line, "excessive routes"));
    }
    case.routes.push(OwnedRoute {
        terminal_ids: terminal_ids(line, terminals)?,
        crossing_minutes: if *minutes == "-" {
            None
        } else {
            Some(binary64(line, minutes)?)
        },
    });
    Ok(())
}

// append one existing slot timestamp
fn append_slot_input(case: &mut Case, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["S", time] = fields else {
        return Err(at(line, "invalid slot input record"));
    };
    require_input_phase(case, line)?;
    // prevent one case from bypassing the per-collection bound
    if case.slots.len() == MAX_ROWS_PER_CASE {
        return Err(at(line, "excessive input slots"));
    }
    case.slots.push(binary64(line, time)?);
    Ok(())
}

// append one cancellation candidate in observed input order
fn append_cancellation(case: &mut Case, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let [
        "C",
        time,
        departure,
        arrival,
        vessel_id,
        vessel_name,
        position,
    ] = fields
    else {
        return Err(at(line, "invalid cancellation record"));
    };
    require_input_phase(case, line)?;
    // prevent one case from bypassing the per-collection bound
    if case.cancellations.len() == MAX_ROWS_PER_CASE {
        return Err(at(line, "excessive cancellations"));
    }
    let position = optional_float(line, position)?;
    let position = match position {
        None => None,
        Some(ExpectedFloat::Bits(bits)) => Some(f64::from_bits(bits)),
        Some(ExpectedFloat::Nan) => Some(f64::NAN),
    };
    case.cancellations.push(OwnedCancellation {
        time: binary64(line, time)?,
        departure_id: text(line, departure)?,
        arrival_id: text(line, arrival)?,
        vessel_id: optional_text(line, vessel_id)?,
        vessel_name: optional_text(line, vessel_name)?,
        position,
    });
    Ok(())
}

// append one expected cancellation effect in exact invocation order
fn append_action(case: &mut Case, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let [
        "A",
        index,
        kind,
        identity,
        name,
        abbreviation,
        capacity,
        departure,
        arrival,
        time,
    ] = fields
    else {
        return Err(at(line, "invalid action record"));
    };
    case.assertions_started = true;
    let index = unsigned(line, index, "invalid action index")?;
    // actions must remain a complete sequential cancellation prefix
    if index != case.actions.len() || index >= case.cancellations.len() {
        return Err(at(line, "invalid action sequence"));
    }
    let vessel = match *kind {
        "registry" => {
            // registry rows have no duplicated string payload
            if *name != "-" || *abbreviation != "-" {
                return Err(at(line, "invalid registry action vessel"));
            }
            ExpectedVessel::Registry(unsigned(line, identity, "invalid registry index")?)
        }
        "synthetic" => ExpectedVessel::Synthetic {
            id: text(line, identity)?,
            name: text(line, name)?,
            abbreviation: text(line, abbreviation)?,
        },
        _ => return Err(at(line, "invalid action vessel kind")),
    };
    case.actions.push(ExpectedAction {
        cancellation: index,
        vessel,
        capacity: binary64(line, capacity)?,
        departure_id: text(line, departure)?,
        arrival_id: text(line, arrival)?,
        time: binary64(line, time)?,
    });
    Ok(())
}

// decode one exact nine-byte weekly identifier
fn wuid(line: usize, field: &str) -> ReplayResult<[u8; 9]> {
    let value = text(line, field)?;
    let bytes: [u8; 9] = value
        .as_bytes()
        .try_into()
        .map_err(|_| at(line, "invalid weekly identifier length"))?;
    // the installed luxon build emits the literal unrecognized ccc token
    if &bytes[..4] != b"CCC-"
        || bytes[6] != b'-'
        || !bytes[4..6].iter().all(u8::is_ascii_digit)
        || !bytes[7..9].iter().all(u8::is_ascii_digit)
        || &bytes[4..6] > b"23"
        || &bytes[7..9] > b"59"
    {
        return Err(at(line, "invalid weekly identifier"));
    }
    Ok(bytes)
}

// append one expected final slot in sorted map order
fn append_result(case: &mut Case, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let [
        "R",
        kind,
        initial,
        last,
        arrival,
        passed,
        mate,
        position,
        weekly,
    ] = fields
    else {
        return Err(at(line, "invalid result record"));
    };
    case.assertions_started = true;
    // the final map cannot exceed all admitted merge inputs
    if case.results.len() == MAX_ROWS_PER_CASE * 2 {
        return Err(at(line, "excessive result slots"));
    }
    let initial = unsigned(line, initial, "invalid slot origin index")?;
    let origin = match *kind {
        "existing" => ExpectedOrigin::Existing(initial),
        "synthetic" => ExpectedOrigin::Synthetic(initial),
        _ => return Err(at(line, "invalid slot origin")),
    };
    let last_cancellation = if *last == "-" {
        None
    } else {
        Some(unsigned(line, last, "invalid last cancellation index")?)
    };
    let metadata = match origin {
        ExpectedOrigin::Existing(_) => {
            // existing slots never carry replayed synthetic metadata
            if [*arrival, *passed, *mate, *position, *weekly]
                .iter()
                .any(|field| *field != "-")
            {
                return Err(at(line, "existing slot has synthetic metadata"));
            }
            None
        }
        ExpectedOrigin::Synthetic(_) => {
            let has_passed = match *passed {
                "0" => false,
                "1" => true,
                _ => return Err(at(line, "invalid passed flag")),
            };
            Some(ExpectedInsert {
                arrival_time: if *arrival == "-" {
                    None
                } else {
                    Some(binary64(line, arrival)?)
                },
                has_passed,
                mate_id: text(line, mate)?,
                position: optional_float(line, position)?,
                wuid: wuid(line, weekly)?,
            })
        }
    };
    case.results.push(ExpectedSlot {
        origin,
        last_cancellation,
        metadata,
    });
    Ok(())
}

// compare one public candidate vessel choice without importing oracle objects
fn same_vessel(expected: &ExpectedVessel, actual: &VesselChoice<'_>) -> bool {
    match (expected, actual) {
        (ExpectedVessel::Registry(expected), VesselChoice::Registry(actual)) => expected == actual,
        (
            ExpectedVessel::Synthetic {
                id: expected_id,
                name: expected_name,
                abbreviation: expected_abbreviation,
            },
            VesselChoice::Synthetic {
                id: actual_id,
                name: actual_name,
                abbreviation: actual_abbreviation,
            },
        ) => {
            expected_id == actual_id
                && expected_name == actual_name
                && expected_abbreviation == actual_abbreviation
        }
        (ExpectedVessel::Registry(_), VesselChoice::Synthetic { .. })
        | (ExpectedVessel::Synthetic { .. }, VesselChoice::Registry(_)) => false,
    }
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

// close one case by invoking the candidate after all expected rows are retained
fn close_case(case: Case, offsets: &OffsetFixture<'_>, counts: &mut Counts) -> ReplayResult<()> {
    // every cancellation must expose one ordered build action
    if case.actions.len() != case.cancellations.len() {
        return Err(format!("{}: action count differs", case.name));
    }
    // oracle identities must point into their corresponding input collections
    if case.actions.iter().any(|action| match &action.vessel {
        ExpectedVessel::Registry(index) => *index >= case.vessels.len(),
        ExpectedVessel::Synthetic { .. } => false,
    }) || case.results.iter().any(|slot| {
        let origin_invalid = match slot.origin {
            ExpectedOrigin::Existing(index) => index >= case.slots.len(),
            ExpectedOrigin::Synthetic(index) => index >= case.cancellations.len(),
        };
        origin_invalid
            || slot
                .last_cancellation
                .is_some_and(|index| index >= case.cancellations.len())
    }) {
        return Err(format!("{}: invalid output provenance", case.name));
    }
    let vessels: Vec<_> = case
        .vessels
        .iter()
        .map(|vessel| Vessel {
            id: &vessel.id,
            name: &vessel.name,
            vehicle_capacity: vessel.vehicle_capacity,
        })
        .collect();
    let route_terminals: Vec<Vec<_>> = case
        .routes
        .iter()
        .map(|route| route.terminal_ids.iter().map(String::as_str).collect())
        .collect();
    let routes: Vec<_> = case
        .routes
        .iter()
        .zip(&route_terminals)
        .map(|(route, terminal_ids)| Route {
            terminal_ids,
            crossing_minutes: route.crossing_minutes,
        })
        .collect();
    let cancellations: Vec<_> = case
        .cancellations
        .iter()
        .map(|cancellation| Cancellation {
            time: cancellation.time,
            departure_id: &cancellation.departure_id,
            arrival_id: &cancellation.arrival_id,
            vessel_id: cancellation.vessel_id.as_deref(),
            vessel_name: cancellation.vessel_name.as_deref(),
            position: cancellation.position,
        })
        .collect();
    let input_count = vessels
        .len()
        .checked_add(routes.len())
        .and_then(|count| count.checked_add(case.slots.len()))
        .and_then(|count| count.checked_add(cancellations.len()))
        .and_then(|count| {
            route_terminals
                .iter()
                .try_fold(count, |count, terminals| count.checked_add(terminals.len()))
        })
        .ok_or_else(|| format!("{}: excessive candidate inputs", case.name))?;
    // the candidate limit accounts for every supplied input collection
    if input_count > MAX_ROWS_PER_CASE {
        return Err(format!("{}: excessive candidate inputs", case.name));
    }
    let actual = project(
        Input {
            zone: case.zone,
            terminal_id: &case.terminal_id,
            mate_id: &case.mate_id,
            vessels: &vessels,
            routes: &routes,
            slots: &case.slots,
            cancellations: &cancellations,
        },
        offsets,
        || case.now_ms,
        MAX_ROWS_PER_CASE,
    )
    .map_err(|_| format!("{}: slot projection failed", case.name))?;
    // compare action cardinality before inspecting its exact prefix
    if actual.actions.len() != case.actions.len() {
        return Err(format!("{}: action count differs", case.name));
    }
    // preserve every cancellation effect and cancelled crossing field
    for (index, (expected, actual)) in case.actions.iter().zip(&actual.actions).enumerate() {
        if expected.cancellation != actual.cancellation
            || !same_vessel(&expected.vessel, &actual.vessel)
            || !same_float(expected.capacity, actual.crossing.total_capacity)
            || expected.departure_id != actual.crossing.departure_id
            || expected.arrival_id != actual.crossing.arrival_id
            || !same_float(expected.time, actual.crossing.time)
            || actual.crossing.departure_delta != 0
            || actual.crossing.drive_up_capacity != 0
            || actual.crossing.has_drive_up
            || actual.crossing.has_reservations
            || !actual.crossing.is_cancelled
            || actual.crossing.reservable_capacity != 0
            || actual.reason != "tidal"
        {
            return Err(format!("{}: action {} differs", case.name, index));
        }
    }
    // compare final slot cardinality before inspecting its exact prefix
    if actual.slots.len() != case.results.len() {
        return Err(format!("{}: slot count differs", case.name));
    }
    // preserve sorted provenance and every synthetic insertion field
    for (index, (expected, actual)) in case.results.iter().zip(&actual.slots).enumerate() {
        let metadata_matches = match (&expected.metadata, &actual.metadata) {
            (None, None) => true,
            (Some(expected), Some(actual)) => {
                same_optional_bits(expected.arrival_time, actual.arrival_time)
                    && expected.has_passed == actual.has_passed
                    && expected.mate_id == actual.mate_id
                    && same_optional_float(expected.position, actual.position)
                    && expected.wuid == actual.wuid
                    && actual.allows_passengers
                    && actual.allows_vehicles
            }
            (None, Some(_)) | (Some(_), None) => false,
        };
        // every output field belongs to one exact final map entry
        if !same_origin(expected.origin, actual.origin)
            || expected.last_cancellation != actual.last_cancellation
            || !metadata_matches
        {
            return Err(format!("{}: slot {} differs", case.name, index));
        }
    }
    counts.cases += 1;
    counts.vessels += case.vessels.len();
    counts.routes += case.routes.len();
    counts.input_slots += case.slots.len();
    counts.cancellations += case.cancellations.len();
    counts.actions += actual.actions.len();
    counts.output_slots += actual.slots.len();
    Ok(())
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

// replay the offset prefix and every complete slot projection case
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
            "D" => {
                // cases cannot nest or bypass the exact count ceiling
                if active.is_some() || counts.cases == MAX_CASES {
                    return Err(at(line, "nested or excessive case"));
                }
                let opened = open_case(line, &fields)?;
                // duplicate labels cannot alias coverage evidence
                if !names.insert(opened.name.clone()) {
                    return Err(at(line, "duplicate case label"));
                }
                active = Some(opened);
            }
            "V" => {
                let case = active
                    .as_mut()
                    .ok_or_else(|| at(line, "vessel outside case"))?;
                append_vessel(case, line, &fields)?;
            }
            "G" => {
                let case = active
                    .as_mut()
                    .ok_or_else(|| at(line, "route outside case"))?;
                append_route(case, line, &fields)?;
            }
            "S" => {
                let case = active
                    .as_mut()
                    .ok_or_else(|| at(line, "slot input outside case"))?;
                append_slot_input(case, line, &fields)?;
            }
            "C" => {
                let case = active
                    .as_mut()
                    .ok_or_else(|| at(line, "cancellation outside case"))?;
                append_cancellation(case, line, &fields)?;
            }
            "A" => {
                let case = active
                    .as_mut()
                    .ok_or_else(|| at(line, "action outside case"))?;
                append_action(case, line, &fields)?;
            }
            "R" => {
                let case = active
                    .as_mut()
                    .ok_or_else(|| at(line, "result outside case"))?;
                append_result(case, line, &fields)?;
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
        total_rows += 1;
        // aggregate retained work cannot reset at case boundaries
        if total_rows > MAX_TOTAL_ROWS {
            return Err(at(line, "excessive aggregate case rows"));
        }
    }
    // a complete corpus has no unterminated or empty case set
    if active.is_some() || counts.cases == 0 {
        return Err("unterminated or empty tide slot witness".into());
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
                "matched {} WSF tide slot cases, {} vessels, {} routes, {} input slots, {} cancellations, {} actions and {} output slots",
                counts.cases,
                counts.vessels,
                counts.routes,
                counts.input_slots,
                counts.cancellations,
                counts.actions,
                counts.output_slots
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("WSF tide slot replay failed: {error}");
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
        assert!(matches!(
            optional_float(1, "nan").unwrap(),
            Some(ExpectedFloat::Nan)
        ));
        assert!(optional_float(1, "7ff8000000000000").is_err());
    }

    #[test]
    // distinguish an empty terminal vector from one actual empty terminal id
    fn parses_route_terminal_identity() {
        assert!(terminal_ids(1, "-").unwrap().is_empty());
        assert_eq!(terminal_ids(1, "").unwrap(), [""]);
        assert_eq!(terminal_ids(1, "31,32").unwrap(), ["1", "2"]);
    }

    #[test]
    // reject spellings outside the observed literal ccc weekly identifier
    fn parses_strict_weekly_identifier() {
        assert_eq!(wuid(1, "4343432d30382d3035").unwrap(), *b"CCC-08-05");
        assert!(wuid(1, "4d6f6e2d30382d3035").is_err());
        assert!(wuid(1, "4343432d32342d3030").is_err());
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
