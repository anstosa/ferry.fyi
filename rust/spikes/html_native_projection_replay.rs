//! Compare the parser's own tree against the pinned peer's projected nodes.

use super::{
    Counts, Document, ExternalKind, ExternalNode, MAX_EXTERNAL_NODES, NodeId, ReplayError, Tree,
    decode_hex, decode_optional_hex, parse_id, require_fields,
};

#[derive(Clone, Copy)]
struct Pending {
    node: NodeId,
    parent: usize,
    fragment: bool,
}

pub(super) struct NativeWalk {
    pending: Vec<Pending>,
    seen: usize,
}

impl NativeWalk {
    // traverse all projected native nodes after the implicit document root
    pub(super) fn new(tree: &Tree, line: usize) -> Result<Self, ReplayError> {
        let mut walk = Self {
            pending: Vec::new(),
            seen: 0,
        };
        walk.push_children(tree, tree.document(), 0, line)?;
        Ok(walk)
    }

    // expose exhaustion without consuming any native node
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    // keep the combined visited and queued view inside the wire node bound
    fn push(&mut self, node: Pending, line: usize) -> Result<(), ReplayError> {
        // also reject a sibling cycle instead of indefinitely queuing new work
        if self.seen + self.pending.len() >= MAX_EXTERNAL_NODES {
            return Err(ReplayError::new(line, "native projection node limit"));
        }
        self.pending.push(node);
        Ok(())
    }

    // enqueue ordinary children in reverse because the next item pops from the tail
    fn push_children(
        &mut self,
        tree: &Tree,
        node: NodeId,
        parent: usize,
        line: usize,
    ) -> Result<(), ReplayError> {
        let start = self.pending.len();
        let mut child = tree
            .first_child(node)
            .map_err(|error| ReplayError::tree(line, error))?;
        // read only native child and sibling links
        while let Some(node) = child {
            self.push(
                Pending {
                    node,
                    parent,
                    fragment: false,
                },
                line,
            )?;
            child = tree
                .next_sibling(node)
                .map_err(|error| ReplayError::tree(line, error))?;
        }
        self.pending[start..].reverse();
        Ok(())
    }

    // visit exactly one native node and enqueue its ordinary and owned fragment children
    fn next(&mut self, tree: &Tree, line: usize) -> Result<(Pending, ExternalKind), ReplayError> {
        let item = self
            .pending
            .pop()
            .ok_or_else(|| ReplayError::new(line, "extra reference node"))?;
        self.seen += 1;
        self.push_children(tree, item.node, self.seen, line)?;
        // template ownership has its own projection record before normal children
        if item.fragment {
            return Ok((item, ExternalKind::Fragment));
        }
        let is_element = tree
            .is_element(item.node)
            .map_err(|error| ReplayError::tree(line, error))?;
        // only elements may own a detached template fragment
        if is_element {
            let contents = tree
                .template_contents(item.node)
                .map_err(|error| ReplayError::tree(line, error))?;
            // visit the fragment before already queued ordinary children
            if let Some(node) = contents {
                self.push(
                    Pending {
                        node,
                        parent: self.seen,
                        fragment: true,
                    },
                    line,
                )?;
            }
            return Ok((item, ExternalKind::Element));
        }
        let is_text = tree
            .text(item.node)
            .map_err(|error| ReplayError::tree(line, error))?
            .is_some();
        Ok((
            item,
            if is_text {
                ExternalKind::Text
            } else {
                ExternalKind::Opaque
            },
        ))
    }
}

