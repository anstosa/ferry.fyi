//! Fixed no-wrap formatter selectors over the source-order home tree.

use html_formatter_home_tree::{self as home, Attribute, ElementClass, Kind, NodeId, Tree};
use html_nowrap_layout::{self as layout, Event, Layout, Mode};
use std::borrow::Cow;

#[path = "html_nowrap_list_marker.rs"]
mod marker;

const RULE: &str = "----------------------------------------";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    // list child inspection and formatter visits are charged separately
    pub visits: usize,
    pub depth: usize,
    pub layout: layout::Limits,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Bases(home::Error),
    Layout(layout::Error),
    VisitLimit,
    WalkDepthLimit,
    InvalidListMarker,
    Allocation,
}

impl From<layout::Error> for Error {
    // retain the exact event or output bound violated by the renderer
    fn from(error: layout::Error) -> Self {
        Self::Layout(error)
    }
}

enum Leave<'a> {
    Inline,
    Block(usize),
    Heading,
    Quote,
    Anchor { href: &'a str, checkpoint: usize },
}

#[derive(Clone, Copy)]
struct Visit {
    id: NodeId,
    follow_siblings: bool,
}

impl Visit {
    // selected bases and individual list rows do not traverse their siblings
    fn single(id: NodeId) -> Self {
        Self {
            id,
            follow_siblings: false,
        }
    }

    // ordinary descendants walk the current sibling chain in source order
    fn siblings(id: NodeId) -> Self {
        Self {
            id,
            follow_siblings: true,
        }
    }
}

struct ListRow {
    id: NodeId,
    prefix: Cow<'static, str>,
}

struct List {
    rows: std::vec::IntoIter<ListRow>,
    current_prefix: Cow<'static, str>,
    width: usize,
    gap: usize,
}

enum Finish<'a> {
    Node(Leave<'a>),
    List(List),
}

struct Descend<'a> {
    next: Option<Visit>,
    finish: Finish<'a>,
}

struct Walker<'tree, 'source> {
    tree: &'tree Tree<'source>,
    layout: Layout,
    parents: Vec<Descend<'source>>,
    visits: usize,
    depth: usize,
    headings: usize,
    word_generation: usize,
}

// look up a real own attribute in the tokenizer-supplied effective entries
fn attribute<'a>(attributes: &[Attribute<'a>], key: &str) -> &'a str {
    attributes
        .iter()
        .find(|entry| entry.name == key)
        .map_or("", |entry| entry.value)
}

