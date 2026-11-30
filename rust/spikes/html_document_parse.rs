//! Compose bounded byte ingress and one private document pass with its query tree.
//! The actual HTML5 driver is not linked here.

use std::panic::UnwindSafe;

#[path = "html_ingress_utf8.rs"]
pub mod ingress;
#[path = "html_parse_publication.rs"]
pub mod publication;
#[path = "html_fixed_selectors_impl.rs"]
pub mod selectors;
pub use publication::storage;

use ingress::{DecodeError, DecodeLimits, HtmlByteSource};
use publication::{BuildError, ParsePass};
use storage::{DocumentMode, ElementLimits, Tree};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentLimits {
    pub decode: DecodeLimits,
    pub nodes: usize,
    pub retained_text_bytes: usize,
    pub elements: ElementLimits,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentOptions {
    pub discard_bom: bool,
    pub scripting_enabled: bool,
    pub drop_doctype: bool,
    pub iframe_srcdoc: bool,
    pub exact_errors: bool,
    pub initial_quirks_mode: DocumentMode,
}

const WSF_DOCUMENT: DocumentOptions = DocumentOptions {
    // the already decoded string can intentionally retain a leading marker
    discard_bom: false,
    // match jsdom's default document parsing regardless of script node presence
    scripting_enabled: false,
    drop_doctype: false,
    iframe_srcdoc: false,
    exact_errors: false,
    initial_quirks_mode: DocumentMode::NoQuirks,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentError {
    Input(DecodeError),
    Build(BuildError),
}

// pass unicode into one trusted synchronous construction-through-finish driver
pub fn parse_body(
    bytes: &[u8],
    source: HtmlByteSource,
    limits: DocumentLimits,
    driver: impl FnOnce(&ParsePass, &str, DocumentOptions) + UnwindSafe,
) -> Result<Tree, DocumentError> {
    let text = ingress::decode(bytes, source, limits.decode).map_err(DocumentError::Input)?;
    let tree = Tree::with_element_limits(limits.nodes, limits.retained_text_bytes, limits.elements)
        .map_err(|error| DocumentError::Build(BuildError::Storage(error)))?;
    // keep both decoding storage and every parser callback inside the private pass lifetime
    publication::build(tree, move |pass| driver(pass, &text, WSF_DOCUMENT))
        .map_err(DocumentError::Build)
}

#[cfg(test)]
#[path = "html_document_parse_tests.rs"]
mod tests;
