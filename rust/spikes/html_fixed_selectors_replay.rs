//! Bounded stdin replay for fixed-selector evidence produced by the Node oracle.

use std::fmt;
use std::io::{self, Read};
use std::ops::ControlFlow;

// tests include selector internals while the executable links the checked library
#[cfg(all(test, not(ferry_html5ever_fixture_replay)))]
#[path = "html_fixed_selectors.rs"]
mod selectors;
#[cfg(ferry_html5ever_fixture_replay)]
use ferry_html5ever_wsf_candidate::composition::{selectors, storage};
#[cfg(all(not(test), not(ferry_html5ever_fixture_replay)))]
use html_fixed_selectors as selectors;
#[cfg(not(ferry_html5ever_fixture_replay))]
use selectors::storage;

#[path = "html_native_projection_replay.rs"]
mod native;
use native::NativeWalk;

use selectors::Selector;
use storage::{
    Attribute, ElementFlags, ElementLimits, Item, NodeId, QualifiedName, Tree, TreeError,
};

const MAX_INPUT_BYTES: usize = 1024 * 1024;
const MAX_EXTERNAL_NODES: usize = 65_536;
const MAX_TEXT_BYTES: usize = MAX_INPUT_BYTES;
const MAX_ELEMENT_BYTES: usize = MAX_INPUT_BYTES;
const MAX_ATTRIBUTES: usize = MAX_EXTERNAL_NODES * 3;
const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExternalKind {
    Document,
    Element,
    Text,
    Opaque,
    Fragment,
}

#[derive(Clone, Copy)]
struct ExternalNode {
    node: NodeId,
    kind: ExternalKind,
}

struct Document {
    tree: Tree,
    nodes: Vec<ExternalNode>,
    assertions_started: bool,
    native: Option<NativeWalk>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FixtureSource {
    Wave2Go,
    Tide,
}

type FixtureParser = fn(&[u8], FixtureSource) -> Result<Tree, &'static str>;

#[derive(Default, Debug, Eq, PartialEq)]
struct Counts {
    documents: usize,
    nodes: usize,
    text_segments: usize,
    coalesced_text_segments: usize,
    queries: usize,
    predicates: usize,
    rows: usize,
    text_checks: usize,
}

#[cfg(ferry_html5ever_fixture_replay)]
const REQUIRED_NATIVE_CORPUS: Counts = Counts {
    documents: 4,
    nodes: 362,
    text_segments: 174,
    coalesced_text_segments: 0,
    queries: 67,
    predicates: 13,
    rows: 4,
    text_checks: 64,
};

#[derive(Debug, Eq, PartialEq)]
struct ReplayError {
    line: usize,
    reason: String,
}

impl ReplayError {
    // retain only the line and a bounded diagnostic category
    fn new(line: usize, reason: impl Into<String>) -> Self {
        Self {
            line,
            reason: reason.into(),
        }
    }

    // translate storage failures without including replay input
    fn tree(line: usize, error: TreeError) -> Self {
        Self::new(line, format!("tree error: {error:?}"))
    }
}

impl fmt::Display for ReplayError {
    // keep command failures concise and attributable
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for ReplayError {}

impl Document {
    // allocate all logical budgets before accepting one document
    fn new(line: usize, has_doctype: bool) -> Result<Self, ReplayError> {
        let limits = ElementLimits {
            attributes_per_element: 3,
            attributes_total: MAX_ATTRIBUTES,
            bytes: MAX_ELEMENT_BYTES,
        };
        let tree = Tree::with_reference_doctype(
            MAX_EXTERNAL_NODES * 2 + 1,
            MAX_TEXT_BYTES,
            limits,
            has_doctype,
        )
        .map_err(|error| ReplayError::tree(line, error))?;
        Ok(Self::from_tree(tree, None))
    }

    // both comparison modes share external ids and assertion evaluation
    fn from_tree(tree: Tree, native: Option<NativeWalk>) -> Self {
        let root = tree.document();
        Self {
            tree,
            nodes: vec![ExternalNode {
                node: root,
                kind: ExternalKind::Document,
            }],
            assertions_started: false,
            native,
        }
    }

