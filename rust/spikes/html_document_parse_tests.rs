use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::ingress::{DecodeError, DecodeLimits, HtmlByteSource};
use super::publication::{BuildError, HandleItem, ParserName};
use super::selectors::{Selector, closest_row, first_match, text_content};
use super::storage::{
    Attribute, DocumentMode, ElementFlags, ElementLimits, QualifiedName, TreeError,
};
use super::{DocumentError, DocumentLimits, DocumentOptions, parse_body};

const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

#[derive(Clone)]
struct FixtureName(&'static str);

impl ParserName for FixtureName {
    // retain one static parser-native name per synthetic callback handle
    fn qualified(&self) -> QualifiedName<'_> {
        QualifiedName {
            prefix: None,
            namespace: HTML_NAMESPACE,
            local: self.0,
        }
    }
}

// prepare exact caller-owned limits without assigning a production policy
fn limits(received: usize, text: usize, nodes: usize) -> DocumentLimits {
    DocumentLimits {
        decode: DecodeLimits {
            received_bytes: received,
            text_bytes: text,
        },
        nodes,
        retained_text_bytes: 64,
        elements: ElementLimits {
            attributes_per_element: 4,
            attributes_total: 8,
            bytes: 256,
        },
    }
}

// require the fixed options that reproduce the current document-from-string callsites
fn assert_document_options(options: DocumentOptions) {
    assert!(!options.discard_bom);
    assert!(!options.scripting_enabled);
    assert!(!options.drop_doctype);
    assert!(!options.iframe_srcdoc);
    assert!(!options.exact_errors);
    assert_eq!(options.initial_quirks_mode, DocumentMode::NoQuirks);
}

// keep valid wave2go text borrowed and preserve every parser-visible scalar
#[test]
fn wave2go_valid_input_reaches_the_driver_borrowed_and_unmodified() {
    let bytes = b"\xef\xbb\xbf<section>ship\r\n\0</section>";
    let observed = AtomicUsize::new(0);
    let published = parse_body(
        bytes,
        HtmlByteSource::Wave2GoStdout,
        limits(bytes.len(), bytes.len(), 1),
        |_pass, text, options| {
            assert_eq!(text, "\u{feff}<section>ship\r\n\0</section>");
            assert_eq!(text.as_ptr(), bytes.as_ptr());
            assert_document_options(options);
            observed.store(text.len(), Ordering::SeqCst);
        },
    )
    .expect("valid wave2go text publishes an empty parsed document");

    assert_eq!(observed.load(Ordering::SeqCst), bytes.len());
    assert_eq!(published.document_mode(), DocumentMode::NoQuirks);
    assert_eq!(published.parse_errors(), 0);
}

// apply both fetch bom stages before repairing malformed utf-8 for the driver
#[test]
fn fetch_input_reaches_the_driver_with_exact_bom_and_repair_policy() {
    let bytes = b"\xef\xbb\xbf\xef\xbb\xbfA\r\n\0\xff";
    let called = AtomicBool::new(false);
    parse_body(
        bytes,
        HtmlByteSource::FetchBodyText,
        limits(bytes.len(), 7, 1),
        |_pass, text, options| {
            assert_eq!(text, "A\r\n\0\u{fffd}");
            assert_document_options(options);
            called.store(true, Ordering::SeqCst);
        },
    )
    .expect("repaired fetch text publishes an empty parsed document");

    assert!(called.load(Ordering::SeqCst));
}

// reject received bytes before constructing a tree or invoking parser callbacks
#[test]
fn input_limit_failure_does_not_invoke_the_driver() {
    let called = AtomicBool::new(false);
    let outcome = parse_body(
        b"x",
        HtmlByteSource::Wave2GoStdout,
        limits(0, 1, 1),
        |_pass, _text, _options| called.store(true, Ordering::SeqCst),
    );

    assert!(matches!(
        outcome,
        Err(DocumentError::Input(DecodeError::ReceivedLimit))
    ));
    assert!(!called.load(Ordering::SeqCst));
}

// reject an impossible document-root budget before invoking parser callbacks
#[test]
fn initial_tree_failure_does_not_invoke_the_driver() {
    let called = AtomicBool::new(false);
    let outcome = parse_body(
        b"",
        HtmlByteSource::Wave2GoStdout,
        limits(0, 0, 0),
        |_pass, _text, _options| called.store(true, Ordering::SeqCst),
    );

    assert!(matches!(
        outcome,
        Err(DocumentError::Build(BuildError::Storage(
            TreeError::NodeLimit
        )))
    ));
    assert!(!called.load(Ordering::SeqCst));
}

// withhold the tree when a parser callback exhausts its storage budget
#[test]
fn callback_storage_failure_returns_no_partial_document() {
    let after_failure = AtomicBool::new(false);
    let outcome = parse_body(
        b"",
        HtmlByteSource::Wave2GoStdout,
        limits(0, 0, 1),
        |pass, _text, _options| {
            pass.handles::<FixtureName>().create_leaf();
            after_failure.store(true, Ordering::SeqCst);
        },
    );

    assert!(matches!(
        outcome,
        Err(DocumentError::Build(BuildError::Storage(
            TreeError::NodeLimit
        )))
    ));
    assert!(!after_failure.load(Ordering::SeqCst));
}

// publish the same tree type consumed directly by the fixed selector adapter
#[test]
fn successful_document_output_flows_directly_into_fixed_selectors() {
    let bytes = b"<synthetic>";
    let published = parse_body(
        bytes,
        HtmlByteSource::Wave2GoStdout,
        limits(bytes.len(), bytes.len(), 4),
        |pass, text, options| {
            assert_eq!(text, "<synthetic>");
            assert_document_options(options);
            let callbacks = pass.handles::<FixtureName>();
            let document = callbacks.document();
            let ticket = callbacks.create_element(
                FixtureName("tr"),
                &[Attribute {
                    name: QualifiedName {
                        prefix: None,
                        namespace: "",
                        local: "id",
                    },
                    value: "TicketLookup",
                }],
                ElementFlags::default(),
            );
            let span = callbacks.create_element(FixtureName("span"), &[], ElementFlags::default());
            callbacks.append(&document, HandleItem::Node(&ticket));
            callbacks.append(&ticket, HandleItem::Node(&span));
            callbacks.append(&span, HandleItem::Text("aboard"));
        },
    )
    .expect("synthetic parser callbacks publish");

    let ticket = first_match(&published, published.document(), Selector::TicketLookup)
        .expect("ticket selector succeeds")
        .expect("ticket selector matches");
    let span = first_match(&published, ticket, Selector::Span)
        .expect("span selector succeeds")
        .expect("span selector matches");
    assert_eq!(closest_row(&published, span), Ok(Some(ticket)));
    assert_eq!(text_content(&published, ticket, 6), Ok("aboard".to_owned()));
}
