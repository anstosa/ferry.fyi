use std::panic::{self, AssertUnwindSafe};

use super::storage::{Attribute, ElementFlags, ElementLimits, QualifiedName, Tree, TreeError};
use super::{BuildError, HandleCallbacks, HandleItem, ParserHandle, ParserName, build};

#[derive(Clone, Debug, Eq, PartialEq)]
struct NativeName {
    prefix: Option<String>,
    namespace: String,
    local: String,
    tokenizer_value: u64,
}

impl NativeName {
    // retain a parser-only value beside the projected qualified name
    fn html(local: impl Into<String>, tokenizer_value: u64) -> Self {
        Self {
            prefix: None,
            namespace: "html".to_owned(),
            local: local.into(),
            tokenizer_value,
        }
    }
}

impl ParserName for NativeName {
    // lend storage only the normalized qualified-name fields
    fn qualified(&self) -> QualifiedName<'_> {
        QualifiedName {
            prefix: self.prefix.as_deref(),
            namespace: &self.namespace,
            local: &self.local,
        }
    }
}

trait ExactNameLifetime {
    type Handle;
    type ElemName<'a>
    where
        Self: 'a;

    // require the upstream lifetime shared by the sink and target
    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a>;
}

impl<'pass> ExactNameLifetime for HandleCallbacks<'pass, NativeName> {
    type Handle = ParserHandle<'pass, NativeName>;
    type ElemName<'a>
        = &'a NativeName
    where
        Self: 'a;

    // witness the exact GAT shape through the opaque handle API
    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        HandleCallbacks::elem_name(self, target)
    }
}

// exercise the GAT without relying on the concrete callback return syntax
fn exact_name<'a, S>(sink: &'a S, target: &'a S::Handle) -> S::ElemName<'a>
where
    S: ExactNameLifetime,
{
    sink.elem_name(target)
}

// provide enough bounded metadata space for parser-name tests
fn named_tree(node_limit: usize, text_byte_limit: usize) -> Tree {
    Tree::with_element_limits(
        node_limit,
        text_byte_limit,
        ElementLimits {
            attributes_per_element: 8,
            attributes_total: 32,
            bytes: 16 * 1024,
        },
    )
    .expect("bounded named tree")
}

// keep the native name borrow valid across tree and metadata reallocations
#[test]
fn exact_gat_name_borrow_survives_mutation_and_publication() {
    let original = NativeName::html("ferry-terminal", 0xfeed_cafe);
    let driver_name = original.clone();
    let published = build(named_tree(96, 64), move |pass| {
        let handles = pass.handles::<NativeName>();
        let document = handles.document();
        let first = handles.create_element(driver_name.clone(), &[], ElementFlags::default());
        handles.append(&document, HandleItem::Node(&first));

        let borrowed = exact_name(&handles, &first);
        assert_eq!(borrowed, &driver_name, "native parser value changed");
        assert!(
            !handles
                .element_flags(&first)
                .mathml_annotation_xml_integration_point
        );
        // force repeated growth while the native name remains borrowed
        for index in 0..64 {
            let extra = handles.create_element(
                NativeName::html(format!("extra-{index}"), index),
                &[],
                ElementFlags::default(),
            );
            handles.append(&document, HandleItem::Node(&extra));
        }
        assert_eq!(borrowed.tokenizer_value, 0xfeed_cafe);
        assert_eq!(borrowed.local, "ferry-terminal");
    })
    .expect("name borrow does not guard mutable tree storage");

    let first = published
        .first_child(published.document())
        .expect("valid document")
        .expect("published first element");
    let stored = published.element_name(first).expect("stored element name");
    assert_eq!(stored.prefix, original.prefix.as_deref());
    assert_eq!(stored.namespace, original.namespace);
    assert_eq!(stored.local, original.local);
}

// distinguish stable identity from equal parser-native name values
#[test]
fn cloned_handle_keeps_identity_but_equal_named_node_is_distinct() {
    let published = build(named_tree(4, 0), |pass| {
        let handles = pass.handles::<NativeName>();
        let document = handles.document();
        let shared_name = NativeName::html("same", 41);
        let first = handles.create_element(shared_name.clone(), &[], ElementFlags::default());
        let first_clone = first.clone();
        let second = handles.create_element(shared_name, &[], ElementFlags::default());

        assert!(handles.same_node(&first, &first_clone));
        assert!(!handles.same_node(&first, &second));
        assert_eq!(handles.elem_name(&first), handles.elem_name(&second));
        handles.append(&document, HandleItem::Node(&first));
        handles.append(&document, HandleItem::Node(&second));
    })
    .expect("distinct equal-named nodes publish");

    let first = published
        .first_child(published.document())
        .expect("valid document")
        .expect("first element");
    let second = published
        .next_sibling(first)
        .expect("valid first element")
        .expect("second element");
    assert_ne!(first, second);
    assert_eq!(
        published.element_name(first),
        published.element_name(second)
    );
}

