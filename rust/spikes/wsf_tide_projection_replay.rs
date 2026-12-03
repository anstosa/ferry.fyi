//! Replay bounded DOM projections against independently observed WSF tide cancellations.

use html_fixed_selectors::storage::{
    Attribute, ElementFlags, ElementLimits, Item, NodeId, QualifiedName, Tree, TreeError,
};
use ospi_school_window::OffsetSource;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::process::ExitCode;
use wsf_tide_projection::{Cancellation, Limits, ResolvedHref, extract};

const MAX_WITNESS_BYTES: usize = 1024 * 1024;
const MAX_WITNESS_LINES: usize = 65_536;
const MAX_CASES: usize = 128;
const MAX_EXTERNAL_NODES: usize = 65_536;
const MAX_TOTAL_NODES: usize = 65_536;
const MAX_TEXT_BYTES: usize = MAX_WITNESS_BYTES;
const MAX_ELEMENT_BYTES: usize = MAX_WITNESS_BYTES;
const MAX_ATTRIBUTES: usize = MAX_EXTERNAL_NODES * 3;
const MAX_LEGEND_ENTRIES: usize = 4_096;
const MAX_ROWS: usize = 4_096;
const MAX_TOTAL_ROWS: usize = 8_192;
const EXPECTED_INTERVALS: usize = 289;
const FIRST_MS: i64 = -157_766_400_000;
const LAST_MS: i64 = 2_082_758_400_000;
const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
const ZONES: [&str; 3] = [
    "America/Los_Angeles",
    "America/New_York",
    "Pacific/Kiritimati",
];
const PROJECTION_LIMITS: Limits = Limits {
    text_bytes: MAX_TEXT_BYTES,
    legend_entries: MAX_LEGEND_ENTRIES,
    rows: MAX_ROWS,
};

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

#[derive(Clone, Copy, Eq, PartialEq)]
enum ExternalKind {
    Document,
    Element,
    Text,
}

#[derive(Clone, Copy)]
struct ExternalNode {
    node: NodeId,
    kind: ExternalKind,
}

struct HrefEntry {
    node: NodeId,
    raw: String,
    resolved: Option<String>,
}

#[derive(Default)]
struct HrefFixture {
    entries: Vec<HrefEntry>,
}

impl ResolvedHref for HrefFixture {
    // expose a property observation only for the exact node and raw attribute pair
    fn resolved<'a>(&'a self, node: NodeId, raw: &'a str) -> Option<Cow<'a, str>> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.node == node && entry.raw == raw)?;
        entry.resolved.as_deref().map(Cow::Borrowed)
    }
}

struct ExpectedCancellation {
    arrival_id: String,
    departure_id: String,
    epoch_seconds: i64,
    vessel_id: Option<String>,
    vessel_name: Option<String>,
    vessel_position: Option<f64>,
}

struct Document {
    name: String,
    now_ms: i64,
    tree: Tree,
    nodes: Vec<ExternalNode>,
    hrefs: HrefFixture,
    expected: Vec<ExpectedCancellation>,
    assertions_started: bool,
}

impl Document {
    // allocate all DOM budgets before accepting a case body
    fn new(line: usize, name: &str, has_doctype: bool, now_ms: i64) -> ReplayResult<Self> {
        let element_limits = ElementLimits {
            attributes_per_element: 3,
            attributes_total: MAX_ATTRIBUTES,
            bytes: MAX_ELEMENT_BYTES,
        };
        let tree = Tree::with_reference_doctype(
            MAX_EXTERNAL_NODES * 2 + 1,
            MAX_TEXT_BYTES,
            element_limits,
            has_doctype,
        )
        .map_err(|error| tree_error(line, error))?;
        let root = tree.document();
        Ok(Self {
            name: name.to_owned(),
            now_ms,
            tree,
            nodes: vec![ExternalNode {
                node: root,
                kind: ExternalKind::Document,
            }],
            hrefs: HrefFixture::default(),
            expected: Vec::new(),
            assertions_started: false,
        })
    }

    // require the next sequential external node identity
    fn next_id(&self, line: usize, field: &str) -> ReplayResult<()> {
        let id = node_id(line, field)?;
        // zero is reserved for the implicit document root
        if id == 0 || id != self.nodes.len() || id > MAX_EXTERNAL_NODES {
            return Err(at(line, "non-sequential node id"));
        }
        Ok(())
    }

