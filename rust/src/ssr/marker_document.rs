//! Precompile request-independent public SSR marker documents.

extern crate alloc;

use alloc::{boxed::Box, string::String};

#[path = "generated_document_contract.rs"]
mod generated_document_contract;

pub use generated_document_contract::{
    PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE, PUBLIC_SSR_DOCUMENT_MODES, PUBLIC_SSR_MARKER_MODES,
    PUBLIC_SSR_SNAPSHOT_SCRIPT_ID, PublicSsrDocumentMode, PublicSsrMarkerMode,
    SSR_DOCUMENT_SCHEMA_SHA256, SSR_DOCUMENT_SOURCE_SHA256,
};

const HEAD_CLOSE: &str = "</head>";
const BODY_CLOSE: &str = "</body>";
const MARKER_HEAD: &str = concat!(
    "<title>Ferry FYI</title>",
    "<meta data-seo-seed=\"true\" name=\"description\" content=\"",
    "Ferry FYI provides Washington State Ferries schedules, route status, terminal information, and travel planning tools.",
    "\">",
    "<meta name=\"robots\" content=\"noindex,nofollow\">",
);

impl PublicSsrMarkerMode {
    /// return the warmed document array index
    const fn index(self) -> usize {
        match self {
            Self::Private => 0,
            Self::Callback => 1,
            Self::Disabled => 2,
            Self::Failure => 3,
        }
    }
}

/// distinguish the two controlled template failures
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkerTemplateError {
    MissingDocumentBoundary,
    MissingRootClosingTag,
}

/// retain all marker bytes for allocation-free repeated serving
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicSsrMarkerDocuments {
    documents: [Box<str>; 4],
}

impl PublicSsrMarkerDocuments {
    /// borrow one warmed marker document
    pub fn document(&self, mode: PublicSsrMarkerMode) -> &str {
        &self.documents[mode.index()]
    }

    /// borrow one warmed marker byte sequence
    pub fn bytes(&self, mode: PublicSsrMarkerMode) -> &[u8] {
        self.document(mode).as_bytes()
    }
}

#[derive(Clone, Copy)]
struct RootBoundary<'a> {
    open_start: usize,
    open_end: usize,
    close_end: usize,
    close_tag: &'a str,
}

/// validate once and warm all four public marker documents
pub fn compile_public_ssr_marker_documents(
    template: &str,
) -> Result<PublicSsrMarkerDocuments, MarkerTemplateError> {
    let Some((open_start, open_end)) = find_root_open(template) else {
        return Err(MarkerTemplateError::MissingDocumentBoundary);
    };
    // require the same case-sensitive document boundaries before mutation
    if !template.contains(HEAD_CLOSE) || !template.contains(BODY_CLOSE) {
        return Err(MarkerTemplateError::MissingDocumentBoundary);
    }
    let Some((close_start, close_end)) = find_root_close(template, open_start) else {
        return Err(MarkerTemplateError::MissingRootClosingTag);
    };
    let boundary = RootBoundary {
        open_start,
        open_end,
        close_end,
        close_tag: &template[close_start..close_end],
    };
    let documents = PUBLIC_SSR_MARKER_MODES
        .map(|mode| assemble_marker_document(template, boundary, mode).into_boxed_str());
    Ok(PublicSsrMarkerDocuments { documents })
}

/// assemble one mode from an already validated root boundary
fn assemble_marker_document(
    template: &str,
    root: RootBoundary<'_>,
    mode: PublicSsrMarkerMode,
) -> String {
    let open = &template[root.open_start..root.open_end];
    let mut replaced = String::with_capacity(
        template.len()
            + PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE.len()
            + mode.as_str().len()
            + MARKER_HEAD.len()
            + 8,
    );
    replaced.push_str(&template[..root.open_start]);
    replaced.push_str(&open[..open.len() - 1]);
    replaced.push(' ');
    replaced.push_str(PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE);
    replaced.push_str("=\"");
    replaced.push_str(mode.as_str());
    replaced.push_str("\">");
    replaced.push_str(root.close_tag);
    replaced.push_str(&template[root.close_end..]);
    let stripped = strip_seed_elements(replaced);
    // string replacement changes only the first surviving head close
    if let Some(head_close) = stripped.find(HEAD_CLOSE) {
        let mut document = String::with_capacity(stripped.len() + MARKER_HEAD.len());
        document.push_str(&stripped[..head_close]);
        document.push_str(MARKER_HEAD);
        document.push_str(&stripped[head_close..]);
        document
    } else {
        stripped
    }
}

