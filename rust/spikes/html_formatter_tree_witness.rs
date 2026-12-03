//! Shared exact tree checks for the formatter's bounded witness replays.

use html_formatter_home_tree::{ElementClass, Kind, Node, NodeId, Tree};
use std::collections::HashSet;
use std::io::{self, Read};

pub const MAX_WITNESS: usize = 128 * 1024;
pub const MAX_PER_CASE: usize = 256;
pub type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

pub struct WitnessCase<'a, I> {
    pub label: &'a str,
    pub input: Vec<I>,
    pub rows: Vec<&'a str>,
    pub bases: &'a str,
}

// decode canonical lowercase fixture digits only
fn nibble(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err("invalid hexadecimal digit"),
    }
}

// preserve all original utf-8 bytes from a canonical fixture field
pub fn string(field: &str) -> TestResult<String> {
    // never accept an incomplete hex byte as empty input
    if !field.len().is_multiple_of(2) {
        return Err("invalid hexadecimal field length".into());
    }
    let bytes = field
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect::<Result<Vec<u8>, &'static str>>()?;
    Ok(String::from_utf8(bytes)?)
}

// admit only complete ordered attribute pairs from a bounded fixture record
pub fn attributes(fields: &[&str]) -> TestResult<Vec<(String, String)>> {
    // require a name and a value for every attribute
    if !fields.len().is_multiple_of(2) || fields.len() > MAX_PER_CASE {
        return Err("invalid effective attribute list".into());
    }
    fields
        .chunks_exact(2)
        .map(|pair| Ok((string(pair[0])?, string(pair[1])?)))
        .collect()
}

// accept only inert bounded case labels in diagnostic messages
pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

// parse a canonical node id without admitting alternate spellings
fn index(field: &str) -> TestResult<usize> {
    let value = field.parse::<usize>()?;
    // row and parent identifiers use the same bounded decimal grammar
    if value >= MAX_PER_CASE || field != value.to_string() {
        return Err("invalid node id".into());
    }
    Ok(value)
}

// compare exact kind, ownership, name, effective attributes and text for one node
fn same_node(order: usize, record: &str, node: &Node<'_>) -> TestResult<bool> {
    let fields: Vec<_> = record.split('\t').collect();
    let ["N", wire, parent, class, payload @ ..] = fields.as_slice() else {
        return Err("malformed node record".into());
    };
    // only the implicit document root has no parent
    let expected_parent = if *parent == "-" {
        None
    } else {
        Some(index(parent)?)
    };
    // validate preorder ids and match the candidate's actual parent link
    if index(wire)? != order || expected_parent != node.parent.map(NodeId::index) {
        return Ok(false);
    }
    Ok(match (&node.kind, *class, payload) {
        (Kind::Root, "root", [])
        | (Kind::Comment, "comment", [])
        | (Kind::Directive, "directive", []) => true,
        (Kind::Text(text), "text", [expected]) => text.as_ref() == string(expected)?,
        (
            Kind::Element {
                name,
                attributes: actual,
                class,
            },
            wire_class,
            [expected, attrs @ ..],
        ) => {
            let kind = match class {
                ElementClass::Tag => "tag",
                ElementClass::Script => "script",
                ElementClass::Style => "style",
            };
            let expected_attrs = attributes(attrs)?;
            kind == wire_class
                && *name == string(expected)?
                && actual.len() == expected_attrs.len()
                && actual
                    .iter()
                    .zip(expected_attrs)
                    .all(|(actual, (name, value))| actual.name == name && actual.value == value)
        }
        _ => false,
    })
}

#[derive(Clone, Copy, Default)]
struct Links {
    first_child: Option<usize>,
    last_child: Option<usize>,
    sibling: Option<usize>,
}