    // choose the input mode before building any fixture document
    fn open(
        line: usize,
        fields: &[&str],
        parser: Option<FixtureParser>,
    ) -> Result<Self, ReplayError> {
        require_fields(line, fields, if parser.is_some() { 5 } else { 3 })?;
        validate_label(line, fields[1])?;
        let has_doctype = parse_doctype_presence(line, fields[2])?;
        // the reference builder is used only by the standalone selector witness
        let Some(parse) = parser else {
            return Self::new(line, has_doctype);
        };
        let source = match fields[3] {
            "wave2go" => FixtureSource::Wave2Go,
            "tide" => FixtureSource::Tide,
            _ => return Err(ReplayError::new(line, "unknown native fixture source")),
        };
        let bytes = decode_bytes(line, fields[4])?;
        let tree = parse(&bytes, source).map_err(|error| ReplayError::new(line, error))?;
        // observed doctype presence drives the css contract but must not configure the parser
        if tree.document_has_doctype() != has_doctype {
            return Err(ReplayError::new(line, "native doctype presence mismatch"));
        }
        let walk = NativeWalk::new(&tree, line)?;
        Ok(Self::from_tree(tree, Some(walk)))
    }

    // prevent an oracle from checking only an early prefix of the native output
    fn require_full_projection(&self, line: usize) -> Result<(), ReplayError> {
        // every native object must have one checked reference record
        if self.native.as_ref().is_some_and(|walk| !walk.is_empty()) {
            return Err(ReplayError::new(line, "unobserved native node"));
        }
        Ok(())
    }

    // require the next declared external handle with no gaps or reuse
    fn require_next_id(&self, line: usize, field: &str) -> Result<usize, ReplayError> {
        let id = parse_id(line, field)?;
        // reserve zero for the implicit document root
        if id == 0 || id != self.nodes.len() || id > MAX_EXTERNAL_NODES {
            return Err(ReplayError::new(line, "non-sequential node id"));
        }
        Ok(id)
    }

    // resolve one existing external handle and its declared kind
    fn external(&self, line: usize, field: &str) -> Result<ExternalNode, ReplayError> {
        let id = parse_id(line, field)?;
        self.nodes
            .get(id)
            .copied()
            .ok_or_else(|| ReplayError::new(line, "unknown node id"))
    }

    // allow only roots and elements to receive replayed children
    fn parent(&self, line: usize, field: &str) -> Result<NodeId, ReplayError> {
        let external = self.external(line, field)?;
        // reject leaf identities before invoking storage
        if !matches!(
            external.kind,
            ExternalKind::Document | ExternalKind::Element | ExternalKind::Fragment
        ) {
            return Err(ReplayError::new(line, "node cannot be a parent"));
        }
        Ok(external.node)
    }

    // require an operation target that the wire declared as an element
    fn element(&self, line: usize, field: &str) -> Result<NodeId, ReplayError> {
        let external = self.external(line, field)?;
        // do not let aliased text handles reach selector APIs
        if external.kind != ExternalKind::Element {
            return Err(ReplayError::new(line, "operation target is not an element"));
        }
        Ok(external.node)
    }

    // permit selector scopes only where descendants can exist
    fn scope(&self, line: usize, field: &str) -> Result<NodeId, ReplayError> {
        let external = self.external(line, field)?;
        // selector roots exclude text and opaque leaves
        if !matches!(
            external.kind,
            ExternalKind::Document | ExternalKind::Element | ExternalKind::Fragment
        ) {
            return Err(ReplayError::new(
                line,
                "selector scope cannot have descendants",
            ));
        }
        Ok(external.node)
    }

    // freeze tree construction once oracle assertions begin
    fn require_build_phase(&self, line: usize) -> Result<(), ReplayError> {
        // assertion records observe one final immutable tree
        if self.assertions_started {
            return Err(ReplayError::new(line, "tree record after assertion"));
        }
        Ok(())
    }