/// find the first root opening tag accepted by the canonical expression
fn find_root_open(template: &str) -> Option<(usize, usize)> {
    let bytes = template.as_bytes();
    let mut cursor = 0;
    // scan candidate div openings in source order
    while let Some(relative) = find_ascii_case_insensitive(&template[cursor..], "<div") {
        let start = cursor + relative;
        let name_end = start + 4;
        // require the JavaScript ASCII word boundary after div
        if name_end < bytes.len() && is_ascii_word(bytes[name_end]) {
            cursor = start + 1;
            continue;
        }
        let relative_end = template[name_end..].find('>')?;
        let end = name_end + relative_end + 1;
        // require an exact quoted id=root fragment anywhere in the tag
        if has_root_id(&template[name_end..end - 1]) {
            return Some((start, end));
        }
        cursor = start + 1;
    }
    None
}

/// recognize the root id fragment with JavaScript word boundaries
fn has_root_id(attributes: &str) -> bool {
    let bytes = attributes.as_bytes();
    let mut cursor = 0;
    // scan every possible id start because the source prefix is greedy
    while cursor + 9 <= bytes.len() {
        // accept id only after an ASCII non-word boundary
        if (cursor == 0 || !is_ascii_word(bytes[cursor - 1]))
            && bytes[cursor..cursor + 3].eq_ignore_ascii_case(b"id=")
        {
            let quote = bytes[cursor + 3];
            // require matching quotes around the case-insensitive root value
            if matches!(quote, b'\'' | b'"')
                && bytes[cursor + 4..cursor + 8].eq_ignore_ascii_case(b"root")
                && bytes[cursor + 8] == quote
            {
                return true;
            }
        }
        cursor += 1;
    }
    false
}

/// find the close selected by the canonical depth scan
fn find_root_close(template: &str, root_start: usize) -> Option<(usize, usize)> {
    let mut cursor = root_start;
    let mut depth = 0_i64;
    // scan only div tags from the selected root onward
    while let Some((start, end)) = find_next_div_tag(template, cursor) {
        let tag = &template[start..end];
        let closing = tag.as_bytes().get(1) == Some(&b'/');
        let self_closing = tag.ends_with("/>");
        // mirror the canonical close-before-open depth updates
        if closing {
            depth -= 1;
        } else if !self_closing {
            depth += 1;
        }
        // retain the exact tag that returns the depth to zero
        if depth == 0 {
            return Some((start, end));
        }
        cursor = end;
    }
    None
}

/// find one div tag using the canonical tag expression
fn find_next_div_tag(template: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = template.as_bytes();
    let mut cursor = from;
    // examine every less-than byte until a complete div tag matches
    while cursor < bytes.len() {
        let relative = template[cursor..].find('<')?;
        let start = cursor + relative;
        let mut name_start = start + 1;
        // permit one exact closing slash
        if bytes.get(name_start) == Some(&b'/') {
            name_start += 1;
        }
        let name_end = name_start + 3;
        // reject truncated or differently named tags
        if name_end > bytes.len()
            || !bytes[name_start..name_end].eq_ignore_ascii_case(b"div")
            || (name_end < bytes.len() && is_ascii_word(bytes[name_end]))
        {
            cursor = start + 1;
            continue;
        }
        let relative_end = template[name_end..].find('>')?;
        return Some((start, name_end + relative_end + 1));
    }
    None
}

/// remove seeded script, title, meta, and link elements in canonical order
fn strip_seed_elements(document: String) -> String {
    let document = strip_seed_pair(&document, "script");
    let document = strip_seed_pair(&document, "title");
    strip_seed_open(&document, &["meta", "link"])
}

/// remove seeded elements that require an exact closing tag
fn strip_seed_pair(document: &str, element: &str) -> String {
    let mut output = String::with_capacity(document.len());
    let mut cursor = 0;
    let closing = format!("</{element}>");
    // copy around every complete seeded pair
    while let Some((start, open_end)) = find_seed_open(document, cursor, &[element]) {
        let Some(relative_close) = find_ascii_case_insensitive(&document[open_end..], &closing)
        else {
            break;
        };
        let close_end = open_end + relative_close + closing.len();
        output.push_str(&document[cursor..start]);
        cursor = close_end;
    }
    output.push_str(&document[cursor..]);
    output
}

/// remove seeded opening tags without paired content
fn strip_seed_open(document: &str, elements: &[&str]) -> String {
    let mut output = String::with_capacity(document.len());
    let mut cursor = 0;
    // copy around every seeded opening tag
    while let Some((start, end)) = find_seed_open(document, cursor, elements) {
        output.push_str(&document[cursor..start]);
        cursor = end;
    }
    output.push_str(&document[cursor..]);
    output
}