// keep template contents detached while preserving parser-supplied flags
#[test]
fn template_handle_exposes_detached_contents_and_exact_flags() {
    let flags = ElementFlags {
        template: true,
        mathml_annotation_xml_integration_point: true,
        had_duplicate_attributes: true,
    };
    let published = build(named_tree(4, 16), |pass| {
        let handles = pass.handles::<NativeName>();
        let document = handles.document();
        let template = handles.create_element(NativeName::html("template", 7), &[], flags);
        let contents = handles.template_contents(&template);
        let contents_again = handles.template_contents(&template);

        assert_eq!(handles.element_flags(&template), flags);
        assert!(handles.same_node(&contents, &contents_again));
        assert!(!handles.same_node(&template, &contents));
        handles.append(&contents, HandleItem::Text("detached"));
        handles.append(&document, HandleItem::Node(&template));
    })
    .expect("template publishes");

    let template = published
        .first_child(published.document())
        .expect("valid document")
        .expect("published template");
    let contents = published
        .template_contents(template)
        .expect("valid template")
        .expect("template contents");
    assert_eq!(published.element_flags(template), Ok(flags));
    assert_eq!(published.parent(contents), Ok(None));
    assert_eq!(published.first_child(template), Ok(None));
    let text = published
        .first_child(contents)
        .expect("valid contents")
        .expect("contents text");
    assert_eq!(published.text(text), Ok(Some("detached")));
}

// reject a same-slot handle from another pass without poisoning its owner
#[test]
fn same_slot_foreign_handle_is_terminal_only_for_the_receiving_pass() {
    let published = build(Tree::new(3, 8).expect("bounded outer tree"), |outer| {
        let outer_handles = outer.handles::<NativeName>();
        let outer_document = outer_handles.document();
        let outer_leaf = outer_handles.create_leaf();
        let foreign_leaf = AssertUnwindSafe(outer_leaf.clone());

        let rejected = build(
            Tree::new(2, 0).expect("matching inner slots"),
            move |inner| {
                let inner_handles = inner.handles::<NativeName>();
                let inner_document = inner_handles.document();
                let _same_slot = inner_handles.create_leaf();
                inner_handles.append(&inner_document, HandleItem::Node(&foreign_leaf));
            },
        );
        assert!(matches!(
            rejected,
            Err(BuildError::Storage(TreeError::InvalidNode))
        ));

        outer_handles.append(&outer_document, HandleItem::Node(&outer_leaf));
        outer_handles.append(&outer_document, HandleItem::Text("ok"));
    })
    .expect("foreign rejection leaves the owning pass live");

    let outer_leaf = published
        .first_child(published.document())
        .expect("valid document")
        .expect("outer leaf");
    let text = published
        .next_sibling(outer_leaf)
        .expect("valid leaf")
        .expect("outer text");
    assert_eq!(published.text(text), Ok(Some("ok")));
}

// latch missing element data and reject a later valid name lookup
#[test]
fn non_element_name_stop_blocks_later_name_access() {
    let outcome = build(named_tree(3, 0), |pass| {
        let handles = pass.handles::<NativeName>();
        let leaf = handles.create_leaf();
        let element = handles.create_element(
            NativeName::html("never-read", 99),
            &[],
            ElementFlags::default(),
        );

        let missing = panic::catch_unwind(AssertUnwindSafe(|| {
            let _ = handles.elem_name(&leaf);
        }));
        assert!(missing.is_err(), "nameless handle must stop the pass");

        let guarded = panic::catch_unwind(AssertUnwindSafe(|| {
            let _ = handles.elem_name(&element);
        }));
        assert!(guarded.is_err(), "stopped pass must not return a name");
    });

    assert!(matches!(
        outcome,
        Err(BuildError::CancellationIntercepted(
            TreeError::MissingElementData
        ))
    ));
}

// exercise every mutation wrapper with opaque handles
#[test]
fn opaque_handle_mutations_publish_order_and_metadata() {
    let published = build(named_tree(12, 64), |pass| {
        let handles = pass.handles::<NativeName>();
        let document = handles.document();
        let body =
            handles.create_element(NativeName::html("body", 1), &[], ElementFlags::default());
        let table =
            handles.create_element(NativeName::html("table", 2), &[], ElementFlags::default());
        let ticket = handles.create_element(NativeName::html("a", 3), &[], ElementFlags::default());
        handles.append(&document, HandleItem::Node(&body));
        handles.append(&body, HandleItem::Node(&table));
        handles.append_based_on_parent_node(&table, &body, HandleItem::Text("foster"));
        handles.insert_before(&table, HandleItem::Text("ed"));
        handles.append(&body, HandleItem::Node(&ticket));
        handles.detach(&ticket);
        handles.append(&table, HandleItem::Node(&ticket));
        handles.reparent_children(&table, &body);
        handles.add_attrs_if_missing(
            &ticket,
            &[Attribute {
                name: QualifiedName {
                    prefix: None,
                    namespace: "",
                    local: "id",
                },
                value: "TicketLookup",
            }],
        );
    })
    .expect("opaque mutations publish");

    let body = published
        .first_child(published.document())
        .expect("valid document")
        .expect("body");
    let text = published
        .first_child(body)
        .expect("valid body")
        .expect("fostered text");
    assert_eq!(published.text(text), Ok(Some("fostered")));
    let table = published
        .next_sibling(text)
        .expect("valid text")
        .expect("table");
    assert_eq!(published.first_child(table), Ok(None));
    let ticket = published
        .next_sibling(table)
        .expect("valid table")
        .expect("reparented ticket");
    assert_eq!(
        published.attribute(ticket, "", "id"),
        Ok(Some("TicketLookup"))
    );
}