    // resolve a declared parent that can actually retain children
    fn parent(&self, line: usize, field: &str) -> ReplayResult<NodeId> {
        let id = node_id(line, field)?;
        let external = self
            .nodes
            .get(id)
            .copied()
            .ok_or_else(|| at(line, "unknown parent node"))?;
        // text nodes cannot receive replayed children
        if !matches!(
            external.kind,
            ExternalKind::Document | ExternalKind::Element
        ) {
            return Err(at(line, "node cannot be a parent"));
        }
        Ok(external.node)
    }

    // freeze the DOM before any expected result records are accepted
    fn require_build_phase(&self, line: usize) -> ReplayResult<()> {
        // result rows describe one final immutable projection
        if self.assertions_started {
            return Err(at(line, "tree record after result row"));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Counts {
    cases: usize,
    nodes: usize,
    rows: usize,
}

// attach a bounded line number without reflecting witness contents
fn at(line: usize, message: &str) -> String {
    format!("line {line}: {message}")
}

// translate storage failures into one bounded replay diagnostic
fn tree_error(line: usize, error: TreeError) -> String {
    format!("line {line}: tree error: {error:?}")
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

// decode one canonical lowercase hexadecimal digit
fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// decode one canonical lowercase hexadecimal utf8 field
fn text(line: usize, field: &str) -> ReplayResult<String> {
    let hex = field.as_bytes();
    // the physical tape cap also bounds each decoded allocation
    if hex.len() > MAX_WITNESS_BYTES || !hex.len().is_multiple_of(2) {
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

// parse one canonical bounded external node id
fn node_id(line: usize, field: &str) -> ReplayResult<usize> {
    // admit decimal digits only before integer conversion
    if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(at(line, "invalid node id"));
    }
    signed(line, field, "invalid node id")
}

// validate one unique diagnostic case label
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

// open one bounded DOM case before accepting any nodes
fn open_document(line: usize, fields: &[&str]) -> ReplayResult<Document> {
    let ["D", name, doctype, now_ms] = fields else {
        return Err(at(line, "invalid document record"));
    };
    // labels remain a bounded diagnostic identity only
    if !valid_name(name) {
        return Err(at(line, "invalid document label"));
    }
    let has_doctype = match *doctype {
        "0" => false,
        "1" => true,
        _ => return Err(at(line, "invalid doctype flag")),
    };
    Document::new(
        line,
        name,
        has_doctype,
        signed(line, now_ms, "invalid document clock")?,
    )
}

// append one exact element with the three projection-visible attributes
fn append_element(document: &mut Document, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let [
        "E",
        id,
        parent,
        namespace,
        local,
        id_attr,
        class_attr,
        href_attr,
        resolved_href,
    ] = fields
    else {
        return Err(at(line, "invalid element record"));
    };
    document.require_build_phase(line)?;
    document.next_id(line, id)?;
    let parent = document.parent(line, parent)?;
    let namespace = text(line, namespace)?;
    let local = text(line, local)?;
    let id_attr = optional_text(line, id_attr)?;
    let class_attr = optional_text(line, class_attr)?;
    let href_attr = optional_text(line, href_attr)?;
    let resolved_href = optional_text(line, resolved_href)?;
    // parser-produced elements always have a local name
    if local.is_empty() {
        return Err(at(line, "empty element local name"));
    }
    // a resolved property cannot exist without its raw href attribute
    if href_attr.is_none() && resolved_href.is_some() {
        return Err(at(line, "resolved href without raw href"));
    }

    let mut attributes = Vec::with_capacity(3);
    // preserve the exact id attribute when present
    if let Some(value) = id_attr.as_deref() {
        attributes.push(Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: "id",
            },
            value,
        });
    }
    // preserve the exact class attribute when present
    if let Some(value) = class_attr.as_deref() {
        attributes.push(Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: "class",
            },
            value,
        });
    }
    // preserve the exact href attribute when present
    if let Some(value) = href_attr.as_deref() {
        attributes.push(Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: "href",
            },
            value,
        });
    }
    let flags = ElementFlags {
        template: namespace == HTML_NAMESPACE && local == "template",
        ..ElementFlags::default()
    };
    let node = document
        .tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: &namespace,
                local: &local,
            },
            &attributes,
            flags,
        )
        .map_err(|error| tree_error(line, error))?;
    let appended = document
        .tree
        .append(parent, Item::Node(node))
        .map_err(|error| tree_error(line, error))?;
    // detached elements must retain their identity on append
    if appended != node {
        return Err(at(line, "element identity changed on append"));
    }
    // bind the property observation to the exact node and raw href
    if let Some(raw) = href_attr {
        document.hrefs.entries.push(HrefEntry {
            node,
            raw,
            resolved: resolved_href,
        });
    }
    document.nodes.push(ExternalNode {
        node,
        kind: ExternalKind::Element,
    });
    Ok(())
}

