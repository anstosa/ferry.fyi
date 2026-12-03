//! Ordered, bounded storage for metadata already normalized by the parser.

use super::TreeError;
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ElementLimits {
    pub attributes_per_element: usize,
    pub attributes_total: usize,
    pub bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QualifiedName<'a> {
    pub prefix: Option<&'a str>,
    pub namespace: &'a str,
    pub local: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attribute<'a> {
    pub name: QualifiedName<'a>,
    pub value: &'a str,
}

// project immutable parser-owned values repeatedly during measurement and commit
pub(crate) trait AttributeView {
    fn view(&self) -> Attribute<'_>;
}

impl AttributeView for Attribute<'_> {
    // retain the already borrowed attribute exactly
    fn view(&self) -> Attribute<'_> {
        *self
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ElementFlags {
    pub template: bool,
    pub mathml_annotation_xml_integration_point: bool,
    pub had_duplicate_attributes: bool,
}

#[derive(Clone, Copy)]
pub(super) struct ElementId(NonZeroUsize);

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct Name {
    prefix: Option<Span>,
    namespace: Span,
    local: Span,
}

#[derive(Clone, Copy)]
struct AttrId(NonZeroUsize);

struct AttrRecord {
    name: Name,
    value: Span,
    next: Option<AttrId>,
}

struct Element {
    name: Name,
    flags: ElementFlags,
    count: usize,
    first: Option<AttrId>,
    last: Option<AttrId>,
}

pub(super) struct ElementStore {
    limits: ElementLimits,
    bytes: String,
    elements: Vec<Element>,
    attrs: Vec<AttrRecord>,
}

impl QualifiedName<'_> {
    // charge the exact retained UTF-8 representation
    fn byte_len(self) -> Result<usize, TreeError> {
        self.namespace
            .len()
            .checked_add(self.local.len())
            .and_then(|size| size.checked_add(self.prefix.map_or(0, str::len)))
            .ok_or(TreeError::ElementBytesLimit)
    }
}

impl ElementStore {
    // allocate metadata only as it arrives
    pub(super) fn new(limits: ElementLimits) -> Self {
        Self {
            limits,
            bytes: String::new(),
            elements: Vec::new(),
            attrs: Vec::new(),
        }
    }

    // keep a stable side-arena index for each published element
    pub(super) fn create<A: AttributeView>(
        &mut self,
        name: QualifiedName<'_>,
        attrs: &[A],
        flags: ElementFlags,
    ) -> Result<ElementId, TreeError> {
        let (count, bytes) = self.measure(None, attrs, name.byte_len()?)?;
        self.elements
            .try_reserve(1)
            .map_err(|_| TreeError::Allocation)?;
        self.reserve(count, bytes)?;
        let id = ElementId(
            NonZeroUsize::new(self.elements.len() + 1).expect("reserved element capacity"),
        );
        let name = self.store_name(name);
        self.elements.push(Element {
            name,
            flags,
            count: 0,
            first: None,
            last: None,
        });
        self.append_attrs(id, attrs, 0);
        Ok(id)
    }

    // append only new names and retain the original value for each existing name
    pub(super) fn add_missing<A: AttributeView>(
        &mut self,
        id: ElementId,
        attrs: &[A],
    ) -> Result<(), TreeError> {
        let existing = self.elements[id.0.get() - 1].count;
        let (count, bytes) = self.measure(Some((id, existing)), attrs, 0)?;
        self.reserve(count, bytes)?;
        self.append_attrs(id, attrs, existing);
        Ok(())
    }

