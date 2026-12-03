//! Append-only source-order tree for the installed converter's handler callbacks.
//! It does not lex HTML or apply browser tree repair.

use std::borrow::Cow;
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attribute<'a> {
    pub name: &'a str,
    pub value: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Open {
        name: &'a str,
        attributes: &'a [Attribute<'a>],
    },
    Close,
    Text(&'a str),
    Comment,
    Directive,
    Eof,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub events: usize,
    pub nodes: usize,
    pub bytes: usize,
    pub attributes: usize,
    pub depth: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    EventLimit,
    NodeLimit,
    ByteLimit,
    AttributeLimit,
    DepthLimit,
    MissingEof,
    InvalidSequence,
    NoParent,
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NodeId(NonZeroUsize);

impl NodeId {
    // expose only the stable append-order projection index
    pub fn index(self) -> usize {
        self.0.get() - 1
    }
}

const ROOT: NodeId = NodeId(NonZeroUsize::MIN);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ElementClass {
    Tag,
    Script,
    Style,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Kind<'a> {
    Root,
    Element {
        name: &'a str,
        attributes: &'a [Attribute<'a>],
        class: ElementClass,
    },
    Text(Cow<'a, str>),
    Comment,
    Directive,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Node<'a> {
    pub parent: Option<NodeId>,
    pub kind: Kind<'a>,
    pub first_child: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
    last_child: Option<NodeId>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Tree<'a> {
    nodes: Vec<Node<'a>>,
}

impl<'a> Tree<'a> {
    // expose the immutable append-order arena without duplicating names or text
    pub fn nodes(&self) -> &[Node<'a>] {
        &self.nodes
    }

    // collect the converter's default body roots in order or its original root children
    pub fn default_bases(&self) -> Result<Vec<NodeId>, Error> {
        let mut bases = Vec::new();
        let root_children = self.nodes[ROOT.index()].first_child;
        let mut cursor = root_children;
        // traverse only ordinary tag nodes and stop under each selected body
        while let Some(id) = cursor {
            let node = &self.nodes[id.index()];
            // script and style nodes never participate in the default base search
            if let Kind::Element {
                name,
                class: ElementClass::Tag,
                ..
            } = node.kind
            {
                // one body is an entire formatter root, including any nested bodies
                if name == "body" {
                    push(&mut bases, id)?;
                } else if let Some(child) = node.first_child {
                    cursor = Some(child);
                    continue;
                }
            }
            cursor = self.after_subtree(id);
        }
        // the installed converter returns the original top-level list only when no body matched
        if bases.is_empty() {
            let mut child = root_children;
            // preserve all top-level nodes for the formatter's subsequent type filter
            while let Some(id) = child {
                push(&mut bases, id)?;
                child = self.nodes[id.index()].next_sibling;
            }
        }
        Ok(bases)
    }

    // find the next sibling outside the current subtree without recursion
    fn after_subtree(&self, mut id: NodeId) -> Option<NodeId> {
        loop {
            let node = &self.nodes[id.index()];
            // the root has no sibling and its parent terminates the walk
            if node.next_sibling.is_some() {
                return node.next_sibling;
            }
            id = node.parent?;
        }
    }
}

#[derive(Clone, Copy)]
enum StreamStatus {
    Open,
    Closed,
    Failed(Error),
}

pub struct Builder<'a> {
    tree: Tree<'a>,
    open: Vec<NodeId>,
    last_text: Option<NodeId>,
    limits: Limits,
    status: StreamStatus,
}

// grow temporary vectors fallibly after their operation-specific admission checks
fn push<T>(items: &mut Vec<T>, value: T) -> Result<(), Error> {
    items.try_reserve(1).map_err(|_| Error::Allocation)?;
    items.push(value);
    Ok(())
}

impl<'a> Builder<'a> {
    // start with the handler's one real document root
    fn new(limits: Limits) -> Result<Self, Error> {
        // even an empty result contains one document record
        if limits.nodes == 0 {
            return Err(Error::NodeLimit);
        }
        let mut nodes = Vec::new();
        push(
            &mut nodes,
            Node {
                parent: None,
                kind: Kind::Root,
                first_child: None,
                next_sibling: None,
                last_child: None,
            },
        )?;
        let mut open = Vec::new();
        push(&mut open, ROOT)?;
        Ok(Self {
            tree: Tree { nodes },
            open,
            last_text: None,
            limits,
            status: StreamStatus::Open,
        })
    }