// append one exact text node using the storage kernel's coalescing semantics
fn append_text(document: &mut Document, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let ["T", id, parent, value] = fields else {
        return Err(at(line, "invalid text record"));
    };
    document.require_build_phase(line)?;
    document.next_id(line, id)?;
    let parent = document.parent(line, parent)?;
    let value = text(line, value)?;
    let node = document
        .tree
        .append(parent, Item::Text(&value))
        .map_err(|error| tree_error(line, error))?;
    document.nodes.push(ExternalNode {
        node,
        kind: ExternalKind::Text,
    });
    Ok(())
}

// decode a missing, nan-category, or exact non-nan binary64 field
fn optional_binary64(line: usize, field: &str) -> ReplayResult<Option<f64>> {
    // a dash represents a missing vessel position
    if field == "-" {
        return Ok(None);
    }
    // nan payload and sign are deliberately outside the JS contract
    if field == "nan" {
        return Ok(Some(f64::NAN));
    }
    // all other numbers retain their exact IEEE-754 bits
    if field.len() != 16 || !field.bytes().all(|byte| nibble(byte).is_some()) {
        return Err(at(line, "invalid binary64 field"));
    }
    let bits = u64::from_str_radix(field, 16).map_err(|_| at(line, "invalid binary64 field"))?;
    let value = f64::from_bits(bits);
    // nan encodings must use the stable category spelling
    if value.is_nan() {
        return Err(at(line, "noncanonical nan field"));
    }
    Ok(Some(value))
}

// append one oracle result without exposing it to the candidate projection
fn append_result(document: &mut Document, line: usize, fields: &[&str]) -> ReplayResult<()> {
    let [
        "R",
        arrival,
        departure,
        epoch_seconds,
        vessel_id,
        vessel_name,
        position,
    ] = fields
    else {
        return Err(at(line, "invalid result record"));
    };
    // keep opaque identifiers bounded and free of framing controls
    if arrival.is_empty()
        || departure.is_empty()
        || arrival.len() > 96
        || departure.len() > 96
        || arrival.chars().any(char::is_control)
        || departure.chars().any(char::is_control)
    {
        return Err(at(line, "invalid terminal identifier"));
    }
    // the extraction result itself enforces the per-document row ceiling
    if document.expected.len() == MAX_ROWS {
        return Err(at(line, "excessive result rows"));
    }
    document.assertions_started = true;
    document.expected.push(ExpectedCancellation {
        arrival_id: (*arrival).to_owned(),
        departure_id: (*departure).to_owned(),
        epoch_seconds: signed(line, epoch_seconds, "invalid cancellation epoch")?,
        vessel_id: optional_text(line, vessel_id)?,
        vessel_name: optional_text(line, vessel_name)?,
        vessel_position: optional_binary64(line, position)?,
    });
    Ok(())
}

// compare one optional binary64 value including signed zero and a nan category
fn same_optional_number(expected: Option<f64>, actual: Option<f64>) -> bool {
    match (expected, actual) {
        (None, None) => true,
        (Some(expected), Some(actual)) => {
            expected.to_bits() == actual.to_bits() || (expected.is_nan() && actual.is_nan())
        }
        (None, Some(_)) | (Some(_), None) => false,
    }
}

// compare every candidate row after the full immutable oracle result is parsed
fn compare(document: &Document, actual: &[Cancellation]) -> ReplayResult<()> {
    // a length mismatch is sufficient without inspecting a partial prefix
    if actual.len() != document.expected.len() {
        return Err(format!("{}: cancellation row count differs", document.name));
    }
    // preserve oracle order while comparing every published field
    for (index, (expected, actual)) in document.expected.iter().zip(actual).enumerate() {
        if actual.arrival_id != expected.arrival_id
            || actual.departure_id != expected.departure_id
            || actual.epoch_seconds != expected.epoch_seconds
            || actual.vessel_id != expected.vessel_id
            || actual.vessel_name != expected.vessel_name
            || !same_optional_number(expected.vessel_position, actual.vessel_position)
        {
            return Err(format!(
                "{}: cancellation row {} differs",
                document.name,
                index + 1
            ));
        }
    }
    Ok(())
}

// close one case by invoking the candidate without any expected domain values
fn close_document(
    document: Document,
    offsets: &OffsetFixture<'_>,
    counts: &mut Counts,
) -> ReplayResult<()> {
    let actual = extract(
        &document.tree,
        offsets,
        document.now_ms,
        &document.hrefs,
        PROJECTION_LIMITS,
    )
    .map_err(|_| format!("{}: projection failed", document.name))?;
    compare(&document, &actual)?;
    counts.cases += 1;
    counts.nodes += document.nodes.len() - 1;
    counts.rows += actual.len();
    Ok(())
}

