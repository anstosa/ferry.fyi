//! Source candidate for exactly html5ever 0.40.1. Not a workspace crate.

#[cfg(not(target_pointer_width = "64"))]
compile_error!("the WSF HTML candidate is reviewed for 64-bit targets only");

use std::borrow::Cow;

use html5ever::tendril::{StrTendril, stream::TendrilSink};
use html5ever::tokenizer::TokenizerOpts;
use html5ever::tree_builder::{
    AppendNode, AppendText, ElementFlags as NativeFlags, NodeOrText, QuirksMode, TreeBuilderOpts,
    TreeSink,
};
use html5ever::{Attribute as NativeAttribute, ParseOpts, QualName, parse_document};

#[path = "html_document_parse.rs"]
pub mod composition;
use composition::ingress::HtmlByteSource;
use composition::publication::{HandleCallbacks, HandleItem, ParserHandle, ParserName};
use composition::storage::{
    Attribute, AttributeView, DocumentMode, ElementFlags, QualifiedName, Tree,
};
use composition::{DocumentError, DocumentLimits, DocumentOptions, parse_body};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CandidateError {
    DecodedLimitOutsideTendrilRange,
    Document(DocumentError),
}

// run construction, unicode feed and eof inside one private publication pass
pub fn parse_wsf_document(
    bytes: &[u8],
    source: HtmlByteSource,
    limits: DocumentLimits,
) -> Result<Tree, CandidateError> {
    // tendril uses a u32 length and grows to the next representable power of two
    if u32::try_from(limits.decode.text_bytes)
        .ok()
        .and_then(u32::checked_next_power_of_two)
        .is_none()
    {
        return Err(CandidateError::DecodedLimitOutsideTendrilRange);
    }
    parse_body(bytes, source, limits, |pass, text, opts| {
        parse_document(
            Sink {
                nodes: pass.handles(),
            },
            native_options(opts),
        )
        .one(text);
    })
    .map_err(CandidateError::Document)
}

// project the exact document policy instead of relying on tokenizer defaults
fn native_options(opts: DocumentOptions) -> ParseOpts {
    ParseOpts {
        tokenizer: TokenizerOpts {
            exact_errors: opts.exact_errors,
            discard_bom: opts.discard_bom,
            ..TokenizerOpts::default()
        },
        tree_builder: TreeBuilderOpts {
            exact_errors: opts.exact_errors,
            scripting_enabled: opts.scripting_enabled,
            iframe_srcdoc: opts.iframe_srcdoc,
            drop_doctype: opts.drop_doctype,
            quirks_mode: match opts.initial_quirks_mode {
                DocumentMode::NoQuirks => QuirksMode::NoQuirks,
                DocumentMode::LimitedQuirks => QuirksMode::LimitedQuirks,
                DocumentMode::Quirks => QuirksMode::Quirks,
            },
        },
    }
}

impl ParserName for QualName {
    // keep the native atoms outside the dynamic tree borrow
    fn qualified(&self) -> QualifiedName<'_> {
        QualifiedName {
            prefix: self.prefix.as_deref(),
            namespace: &self.ns,
            local: &self.local,
        }
    }
}

impl AttributeView for NativeAttribute {
    // borrow from the parser's original attribute allocation
    fn view(&self) -> Attribute<'_> {
        Attribute {
            name: self.name.qualified(),
            value: &self.value,
        }
    }
}

type Handle<'pass> = ParserHandle<'pass, QualName>;

struct Sink<'pass> {
    nodes: HandleCallbacks<'pass, QualName>,
}

// borrow each native item only until its synchronous storage callback returns
fn with_item<'pass>(
    item: NodeOrText<Handle<'pass>>,
    use_item: impl FnOnce(HandleItem<'_, 'pass, QualName>),
) {
    match item {
        AppendNode(node) => use_item(HandleItem::Node(&node)),
        AppendText(text) => use_item(HandleItem::Text(&text)),
    }
}

impl<'pass> TreeSink for Sink<'pass> {
    type Handle = Handle<'pass>;
    type Output = ();
    type ElemName<'a>
        = &'a QualName
    where
        Self: 'a;

    // only the outer private pass can publish the completed tree
    fn finish(self) -> Self::Output {}

    // account for diagnostic events without retaining parser text
    fn parse_error(&self, _message: Cow<'static, str>) {
        self.nodes.record_parse_error();
    }

    // use the existing private document root
    fn get_document(&self) -> Self::Handle {
        self.nodes.document()
    }

    // borrow the real immutable name through the shared handle lifetime
    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        self.nodes.elem_name(target)
    }

    // admit native attribute views and all parser creation flags together
    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<NativeAttribute>,
        flags: NativeFlags,
    ) -> Self::Handle {
        self.nodes.create_element_from(
            name,
            &attrs,
            ElementFlags {
                template: flags.template,
                mathml_annotation_xml_integration_point: flags
                    .mathml_annotation_xml_integration_point,
                had_duplicate_attributes: flags.had_duplicate_attributes,
            },
        )
    }

    // comments participate in tree order but not the fixed text projection
    fn create_comment(&self, _text: StrTendril) -> Self::Handle {
        self.nodes.create_leaf()
    }

    // retain only the position of an opaque non-text instruction
    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Self::Handle {
        self.nodes.create_leaf()
    }

    // append in order and delegate text coalescing to the arena
    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        with_item(child, |item| self.nodes.append(parent, item));
    }

    // take the parser's explicit foster-parent alternatives
    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        previous: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        with_item(child, |item| {
            self.nodes
                .append_based_on_parent_node(element, previous, item)
        });
    }

    // retain doctype presence and position without storing its payload
    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public: StrTendril,
        _system: StrTendril,
    ) {
        self.nodes.append_doctype_to_document();
    }

    // distinguish separate template contents from ordinary element children
    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        self.nodes.template_contents(target)
    }

    // use slot identity rather than names or native handle addresses
    fn same_node(&self, left: &Self::Handle, right: &Self::Handle) -> bool {
        self.nodes.same_node(left, right)
    }

    // observe actual tree builder mode separately from selector compatibility
    fn set_quirks_mode(&self, mode: QuirksMode) {
        let mode = match mode {
            QuirksMode::NoQuirks => DocumentMode::NoQuirks,
            QuirksMode::LimitedQuirks => DocumentMode::LimitedQuirks,
            QuirksMode::Quirks => DocumentMode::Quirks,
        };
        self.nodes.set_quirks_mode(mode);
    }

    // use the current sibling position even when moving a linked node
    fn append_before_sibling(&self, sibling: &Self::Handle, child: NodeOrText<Self::Handle>) {
        with_item(child, |item| self.nodes.insert_before(sibling, item));
    }

    // measure and merge on native borrowed views without a second vector
    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<NativeAttribute>) {
        self.nodes.add_attrs_if_missing_from(target, &attrs);
    }

    // unlink without invalidating other live parser handles
    fn remove_from_parent(&self, target: &Self::Handle) {
        self.nodes.detach(target);
    }

    // keep the original child chain and destination order
    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        self.nodes.reparent_children(node, new_parent);
    }

    // foreign element handling depends on this specific creation flag
    fn is_mathml_annotation_xml_integration_point(&self, target: &Self::Handle) -> bool {
        self.nodes
            .element_flags(target)
            .mathml_annotation_xml_integration_point
    }

    // jsdom's pinned parse5 preserves ordinary templates rather than attaching shadow roots
    fn allow_declarative_shadow_roots(&self, _parent: &Self::Handle) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "html5ever_wsf_candidate_tests.rs"]
mod callback_tests;
