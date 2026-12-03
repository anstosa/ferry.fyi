//! Bounded tree mutation kernel underneath a future HTML5 parser sink.
//! No markup is parsed here; handles are local to one tree.

use std::num::NonZeroUsize;

#[path = "html_tree_element_data.rs"]
mod element_data;
pub(crate) use element_data::AttributeView;
pub use element_data::{Attribute, ElementFlags, ElementLimits, QualifiedName};
use element_data::{ElementId, ElementStore};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NodeId(NonZeroUsize);

impl NodeId {
    // use one-based handles so empty links fit in one machine word
    fn index(self) -> usize {
        self.0.get() - 1
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeError {
    InvalidNode,
    InvalidParent,
    InvalidChild,
    DetachedSibling,
    Cycle,
    NodeLimit,
    TextLimit,
    AttributeLimit,
    ElementBytesLimit,
    MissingElementData,
    DuplicateDoctype,
    ImportedDoctype,
    DiagnosticOverflow,
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentMode {
    NoQuirks,
    LimitedQuirks,
    Quirks,
}

pub enum Item<'a> {
    Node(NodeId),
    Text(&'a str),
}

enum Kind {
    Document,
    Element {
        template: Option<NodeId>,
        data: Option<ElementId>,
    },
    TemplateContents {
        owner: NodeId,
    },
    Text(String),
    Leaf,
}

#[derive(Default)]
struct Links {
    parent: Option<NodeId>,
    previous: Option<NodeId>,
    next: Option<NodeId>,
    first: Option<NodeId>,
    last: Option<NodeId>,
}

struct Node {
    links: Links,
    kind: Kind,
}

enum DoctypeEvidence {
    Parsed(Option<NodeId>),
    Reference(bool),
}

pub struct Tree {
    nodes: Vec<Node>,
    elements: ElementStore,
    document_mode: DocumentMode,
    doctype: DoctypeEvidence,
    parse_errors: usize,
    node_limit: usize,
    text_byte_limit: usize,
    text_bytes: usize,
}

impl Tree {
    // count the document itself toward the retained nodes
    pub fn new(node_limit: usize, text_byte_limit: usize) -> Result<Self, TreeError> {
        Self::with_element_limits(node_limit, text_byte_limit, ElementLimits::default())
    }

    // fix all logical storage budgets before accepting parser data
    pub fn with_element_limits(
        node_limit: usize,
        text_byte_limit: usize,
        element_limits: ElementLimits,
    ) -> Result<Self, TreeError> {
        Self::new_document(
            node_limit,
            text_byte_limit,
            element_limits,
            DoctypeEvidence::Parsed(None),
        )
    }

    // construct a projection whose imported doctype node is already opaque
    pub fn with_reference_doctype(
        node_limit: usize,
        text_byte_limit: usize,
        element_limits: ElementLimits,
        present: bool,
    ) -> Result<Self, TreeError> {
        Self::new_document(
            node_limit,
            text_byte_limit,
            element_limits,
            DoctypeEvidence::Reference(present),
        )
    }

    // establish doctype provenance before allocating the document root
    fn new_document(
        node_limit: usize,
        text_byte_limit: usize,
        element_limits: ElementLimits,
        doctype: DoctypeEvidence,
    ) -> Result<Self, TreeError> {
        let mut tree = Self {
            nodes: Vec::new(),
            elements: ElementStore::new(element_limits),
            document_mode: DocumentMode::NoQuirks,
            doctype,
            parse_errors: 0,
            node_limit,
            text_byte_limit,
            text_bytes: 0,
        };
        tree.reserve_nodes(1)?;
        tree.push(Kind::Document);
        Ok(tree)
    }

    // retain the latest mode from the parser's document callback
    pub fn set_document_mode(&mut self, mode: DocumentMode) {
        self.document_mode = mode;
    }

    // preserve the full parser mode even when the reference selector differs
    pub fn document_mode(&self) -> DocumentMode {
        self.document_mode
    }

    // keep the actual doctype callback separate from parser quirks classification
    pub fn append_doctype_to_document(&mut self) -> Result<(), TreeError> {
        // only a parser-owned tree can receive its first doctype
        match self.doctype {
            DoctypeEvidence::Parsed(None) => {}
            DoctypeEvidence::Parsed(Some(_)) => return Err(TreeError::DuplicateDoctype),
            DoctypeEvidence::Reference(_) => return Err(TreeError::ImportedDoctype),
        }
        self.reserve_nodes(1)?;
        let doctype = self.push(Kind::Leaf);
        self.link(doctype, self.document(), None);
        self.doctype = DoctypeEvidence::Parsed(Some(doctype));
        Ok(())
    }

    // retain the doctype presence that the current Node selector engine observes
    pub fn document_has_doctype(&self) -> bool {
        // imported snapshots report an observation rather than a parser callback
        match self.doctype {
            DoctypeEvidence::Parsed(node) => {
                node.is_some_and(|id| self.nodes[id.index()].links.parent == Some(self.document()))
            }
            DoctypeEvidence::Reference(present) => present,
        }
    }

    // count parser diagnostics without preserving messages or failing the parse
    pub fn record_parse_error(&mut self) -> Result<(), TreeError> {
        self.parse_errors = self
            .parse_errors
            .checked_add(1)
            .ok_or(TreeError::DiagnosticOverflow)?;
        Ok(())
    }

    // expose the exact count after the document is published
    pub fn parse_errors(&self) -> usize {
        self.parse_errors
    }

    // address the one document root
    pub fn document(&self) -> NodeId {
        NodeId(NonZeroUsize::MIN)
    }

    // create a detached element
    pub fn create_element(&mut self) -> Result<NodeId, TreeError> {
        self.reserve_nodes(1)?;
        Ok(self.push_element(None, false))
    }

    // reserve an opaque non-text leaf such as a comment
    pub fn create_leaf(&mut self) -> Result<NodeId, TreeError> {
        self.reserve_nodes(1)?;
        Ok(self.push(Kind::Leaf))
    }

    // allocate the template and its separate contents together
    pub fn create_template(&mut self) -> Result<NodeId, TreeError> {
        self.reserve_nodes(2)?;
        Ok(self.push_element(None, true))
    }

    // publish a named node only after its tree and metadata reservations succeed
    pub fn create_named_element(
        &mut self,
        name: QualifiedName<'_>,
        attrs: &[Attribute<'_>],
        flags: ElementFlags,
    ) -> Result<NodeId, TreeError> {
        self.create_named_element_from(name, attrs, flags)
    }

    // reserve from stable source views before copying the retained bytes
    pub(crate) fn create_named_element_from<A: AttributeView>(
        &mut self,
        name: QualifiedName<'_>,
        attrs: &[A],
        flags: ElementFlags,
    ) -> Result<NodeId, TreeError> {
        self.reserve_nodes(1 + usize::from(flags.template))?;
        let data = self.elements.create(name, attrs, flags)?;
        Ok(self.push_element(Some(data), flags.template))
    }

    // borrow the exact name needed by the parser and fixed selectors
    pub fn element_name(&self, element: NodeId) -> Result<QualifiedName<'_>, TreeError> {
        Ok(self.elements.name(self.element_data(element)?))
    }

    // distinguish a parser-provided integration flag from an inferred name
    pub fn element_flags(&self, element: NodeId) -> Result<ElementFlags, TreeError> {
        Ok(self.elements.flags(self.element_data(element)?))
    }

    // expose ordered attributes without cloning their strings
    pub fn attributes(
        &self,
        element: NodeId,
    ) -> Result<impl Iterator<Item = Attribute<'_>>, TreeError> {
        Ok(self.elements.attributes(self.element_data(element)?))
    }

    // read the first raw value for an exact namespace and local name
    pub fn attribute(
        &self,
        element: NodeId,
        namespace: &str,
        local: &str,
    ) -> Result<Option<&str>, TreeError> {
        Ok(self
            .attributes(element)?
            .find(|attr| attr.name.namespace == namespace && attr.name.local == local)
            .map(|attr| attr.value))
    }

    // extend one element with names not already present
    pub fn add_attrs_if_missing(
        &mut self,
        element: NodeId,
        attrs: &[Attribute<'_>],
    ) -> Result<(), TreeError> {
        self.add_attrs_if_missing_from(element, attrs)
    }

    // append only absent stable views after admission of the whole batch
    pub(crate) fn add_attrs_if_missing_from<A: AttributeView>(
        &mut self,
        element: NodeId,
        attrs: &[A],
    ) -> Result<(), TreeError> {
        let data = self.element_data(element)?;
        self.elements.add_missing(data, attrs)
    }

    // expose template contents without linking them as a child
    pub fn template_contents(&self, node: NodeId) -> Result<Option<NodeId>, TreeError> {
        // only an actual template element owns a contents root
        match &self.get(node)?.kind {
            Kind::Element { template, .. } => Ok(*template),
            _ => Ok(None),
        }
    }

    // read the recorded parent for one handle
    pub fn parent(&self, node: NodeId) -> Result<Option<NodeId>, TreeError> {
        Ok(self.get(node)?.links.parent)
    }

    // start a forward walk without allocating
    pub fn first_child(&self, node: NodeId) -> Result<Option<NodeId>, TreeError> {
        Ok(self.get(node)?.links.first)
    }

    // expose the tail of the same child chain
    pub fn last_child(&self, node: NodeId) -> Result<Option<NodeId>, TreeError> {
        Ok(self.get(node)?.links.last)
    }

    // follow the next sibling without walking from the parent
    pub fn next_sibling(&self, node: NodeId) -> Result<Option<NodeId>, TreeError> {
        Ok(self.get(node)?.links.next)
    }

    // borrow text without exposing the mutation buffer
    pub fn text(&self, node: NodeId) -> Result<Option<&str>, TreeError> {
        // only text nodes contribute a text fragment here
        match &self.get(node)?.kind {
            Kind::Text(text) => Ok(Some(text)),
            _ => Ok(None),
        }
    }

    // distinguish a real element from text, leaves and roots before name lookup
    pub fn is_element(&self, node: NodeId) -> Result<bool, TreeError> {
        Ok(matches!(self.get(node)?.kind, Kind::Element { .. }))
    }

    // append to the end of a single container
    pub fn append(&mut self, parent: NodeId, item: Item<'_>) -> Result<NodeId, TreeError> {
        self.insert(parent, None, item)
    }

    // insert before an attached sibling without guessing a parent
    pub fn insert_before(&mut self, sibling: NodeId, item: Item<'_>) -> Result<NodeId, TreeError> {
        let parent = self.parent(sibling)?.ok_or(TreeError::DetachedSibling)?;
        self.insert(parent, Some(sibling), item)
    }

    // follow the tree builder's two explicit foster destinations
    pub fn append_based_on_parent_node(
        &mut self,
        element: NodeId,
        previous: NodeId,
        item: Item<'_>,
    ) -> Result<NodeId, TreeError> {
        // the previous element is the parent only when the anchor is detached
        match self.parent(element)? {
            Some(parent) => self.insert(parent, Some(element), item),
            None => self.append(previous, item),
        }
    }

    // keep the handle stable while unlinking a node
    pub fn detach(&mut self, child: NodeId) -> Result<(), TreeError> {
        self.require_child(child)?;
        self.unlink(child);
        Ok(())
    }

    // move the original ordered child chain without rebuilding individual nodes
    pub fn reparent_children(&mut self, from: NodeId, to: NodeId) -> Result<(), TreeError> {
        self.require_parent(from)?;
        self.require_parent(to)?;
        // moving a chain to itself is a no-op
        if from == to {
            return Ok(());
        }
        self.require_no_cycle(from, to)?;
        // an empty source leaves the destination untouched
        let Some(first) = self.nodes[from.index()].links.first else {
            return Ok(());
        };
        let last = self.nodes[from.index()].links.last;
        let before = self.nodes[to.index()].links.last;
        // relabel the moved parents before joining the sibling chains
        let mut current = Some(first);
        while let Some(child) = current {
            let links = &mut self.nodes[child.index()].links;
            links.parent = Some(to);
            current = links.next;
        }
        // splice after the existing destination tail
        if let Some(before) = before {
            self.nodes[before.index()].links.next = Some(first);
        } else {
            self.nodes[to.index()].links.first = Some(first);
        }
        self.nodes[first.index()].links.previous = before;
        self.nodes[to.index()].links.last = last;
        self.nodes[from.index()].links.first = None;
        self.nodes[from.index()].links.last = None;
        Ok(())
    }

    // validate a caller-supplied handle before indexing the arena
    fn get(&self, node: NodeId) -> Result<&Node, TreeError> {
        self.nodes.get(node.index()).ok_or(TreeError::InvalidNode)
    }

    // reject unnamed fixture nodes and non-elements rather than invent metadata
    fn element_data(&self, node: NodeId) -> Result<ElementId, TreeError> {
        // named parser nodes always keep a side-arena record
        match self.get(node)?.kind {
            Kind::Element {
                data: Some(data), ..
            } => Ok(data),
            _ => Err(TreeError::MissingElementData),
        }
    }

    // permit children only under a recognized container
    fn require_parent(&self, node: NodeId) -> Result<(), TreeError> {
        // neither text nor opaque leaves can own a subtree
        match self.get(node)?.kind {
            Kind::Document | Kind::Element { .. } | Kind::TemplateContents { .. } => Ok(()),
            _ => Err(TreeError::InvalidParent),
        }
    }

    // keep the document and template contents outside the child lists
    fn require_child(&self, node: NodeId) -> Result<(), TreeError> {
        // roots are managed separately from ordinary nodes
        match self.get(node)?.kind {
            Kind::Document | Kind::TemplateContents { .. } => Err(TreeError::InvalidChild),
            _ => Ok(()),
        }
    }

    // validate the new ancestry without recursion
    fn require_no_cycle(&self, child: NodeId, parent: NodeId) -> Result<(), TreeError> {
        // even an empty element cannot become its own parent
        if child == parent {
            return Err(TreeError::Cycle);
        }
        let moving = &self.nodes[child.index()];
        // a fresh non-template node cannot own any other node
        if moving.links.first.is_none()
            && !matches!(
                moving.kind,
                Kind::Element {
                    template: Some(_),
                    ..
                }
            )
        {
            return Ok(());
        }
        let mut at = Some(parent);
        // a would-be descendant cannot become the node's parent
        while let Some(node) = at {
            // reject before the existing links change
            if node == child {
                return Err(TreeError::Cycle);
            }
            let current = &self.nodes[node.index()];
            // a detached contents root still belongs to its template
            at = match current.kind {
                Kind::TemplateContents { owner } => Some(owner),
                _ => current.links.parent,
            };
        }
        Ok(())
    }

    // reserve whole mutations before publishing any new handle
    fn reserve_nodes(&mut self, count: usize) -> Result<(), TreeError> {
        let len = self.nodes.len();
        let needed = len.checked_add(count).ok_or(TreeError::NodeLimit)?;
        // bound the logical arena and its requested growth
        if needed > self.node_limit {
            return Err(TreeError::NodeLimit);
        }
        let capacity = self.nodes.capacity();
        // keep growth amortized without asking for slots above the limit
        if needed > capacity {
            let next = needed.max(capacity.saturating_mul(2).min(self.node_limit));
            self.nodes
                .try_reserve_exact(next - len)
                .map_err(|_| TreeError::Allocation)?;
        }
        Ok(())
    }

    // insert a detached slot only after reservation
    fn push(&mut self, kind: Kind) -> NodeId {
        let id =
            NodeId(NonZeroUsize::new(self.nodes.len() + 1).expect("reserved a bounded arena slot"));
        self.nodes.push(Node {
            links: Links::default(),
            kind,
        });
        id
    }

    // publish a reserved element and its reserved optional contents together
    fn push_element(&mut self, data: Option<ElementId>, template: bool) -> NodeId {
        let owner = self.push(Kind::Element {
            template: None,
            data,
        });
        // a template index is separate from the ordinary child chain
        if template {
            let contents = self.push(Kind::TemplateContents { owner });
            self.nodes[owner.index()].kind = Kind::Element {
                template: Some(contents),
                data,
            };
        }
        owner
    }

    // preserve tree endpoints when removing an existing child
    fn unlink(&mut self, child: NodeId) {
        let links = &self.nodes[child.index()].links;
        // a detached child has nothing to unlink
        let Some(parent) = links.parent else {
            return;
        };
        let (previous, next) = (links.previous, links.next);
        // update the preceding link or the parent head
        if let Some(previous) = previous {
            self.nodes[previous.index()].links.next = next;
        } else {
            self.nodes[parent.index()].links.first = next;
        }
        // update the following link or the parent tail
        if let Some(next) = next {
            self.nodes[next.index()].links.previous = previous;
        } else {
            self.nodes[parent.index()].links.last = previous;
        }
        let links = &mut self.nodes[child.index()].links;
        links.parent = None;
        links.previous = None;
        links.next = None;
    }

    // select only the predecessor at the actual insertion position
    fn predecessor(&self, parent: NodeId, before: Option<NodeId>) -> Option<NodeId> {
        // an append uses the current last child
        match before {
            Some(before) => self.nodes[before.index()].links.previous,
            None => self.nodes[parent.index()].links.last,
        }
    }

    // attach a detached validated child at the selected position
    fn link(&mut self, child: NodeId, parent: NodeId, before: Option<NodeId>) {
        let previous = self.predecessor(parent, before);
        let links = &mut self.nodes[child.index()].links;
        links.parent = Some(parent);
        links.previous = previous;
        links.next = before;
        // place the child after the existing predecessor or at the head
        if let Some(previous) = previous {
            self.nodes[previous.index()].links.next = Some(child);
        } else {
            self.nodes[parent.index()].links.first = Some(child);
        }
        // place the child before the next sibling or at the tail
        if let Some(before) = before {
            self.nodes[before.index()].links.previous = Some(child);
        } else {
            self.nodes[parent.index()].links.last = Some(child);
        }
    }

    // dispatch to the stable node move or bounded text path
    fn insert(
        &mut self,
        parent: NodeId,
        before: Option<NodeId>,
        item: Item<'_>,
    ) -> Result<NodeId, TreeError> {
        self.require_parent(parent)?;
        // distinguish existing node identity from a new text fragment
        match item {
            Item::Node(child) => {
                self.require_child(child)?;
                // inserting a node before itself leaves all links intact
                if before == Some(child) {
                    return Ok(child);
                }
                self.require_no_cycle(child, parent)?;
                self.unlink(child);
                self.link(child, parent, before);
                Ok(child)
            }
            Item::Text(text) => self.insert_text(parent, before, text),
        }
    }

    // coalesce appended text with the predecessor if it is text
    fn insert_text(
        &mut self,
        parent: NodeId,
        before: Option<NodeId>,
        text: &str,
    ) -> Result<NodeId, TreeError> {
        let bytes = self
            .text_bytes
            .checked_add(text.len())
            .ok_or(TreeError::TextLimit)?;
        // detached text still consumes the logical retention budget
        if bytes > self.text_byte_limit {
            return Err(TreeError::TextLimit);
        }
        // append to existing text without consuming another node
        if let Some(previous) = self.predecessor(parent, before) {
            // non-text predecessors leave the incoming fragment separate
            if let Kind::Text(value) = &mut self.nodes[previous.index()].kind {
                value
                    .try_reserve(text.len())
                    .map_err(|_| TreeError::Allocation)?;
                value.push_str(text);
                self.text_bytes = bytes;
                return Ok(previous);
            }
        }
        self.reserve_nodes(1)?;
        let mut value = String::new();
        value
            .try_reserve_exact(text.len())
            .map_err(|_| TreeError::Allocation)?;
        value.push_str(text);
        let child = self.push(Kind::Text(value));
        self.link(child, parent, before);
        self.text_bytes = bytes;
        Ok(child)
    }
}

#[cfg(test)]
#[path = "html_tree_storage_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "html_tree_element_tests.rs"]
mod element_tests;
