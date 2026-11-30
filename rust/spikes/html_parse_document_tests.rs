use std::panic::{self, AssertUnwindSafe};

use super::storage::{DocumentMode, QualifiedName, Tree, TreeError};
use super::{BuildError, ParserName, build};

#[derive(Clone)]
struct FixtureName;

impl ParserName for FixtureName {
    // provide the parser-name shape required by the callback facade
    fn qualified(&self) -> QualifiedName<'_> {
        QualifiedName {
            prefix: None,
            namespace: "html",
            local: "fixture",
        }
    }
}

// publish the fresh document defaults without parser metadata callbacks
#[test]
fn fresh_document_defaults_to_no_quirks_without_parse_errors() {
    let published = build(Tree::new(1, 0).expect("document-only tree"), |_pass| {})
        .expect("default document publishes");

    assert_eq!(published.document_mode(), DocumentMode::NoQuirks);
    assert_eq!(published.parse_errors(), 0);
}

// preserve caller-seeded fragment settings through an otherwise empty pass
#[test]
fn seeded_limited_quirks_mode_survives_publication() {
    let mut fragment = Tree::new(1, 0).expect("document-only fragment");
    fragment.set_document_mode(DocumentMode::LimitedQuirks);

    let published = build(fragment, |_pass| {}).expect("seeded fragment publishes");

    assert_eq!(published.document_mode(), DocumentMode::LimitedQuirks);
    assert_eq!(published.parse_errors(), 0);
}

// retain the latest mode while recoverable diagnostics allow later callbacks
#[test]
fn late_mode_change_and_parse_errors_publish_without_stopping_the_pass() {
    let published = build(Tree::new(2, 0).expect("document plus leaf"), |pass| {
        let callbacks = pass.handles::<FixtureName>();
        let document = callbacks.document();

        callbacks.set_quirks_mode(DocumentMode::Quirks);
        callbacks.record_parse_error();
        callbacks.set_quirks_mode(DocumentMode::LimitedQuirks);
        callbacks.record_parse_error();
        let leaf = callbacks.create_leaf();
        callbacks.append(&document, super::HandleItem::Node(&leaf));
    })
    .expect("recoverable parser metadata publishes");

    assert_eq!(published.document_mode(), DocumentMode::LimitedQuirks);
    assert_eq!(published.parse_errors(), 2);
    assert!(
        published
            .first_child(published.document())
            .expect("valid document")
            .is_some(),
        "callbacks after recoverable diagnostics must still run"
    );
}

// keep doctype presence independent from quirks mode and preserve child order
#[test]
fn quirks_document_publishes_one_opaque_doctype_in_callback_order() {
    let published = build(
        Tree::new(4, 16).expect("document plus ordered children"),
        |pass| {
            let callbacks = pass.handles::<FixtureName>();
            let document = callbacks.document();

            callbacks.append(&document, super::HandleItem::Text("before"));
            callbacks.set_quirks_mode(DocumentMode::Quirks);
            callbacks.append_doctype_to_document();
            callbacks.append(&document, super::HandleItem::Text("after"));
        },
    )
    .expect("quirks document with doctype publishes");

    assert_eq!(published.document_mode(), DocumentMode::Quirks);
    assert!(published.document_has_doctype());
    let before = published
        .first_child(published.document())
        .expect("valid document")
        .expect("text before doctype");
    let doctype = published
        .next_sibling(before)
        .expect("valid leading text")
        .expect("opaque doctype");
    let after = published
        .next_sibling(doctype)
        .expect("valid doctype")
        .expect("text after doctype");
    assert_eq!(published.text(before), Ok(Some("before")));
    assert_eq!(published.text(doctype), Ok(None));
    assert_eq!(published.is_element(doctype), Ok(false));
    assert_eq!(published.text(after), Ok(Some("after")));
    assert_eq!(published.next_sibling(after), Ok(None));
}

// reject a second doctype without returning a partially published document
#[test]
fn duplicate_doctype_callback_prevents_publication() {
    let outcome = build(Tree::new(3, 0).expect("room beyond one doctype"), |pass| {
        let callbacks = pass.handles::<FixtureName>();
        callbacks.append_doctype_to_document();
        callbacks.append_doctype_to_document();
    });

    assert!(matches!(
        outcome,
        Err(BuildError::Storage(TreeError::DuplicateDoctype))
    ));
}

// reject an unreserved doctype without returning a partially published document
#[test]
fn doctype_node_limit_prevents_publication() {
    let outcome = build(Tree::new(1, 0).expect("document-only tree"), |pass| {
        pass.handles::<FixtureName>().append_doctype_to_document();
    });

    assert!(matches!(
        outcome,
        Err(BuildError::Storage(TreeError::NodeLimit))
    ));
}

// keep metadata attached to each successful document rather than the pass type
#[test]
fn separate_successful_passes_do_not_inherit_mode_or_error_count() {
    let modified = build(Tree::new(1, 0).expect("first document"), |pass| {
        let callbacks = pass.handles::<FixtureName>();
        callbacks.set_quirks_mode(DocumentMode::Quirks);
        callbacks.record_parse_error();
        callbacks.record_parse_error();
    })
    .expect("modified document publishes");
    let fresh = build(Tree::new(1, 0).expect("second document"), |_pass| {})
        .expect("fresh document publishes");

    assert_eq!(modified.document_mode(), DocumentMode::Quirks);
    assert_eq!(modified.parse_errors(), 2);
    assert_eq!(fresh.document_mode(), DocumentMode::NoQuirks);
    assert_eq!(fresh.parse_errors(), 0);
}

// reject metadata callbacks after an intercepted terminal storage failure
#[test]
fn intercepted_storage_stop_blocks_mode_and_diagnostic_callbacks() {
    let outcome = build(Tree::new(1, 0).expect("document-only tree"), |pass| {
        let callbacks = pass.handles::<FixtureName>();
        let storage_stop = panic::catch_unwind(AssertUnwindSafe(|| {
            callbacks.create_leaf();
        }));
        assert!(storage_stop.is_err(), "node exhaustion must stop the pass");

        let mode_stop = panic::catch_unwind(AssertUnwindSafe(|| {
            callbacks.set_quirks_mode(DocumentMode::Quirks);
        }));
        assert!(mode_stop.is_err(), "stopped pass must reject mode changes");

        let doctype_stop = panic::catch_unwind(AssertUnwindSafe(|| {
            callbacks.append_doctype_to_document();
        }));
        assert!(
            doctype_stop.is_err(),
            "stopped pass must reject doctype changes"
        );

        let diagnostic_stop = panic::catch_unwind(AssertUnwindSafe(|| {
            callbacks.record_parse_error();
        }));
        assert!(
            diagnostic_stop.is_err(),
            "stopped pass must reject diagnostic accounting"
        );
    });

    assert!(matches!(
        outcome,
        Err(BuildError::CancellationIntercepted(TreeError::NodeLimit))
    ));
}