/// find the next seeded opening tag for the selected element names
fn find_seed_open(document: &str, from: usize, elements: &[&str]) -> Option<(usize, usize)> {
    let bytes = document.as_bytes();
    let mut cursor = from;
    // inspect tags in document order
    while cursor < bytes.len() {
        let relative = document[cursor..].find('<')?;
        let start = cursor + relative;
        let mut matched_end = None;
        // select one accepted element name
        for element in elements {
            let end = start + 1 + element.len();
            // require a complete case-insensitive name and word boundary
            if end <= bytes.len()
                && bytes[start + 1..end].eq_ignore_ascii_case(element.as_bytes())
                && (end == bytes.len() || !is_ascii_word(bytes[end]))
            {
                matched_end = Some(end);
                break;
            }
        }
        let Some(name_end) = matched_end else {
            cursor = start + 1;
            continue;
        };
        let relative_end = document[name_end..].find('>')?;
        let end = name_end + relative_end + 1;
        // require the same boundary-delimited seed attribute fragment
        if contains_seed_attribute(&document[name_end..end - 1]) {
            return Some((start, end));
        }
        cursor = start + 1;
    }
    None
}

/// recognize the canonical seed attribute fragment
fn contains_seed_attribute(attributes: &str) -> bool {
    const SEED: &[u8] = b"data-seo-seed";
    let bytes = attributes.as_bytes();
    let mut cursor = 0;
    // scan every case-insensitive seed occurrence
    while cursor + SEED.len() <= bytes.len() {
        // require ASCII word boundaries on both sides
        if bytes[cursor..cursor + SEED.len()].eq_ignore_ascii_case(SEED)
            && (cursor == 0 || !is_ascii_word(bytes[cursor - 1]))
            && (cursor + SEED.len() == bytes.len() || !is_ascii_word(bytes[cursor + SEED.len()]))
        {
            return true;
        }
        cursor += 1;
    }
    false
}

/// find one ASCII case-insensitive literal without allocating
fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    // examine each possible byte-aligned literal start
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// identify the ASCII word class used by JavaScript expressions
const fn is_ascii_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = concat!(
        "<html><head><title data-seo-seed=\"true\">old</title>",
        "<meta data-seo-seed=\"true\" name=\"description\" content=\"old\"></head>",
        "<body><div class=\"shell\" id=\"root\"><div>root-secret</div></div>",
        "<script>boot()</script></body></html>",
    );

    /// warm every mode and remove private root contents
    #[test]
    fn compiles_all_marker_modes_once() {
        let documents = compile_public_ssr_marker_documents(TEMPLATE).expect("valid template");
        // verify every public marker mode
        for mode in PUBLIC_SSR_MARKER_MODES {
            let document = documents.document(mode);
            assert!(document.contains(&format!(
                "{PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE}=\"{}\"",
                mode.as_str()
            )));
            assert!(!document.contains("root-secret"));
            assert!(document.contains("noindex,nofollow"));
            assert_eq!(documents.bytes(mode).as_ptr(), document.as_bytes().as_ptr());
        }
    }

    /// preserve nested div framing and exact seed boundaries
    #[test]
    fn preserves_root_framing_and_seed_boundaries() {
        let template = concat!(
            "<html><head><meta xdata-seo-seed=\"true\" content=\"keep\">",
            "<link data-seo-seed-x=\"true\" href=\"drop\"></head>",
            "<body><DIV data-id='ROOT'><div/></DIV><p>after</p></body></html>",
        );
        let documents = compile_public_ssr_marker_documents(template).expect("valid template");
        let document = documents.document(PublicSsrMarkerMode::Failure);
        assert!(document.contains("xdata-seo-seed"));
        assert!(!document.contains("href=\"drop\""));
        assert!(document.contains("</DIV><p>after</p>"));
    }

    /// expose controlled failures without retaining partial documents
    #[test]
    fn rejects_missing_document_boundaries() {
        assert_eq!(
            compile_public_ssr_marker_documents("<html><head></head><body></body></html>"),
            Err(MarkerTemplateError::MissingDocumentBoundary)
        );
        assert_eq!(
            compile_public_ssr_marker_documents(
                "<html><head></head><body><div id=\"root\"></body></html>"
            ),
            Err(MarkerTemplateError::MissingRootClosingTag)
        );
    }
}