    // mark the first record that evaluates the immutable tree
    fn begin_assertions(&mut self) {
        self.assertions_started = true;
    }
}

// decode canonical lowercase hexadecimal UTF-8 including an empty string
fn decode_hex(line: usize, field: &str) -> Result<String, ReplayError> {
    String::from_utf8(decode_bytes(line, field)?)
        .map_err(|_| ReplayError::new(line, "hex is not UTF-8"))
}

// decode native input bytes separately from already decoded observation strings
fn decode_bytes(line: usize, field: &str) -> Result<Vec<u8>, ReplayError> {
    let bytes = field.as_bytes();
    // hexadecimal encodes whole bytes
    if !bytes.len().is_multiple_of(2) {
        return Err(ReplayError::new(line, "odd hexadecimal field"));
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 2);
    // reject uppercase and non-hex input rather than normalizing evidence
    for pair in bytes.chunks_exact(2) {
        let high = hex_nibble(pair[0]).ok_or_else(|| ReplayError::new(line, "invalid hex"))?;
        let low = hex_nibble(pair[1]).ok_or_else(|| ReplayError::new(line, "invalid hex"))?;
        decoded.push((high << 4) | low);
    }
    Ok(decoded)
}

// recognize only canonical lowercase hexadecimal digits
fn hex_nibble(byte: u8) -> Option<u8> {
    // keep the accepted alphabet exact
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// decode an optional field while preserving present empty strings
fn decode_optional_hex(line: usize, field: &str) -> Result<Option<String>, ReplayError> {
    // a dash is the sole missing-value sentinel
    if field == "-" {
        return Ok(None);
    }
    decode_hex(line, field).map(Some)
}

// parse a canonical bounded decimal external id
fn parse_id(line: usize, field: &str) -> Result<usize, ReplayError> {
    // disallow empty values and non-canonical leading zeroes
    if field.is_empty() || (field.len() > 1 && field.starts_with('0')) {
        return Err(ReplayError::new(line, "invalid node id"));
    }
    // accept digits only before integer conversion
    if !field.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ReplayError::new(line, "invalid node id"));
    }
    field
        .parse::<usize>()
        .map_err(|_| ReplayError::new(line, "invalid node id"))
}

// map the stable wire vocabulary to the closed selector set
fn parse_selector(line: usize, key: &str) -> Result<Selector, ReplayError> {
    // reject unknown selectors instead of adding a generic selector engine
    match key {
        "ticket-lookup" => Ok(Selector::TicketLookup),
        "span" => Ok(Selector::Span),
        "vessel-legend" => Ok(Selector::VesselLegend),
        "cell" => Ok(Selector::Cell),
        "direct-span-div" => Ok(Selector::DirectSpanDiv),
        "time-marker" => Ok(Selector::TimeMarker),
        "month-box" => Ok(Selector::MonthBox),
        "month-heading" => Ok(Selector::MonthHeading),
        "cancellation-row" => Ok(Selector::CancellationRow),
        _ => Err(ReplayError::new(line, "unknown selector key")),
    }
}

// parse the ordered unique element ids emitted by querySelectorAll
fn parse_expected_ids(
    document: &Document,
    line: usize,
    field: &str,
) -> Result<Vec<usize>, ReplayError> {
    // a dash represents an empty result list
    if field == "-" {
        return Ok(Vec::new());
    }
    // an empty field is not an alternate empty-list encoding
    if field.is_empty() {
        return Err(ReplayError::new(line, "empty result list"));
    }
    let mut ids = Vec::new();
    // retain wire ordering exactly for the selector comparison
    for item in field.split(',') {
        let id = parse_id(line, item)?;
        let external = document
            .nodes
            .get(id)
            .ok_or_else(|| ReplayError::new(line, "unknown result id"))?;
        // querySelectorAll can return only elements
        if external.kind != ExternalKind::Element {
            return Err(ReplayError::new(line, "result id is not an element"));
        }
        // duplicate result identities cannot be produced by querySelectorAll
        if ids.contains(&id) {
            return Err(ReplayError::new(line, "duplicate result id"));
        }
        ids.push(id);
    }
    Ok(ids)
}

// require an exact field count for one record type
fn require_fields(line: usize, fields: &[&str], count: usize) -> Result<(), ReplayError> {
    // field count is part of the evidence framing
    if fields.len() != count {
        return Err(ReplayError::new(line, "wrong field count"));
    }
    Ok(())
}

// validate a bounded opaque document label without retaining it
fn validate_label(line: usize, label: &str) -> Result<(), ReplayError> {
    // labels are diagnostics, not a second unbounded payload channel
    if label.is_empty() || label.len() > 256 || label.chars().any(char::is_control) {
        return Err(ReplayError::new(line, "invalid document label"));
    }
    Ok(())
}

// recover doctype presence from pinned JSDOM's HTML-only compatibility value
fn parse_doctype_presence(line: usize, compat_mode: &str) -> Result<bool, ReplayError> {
    // JSDOM reports CSS1Compat for any HTML doctype and BackCompat without one
    match compat_mode {
        "CSS1Compat" => Ok(true),
        "BackCompat" => Ok(false),
        _ => Err(ReplayError::new(line, "invalid document mode")),
    }
}

// append one named element and preserve its declared external identity
fn append_element(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 9)?;
    document.require_build_phase(line)?;
    document.require_next_id(line, fields[1])?;
    let parent = document.parent(line, fields[2])?;
    let namespace = decode_hex(line, fields[3])?;
    let local = decode_hex(line, fields[4])?;
    let prefix = decode_optional_hex(line, fields[5])?;
    let id = decode_optional_hex(line, fields[6])?;
    let class = decode_optional_hex(line, fields[7])?;
    let href = decode_optional_hex(line, fields[8])?;
    // an element local name is never empty after HTML parsing
    if local.is_empty() {
        return Err(ReplayError::new(line, "empty element local name"));
    }