// parse a strict newline-delimited cursor before allocating DOM state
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

// replay the offset prefix and every complete DOM projection case
fn replay(input: &str) -> ReplayResult<Counts> {
    let mut cursor = cursor(input)?;
    let offsets = offsets(&mut cursor)?;
    let mut counts = Counts::default();
    let mut names = HashSet::new();
    let mut document: Option<Document> = None;
    // consume one strict record at a time without accepting trailing state
    while !cursor.exhausted() {
        let (line, fields) = cursor.fields()?;
        let kind = fields
            .first()
            .copied()
            .ok_or_else(|| at(line, "missing record kind"))?;
        match kind {
            "D" => {
                // documents cannot nest or bypass aggregate ceilings
                if document.is_some() || counts.cases == MAX_CASES {
                    return Err(at(line, "nested or excessive document"));
                }
                let opened = open_document(line, &fields)?;
                // duplicate labels cannot alias coverage evidence
                if !names.insert(opened.name.clone()) {
                    return Err(at(line, "duplicate document label"));
                }
                document = Some(opened);
            }
            "E" => {
                let active = document
                    .as_mut()
                    .ok_or_else(|| at(line, "element outside document"))?;
                append_element(active, line, &fields)?;
                // aggregate retained work cannot reset at document boundaries
                if counts.nodes + active.nodes.len() - 1 > MAX_TOTAL_NODES {
                    return Err(at(line, "excessive aggregate nodes"));
                }
            }
            "T" => {
                let active = document
                    .as_mut()
                    .ok_or_else(|| at(line, "text outside document"))?;
                append_text(active, line, &fields)?;
                // aggregate retained work cannot reset at document boundaries
                if counts.nodes + active.nodes.len() - 1 > MAX_TOTAL_NODES {
                    return Err(at(line, "excessive aggregate nodes"));
                }
            }
            "R" => {
                let active = document
                    .as_mut()
                    .ok_or_else(|| at(line, "result outside document"))?;
                append_result(active, line, &fields)?;
                // cap expected work independently of candidate output
                if counts.rows + active.expected.len() > MAX_TOTAL_ROWS {
                    return Err(at(line, "excessive aggregate result rows"));
                }
            }
            "X" => {
                // the terminator contains no hidden suffix fields
                if fields.as_slice() != ["X"] {
                    return Err(at(line, "invalid document terminator"));
                }
                let active = document
                    .take()
                    .ok_or_else(|| at(line, "terminator outside document"))?;
                close_document(active, &offsets, &mut counts)?;
            }
            _ => return Err(at(line, "unknown record kind")),
        }
    }
    // a complete corpus has no unterminated or empty case set
    if document.is_some() || counts.cases == 0 {
        return Err("unterminated or empty tide projection witness".into());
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
                "matched {} WSF tide documents, {} DOM nodes and {} cancellation rows",
                counts.cases, counts.nodes, counts.rows
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("WSF tide projection replay failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // acquire a valid opaque node handle without constructing private internals
    fn document_node() -> NodeId {
        Tree::new(1, 0).unwrap().document()
    }

    #[test]
    // require exact raw href identity before exposing a resolved property
    fn href_fixture_keys_node_and_raw_value() {
        let node = document_node();
        let fixture = HrefFixture {
            entries: vec![HrefEntry {
                node,
                raw: "../vessel/7".into(),
                resolved: Some("https://example.test/vessel/7".into()),
            }],
        };
        assert_eq!(
            fixture.resolved(node, "../vessel/7").as_deref(),
            Some("https://example.test/vessel/7")
        );
        assert!(fixture.resolved(node, "/vessel/7").is_none());
    }

    #[test]
    // reject uppercase utf8 hex and noncanonical nan payload evidence
    fn rejects_noncanonical_scalar_fields() {
        assert_eq!(text(1, "61").unwrap(), "a");
        assert!(text(1, "6A").is_err());
        assert!(optional_binary64(1, "7ff8000000000000").is_err());
        assert!(optional_binary64(1, "nan").unwrap().unwrap().is_nan());
    }

    #[test]
    // preserve signed zero while treating nan payloads as one category
    fn compares_optional_binary64_exactly() {
        assert!(same_optional_number(Some(f64::NAN), Some(-f64::NAN)));
        assert!(same_optional_number(Some(0.0), Some(0.0)));
        assert!(!same_optional_number(Some(0.0), Some(-0.0)));
        assert!(!same_optional_number(None, Some(0.0)));
    }

    #[test]
    // fail a gap before any candidate timezone lookup can observe it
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
