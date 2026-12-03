//! Parser-native names are borrowed from handles, not the mutable tree.

use super::ParsePass;
use super::storage::{
    Attribute, AttributeView, DocumentMode, ElementFlags, Item, NodeId, QualifiedName, Tree,
    TreeError,
};
use std::marker::PhantomData;
use std::ptr;

pub trait ParserName: Clone {
    // project bytes from the same immutable name kept in the handle
    fn qualified(&self) -> QualifiedName<'_>;
}

#[derive(Clone)]
pub struct ParserHandle<'pass, N> {
    owner: &'pass ParsePass,
    node: NodeId,
    name: Option<N>,
}

pub enum HandleItem<'a, 'pass, N> {
    Node(&'a ParserHandle<'pass, N>),
    Text(&'a str),
}

pub struct HandleCallbacks<'pass, N> {
    pass: &'pass ParsePass,
    name_type: PhantomData<fn() -> N>,
}

impl<'pass, N: ParserName> HandleCallbacks<'pass, N> {
    // bind the parser vocabulary to one live pass
    pub(super) fn new(pass: &'pass ParsePass) -> Self {
        Self {
            pass,
            name_type: PhantomData,
        }
    }

    // keep the document handle nameless
    pub fn document(&self) -> ParserHandle<'pass, N> {
        self.handle(self.pass.document(), None)
    }

    // set document metadata only while the pass can still publish
    pub fn set_quirks_mode(&self, mode: DocumentMode) {
        self.pass.change(|tree| {
            tree.set_document_mode(mode);
            Ok(())
        });
    }

    // record the opaque doctype node only on a live parser pass
    pub fn append_doctype_to_document(&self) {
        self.pass.change(Tree::append_doctype_to_document);
    }

    // record a recoverable parser diagnostic without copying its text
    pub fn record_parse_error(&self) {
        self.pass.change(Tree::record_parse_error);
    }

    // retain the exact incoming native name without an extra allocation
    pub fn create_element(
        &self,
        name: N,
        attrs: &[Attribute<'_>],
        flags: ElementFlags,
    ) -> ParserHandle<'pass, N> {
        self.create_element_from(name, attrs, flags)
    }

    // project native attributes directly while retaining the native name by value
    pub(crate) fn create_element_from<A: AttributeView>(
        &self,
        name: N,
        attrs: &[A],
        flags: ElementFlags,
    ) -> ParserHandle<'pass, N> {
        self.pass.require_running();
        let node = self.pass.create_element(name.qualified(), attrs, flags);
        self.handle(node, Some(name))
    }

    // return an opaque nameless leaf handle
    pub fn create_leaf(&self) -> ParserHandle<'pass, N> {
        self.handle(self.pass.create_leaf(), None)
    }

    // return the owned template's separate nameless contents root
    pub fn template_contents(&self, element: &ParserHandle<'pass, N>) -> ParserHandle<'pass, N> {
        self.handle(self.pass.template_contents(self.node(element)), None)
    }

    // keep parser-supplied flags attached to the exact node identity
    pub fn element_flags(&self, element: &ParserHandle<'pass, N>) -> ElementFlags {
        self.pass.element_flags(self.node(element))
    }

    // borrow only the native handle name and hold no dynamic tree guard
    pub fn elem_name<'a>(&'a self, target: &'a ParserHandle<'pass, N>) -> &'a N {
        self.node(target);
        // non-elements have no synthesized name
        match &target.name {
            Some(name) => name,
            None => self.pass.stop(TreeError::MissingElementData),
        }
    }

    // compare stable node identities rather than matching name values
    pub fn same_node(&self, left: &ParserHandle<'pass, N>, right: &ParserHandle<'pass, N>) -> bool {
        self.node(left) == self.node(right)
    }

    // append a validated node or text under the same pass
    pub fn append(&self, parent: &ParserHandle<'pass, N>, item: HandleItem<'_, 'pass, N>) {
        self.pass.append(self.node(parent), self.item(item));
    }

    // insert at the exact validated sibling
    pub fn insert_before(&self, sibling: &ParserHandle<'pass, N>, item: HandleItem<'_, 'pass, N>) {
        self.pass.insert_before(self.node(sibling), self.item(item));
    }

    // validate both possible parser-selected foster destinations
    pub fn append_based_on_parent_node(
        &self,
        element: &ParserHandle<'pass, N>,
        previous: &ParserHandle<'pass, N>,
        item: HandleItem<'_, 'pass, N>,
    ) {
        self.pass.append_based_on_parent_node(
            self.node(element),
            self.node(previous),
            self.item(item),
        );
    }

    // unlink the validated node without changing its handle identity
    pub fn detach(&self, node: &ParserHandle<'pass, N>) {
        self.pass.detach(self.node(node));
    }

    // move children only between containers in this pass
    pub fn reparent_children(&self, from: &ParserHandle<'pass, N>, to: &ParserHandle<'pass, N>) {
        self.pass.reparent_children(self.node(from), self.node(to));
    }

    // extend only the validated element's own attributes
    pub fn add_attrs_if_missing(&self, element: &ParserHandle<'pass, N>, attrs: &[Attribute<'_>]) {
        self.add_attrs_if_missing_from(element, attrs);
    }

    // merge projected native views only on the currently owned node
    pub(crate) fn add_attrs_if_missing_from<A: AttributeView>(
        &self,
        element: &ParserHandle<'pass, N>,
        attrs: &[A],
    ) {
        self.pass.add_attrs_if_missing(self.node(element), attrs);
    }

    // mint handles only from successful callbacks on this pass
    fn handle(&self, node: NodeId, name: Option<N>) -> ParserHandle<'pass, N> {
        ParserHandle {
            owner: self.pass,
            node,
            name,
        }
    }

    // check live pass identity before using a private tree index
    fn node(&self, handle: &ParserHandle<'_, N>) -> NodeId {
        self.pass.require_running();
        // another live tree can reuse the very same slot number
        if !ptr::eq(self.pass, handle.owner) {
            self.pass.stop(TreeError::InvalidNode);
        }
        handle.node
    }

    // validate a node item without borrowing tree state
    fn item<'a>(&self, item: HandleItem<'a, 'pass, N>) -> Item<'a> {
        // text has no handle provenance
        match item {
            HandleItem::Node(node) => Item::Node(self.node(node)),
            HandleItem::Text(text) => Item::Text(text),
        }
    }
}