    let mut attrs = Vec::with_capacity(3);
    // retain the three selector-visible attributes when present
    if let Some(value) = id.as_deref() {
        attrs.push(Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: "id",
            },
            value,
        });
    }
    // class matching uses the exact raw DOM attribute
    if let Some(value) = class.as_deref() {
        attrs.push(Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: "class",
            },
            value,
        });
    }
    // ticket lookup matching uses the exact raw href
    if let Some(value) = href.as_deref() {
        attrs.push(Attribute {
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
                prefix: prefix.as_deref(),
                namespace: &namespace,
                local: &local,
            },
            &attrs,
            flags,
        )
        .map_err(|error| ReplayError::tree(line, error))?;
    let appended = document
        .tree
        .append(parent, Item::Node(node))
        .map_err(|error| ReplayError::tree(line, error))?;
    // a new detached element must retain its created identity
    if appended != node {
        return Err(ReplayError::new(line, "element identity changed on append"));
    }
    document.nodes.push(ExternalNode {
        node,
        kind: ExternalKind::Element,
    });
    counts.nodes += 1;
    Ok(())
}

// append one exact text callback and verify any explicit coalescing
fn append_text(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 4)?;
    document.require_build_phase(line)?;
    document.require_next_id(line, fields[1])?;
    let parent = document.parent(line, fields[2])?;
    let text = decode_hex(line, fields[3])?;
    let previous = document
        .tree
        .last_child(parent)
        .map_err(|error| ReplayError::tree(line, error))?;
    let previous_text = previous
        .map(|node| {
            document
                .tree
                .text(node)
                .map(|part| part.map(str::to_owned))
                .map_err(|error| ReplayError::tree(line, error))
        })
        .transpose()?
        .flatten();
    let node = document
        .tree
        .append(parent, Item::Text(&text))
        .map_err(|error| ReplayError::tree(line, error))?;
    let stored = document
        .tree
        .text(node)
        .map_err(|error| ReplayError::tree(line, error))?
        .ok_or_else(|| ReplayError::new(line, "text append returned a non-text node"))?;
    // prove the new callback bytes survived storage in order
    if let Some(mut expected) = previous_text {
        expected.push_str(&text);
        // adjacent text callbacks must coalesce only into their predecessor
        if previous != Some(node) || stored != expected {
            return Err(ReplayError::new(line, "invalid text coalescing"));
        }
        counts.coalesced_text_segments += 1;
    } else if stored != text {
        return Err(ReplayError::new(line, "text bytes changed on append"));
    }
    document.nodes.push(ExternalNode {
        node,
        kind: ExternalKind::Text,
    });
    counts.nodes += 1;
    counts.text_segments += 1;
    Ok(())
}

// append one opaque non-text leaf used to preserve sibling ordering
fn append_opaque(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 3)?;
    document.require_build_phase(line)?;
    document.require_next_id(line, fields[1])?;
    let parent = document.parent(line, fields[2])?;
    let node = document
        .tree
        .create_leaf()
        .map_err(|error| ReplayError::tree(line, error))?;
    let appended = document
        .tree
        .append(parent, Item::Node(node))
        .map_err(|error| ReplayError::tree(line, error))?;
    // an opaque leaf keeps its detached identity
    if appended != node {
        return Err(ReplayError::new(line, "opaque identity changed on append"));
    }
    document.nodes.push(ExternalNode {
        node,
        kind: ExternalKind::Opaque,
    });
    counts.nodes += 1;
    Ok(())
}

