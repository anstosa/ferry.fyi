use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::storage::{
    Attribute, ElementFlags, ElementLimits, Item, QualifiedName, Tree, TreeError,
};
use super::{BuildError, build};

// publish all successful changes and preserve public tree relations
#[test]
fn successful_driver_publishes_the_complete_tree() {
    let published = build(Tree::new(4, 16).expect("bounded tree"), |pass| {
        let document = pass.read(|tree| Ok(tree.document()));
        let element = pass.change(|tree| tree.create_element());
        pass.change(|tree| tree.append(document, Item::Node(element)));
        let text = pass.change(|tree| tree.append(element, Item::Text("aboard")));
        assert_eq!(
            pass.read(|tree| tree.parent(element)),
            Some(document),
            "successful reads observe prior changes"
        );
        assert!(
            pass.read(|tree| tree.text(text).map(|value| value == Some("aboard"))),
            "successful text is visible before publication"
        );
    })
    .expect("successful pass");

    let document = published.document();
    let element = published
        .first_child(document)
        .expect("valid document")
        .expect("published element");
    let text = published
        .first_child(element)
        .expect("valid element")
        .expect("published text");
    assert_eq!(published.text(text).expect("valid text"), Some("aboard"));
}

// exercise the sealed callback surface through a complete synthetic pass
#[test]
fn public_callbacks_publish_ordered_nodes_and_owned_metadata() {
    let tree = Tree::with_element_limits(
        8,
        32,
        ElementLimits {
            attributes_per_element: 4,
            attributes_total: 8,
            bytes: 128,
        },
    )
    .expect("bounded tree");
    // build simple names without depending on a tokenizer
    fn html(local: &str) -> QualifiedName<'_> {
        QualifiedName {
            prefix: None,
            namespace: "html",
            local,
        }
    }
    let published = build(tree, |pass| {
        let document = pass.document();
        let no_attrs: &[Attribute<'_>] = &[];
        let body = pass.create_element(html("body"), no_attrs, ElementFlags::default());
        let table = pass.create_element(html("table"), no_attrs, ElementFlags::default());
        let ticket = pass.create_element(html("a"), no_attrs, ElementFlags::default());
        pass.append(document, Item::Node(body));
        pass.append(body, Item::Node(table));
        pass.append_based_on_parent_node(table, body, Item::Text("foster"));
        pass.insert_before(table, Item::Text("ed"));
        pass.append(body, Item::Node(ticket));
        pass.detach(ticket);
        pass.append(table, Item::Node(ticket));
        pass.reparent_children(table, body);
        pass.add_attrs_if_missing(
            ticket,
            &[Attribute {
                name: QualifiedName {
                    prefix: None,
                    namespace: "",
                    local: "id",
                },
                value: "TicketLookup",
            }],
        );
        let template = pass.create_element(
            html("template"),
            no_attrs,
            ElementFlags {
                template: true,
                ..ElementFlags::default()
            },
        );
        pass.append(body, Item::Node(template));
        assert!(pass.element_flags(template).template);
        pass.append(pass.template_contents(template), Item::Text("separate"));
    })
    .expect("public callbacks complete");
    let body = published
        .first_child(published.document())
        .unwrap()
        .unwrap();
    let first = published.first_child(body).unwrap().unwrap();
    assert_eq!(published.text(first), Ok(Some("fostered")));
    let table = published.next_sibling(first).unwrap().unwrap();
    assert_eq!(published.first_child(table), Ok(None));
    let ticket = published.next_sibling(table).unwrap().unwrap();
    assert_eq!(
        published.attribute(ticket, "", "id"),
        Ok(Some("TicketLookup"))
    );
    let template = published.next_sibling(ticket).unwrap().unwrap();
    let contents = published.template_contents(template).unwrap().unwrap();
    let text = published.first_child(contents).unwrap().unwrap();
    assert_eq!(published.text(text), Ok(Some("separate")));
    assert_eq!(published.first_child(template), Ok(None));
}

// stop the driver at the first exhausted node reservation
#[test]
fn node_limit_stops_statements_after_an_original_success() {
    let after_failure = AtomicBool::new(false);
    let outcome = build(Tree::new(2, 0).expect("document plus one node"), |pass| {
        pass.create_leaf();
        pass.create_leaf();
        after_failure.store(true, Ordering::SeqCst);
    });

    assert!(matches!(
        outcome,
        Err(BuildError::Storage(TreeError::NodeLimit))
    ));
    assert!(!after_failure.load(Ordering::SeqCst));
}

// stop the driver when a later text mutation exceeds its byte budget
#[test]
fn text_limit_stops_statements_after_an_original_success() {
    let after_failure = AtomicBool::new(false);
    let outcome = build(Tree::new(4, 4).expect("four text bytes"), |pass| {
        let document = pass.document();
        pass.append(document, Item::Text("éß"));
        pass.append(document, Item::Text("x"));
        after_failure.store(true, Ordering::SeqCst);
    });

    assert!(matches!(
        outcome,
        Err(BuildError::Storage(TreeError::TextLimit))
    ));
    assert!(!after_failure.load(Ordering::SeqCst));
}