// assign external ids only after each peer observation matches the independent native node
pub(super) fn observe_node(
    document: &mut Document,
    counts: &mut Counts,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    document.require_build_phase(line)?;
    let (expected, field_count) = match fields[0] {
        "E" => (ExternalKind::Element, 9),
        "T" => (ExternalKind::Text, 4),
        "O" => (ExternalKind::Opaque, 3),
        "F" => (ExternalKind::Fragment, 3),
        _ => return Err(ReplayError::new(line, "invalid native observation")),
    };
    require_fields(line, fields, field_count)?;
    document.require_next_id(line, fields[1])?;
    let parent = parse_id(line, fields[2])?;
    let (item, actual) = document
        .native
        .as_mut()
        .expect("native walk selected")
        .next(&document.tree, line)?;
    // parent ids are from the native traversal, not from lookup by peer ids
    if item.parent != parent || actual != expected {
        return Err(ReplayError::new(line, "native kind or parent mismatch"));
    }
    // keep the checked projection to the exact observable peer fields
    match actual {
        ExternalKind::Element => compare_element(&document.tree, item.node, line, fields)?,
        ExternalKind::Text => {
            let text = document
                .tree
                .text(item.node)
                .map_err(|error| ReplayError::tree(line, error))?;
            // compare one retained node rather than coalescing the oracle's bytes into it
            if text != Some(decode_hex(line, fields[3])?.as_str()) {
                return Err(ReplayError::new(line, "native text node mismatch"));
            }
            counts.text_segments += 1;
        }
        ExternalKind::Fragment | ExternalKind::Opaque => {}
        ExternalKind::Document => {
            return Err(ReplayError::new(line, "unexpected native document node"));
        }
    }
    document.nodes.push(ExternalNode {
        node: item.node,
        kind: actual,
    });
    counts.nodes += 1;
    Ok(())
}

// compare exact names and the three raw attributes the selector corpus consumes
fn compare_element(
    tree: &Tree,
    node: NodeId,
    line: usize,
    fields: &[&str],
) -> Result<(), ReplayError> {
    let actual = tree
        .element_name(node)
        .map_err(|error| ReplayError::tree(line, error))?;
    // a missing prefix is different from a present empty string
    if actual.namespace != decode_hex(line, fields[3])?
        || actual.local != decode_hex(line, fields[4])?
        || actual.prefix != decode_optional_hex(line, fields[5])?.as_deref()
    {
        return Err(ReplayError::new(line, "native element name mismatch"));
    }
    // compare raw content rather than normalized class tokens or resolved urls
    for (name, field) in ["id", "class", "href"].into_iter().zip(&fields[6..9]) {
        let actual = tree
            .attribute(node, "", name)
            .map_err(|error| ReplayError::tree(line, error))?;
        // an absent attribute differs from a present empty value
        if actual != decode_optional_hex(line, field)?.as_deref() {
            return Err(ReplayError::new(line, "native attribute mismatch"));
        }
    }
    Ok(())
}

// feed only source bytes and limits to the independently linked candidate
#[cfg(ferry_html5ever_fixture_replay)]
pub(super) fn parse_candidate(
    bytes: &[u8],
    source: super::FixtureSource,
) -> Result<Tree, &'static str> {
    use ferry_html5ever_wsf_candidate::composition::DocumentLimits;
    use ferry_html5ever_wsf_candidate::composition::ingress::{DecodeLimits, HtmlByteSource};
    use ferry_html5ever_wsf_candidate::parse_wsf_document;

    let source = match source {
        super::FixtureSource::Wave2Go => HtmlByteSource::Wave2GoStdout,
        super::FixtureSource::Tide => HtmlByteSource::FetchBodyText,
    };
    // these are corpus bounds rather than a new transport or production cap
    let limits = DocumentLimits {
        decode: DecodeLimits {
            received_bytes: super::MAX_INPUT_BYTES,
            text_bytes: super::MAX_INPUT_BYTES,
        },
        nodes: MAX_EXTERNAL_NODES * 2 + 1,
        retained_text_bytes: super::MAX_TEXT_BYTES,
        elements: super::ElementLimits {
            attributes_per_element: 64,
            attributes_total: super::MAX_ATTRIBUTES,
            bytes: super::MAX_ELEMENT_BYTES,
        },
    };
    parse_wsf_document(bytes, source, limits).map_err(|_| "native parser rejected fixture")
}