impl<'source> Walker<'_, 'source> {
    // count discarded list text as work even though it emits no layout event
    fn visit(&mut self) -> Result<(), Error> {
        self.visits = self.visits.checked_sub(1).ok_or(Error::VisitLimit)?;
        Ok(())
    }

    // keep only pending ancestor operations and enforce the common descent bound
    fn hold(&mut self, action: Descend<'source>) -> Result<(), Error> {
        // the selected base itself is depth zero
        if self.parents.len() == self.depth {
            return Err(Error::WalkDepthLimit);
        }
        self.parents.try_reserve(1).map_err(|_| Error::Allocation)?;
        self.parents.push(action);
        Ok(())
    }

    // track whether anchor text reached the actual word-transform boundary
    fn inline(&mut self, value: &str) -> Result<(), Error> {
        let event = if self.headings == 0 {
            Event::Inline(value)
        } else {
            Event::UpperInline(value)
        };
        // at most one generation increments per admitted layout event
        if self.layout.accept(event)? {
            self.word_generation += 1;
        }
        Ok(())
    }

    // prepare a normal block and preserve the installed minimum gap
    fn block(
        &mut self,
        leading: usize,
        pre: bool,
        trailing: usize,
    ) -> Result<Leave<'source>, Error> {
        self.layout.accept(Event::Open { leading, pre })?;
        Ok(Leave::Block(trailing))
    }

    // dispatch only the fixed default selector set used by the ferry callers
    fn enter(
        &mut self,
        name: &str,
        attributes: &[Attribute<'source>],
    ) -> Result<Option<Leave<'source>>, Error> {
        Ok(Some(match name {
            "article" | "aside" | "div" | "footer" | "form" | "header" | "main" | "nav"
            | "section" => self.block(1, false, 1)?,
            // no data-table selector is enabled by either caller
            "p" | "table" => self.block(2, false, 2)?,
            "pre" => self.block(2, true, 2)?,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let leading = if matches!(name, "h1" | "h2" | "h3") {
                    3
                } else {
                    2
                };
                self.layout.accept(Event::Open {
                    leading,
                    pre: false,
                })?;
                self.headings += 1;
                Leave::Heading
            }
            "blockquote" => {
                self.layout.accept(Event::Open {
                    leading: 2,
                    pre: false,
                })?;
                Leave::Quote
            }
            "a" => {
                let href = attribute(attributes, "href");
                let href = href.strip_prefix("mailto:").unwrap_or(href);
                // the default noanchorurl suppresses hash-only targets
                if href.is_empty() || href.starts_with('#') {
                    Leave::Inline
                } else {
                    Leave::Anchor {
                        href,
                        checkpoint: self.word_generation,
                    }
                }
            }
            "img" => {
                let alt = attribute(attributes, "alt");
                let src = attribute(attributes, "src");
                // image text bypasses heading transforms and anchor word capture
                let parts: &[&str] = match (alt.is_empty(), src.is_empty()) {
                    (_, true) => &[alt],
                    (true, false) => &["[", src, "]"],
                    (false, false) => &[alt, " [", src, "]"],
                };
                self.layout.accept(Event::JoinedInline(parts))?;
                return Ok(None);
            }
            "br" => {
                self.layout.accept(Event::Break)?;
                return Ok(None);
            }
            // there is no wrap opportunity to consume in these application modes
            "wbr" => return Ok(None),
            "hr" => {
                self.layout.accept(Event::Open {
                    leading: 2,
                    pre: false,
                })?;
                self.inline(RULE)?;
                self.layout.accept(Event::Close { trailing: 2 })?;
                return Ok(None);
            }
            // the installed wildcard formatter walks children inline
            _ => Leave::Inline,
        }))
    }

    // finish the default formatter that owns the completed subtree
    fn leave(&mut self, action: Leave<'source>) -> Result<(), Error> {
        match action {
            Leave::Inline => {}
            Leave::Block(trailing) => {
                self.layout.accept(Event::Close { trailing })?;
            }
            Leave::Heading => {
                self.headings -= 1;
                self.layout.accept(Event::Close { trailing: 2 })?;
            }
            Leave::Quote => {
                self.layout.accept(Event::CloseQuote { trailing: 2 })?;
            }
            Leave::Anchor { href, checkpoint } => {
                // emit bare href only when no ordinary word passed this anchor
                let parts: &[&str] = if self.word_generation == checkpoint {
                    &[href]
                } else {
                    &[" [", href, "]"]
                };
                self.layout.accept(Event::JoinedInline(parts))?;
            }
        }
        Ok(())
    }

    // precompute direct row markers so the widest aligns earlier rows too
    fn list_rows(
        &mut self,
        mut child: Option<NodeId>,
        ordered: bool,
        attributes: &[Attribute<'source>],
        nested: bool,
    ) -> Result<(std::vec::IntoIter<ListRow>, usize), Error> {
        let mut rows = Vec::new();
        let mut width = 0;
        // numeric attributes have no effect on an unordered list
        let mut numbering = ordered.then(|| {
            (
                marker::start(attribute(attributes, "start")),
                attribute(attributes, "type"),
            )
        });
        // inspect every direct child before executing any child formatter
        while let Some(id) = child {
            self.visit()?;
            let node = &self.tree.nodes()[id.index()];
            child = node.next_sibling;
            let prefix = match &node.kind {
                // the list filter is JS whitespace, not the layout whitespace alphabet
                Kind::Text(text) if text.chars().all(layout::ecma_space) => continue,
                Kind::Element { name: "li", .. } => {
                    // only actual items advance an ordered marker
                    if let Some((index, kind)) = numbering.as_mut() {
                        let mut value =
                            marker::number(*index, kind).map_err(|error| match error {
                                marker::MarkerError::Allocation => Error::Allocation,
                                marker::MarkerError::Rejected => Error::InvalidListMarker,
                            })?;
                        *index += 1.0;
                        value.try_reserve(3).map_err(|_| Error::Allocation)?;
                        // nested lists omit the initial spacer
                        if !nested {
                            value.insert(0, ' ');
                        }
                        value.push_str(". ");
                        Cow::Owned(value)
                    } else {
                        Cow::Borrowed(if nested { "* " } else { " * " })
                    }
                }
                // all other nodes still occupy rows, including opaque boundary nodes
                _ => Cow::Borrowed(""),
            };
            width = width.max(prefix.encode_utf16().count());
            rows.try_reserve(1).map_err(|_| Error::Allocation)?;
            rows.push(ListRow { id, prefix });
        }
        Ok((rows.into_iter(), width))
    }

    // open the list and stream its first row as a single selected subtree
    fn start_list(
        &mut self,
        id: NodeId,
        ordered: bool,
        attributes: &[Attribute<'source>],
        next: Option<Visit>,
    ) -> Result<Option<Visit>, Error> {
        let node = &self.tree.nodes()[id.index()];
        let nested = node.parent.is_some_and(|parent| {
            matches!(
                self.tree.nodes()[parent.index()].kind,
                Kind::Element { name: "li", .. }
            )
        });
        let (mut rows, width) = self.list_rows(node.first_child, ordered, attributes, nested)?;
        // an empty or whitespace-only list adds neither output nor a gap
        let Some(ListRow { id, prefix }) = rows.next() else {
            return Ok(next);
        };
        let gap = if nested { 1 } else { 2 };
        self.layout.accept(Event::Open {
            leading: gap,
            pre: false,
        })?;
        self.layout.accept(Event::Open {
            leading: 1,
            pre: false,
        })?;
        self.hold(Descend {
            next,
            finish: Finish::List(List {
                rows,
                current_prefix: prefix,
                width,
                gap,
            }),
        })?;
        Ok(Some(Visit::single(id)))
    }

    // apply the aligned row and advance to the next isolated child or list exit
    fn continue_list(
        &mut self,
        mut list: List,
        next: Option<Visit>,
    ) -> Result<Option<Visit>, Error> {
        self.layout.accept(Event::CloseListItem {
            prefix: &list.current_prefix,
            width: list.width,
        })?;
        // every row starts with independent inline state
        if let Some(ListRow { id, prefix }) = list.rows.next() {
            self.layout.accept(Event::Open {
                leading: 1,
                pre: false,
            })?;
            list.current_prefix = prefix;
            self.hold(Descend {
                next,
                finish: Finish::List(list),
            })?;
            Ok(Some(Visit::single(id)))
        } else {
            self.layout
                .accept(Event::CloseList { trailing: list.gap })?;
            Ok(next)
        }
    }

    // walk one selected root without visiting any of its unselected siblings
    fn root(&mut self, base: NodeId) -> Result<(), Error> {
        let mut current = Some(Visit::single(base));
        // keep at most one return frame per ancestor instead of enqueueing siblings
        loop {
            let Some(Visit {
                id,
                follow_siblings,
            }) = current
            else {
                // ancestor exits continue the stored sibling chain
                let Some(Descend { next, finish }) = self.parents.pop() else {
                    return Ok(());
                };
                current = match finish {
                    Finish::Node(leave) => {
                        self.leave(leave)?;
                        next
                    }
                    Finish::List(list) => self.continue_list(list, next)?,
                };
                continue;
            };
            self.visit()?;
            let node = &self.tree.nodes()[id.index()];
            let next = if follow_siblings {
                node.next_sibling.map(Visit::siblings)
            } else {
                None
            };
            let action = match &node.kind {
                Kind::Text(value) => {
                    self.inline(value)?;
                    None
                }
                Kind::Element {
                    name: name @ ("ol" | "ul"),
                    attributes,
                    class: ElementClass::Tag,
                } => {
                    current = self.start_list(id, *name == "ol", attributes, next)?;
                    continue;
                }
                Kind::Element {
                    name,
                    attributes,
                    class: ElementClass::Tag,
                } => self.enter(name, attributes)?,
                // script, style and opaque nodes never enter the converter's tag walk
                _ => None,
            };
            // only formatters that walk children create pending leave actions
            if let Some(leave) = action {
                // empty containers still complete their formatter
                if let Some(child) = node.first_child {
                    self.hold(Descend {
                        next,
                        finish: Finish::Node(leave),
                    })?;
                    current = Some(Visit::siblings(child));
                    continue;
                }
                self.leave(leave)?;
            }
            current = next;
        }
    }
}

// stream fixed formatter actions into private layout frames
pub fn format(tree: &Tree<'_>, mode: Mode, limits: Limits) -> Result<String, Error> {
    let bases = tree.default_bases().map_err(Error::Bases)?;
    let mut walker = Walker {
        tree,
        layout: Layout::new(mode, limits.layout)?,
        parents: Vec::new(),
        visits: limits.visits,
        depth: limits.depth,
        headings: 0,
        word_generation: 0,
    };
    // preserve base selection order within a single layout transaction
    for base in bases {
        walker.root(base)?;
    }
    Ok(walker.layout.finish()?)
}

#[cfg(test)]
#[path = "html_nowrap_document_tests.rs"]
mod tests;