    // count the logical retained bytes even when values are borrowed
    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.limits.bytes = self
            .limits
            .bytes
            .checked_sub(bytes)
            .ok_or(Error::ByteLimit)?;
        Ok(())
    }

    // append a node to the current handler stack head and break text coalescing
    fn append(&mut self, kind: Kind<'a>) -> Result<NodeId, Error> {
        let parent = *self.open.last().ok_or(Error::NoParent)?;
        // opaque and root records are counted alongside visible nodes
        if self.tree.nodes.len() == self.limits.nodes {
            return Err(Error::NodeLimit);
        }
        self.tree
            .nodes
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        let id = NodeId(NonZeroUsize::new(self.tree.nodes.len() + 1).expect("reserved node slot"));
        let owner = &mut self.tree.nodes[parent.index()];
        let previous = owner.last_child.replace(id);
        // the first child and previous sibling links are mutually exclusive
        if let Some(previous) = previous {
            self.tree.nodes[previous.index()].next_sibling = Some(id);
        } else {
            owner.first_child = Some(id);
        }
        self.tree.nodes.push(Node {
            parent: Some(parent),
            kind,
            first_child: None,
            next_sibling: None,
            last_child: None,
        });
        self.last_text = None;
        Ok(id)
    }

    // attach a complete element with the parser's effective attribute entries
    fn open(&mut self, name: &'a str, attributes: &'a [Attribute<'a>]) -> Result<(), Error> {
        // the decoder must provide an actual tag name; depth excludes the root
        if name.is_empty() {
            return Err(Error::InvalidSequence);
        }
        // do not carry a new name on the handler stack past its depth bound
        if self.open.len() > self.limits.depth {
            return Err(Error::DepthLimit);
        }
        self.limits.attributes = self
            .limits
            .attributes
            .checked_sub(attributes.len())
            .ok_or(Error::AttributeLimit)?;
        self.charge(name.len())?;
        // preserve exact name and value bytes without building a second attribute table
        for attribute in attributes {
            self.charge(attribute.name.len())?;
            self.charge(attribute.value.len())?;
        }
        let class = match name {
            "script" => ElementClass::Script,
            "style" => ElementClass::Style,
            _ => ElementClass::Tag,
        };
        self.open.try_reserve(1).map_err(|_| Error::Allocation)?;
        let id = self.append(Kind::Element {
            name,
            attributes,
            class,
        })?;
        self.open.push(id);
        Ok(())
    }

    // match the reference's blind close, including unmatched terminal pops
    fn close(&mut self) {
        self.open.pop();
        self.last_text = None;
    }

    // coalesce only text still marked current by the last handler callback
    fn text(&mut self, value: &'a str) -> Result<(), Error> {
        self.charge(value.len())?;
        // initially borrow the text verbatim instead of allocating per callback
        let Some(previous) = self.last_text else {
            let id = self.append(Kind::Text(Cow::Borrowed(value)))?;
            self.last_text = Some(id);
            return Ok(());
        };
        // an empty continuation leaves the existing run and its identity unchanged
        if value.is_empty() {
            return Ok(());
        }
        let Kind::Text(text) = &mut self.tree.nodes[previous.index()].kind else {
            unreachable!("current text slot is always a text node");
        };
        match text {
            Cow::Borrowed(first) => {
                let size = first
                    .len()
                    .checked_add(value.len())
                    .ok_or(Error::ByteLimit)?;
                let mut combined = String::new();
                combined
                    .try_reserve_exact(size)
                    .map_err(|_| Error::Allocation)?;
                combined.push_str(first);
                combined.push_str(value);
                *text = Cow::Owned(combined);
            }
            Cow::Owned(existing) => {
                existing
                    .try_reserve(value.len())
                    .map_err(|_| Error::Allocation)?;
                existing.push_str(value);
            }
        }
        Ok(())
    }

    // latch a rejected event so a producer cannot publish the accepted prefix
    pub fn accept(&mut self, event: Event<'a>) -> Result<(), Error> {
        let result = self.apply(event);
        // preserve the original admission failure even on a retry
        if let Err(error) = result {
            self.status = StreamStatus::Failed(error);
        }
        result
    }

    // consume the handler's bounded callback vocabulary in source order
    fn apply(&mut self, event: Event<'a>) -> Result<(), Error> {
        match self.status {
            StreamStatus::Closed => return Err(Error::InvalidSequence),
            StreamStatus::Failed(error) => return Err(error),
            StreamStatus::Open => {}
        }
        self.limits.events = self.limits.events.checked_sub(1).ok_or(Error::EventLimit)?;
        match event {
            Event::Open { name, attributes } => self.open(name, attributes)?,
            Event::Close => self.close(),
            Event::Text(text) => self.text(text)?,
            Event::Comment => {
                self.append(Kind::Comment)?;
            }
            Event::Directive => {
                self.append(Kind::Directive)?;
            }
            Event::Eof => self.status = StreamStatus::Closed,
        }
        Ok(())
    }
}

// drive a private tree from a synchronous event producer without an event buffer
pub fn build_with<'a, E: From<Error>>(
    limits: Limits,
    produce: impl FnOnce(&mut Builder<'a>) -> Result<(), E>,
) -> Result<Tree<'a>, E> {
    let mut builder = Builder::new(limits)?;
    let produced = produce(&mut builder);
    match builder.status {
        StreamStatus::Closed => produced.map(|()| builder.tree),
        // the first tree rejection outranks any later producer error
        StreamStatus::Failed(error) => Err(error.into()),
        StreamStatus::Open => {
            produced?;
            Err(Error::MissingEof.into())
        }
    }
}

// publish only after one explicit terminal event and every bounded callback succeeds
pub fn build<'a>(events: &[Event<'a>], limits: Limits) -> Result<Tree<'a>, Error> {
    // silent header and closing events still add work
    if events.len() > limits.events {
        return Err(Error::EventLimit);
    }
    // no tree prefix escapes on a missing final event
    if events.last() != Some(&Event::Eof) {
        return Err(Error::MissingEof);
    }
    // use the same transactional receiver as the direct parser path
    build_with(limits, |builder| {
        // include the final event in the stream's event budget
        for &event in events {
            builder.accept(event)?;
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "html_formatter_home_tree_tests.rs"]
mod tests;