// publish a template's already allocated detached contents root
fn append_fragment(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 3)?;
    document.require_build_phase(line)?;
    document.require_next_id(line, fields[1])?;
    let template = document.element(line, fields[2])?;
    let fragment = document
        .tree
        .template_contents(template)
        .map_err(|error| ReplayError::tree(line, error))?
        .ok_or_else(|| ReplayError::new(line, "fragment owner is not a template"))?;
    let parent = document
        .tree
        .parent(fragment)
        .map_err(|error| ReplayError::tree(line, error))?;
    // template contents remain a detached selector root
    if parent.is_some() {
        return Err(ReplayError::new(line, "template fragment is attached"));
    }
    // the same contents root can be declared only once
    if document
        .nodes
        .iter()
        .any(|external| external.node == fragment)
    {
        return Err(ReplayError::new(line, "template fragment already declared"));
    }
    document.nodes.push(ExternalNode {
        node: fragment,
        kind: ExternalKind::Fragment,
    });
    counts.nodes += 1;
    Ok(())
}

// compare ordered selector results and the corresponding first match
fn check_query(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 4)?;
    document.begin_assertions();
    let scope = document.scope(line, fields[1])?;
    let selector = parse_selector(line, fields[2])?;
    let expected = parse_expected_ids(document, line, fields[3])?;
    let mut position = 0;
    let mut ordered = true;
    selectors::visit_matches(&document.tree, scope, selector, |node| {
        // compare handles in place instead of allocating a second result list
        ordered &= expected
            .get(position)
            .is_some_and(|id| document.nodes[*id].node == node);
        position += 1;
        ControlFlow::Continue(())
    })
    .map_err(|error| ReplayError::tree(line, error))?;
    // ordered querySelectorAll parity is byte-for-byte wire evidence
    if !ordered || position != expected.len() {
        return Err(ReplayError::new(line, "ordered selector result mismatch"));
    }
    let first = selectors::first_match(&document.tree, scope, selector)
        .map_err(|error| ReplayError::tree(line, error))?;
    let expected_first = expected.first().map(|id| document.nodes[*id].node);
    // querySelector parity must agree with the first ordered result
    if first != expected_first {
        return Err(ReplayError::new(line, "first selector result mismatch"));
    }
    counts.queries += 1;
    Ok(())
}

// compare the one supported class predicate against the oracle
fn check_predicate(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 4)?;
    document.begin_assertions();
    let element = document.element(line, fields[1])?;
    // keep the predicate vocabulary closed
    if fields[2] != "pm" {
        return Err(ReplayError::new(line, "unknown predicate key"));
    }
    let expected = match fields[3] {
        "0" => false,
        "1" => true,
        _ => return Err(ReplayError::new(line, "invalid predicate result")),
    };
    let actual = selectors::has_html_class(&document.tree, element, "pm")
        .map_err(|error| ReplayError::tree(line, error))?;
    // class token matching must equal the DOM oracle
    if actual != expected {
        return Err(ReplayError::new(line, "predicate result mismatch"));
    }
    counts.predicates += 1;
    Ok(())
}

// compare the fixed closest-row ancestor result
fn check_row(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 3)?;
    document.begin_assertions();
    let element = document.element(line, fields[1])?;
    let expected = if fields[2] == "-" {
        None
    } else {
        let id = parse_id(line, fields[2])?;
        let external = document
            .nodes
            .get(id)
            .ok_or_else(|| ReplayError::new(line, "unknown row result id"))?;
        // closest tr can return only a declared element
        if external.kind != ExternalKind::Element {
            return Err(ReplayError::new(line, "row result is not an element"));
        }
        Some(external.node)
    };
    let actual = selectors::closest_row(&document.tree, element)
        .map_err(|error| ReplayError::tree(line, error))?;
    // closest must include the target itself exactly as the DOM method does
    if actual != expected {
        return Err(ReplayError::new(line, "closest row mismatch"));
    }
    counts.rows += 1;
    Ok(())
}

// compare bounded descendant text in tree order
fn check_text(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    require_fields(line, fields, 3)?;
    document.begin_assertions();
    let element = document.element(line, fields[1])?;
    let expected = decode_hex(line, fields[2])?;
    let actual = selectors::text_content(&document.tree, element, MAX_TEXT_BYTES)
        .map_err(|error| ReplayError::tree(line, error))?;
    // retain exact DOM text bytes including whitespace
    if actual != expected {
        return Err(ReplayError::new(line, "text content mismatch"));
    }
    counts.text_checks += 1;
    Ok(())
}