    // borrow the original qualified name without copying strings
    pub(super) fn name(&self, id: ElementId) -> QualifiedName<'_> {
        self.read_name(self.elements[id.0.get() - 1].name)
    }

    // return the flags supplied by the parser
    pub(super) fn flags(&self, id: ElementId) -> ElementFlags {
        self.elements[id.0.get() - 1].flags
    }

    // keep iteration in recorded source order
    pub(super) fn attributes(&self, id: ElementId) -> impl Iterator<Item = Attribute<'_>> {
        std::iter::successors(self.elements[id.0.get() - 1].first, |&at| {
            self.attrs[at.0.get() - 1].next
        })
        .map(|at| {
            let record = &self.attrs[at.0.get() - 1];
            Attribute {
                name: self.read_name(record.name),
                value: self.read(record.value),
            }
        })
    }

    // measure only the attributes the merge would retain
    fn measure<A: AttributeView>(
        &self,
        snapshot: Option<(ElementId, usize)>,
        attrs: &[A],
        mut bytes: usize,
    ) -> Result<(usize, usize), TreeError> {
        // bound per-callback work before duplicate comparisons
        if attrs.len() > self.limits.attributes_per_element {
            return Err(TreeError::AttributeLimit);
        }
        let mut count = 0;
        // account for every entry that was absent at callback entry
        for attr in attrs {
            let attr = attr.view();
            // the parser removes token duplicates before calling this storage
            if snapshot.is_some_and(|(id, existing)| self.contains(id, attr.name, existing)) {
                continue;
            }
            count += 1;
            bytes = bytes
                .checked_add(attr.name.byte_len()?)
                .and_then(|size| size.checked_add(attr.value.len()))
                .ok_or(TreeError::ElementBytesLimit)?;
        }
        let existing = snapshot.map_or(0, |(_, count)| count);
        // enforce the retained per-element limit separately from the input batch
        if count > self.limits.attributes_per_element - existing {
            return Err(TreeError::AttributeLimit);
        }
        Ok((count, bytes))
    }

    // allocate before writing any names, values or links
    fn reserve(&mut self, attrs: usize, bytes: usize) -> Result<(), TreeError> {
        // count all retained attributes and bytes including detached elements
        if attrs > self.limits.attributes_total - self.attrs.len() {
            return Err(TreeError::AttributeLimit);
        }
        if bytes > self.limits.bytes - self.bytes.len() {
            return Err(TreeError::ElementBytesLimit);
        }
        self.attrs
            .try_reserve(attrs)
            .map_err(|_| TreeError::Allocation)?;
        self.bytes
            .try_reserve(bytes)
            .map_err(|_| TreeError::Allocation)?;
        Ok(())
    }

    // compare the complete parser-supplied name without normalization here
    fn contains(&self, id: ElementId, name: QualifiedName<'_>, existing: usize) -> bool {
        self.attributes(id)
            .take(existing)
            .any(|attr| attr.name == name)
    }

    // commit the exact planned additions after successful reservation
    fn append_attrs<A: AttributeView>(&mut self, id: ElementId, attrs: &[A], existing: usize) {
        // preserve the original attribute vector or extend a prior snapshot in order
        for attr in attrs {
            let attr = attr.view();
            // entries appended from this batch are not part of the snapshot
            if existing != 0 && self.contains(id, attr.name, existing) {
                continue;
            }
            let at = AttrId(
                NonZeroUsize::new(self.attrs.len() + 1).expect("reserved attribute capacity"),
            );
            let name = self.store_name(attr.name);
            let value = self.store(attr.value);
            self.attrs.push(AttrRecord {
                name,
                value,
                next: None,
            });
            let entry = &mut self.elements[id.0.get() - 1];
            // preserve the head when the element already has attributes
            if let Some(last) = entry.last {
                self.attrs[last.0.get() - 1].next = Some(at);
            } else {
                entry.first = Some(at);
            }
            entry.last = Some(at);
            entry.count += 1;
        }
    }

    // keep an offset into the UTF-8 buffer across reallocations
    fn store(&mut self, value: &str) -> Span {
        let start = self.bytes.len();
        self.bytes.push_str(value);
        Span {
            start,
            end: self.bytes.len(),
        }
    }

    // retain all name components informed by the parser
    fn store_name(&mut self, name: QualifiedName<'_>) -> Name {
        Name {
            prefix: name.prefix.map(|part| self.store(part)),
            namespace: self.store(name.namespace),
            local: self.store(name.local),
        }
    }

    // read the original byte boundaries recorded during storage
    fn read(&self, span: Span) -> &str {
        &self.bytes[span.start..span.end]
    }

    // preserve distinction between absent and present prefix
    fn read_name(&self, name: Name) -> QualifiedName<'_> {
        QualifiedName {
            prefix: name.prefix.map(|part| self.read(part)),
            namespace: self.read(name.namespace),
            local: self.read(name.local),
        }
    }
}