// derive every child and sibling edge from independently matched parent records
fn same_links(nodes: &[Node<'_>]) -> bool {
    let mut expected = vec![Links::default(); nodes.len()];
    // the exact parent and observed node order determine the full traversable tree
    for (id, node) in nodes.iter().enumerate().skip(1) {
        let Some(parent) = node.parent.map(NodeId::index) else {
            return false;
        };
        // preorder requires each parent before its descendants
        if parent >= id {
            return false;
        }
        // the previous child points to this sibling in the reference order
        if let Some(sibling) = expected[parent].last_child.replace(id) {
            expected[sibling].sibling = Some(id);
        } else {
            expected[parent].first_child = Some(id);
        }
    }
    nodes.iter().zip(expected).all(|(actual, expected)| {
        actual.first_child.map(NodeId::index) == expected.first_child
            && actual.next_sibling.map(NodeId::index) == expected.sibling
    })
}

// compare one complete tree and its default roots without printing fixture contents
pub fn verify_tree(
    label: &str,
    tree: &Tree<'_>,
    rows: Vec<&str>,
    wire_bases: &str,
) -> TestResult<(usize, usize)> {
    // a matching prefix is not sufficient
    if rows.len() != tree.nodes().len() {
        return Err(format!("{label}: node count differs").into());
    }
    // every allocation has one matched projection row in document order
    for (id, (expected, node)) in rows.into_iter().zip(tree.nodes()).enumerate() {
        // report only the position of a disagreement
        if !same_node(id, expected, node)? {
            return Err(format!("{label}: node differs at {id}").into());
        }
    }
    // reject a traversal-link defect even if the arena order and roots are unchanged
    if !same_links(tree.nodes()) {
        return Err(format!("{label}: child or sibling linkage differs").into());
    }
    let expected_bases = if wire_bases == "-" {
        Vec::new()
    } else {
        wire_bases
            .split(',')
            .map(index)
            .collect::<TestResult<Vec<_>>>()?
    };
    let bases = tree
        .default_bases()
        .map_err(|error| format!("{label}: base selection error {error:?}"))?;
    // default selection preserves the exact original order of chosen roots
    if bases.iter().copied().map(NodeId::index).ne(expected_bases) {
        return Err(format!("{label}: base roots differ").into());
    }
    Ok((tree.nodes().len(), bases.len()))
}

// parse one exact framed corpus and compare only complete typed cases
fn witness<'a, I, P, C>(
    input: &'a str,
    mut parse_input: P,
    mut compare: C,
) -> TestResult<(usize, usize, usize)>
where
    P: FnMut(&[&str]) -> TestResult<I>,
    C: FnMut(WitnessCase<'a, I>) -> TestResult<(usize, usize)>,
{
    struct Active<'a, I> {
        label: &'a str,
        input: Vec<I>,
        rows: Option<Vec<&'a str>>,
        bases: Option<&'a str>,
    }

    let body = input.strip_suffix('\n').ok_or("missing final terminator")?;
    let mut active = None::<Active<'_, I>>;
    let mut labels = HashSet::new();
    let (mut cases, mut nodes, mut bases) = (0, 0, 0);
    // process every row including malformed empty records
    for record in body.split('\n') {
        let fields: Vec<_> = record.split('\t').collect();
        match fields.as_slice() {
            ["CASE", label] if active.is_none() => {
                // labels are unique inert diagnostics and never contain markup
                if !valid_label(label) || !labels.insert(*label) {
                    return Err("invalid or duplicate witness label".into());
                }
                active = Some(Active {
                    label,
                    input: Vec::new(),
                    rows: None,
                    bases: None,
                });
            }
            ["EXPECT"] => {
                let case = active.as_mut().ok_or("expected section outside case")?;
                // one marker separates typed input from observations
                if case.rows.is_some() {
                    return Err("duplicate expected marker".into());
                }
                case.rows = Some(Vec::new());
            }
            ["BASE", wire] => {
                let case = active.as_mut().ok_or("base roots outside case")?;
                // roots are the final observation in each complete case
                if case.rows.is_none() || case.bases.replace(wire).is_some() {
                    return Err("invalid base observation order".into());
                }
            }
            ["END"] => {
                let case = active.take().ok_or("end outside case")?;
                let (node_count, base_count) = compare(WitnessCase {
                    label: case.label,
                    input: case.input,
                    rows: case.rows.ok_or("missing node observation section")?,
                    bases: case.bases.ok_or("missing default bases observation")?,
                })?;
                (cases, nodes, bases) = (cases + 1, nodes + node_count, bases + base_count);
            }
            _ => {
                let case = active.as_mut().ok_or("record outside case")?;
                // cap typed input and observation records independently
                if let Some(rows) = case.rows.as_mut() {
                    // accept only node rows before the single root record
                    if case.bases.is_some() || rows.len() == MAX_PER_CASE || fields[0] != "N" {
                        return Err("invalid node observation record".into());
                    }
                    rows.push(record);
                } else {
                    // prevent a silent unbounded input prelude
                    if case.input.len() == MAX_PER_CASE {
                        return Err("too many input events".into());
                    }
                    case.input.push(parse_input(&fields)?);
                }
            }
        }
    }
    // do not publish counts from a missing terminator or empty corpus
    if active.is_some() || cases == 0 {
        return Err("incomplete formatter witness".into());
    }
    Ok((cases, nodes, bases))
}

// read capped stdin and print one stable aggregate result
pub fn run<I, P, C>(parse_input: P, compare: C) -> TestResult<()>
where
    P: FnMut(&[&str]) -> TestResult<I>,
    C: for<'a> FnMut(WitnessCase<'a, I>) -> TestResult<(usize, usize)>,
{
    let mut input = Vec::new();
    io::stdin()
        .take((MAX_WITNESS + 1) as u64)
        .read_to_end(&mut input)?;
    // reject overflow instead of treating a prefix as full evidence
    if input.len() > MAX_WITNESS {
        return Err("witness exceeds input cap".into());
    }
    let (cases, nodes, bases) = witness(std::str::from_utf8(&input)?, parse_input, compare)?;
    println!("matched {cases} home trees, {nodes} nodes and {bases} base roots");
    Ok(())
}