// replay complete framed input and return only aggregate success counts
#[cfg(any(test, not(ferry_html5ever_fixture_replay)))]
fn replay(input: &[u8]) -> Result<Counts, ReplayError> {
    replay_with(input, None)
}

// compare only the tree returned by the configured native fixture parser
#[cfg(any(test, ferry_html5ever_fixture_replay))]
fn replay_native(input: &[u8], parse: FixtureParser) -> Result<Counts, ReplayError> {
    replay_with(input, Some(parse))
}

// share the exact observation grammar and comparison between both entry points
fn replay_with(input: &[u8], native_parser: Option<FixtureParser>) -> Result<Counts, ReplayError> {
    // reject unbounded or empty evidence before UTF-8 decoding
    if input.is_empty() || input.len() > MAX_INPUT_BYTES {
        return Err(ReplayError::new(0, "input size out of bounds"));
    }
    // line framing is canonical LF with a required final terminator
    if !input.ends_with(b"\n") || input.contains(&b'\r') {
        return Err(ReplayError::new(0, "invalid line framing"));
    }
    let input =
        std::str::from_utf8(input).map_err(|_| ReplayError::new(0, "input is not UTF-8"))?;
    let mut counts = Counts::default();
    let mut current: Option<Document> = None;

    // process every non-empty framed record exactly once
    for (offset, record) in input[..input.len() - 1].split('\n').enumerate() {
        let line = offset + 1;
        // blank records are never padding
        if record.is_empty() {
            return Err(ReplayError::new(line, "empty record"));
        }
        let fields = record.split('\t').collect::<Vec<_>>();
        // dispatch only the closed protocol vocabulary
        match fields[0] {
            "DOC" => {
                // documents cannot overlap
                if current.is_some() {
                    return Err(ReplayError::new(line, "nested document"));
                }
                current = Some(Document::open(line, &fields, native_parser)?);
                counts.documents += 1;
            }
            "END" => {
                require_fields(line, &fields, 1)?;
                // every end closes exactly one active document
                let document = current
                    .take()
                    .ok_or_else(|| ReplayError::new(line, "end without document"))?;
                document.require_full_projection(line)?;
            }
            "E" | "T" | "O" | "F" | "Q" | "P" | "R" | "X" => {
                let document = current
                    .as_mut()
                    .ok_or_else(|| ReplayError::new(line, "record outside document"))?;
                // native topology is observed and never reconstructed from peer records
                if document.native.is_some() && matches!(fields[0], "E" | "T" | "O" | "F") {
                    native::observe_node(document, &mut counts, line, &fields)?;
                    continue;
                }
                // compare any queries only after all native nodes were observed
                if matches!(fields[0], "Q" | "P" | "R" | "X") {
                    document.require_full_projection(line)?;
                }
                // route each record to its one bounded operation
                match fields[0] {
                    "E" => append_element(document, &mut counts, line, &fields)?,
                    "T" => append_text(document, &mut counts, line, &fields)?,
                    "O" => append_opaque(document, &mut counts, line, &fields)?,
                    "F" => append_fragment(document, &mut counts, line, &fields)?,
                    "Q" => check_query(document, &mut counts, line, &fields)?,
                    "P" => check_predicate(document, &mut counts, line, &fields)?,
                    "R" => check_row(document, &mut counts, line, &fields)?,
                    "X" => check_text(document, &mut counts, line, &fields)?,
                    _ => unreachable!("closed record dispatch"),
                }
            }
            _ => return Err(ReplayError::new(line, "unknown record type")),
        }
    }
    // the final document must have an explicit end marker
    if current.is_some() {
        return Err(ReplayError::new(0, "unterminated document"));
    }
    // require at least one complete document as a positive control
    if counts.documents == 0 {
        return Err(ReplayError::new(0, "no documents"));
    }
    Ok(counts)
}

// read only bounded stdin and emit a compact success summary
fn run() -> Result<(), ReplayError> {
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| ReplayError::new(0, "stdin read failed"))?;
    // the extra byte distinguishes a full valid input from overflow
    if input.len() > MAX_INPUT_BYTES {
        return Err(ReplayError::new(0, "input size out of bounds"));
    }
    #[cfg(ferry_html5ever_fixture_replay)]
    let (counts, mode) = {
        let counts = replay_native(&input, native::parse_candidate)?;
        // a matching subset is not evidence for the complete pinned corpus
        if counts != REQUIRED_NATIVE_CORPUS {
            return Err(ReplayError::new(0, "incomplete native corpus"));
        }
        (counts, "native ")
    };
    #[cfg(not(ferry_html5ever_fixture_replay))]
    let (counts, mode) = (replay(&input)?, "");
    println!(
        "ok {mode}docs={} nodes={} text={} coalesced={} q={} p={} r={} x={}",
        counts.documents,
        counts.nodes,
        counts.text_segments,
        counts.coalesced_text_segments,
        counts.queries,
        counts.predicates,
        counts.rows,
        counts.text_checks
    );
    Ok(())
}

