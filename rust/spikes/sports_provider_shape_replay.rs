//! Replay bounded structural provider values through the Rust sports adapter and coordinator.

use demand_event_persist::{Event, Title};
use js_json_text::{Error as TextError, Limits as TextLimits, coerce};
use ospi_school_window::{OffsetSource, Zone};
use sports_provider_iso::{Error as IsoError, Lookup};
use sports_provider_shape::{Json, Kind, Limits as ShapeLimits, espn, mlb};
use sports_schedule::{Action, Job, Key, Phase, Reply, Team, Window};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 32 * 1024;
const MAX_CASES: usize = 128;
const MAX_NODES: usize = 16 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_EVENTS: usize = 4_096;
const TEXT_LIMITS: TextLimits = TextLimits {
    bytes: 16 * 1024,
    depth: 32,
    visits: 4_096,
};
const SHAPE_LIMITS: ShapeLimits = ShapeLimits {
    records: MAX_EVENTS,
    coercion: TEXT_LIMITS,
};
const EXPECTED_INTERVALS: usize = 289;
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
    // classify only names declared by the independent timezone fixture
    fn named_zone<'a>(&self, name: &'a str) -> Result<Option<Zone<'a>>, IsoError> {
        match name {
            "America/Los_Angeles" | "America/New_York" | "Pacific/Kiritimati" => {
                Ok(Some(Zone::Named(name)))
            }
            "UTC" => Ok(Some(Zone::FixedSeconds(0))),
            "Mars/Olympus" => Ok(None),
            _ => Err(IsoError::UnknownZone),
        }
    }
}

struct Cursor<'a> {
    records: Vec<&'a str>,
    next: usize,
}

impl<'a> Cursor<'a> {
    // consume one complete record without reflecting its content in errors
    fn fields(&mut self) -> ReplayResult<Vec<&'a str>> {
        let record = self.records.get(self.next).ok_or("truncated witness")?;
        self.next += 1;
        Ok(record.split('\t').collect())
    }

    // report whether every framed record was consumed
    fn exhausted(&self) -> bool {
        self.next == self.records.len()
    }
}

enum Coercion {
    Text(String),
    Throws,
}

enum Value {
    Null,
    Bool(bool),
    Number {
        value: f64,
        text: String,
    },
    String(String),
    Array {
        items: Vec<usize>,
        coercion: Coercion,
    },
    Object {
        fields: Vec<(String, usize)>,
        coercion: Coercion,
    },
}

struct Tree {
    nodes: Vec<Value>,
}

impl Json for Tree {
    type Node = usize;

    // expose only the structural kind and primitive payload of one retained node
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.nodes[node] {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number { value, .. } => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array { .. } => Kind::Array,
            Value::Object { .. } => Kind::Object,
        }
    }

    // retrieve one own object property without prototype behavior
    fn field(&self, node: Self::Node, key: &str) -> Option<Self::Node> {
        let Value::Object { fields, .. } = &self.nodes[node] else {
            return None;
        };
        fields
            .iter()
            .find_map(|(name, child)| (name == key).then_some(*child))
    }

    // expose an array length only for an actual array node
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.nodes[node] {
            Value::Array { items, .. } => Some(items.len()),
            _ => None,
        }
    }

    // retrieve one in-range array item without synthesizing holes
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.nodes[node] {
            Value::Array { items, .. } => items.get(index).copied(),
            _ => None,
        }
    }
}