// reject a swallowed stop and prevent every later callback body from entering
#[test]
fn swallowed_stop_rejects_publication_and_guards_later_access() {
    let read_entered = AtomicBool::new(false);
    let change_entered = AtomicBool::new(false);
    let outcome = build(Tree::new(1, 0).expect("document-only tree"), |pass| {
        let first_stop = panic::catch_unwind(AssertUnwindSafe(|| {
            pass.change(|tree| tree.create_element());
        }));
        assert!(
            first_stop.is_err(),
            "storage failure must stop the callback"
        );

        let guarded_read = panic::catch_unwind(AssertUnwindSafe(|| {
            pass.read(|tree| {
                read_entered.store(true, Ordering::SeqCst);
                Ok(tree.document())
            });
        }));
        assert!(guarded_read.is_err(), "stopped pass must reject reads");

        let guarded_change = panic::catch_unwind(AssertUnwindSafe(|| {
            pass.change(|tree| {
                change_entered.store(true, Ordering::SeqCst);
                tree.create_leaf()
            });
        }));
        assert!(guarded_change.is_err(), "stopped pass must reject changes");
    });

    assert!(matches!(
        outcome,
        Err(BuildError::CancellationIntercepted(TreeError::NodeLimit))
    ));
    assert!(!read_entered.load(Ordering::SeqCst));
    assert!(!change_entered.load(Ordering::SeqCst));
}

#[derive(Debug)]
struct RawPanic;

// preserve the exact payload for panics unrelated to storage cancellation
#[test]
fn unrelated_raw_panic_payload_propagates_unchanged() {
    let original = Arc::new(RawPanic);
    let thrown = Arc::clone(&original);
    let outcome = panic::catch_unwind(move || {
        build(Tree::new(1, 0).expect("document-only tree"), move |_pass| {
            panic::panic_any(thrown)
        })
    });
    let payload = match outcome {
        Err(payload) => payload,
        Ok(_) => panic!("unrelated panic was converted or swallowed"),
    };
    let recovered = match payload.downcast::<Arc<RawPanic>>() {
        Ok(recovered) => recovered,
        Err(_) => panic!("unrelated panic payload type changed"),
    };

    assert!(Arc::ptr_eq(&original, recovered.as_ref()));
}

// identify an outer marker by pointer even when the inner error has the same kind
#[test]
fn nested_pass_resumes_a_foreign_outer_marker_after_its_own_stop() {
    let after_inner = AtomicBool::new(false);
    let outcome = build(
        Tree::new(1, 0).expect("document-only outer tree"),
        |outer| {
            let inner = Tree::new(1, 0).expect("document-only inner tree");
            let outer = AssertUnwindSafe(outer);
            let _ = build(inner, move |inner| {
                let inner_stop = panic::catch_unwind(AssertUnwindSafe(|| {
                    inner.change(|tree| tree.create_element());
                }));
                assert!(inner_stop.is_err(), "inner pass must latch its own stop");
                (*outer).change(|tree| tree.create_element());
            });
            after_inner.store(true, Ordering::SeqCst);
        },
    );

    assert!(matches!(
        outcome,
        Err(BuildError::Storage(TreeError::NodeLimit))
    ));
    assert!(!after_inner.load(Ordering::SeqCst));
}

// isolate new successful passes while an intercepted marker remains alive
#[test]
fn independent_passes_succeed_repeatedly_while_an_old_marker_is_held() {
    let held = Mutex::new(None);
    let rejected = build(Tree::new(1, 0).expect("document-only tree"), |pass| {
        let payload = match panic::catch_unwind(AssertUnwindSafe(|| {
            pass.change(|tree| tree.create_element());
        })) {
            Err(payload) => payload,
            Ok(()) => panic!("node limit unexpectedly accepted a node"),
        };
        *held.lock().expect("unpoisoned payload slot") = Some(payload);
    });
    assert!(matches!(
        rejected,
        Err(BuildError::CancellationIntercepted(TreeError::NodeLimit))
    ));
    assert!(held.lock().expect("unpoisoned payload slot").is_some());

    let first = build(Tree::new(2, 0).expect("first independent tree"), |pass| {
        pass.change(|tree| tree.create_element());
    })
    .expect("first independent pass");
    assert!(
        first
            .first_child(first.document())
            .expect("valid first document")
            .is_none(),
        "detached creation still proves the pass completed"
    );

    let second = build(Tree::new(2, 0).expect("second independent tree"), |pass| {
        let document = pass.read(|tree| Ok(tree.document()));
        let element = pass.change(|tree| tree.create_element());
        pass.change(|tree| tree.append(document, Item::Node(element)));
    })
    .expect("second independent pass");
    assert!(
        second
            .first_child(second.document())
            .expect("valid second document")
            .is_some()
    );
    assert!(held.lock().expect("unpoisoned payload slot").is_some());
}

// route read errors through the same terminal storage result
#[test]
fn read_failure_stops_the_driver_with_its_original_error() {
    let after_failure = AtomicBool::new(false);
    let outcome = build(Tree::new(1, 0).expect("document-only tree"), |pass| {
        pass.read(|tree| tree.element_name(tree.document()).map(|_| ()));
        after_failure.store(true, Ordering::SeqCst);
    });

    assert!(matches!(
        outcome,
        Err(BuildError::Storage(TreeError::MissingElementData))
    ));
    assert!(!after_failure.load(Ordering::SeqCst));
}