#[cfg(test)]
#[path = "html_native_replay_tests.rs"]
mod native_tests;

// fail closed without printing any replay-controlled bytes
fn main() {
    // preserve a nonzero process result for malformed or mismatched evidence
    if let Err(error) = run() {
        eprintln!("fixed-selector replay failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // encode trusted fixture strings through the same lowercase wire alphabet
    fn hex(value: &str) -> String {
        value
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    // build a minimal selector fixture with both matching and empty controls
    fn fixture(span_result: &str) -> Vec<u8> {
        format!(
            concat!(
                "DOC\tselector-controls\tCSS1Compat\n",
                "E\t1\t0\t{}\t{}\t-\t-\t-\t-\n",
                "E\t2\t1\t{}\t{}\t-\t-\t{}\t-\n",
                "T\t3\t2\t{}\n",
                "T\t4\t2\t{}\n",
                "O\t5\t1\n",
                "Q\t1\tspan\t{}\n",
                "Q\t2\tspan\t-\n",
                "P\t2\tpm\t1\n",
                "R\t2\t-\n",
                "X\t1\t{}\n",
                "END\n"
            ),
            hex(HTML_NAMESPACE),
            hex("div"),
            hex(HTML_NAMESPACE),
            hex("span"),
            hex("pm secondary"),
            hex("a"),
            hex("b"),
            span_result,
            hex("ab")
        )
        .into_bytes()
    }

    #[test]
    // accept ordered and empty selector controls while reporting text coalescing
    fn replays_positive_and_negative_controls() {
        let counts = replay(&fixture("2")).expect("valid replay");
        assert_eq!(counts.documents, 1);
        assert_eq!(counts.nodes, 5);
        assert_eq!(counts.queries, 2);
        assert_eq!(counts.coalesced_text_segments, 1);
    }

    #[test]
    // reject an oracle result that disagrees with the fixed selector
    fn rejects_selector_mismatch() {
        let error = replay(&fixture("-")).expect_err("mismatch must fail");
        assert_eq!(error.reason, "ordered selector result mismatch");
    }

    #[test]
    // reject uppercase hexadecimal instead of normalizing oracle evidence
    fn rejects_noncanonical_hexadecimal() {
        let input = b"DOC\thex-control\tCSS1Compat\nE\t1\t0\t\t4A\t-\t-\t-\t-\nEND\n";
        let error = replay(input).expect_err("uppercase hex must fail");
        assert_eq!(error.reason, "invalid hex");
    }

    #[test]
    // apply BackCompat folding without changing classList matching
    fn replays_backcompat_doctype_absence_separately_from_class_list() {
        let input = format!(
            concat!(
                "DOC\tquirks-control\tBackCompat\n",
                "E\t1\t0\t{}\t{}\t-\t-\t-\t-\n",
                "E\t2\t1\t{}\t{}\t-\t-\t{}\t-\n",
                "Q\t1\ttime-marker\t2\n",
                "P\t2\tpm\t0\n",
                "END\n"
            ),
            hex(HTML_NAMESPACE),
            hex("div"),
            hex(HTML_NAMESPACE),
            hex("i"),
            hex("PM")
        );
        let counts = replay(input.as_bytes()).expect("valid quirks replay");
        assert_eq!(counts.queries, 1);
        assert_eq!(counts.predicates, 1);
    }

    #[test]
    // reject mutations after the first immutable-tree assertion
    fn rejects_tree_records_after_assertions() {
        let input = format!(
            concat!(
                "DOC\tphase-control\tCSS1Compat\n",
                "E\t1\t0\t{}\t{}\t-\t-\t-\t-\n",
                "Q\t1\tspan\t-\n",
                "O\t2\t1\n",
                "END\n"
            ),
            hex(HTML_NAMESPACE),
            hex("div")
        );
        let error = replay(input.as_bytes()).expect_err("late mutation must fail");
        assert_eq!(error.reason, "tree record after assertion");
    }
}
