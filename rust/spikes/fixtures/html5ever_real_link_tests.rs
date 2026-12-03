//! Held integration tests. Expect the actual html5ever 0.40.1 crate, not the interface model.

use ferry_html5ever_wsf_candidate::composition::ingress::{DecodeLimits, HtmlByteSource};
use ferry_html5ever_wsf_candidate::composition::publication::BuildError;
use ferry_html5ever_wsf_candidate::composition::selectors::{Selector, first_match, text_content};
use ferry_html5ever_wsf_candidate::composition::storage::{DocumentMode, ElementLimits, TreeError};
use ferry_html5ever_wsf_candidate::composition::{DocumentError, DocumentLimits};
use ferry_html5ever_wsf_candidate::{CandidateError, parse_wsf_document};

// size only the synthetic integration fixtures rather than the application
fn limits(nodes: usize) -> DocumentLimits {
    DocumentLimits {
        decode: DecodeLimits {
            received_bytes: 1024,
            text_bytes: 1024,
        },
        nodes,
        retained_text_bytes: 256,
        elements: ElementLimits {
            attributes_per_element: 4,
            attributes_total: 32,
            bytes: 1024,
        },
    }
}

// preserve observed doctype and selector differences from the pinned JSDOM oracle
#[test]
fn native_parse_preserves_the_source_specific_bom_boundary() {
    let input = b"\xef\xbb\xbf<!doctype html><p class=LEFTNAVBOX>class</p>";
    let wave = parse_wsf_document(input, HtmlByteSource::Wave2GoStdout, limits(24)).unwrap();
    assert!(!wave.document_has_doctype());
    assert_eq!(wave.document_mode(), DocumentMode::Quirks);
    assert!(
        first_match(&wave, wave.document(), Selector::MonthBox)
            .unwrap()
            .is_some()
    );

    let tide = parse_wsf_document(input, HtmlByteSource::FetchBodyText, limits(24)).unwrap();
    assert!(tide.document_has_doctype());
    assert_eq!(tide.document_mode(), DocumentMode::NoQuirks);
    assert_eq!(
        first_match(&tide, tide.document(), Selector::MonthBox),
        Ok(None)
    );
}

// continue after raw script tokens and the final unterminated script at eof
#[test]
fn native_parse_keeps_noscript_nodes_and_finishes_at_eof() {
    let input = b"<!doctype html><script>unexecuted</script><noscript><div id=TicketLookup><span>a\r\nb</span></div></noscript><script>tail";
    let tree = parse_wsf_document(input, HtmlByteSource::Wave2GoStdout, limits(24)).unwrap();
    let lookup = first_match(&tree, tree.document(), Selector::TicketLookup)
        .unwrap()
        .unwrap();
    let span = first_match(&tree, lookup, Selector::Span).unwrap().unwrap();
    assert_eq!(text_content(&tree, span, 3), Ok("a\nb".into()));
}

// insist on one ordinary detached-template pair under an exact retained-node budget
#[test]
fn native_parse_does_not_allocate_a_second_declarative_template() {
    let input = b"<!doctype html><div id=TicketLookup><template shadowrootmode=open><span>hidden</span></template><span>ok</span></div>";
    let tree = parse_wsf_document(input, HtmlByteSource::Wave2GoStdout, limits(12)).unwrap();
    let host = first_match(&tree, tree.document(), Selector::TicketLookup)
        .unwrap()
        .unwrap();
    let template = tree.first_child(host).unwrap().unwrap();
    assert_eq!(tree.element_name(template).unwrap().local, "template");
    let contents = tree.template_contents(template).unwrap().unwrap();
    let hidden = first_match(&tree, contents, Selector::Span)
        .unwrap()
        .unwrap();
    assert_eq!(text_content(&tree, hidden, 6), Ok("hidden".into()));
    assert_eq!(text_content(&tree, host, 2), Ok("ok".into()));
}

// preserve the native flag's effect on foreign-to-html namespace integration
#[test]
fn native_parse_enters_html_inside_mathml_annotation() {
    let input = b"<math><annotation-xml encoding=text/html><span id=TicketLookup>inside</span></annotation-xml></math>";
    let tree = parse_wsf_document(input, HtmlByteSource::Wave2GoStdout, limits(24)).unwrap();
    let span = first_match(&tree, tree.document(), Selector::TicketLookup)
        .unwrap()
        .unwrap();
    let parent = tree.parent(span).unwrap().unwrap();
    assert_eq!(
        tree.element_name(span).unwrap().namespace,
        "http://www.w3.org/1999/xhtml"
    );
    assert_eq!(tree.element_name(parent).unwrap().local, "annotation-xml");
    assert_eq!(
        tree.element_name(parent).unwrap().namespace,
        "http://www.w3.org/1998/Math/MathML"
    );
}

// reject a real storage failure instead of returning the partial parser tree
#[test]
fn native_parse_translates_a_callback_stop() {
    let result = parse_wsf_document(b"<span>fixture", HtmlByteSource::Wave2GoStdout, limits(1));
    assert!(matches!(
        result,
        Err(CandidateError::Document(DocumentError::Build(
            BuildError::Storage(TreeError::NodeLimit)
        )))
    ));
}