// compare every retained oracle coercion independently from provider projection
fn verify_coercions(tree: &Tree) -> ReplayResult<()> {
    // verify numeric spellings and every compound observation after tree construction
    for (node, value) in tree.nodes.iter().enumerate() {
        let expected = match value {
            Value::Number { text, .. } => Some(Ok(text.as_str())),
            Value::Array { coercion, .. } | Value::Object { coercion, .. } => {
                Some(match coercion {
                    Coercion::Text(text) => Ok(text.as_str()),
                    Coercion::Throws => Err(()),
                })
            }
            Value::Null | Value::Bool(_) | Value::String(_) => None,
        };
        // nodes without an independent coercion observation need no comparison
        let Some(expected) = expected else {
            continue;
        };
        match (coerce(tree, Some(node), TEXT_LIMITS), expected) {
            (Ok(actual), Ok(expected)) if actual.as_str() == expected => {}
            (Err(TextError::Uncoercible), Err(())) => {}
            (Err(TextError::Uncoercible), Ok(_)) | (Ok(_), Ok(_) | Err(())) => {
                return Err("javascript coercion mismatch".into());
            }
            (Err(_), _) => return Err("unexpected coercion boundary".into()),
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Source {
    Mlb,
    Espn,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Status {
    Ok,
    Warn,
    Failed,
}

enum ExpectedTitle {
    Text(String),
    Number(String),
    Bool(bool),
    Array,
    Object,
}

struct ExpectedRow {
    source: String,
    source_id: String,
    starts_at: f64,
    ends_at: f64,
    title: ExpectedTitle,
    event_type: String,
    location: String,
    pressure: f64,
}

struct Expected {
    status: Status,
    cause: Option<String>,
    rows: Vec<ExpectedRow>,
}

#[derive(Default)]
struct Counts {
    cases: usize,
    nodes: usize,
    rows: usize,
    warnings: usize,
    failures: usize,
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

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> ReplayResult<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid text encoding".into()),
    }
}

// decode one bounded canonical utf-8 fixture string
fn text(field: &str) -> ReplayResult<String> {
    // reject odd or oversized encodings before allocating decoded text
    if field.len() > MAX_TEXT_BYTES * 2 || !field.len().is_multiple_of(2) {
        return Err("invalid or excessive text encoding".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<ReplayResult<Vec<_>>>()?;
    Ok(String::from_utf8(bytes).map_err(|_| "invalid text utf-8")?)
}

// validate one bounded inert case label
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

// parse one finite javascript number spelling without accepting whitespace or aliases
fn finite_number(field: &str) -> ReplayResult<f64> {
    let bytes = field.as_bytes();
    let mut index = usize::from(bytes.first() == Some(&b'-'));
    // require a nonempty decimal integer component and reject negative zero
    if index == bytes.len() || field == "-0" {
        return Err("invalid javascript number".into());
    }
    if bytes[index] == b'0' {
        index += 1;
        // a zero integer component cannot have leading digits
        if bytes.get(index).is_some_and(u8::is_ascii_digit) {
            return Err("invalid javascript number".into());
        }
    } else if bytes[index].is_ascii_digit() && bytes[index] != b'0' {
        // consume the nonzero integer component
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
    } else {
        return Err("invalid javascript number".into());
    }
    // admit a fraction only when it contains at least one digit
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        // consume every fractional digit
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == start {
            return Err("invalid javascript number".into());
        }
    }
    // admit the lowercase exponent form emitted by javascript String(number)
    if bytes.get(index) == Some(&b'e') {
        index += 1;
        // consume one optional exponent sign
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let start = index;
        // consume every exponent digit
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == start {
            return Err("invalid javascript number".into());
        }
    }
    // prohibit suffixes and nonfinite decimal overflow
    if index != bytes.len() {
        return Err("invalid javascript number".into());
    }
    let value = field
        .parse::<f64>()
        .map_err(|_| "invalid javascript number")?;
    // decimal spellings cannot stand in for the three named nonfinite values
    if !value.is_finite() {
        return Err("invalid javascript number".into());
    }
    Ok(value)
}

// parse the exact String(number) spelling carried by a structural node or event row
fn number(field: &str) -> ReplayResult<f64> {
    match field {
        "NaN" => Ok(f64::NAN),
        "Infinity" => Ok(f64::INFINITY),
        "-Infinity" => Ok(f64::NEG_INFINITY),
        value => finite_number(value),
    }
}

// compare numbers while treating every nan payload as the same javascript value
fn same_number(left: f64, right: f64) -> bool {
    left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
}

// admit only offset blocks backed by the pinned timezone witness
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
    if !named_zone(zone_name) || fixture.count == EXPECTED_INTERVALS {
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

// parse the exact independent 289-row offset prefix through the cases marker
fn fixture<'a>(cursor: &mut Cursor<'a>) -> ReplayResult<Fixture<'a>> {
    let mut fixture = Fixture::default();
    let mut expected_zone = 0usize;
    let mut saw_marker = false;
    // consume exactly one complete ordered block per declared timezone
    while !cursor.exhausted() {
        let fields = cursor.fields()?;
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
    // reject truncated, extra, or partially covered timezone evidence
    if !saw_marker || expected_zone != ZONES.len() || fixture.count != EXPECTED_INTERVALS {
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

// decode one array or object String(value) result or its thrown coercion
fn coercion(field: &str) -> ReplayResult<Coercion> {
    // an exclamation mark is reserved solely for a thrown coercion
    if field == "!" {
        Ok(Coercion::Throws)
    } else {
        Ok(Coercion::Text(text(field)?))
    }
}

// parse one bounded preorder structural node into an indexed immutable tree
fn node(
    cursor: &mut Cursor<'_>,
    tree: &mut Tree,
    total_nodes: &mut usize,
    depth: usize,
) -> ReplayResult<usize> {
    // reject recursion and aggregate-node growth before retaining another node
    if depth > MAX_DEPTH || *total_nodes == MAX_NODES {
        return Err("excessive structural tree".into());
    }
    let fields = cursor.fields()?;
    let index = tree.nodes.len();
    tree.nodes.push(Value::Null);
    *total_nodes += 1;
    let value = match fields.as_slice() {
        ["null"] => Value::Null,
        ["bool", "0"] => Value::Bool(false),
        ["bool", "1"] => Value::Bool(true),
        ["num", value] => Value::Number {
            value: number(value)?,
            text: (*value).to_owned(),
        },
        ["str", value] => Value::String(text(value)?),
        ["arr", length, coercion_text] => {
            let length = signed::<usize>(length, "invalid array length")?;
            // length cannot exceed either the case or aggregate node budget
            if length > MAX_NODES.saturating_sub(*total_nodes) {
                return Err("excessive structural tree".into());
            }
            let mut items = Vec::new();
            items
                .try_reserve(length)
                .map_err(|_| "structural allocation failed")?;
            // retain every child in exact array order
            for _ in 0..length {
                items.push(node(cursor, tree, total_nodes, depth + 1)?);
            }
            Value::Array {
                items,
                coercion: coercion(coercion_text)?,
            }
        }
        ["obj", length, coercion_text] => {
            let length = signed::<usize>(length, "invalid object length")?;
            // length cannot exceed either the case or aggregate node budget
            if length > MAX_NODES.saturating_sub(*total_nodes) {
                return Err("excessive structural tree".into());
            }
            let mut fields = Vec::new();
            let mut keys = HashSet::new();
            fields
                .try_reserve(length)
                .map_err(|_| "structural allocation failed")?;
            keys.try_reserve(length)
                .map_err(|_| "structural allocation failed")?;
            // require one unique field frame before every object child
            for _ in 0..length {
                let field = cursor.fields()?;
                let ["field", encoded_key] = field.as_slice() else {
                    return Err("invalid object field".into());
                };
                let key = text(encoded_key)?;
                // duplicate own keys cannot occur in a materialized javascript object
                if !keys.insert(key.clone()) {
                    return Err("duplicate object field".into());
                }
                let child = node(cursor, tree, total_nodes, depth + 1)?;
                fields.push((key, child));
            }
            Value::Object {
                fields,
                coercion: coercion(coercion_text)?,
            }
        }
        _ => return Err("invalid structural node".into()),
    };
    tree.nodes[index] = value;
    Ok(index)
}

// parse one exact expected adapter outcome and its ordered coordinator rows
fn expected(cursor: &mut Cursor<'_>) -> ReplayResult<Expected> {
    let fields = cursor.fields()?;
    let ["expect", status, cause] = fields.as_slice() else {
        return Err("invalid expectation".into());
    };
    let status = match *status {
        "ok" => Status::Ok,
        "warn" => Status::Warn,
        "failed" => Status::Failed,
        _ => return Err("invalid expectation status".into()),
    };
    let cause = match *cause {
        "-" => None,
        encoded => Some(text(encoded)?),
    };
    // only warning and failure outcomes carry an exact coordinator diagnostic
    if matches!(status, Status::Warn | Status::Failed) != cause.is_some() {
        return Err("invalid expectation cause".into());
    }
    let rows = cursor.fields()?;
    let ["rows", count] = rows.as_slice() else {
        return Err("invalid row count".into());
    };
    let count = signed::<usize>(count, "invalid row count")?;
    // keep retained output below the coordinator's local admission bound
    if count > MAX_EVENTS {
        return Err("excessive rows".into());
    }
    let mut rows = Vec::new();
    rows.try_reserve(count)
        .map_err(|_| "expected row allocation failed")?;
    // decode every expected persistence row in provider order
    for _ in 0..count {
        let fields = cursor.fields()?;
        let [
            "row",
            source,
            source_id,
            starts_at,
            ends_at,
            title_kind,
            title_payload,
            event_type,
            location,
            pressure,
        ] = fields.as_slice()
        else {
            return Err("invalid expected row".into());
        };
        rows.push(ExpectedRow {
            source: text(source)?,
            source_id: text(source_id)?,
            starts_at: number(starts_at)?,
            ends_at: number(ends_at)?,
            title: expected_title(title_kind, title_payload)?,
            event_type: (*event_type).to_owned(),
            location: text(location)?,
            pressure: number(pressure)?,
        });
    }
    // one exact terminator prevents rows from leaking into the next case
    if cursor.fields()?.as_slice() != ["end"] {
        return Err("invalid case terminator".into());
    }
    Ok(Expected {
        status,
        cause,
        rows,
    })
}

// parse one exact typed title row without inventing aggregate content
fn expected_title(kind: &str, payload: &str) -> ReplayResult<ExpectedTitle> {
    match (kind, payload) {
        ("text", encoded) => Ok(ExpectedTitle::Text(text(encoded)?)),
        ("number", spelling) => {
            finite_number(spelling)?;
            Ok(ExpectedTitle::Number(spelling.to_owned()))
        }
        ("bool", "0") => Ok(ExpectedTitle::Bool(false)),
        ("bool", "1") => Ok(ExpectedTitle::Bool(true)),
        ("array", "-") => Ok(ExpectedTitle::Array),
        ("object", "-") => Ok(ExpectedTitle::Object),
        _ => Err("invalid expected title".into()),
    }
}

// require one actual request with the expected coordinator key
fn request(job: &mut Job<'_>, expected: Key) -> ReplayResult<()> {
    let Action::Request { key, accept, .. } = job.poll() else {
        return Err("request action mismatch".into());
    };
    // transport metadata remains part of the coordinator boundary
    if key != expected || accept != "application/json" {
        return Err("request action mismatch".into());
    }
    Ok(())
}

// settle one request only after proving the coordinator has no queued effect
fn settle(job: &mut Job<'_>, key: Key, reply: Reply) -> ReplayResult<()> {
    // a provider completion cannot conceal a queued request or warning
    if !matches!(job.poll(), Action::Pending) {
        return Err("unreported action before settlement".into());
    }
    job.settle(key, reply)
        .map_err(|_| "candidate rejected settlement".into())
}

// construct the inert one-year window used by both projection and coordinator
fn window(from_ms: i64, to_ms: i64) -> Window<'static> {
    Window {
        from_date: "2000-01-01",
        to_date: "2000-12-31",
        from_year: 2000,
        to_year: 2000,
        from_ms,
        to_ms,
    }
}

// compare all public demand-event fields without reconstructing candidate rows
fn compare_row(actual: &Event<'_>, expected: &ExpectedRow) -> ReplayResult<()> {
    // require exact text, enum, location, and javascript-number projections
    if actual.source != expected.source
        || actual.source_id != expected.source_id
        || !same_number(actual.starts_at, expected.starts_at)
        || !same_number(actual.ends_at, expected.ends_at)
        || !same_title(actual.title, &expected.title)
        || actual.event_type.as_str() != expected.event_type
        || actual.location != expected.location
        || !same_number(actual.pressure, expected.pressure)
    {
        return Err("persisted row mismatch".into());
    }
    Ok(())
}

// compare the exact primitive payload or the retained aggregate persistence class
fn same_title(actual: Title<'_>, expected: &ExpectedTitle) -> bool {
    match (actual, expected) {
        (Title::Text(actual), ExpectedTitle::Text(expected))
        | (Title::Number(actual), ExpectedTitle::Number(expected)) => actual == expected,
        (Title::Bool(actual), ExpectedTitle::Bool(expected)) => actual == *expected,
        (Title::Array, ExpectedTitle::Array) | (Title::Object, ExpectedTitle::Object) => true,
        _ => false,
    }
}

// compare the full persistence batch and acknowledge it successfully
fn persistence(job: &mut Job<'_>, expected: &[ExpectedRow]) -> ReplayResult<()> {
    {
        let Action::Persist(rows) = job.poll() else {
            return Err("persistence action mismatch".into());
        };
        // prevent the oracle from hiding, appending, or reordering rows
        if rows.len() != expected.len() {
            return Err("persistence row count mismatch".into());
        }
        // compare rows in exact MLB-then-team output order
        for (actual, expected) in rows.iter().zip(expected) {
            compare_row(&actual.event(), expected)?;
        }
    }
    job.persisted(Ok(()))
        .map_err(|_| -> Box<dyn std::error::Error> {
            "candidate rejected persistence success".into()
        })?;
    let Action::Done { events_written } = job.poll() else {
        return Err("completion action mismatch".into());
    };
    // the completion count must describe exactly the compared batch
    if events_written != expected.len() {
        return Err("completion count mismatch".into());
    }
    Ok(())
}

// drain the fixed one-year ESPN request fanout and retain its exact keys
fn espn_requests(job: &mut Job<'_>) -> ReplayResult<[Key; 4]> {
    let keys = [
        Key::Espn {
            team: Team::Nfl,
            year: 2000,
        },
        Key::Espn {
            team: Team::Nhl,
            year: 2000,
        },
        Key::Espn {
            team: Team::Mls,
            year: 2000,
        },
        Key::Espn {
            team: Team::Wnba,
            year: 2000,
        },
    ];
    // all lanes are launched before the first provider completion
    for key in keys {
        request(job, key)?;
    }
    Ok(keys)
}

// finish every synthetic non-target ESPN lane with an empty successful reply
fn settle_empty_espn(job: &mut Job<'_>, keys: &[Key]) -> ReplayResult<()> {
    // preserve the coordinator's request-key identity on every empty completion
    for key in keys {
        settle(
            job,
            *key,
            Reply::Espn {
                games: Vec::new(),
                partial_failure: None,
            },
        )?;
    }
    Ok(())
}

// drive an MLB projection through the actual coordinator to its exact terminal state
fn drive_mlb(
    reply: Reply,
    expected: &Expected,
    counts: &mut Counts,
    from_ms: i64,
    to_ms: i64,
) -> ReplayResult<()> {
    let mut job = Job::new(window(from_ms, to_ms), MAX_EVENTS);
    request(&mut job, Key::Mlb)?;
    settle(&mut job, Key::Mlb, reply)?;
    // a failed MLB adapter is the only terminal provider failure in this replay
    if expected.status == Status::Failed {
        let Action::Failed { phase, cause } = job.poll() else {
            return Err("failure action mismatch".into());
        };
        if phase != Phase::Mlb
            || expected.cause.as_deref() != Some(cause)
            || !expected.rows.is_empty()
        {
            return Err("terminal failure mismatch".into());
        }
        counts.failures += 1;
        return Ok(());
    }
    // MLB success must continue through every synthetic empty ESPN lane
    if expected.status != Status::Ok {
        return Err("MLB expectation status mismatch".into());
    }
    let keys = espn_requests(&mut job)?;
    settle_empty_espn(&mut job, &keys)?;
    persistence(&mut job, &expected.rows)
}

// drive the target NFL projection beside three empty ESPN lanes
fn drive_espn(
    reply: Reply,
    expected: &Expected,
    counts: &mut Counts,
    from_ms: i64,
    to_ms: i64,
) -> ReplayResult<()> {
    let mut job = Job::new(window(from_ms, to_ms), MAX_EVENTS);
    request(&mut job, Key::Mlb)?;
    settle(&mut job, Key::Mlb, Reply::Mlb(Vec::new()))?;
    let keys = espn_requests(&mut job)?;
    settle(&mut job, keys[0], reply)?;
    match expected.status {
        Status::Warn => {
            let Action::Warn { team, message } = job.poll() else {
                return Err("warning action mismatch".into());
            };
            // compare the full actual NFL warning rather than rebuilding its prefix
            if team != Team::Nfl || expected.cause.as_deref() != Some(message.as_str()) {
                return Err("warning mismatch".into());
            }
            counts.warnings += 1;
        }
        Status::Ok => {
            // a successful decoder cannot emit a hidden warning
            if !matches!(job.poll(), Action::Pending) {
                return Err("unexpected ESPN action".into());
            }
        }
        Status::Failed => {
            return Err("ESPN expectation status mismatch".into());
        }
    }
    settle_empty_espn(&mut job, &keys[1..])?;
    persistence(&mut job, &expected.rows)
}

// replay one provider tree and its exact observable coordinator projection
fn replay_case(
    cursor: &mut Cursor<'_>,
    offsets: &Fixture<'_>,
    total_nodes: &mut usize,
    counts: &mut Counts,
) -> ReplayResult<String> {
    let fields = cursor.fields()?;
    let ["case", name, source, now_ms, from_ms, to_ms] = fields.as_slice() else {
        return Err("invalid case header".into());
    };
    // keep case identity and provider selection within their closed fixture sets
    if !label(name) {
        return Err("invalid case label".into());
    }
    let source = match *source {
        "mlb" => Source::Mlb,
        "espn" => Source::Espn,
        _ => return Err("invalid case source".into()),
    };
    let now_ms = signed(now_ms, "invalid case clock")?;
    let from_ms = signed(from_ms, "invalid window start")?;
    let to_ms = signed(to_ms, "invalid window end")?;
    let mut tree = Tree { nodes: Vec::new() };
    let root = node(cursor, &mut tree, total_nodes, 0)?;
    let expected = expected(cursor)?;
    verify_coercions(&tree)?;
    // warning and terminal failure contracts belong only to their actual providers
    if (expected.status == Status::Warn && source != Source::Espn)
        || (expected.status == Status::Failed && source != Source::Mlb)
    {
        return Err("expectation source mismatch".into());
    }
    let projection = match source {
        Source::Mlb => mlb(&tree, root, offsets, now_ms, SHAPE_LIMITS),
        Source::Espn => espn(
            &tree,
            root,
            offsets,
            now_ms,
            window(from_ms, to_ms),
            SHAPE_LIMITS,
        ),
    };
    let reply = projection.map_err(|_| "unexpected typed projection boundary")?;
    match source {
        Source::Mlb => drive_mlb(reply, &expected, counts, from_ms, to_ms)?,
        Source::Espn => drive_espn(reply, &expected, counts, from_ms, to_ms)?,
    }
    counts.rows += expected.rows.len();
    counts.nodes += tree.nodes.len();
    Ok((*name).to_owned())
}

// replay the pinned timezone prefix and every strictly framed structural case
fn replay(input: &str) -> ReplayResult<Counts> {
    let mut cursor = cursor(input)?;
    let offsets = fixture(&mut cursor)?;
    let mut counts = Counts::default();
    let mut names = HashSet::new();
    let mut total_nodes = 0usize;
    // every remaining record must begin one unique bounded case
    while !cursor.exhausted() {
        if counts.cases == MAX_CASES {
            return Err("excessive cases".into());
        }
        let name = replay_case(&mut cursor, &offsets, &mut total_nodes, &mut counts)?;
        // duplicate names would make structural coverage accounting ambiguous
        if !names.insert(name) {
            return Err("duplicate case label".into());
        }
        counts.cases += 1;
    }
    // an empty corpus cannot establish provider-shape behavior
    if counts.cases == 0 {
        return Err("empty shape witness".into());
    }
    Ok(counts)
}

// construct a strict record cursor without admitting empty or carriage-return lines
fn cursor(input: &str) -> ReplayResult<Cursor<'_>> {
    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let records: Vec<_> = body.split('\n').collect();
    // reject ambiguous framing and excessive line counts before parsing records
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

// read one bounded utf-8 witness before replaying it
fn input() -> ReplayResult<String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take((MAX_WITNESS_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "witness read failed")?;
    // distinguish a complete maximum-sized witness from a truncated overflow
    if bytes.len() > MAX_WITNESS_BYTES {
        return Err("witness exceeds input cap".into());
    }
    Ok(String::from_utf8(bytes).map_err(|_| "witness is not utf-8")?)
}

// print only aggregate synthetic coverage after an exact comparison
fn report(result: ReplayResult<Counts>) -> ExitCode {
    match result {
        Ok(counts) => {
            println!(
                "matched {} sports shape cases, {} nodes, {} rows, {} warnings and {} failures",
                counts.cases, counts.nodes, counts.rows, counts.warnings, counts.failures
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sports shape replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    report(input().and_then(|input| replay(&input)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // parse one structural fragment without requiring an offset prefix
    fn fragment(input: &str) -> ReplayResult<Tree> {
        let mut cursor = cursor(input)?;
        let mut tree = Tree { nodes: Vec::new() };
        let mut total = 0usize;
        node(&mut cursor, &mut tree, &mut total, 0)?;
        // a fragment must contain exactly one complete preorder tree
        if !cursor.exhausted() {
            return Err("unconsumed fragment".into());
        }
        Ok(tree)
    }

    #[test]
    // retain object field identity and exact aggregate coercion text
    fn parses_structural_object() {
        let tree =
            fragment("obj\t1\t5b6f626a656374204f626a6563745d\nfield\t6964\nnum\t42\n").unwrap();
        assert_eq!(tree.field(0, "id"), Some(1));
        assert!(matches!(tree.kind(1), Kind::Number(value) if value == 42.0));
        verify_coercions(&tree).unwrap();
    }

    #[test]
    // reject an oracle observation that invents text for a null array slot
    fn rejects_corrupt_coercion_observation() {
        let tree = fragment("arr\t1\t6e756c6c\nnull\n").unwrap();
        assert_eq!(
            verify_coercions(&tree).err().unwrap().to_string(),
            "javascript coercion mismatch"
        );
    }

    #[test]
    // reject a preorder tree deeper than the fixed recursion boundary
    fn rejects_excessive_depth() {
        let mut input = "arr\t1\t\n".repeat(MAX_DEPTH + 1);
        input.push_str("null\n");
        assert_eq!(
            fragment(&input).err().unwrap().to_string(),
            "excessive structural tree"
        );
    }

    #[test]
    // reject an object child that lacks its required field frame
    fn rejects_missing_object_field() {
        assert_eq!(
            fragment("obj\t1\t\nnull\n").err().unwrap().to_string(),
            "invalid object field"
        );
    }

    #[test]
    // reject number aliases that javascript String(number) cannot emit
    fn rejects_number_alias() {
        assert_eq!(
            fragment("num\t01\n").err().unwrap().to_string(),
            "invalid javascript number"
        );
    }
}
