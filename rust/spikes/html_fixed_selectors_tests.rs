use super::storage::{
    Attribute, DocumentMode, ElementFlags, ElementLimits, Item, NodeId, QualifiedName, Tree,
    TreeError,
};
use super::{Selector, first_match, text_content, visit_matches};
use std::ops::ControlFlow;

// prepare named nodes without involving a parser
fn tree(nodes: usize, text_bytes: usize, names: usize) -> Tree {
    Tree::with_element_limits(
        nodes,
        text_bytes,
        ElementLimits {
            attributes_total: 0,
            attributes_per_element: 0,
            bytes: names,
        },
    )
    .expect("bounded named fixture")
}

// append an element with only the retained local name
fn element(tree: &mut Tree, parent: NodeId, local: &str, flags: ElementFlags) -> NodeId {
    let node = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: "",
                local,
            },
            &[],
            flags,
        )
        .expect("fixture element fits");
    tree.append(parent, Item::Node(node))
        .expect("attach element");
    node
}

// return the first match before accessing a later unnamed fixture element
#[test]
fn first_match_stops_before_later_errors() {
    let mut tree = tree(4, 0, 32);
    let root = tree.document();
    let first = element(&mut tree, root, "span", ElementFlags::default());
    let unnamed = tree.create_element().unwrap();
    tree.append(root, Item::Node(unnamed)).unwrap();
    assert_eq!(first_match(&tree, root, Selector::Span), Ok(Some(first)));
    assert_eq!(
        visit_matches(&tree, root, Selector::Span, |_| {
            ControlFlow::Continue(())
        }),
        Err(TreeError::MissingElementData)
    );
}

// project descendant text and reject overflow without exposing the accumulated prefix
#[test]
fn text_content_excludes_opaque_leaves_and_template_contents() {
    let mut tree = tree(12, 32, 32);
    let root = tree.document();
    let body = element(&mut tree, root, "body", ElementFlags::default());
    tree.append(body, Item::Text("a")).unwrap();
    let leaf = tree.create_leaf().unwrap();
    tree.append(body, Item::Node(leaf)).unwrap();
    let template = element(
        &mut tree,
        body,
        "template",
        ElementFlags {
            template: true,
            ..ElementFlags::default()
        },
    );
    let contents = tree.template_contents(template).unwrap().unwrap();
    tree.append(contents, Item::Text("not visible")).unwrap();
    let span = element(&mut tree, body, "span", ElementFlags::default());
    tree.append(span, Item::Text("é")).unwrap();
    assert_eq!(text_content(&tree, body, 3), Ok("aé".to_owned()));
    assert_eq!(text_content(&tree, body, 2), Err(TreeError::TextLimit));
    assert_eq!(text_content(&tree, template, 0), Ok(String::new()));
}

// walk deeply nested elements without crossing the sibling of the original scope
#[test]
fn traversal_is_nonrecursive_and_bounded_by_scope() {
    const DEPTH: usize = 4_096;
    let mut tree = tree(DEPTH + 4, 0, DEPTH * 5 + 64);
    let doc = tree.document();
    let scope = element(&mut tree, doc, "div", ElementFlags::default());
    let outside = element(&mut tree, doc, "span", ElementFlags::default());
    let mut tip = scope;
    // build a single deep path inside the scope
    for _ in 0..DEPTH {
        tip = element(&mut tree, tip, "span", ElementFlags::default());
    }
    let mut visited = 0;
    visit_matches(&tree, scope, Selector::Span, |node| {
        assert_ne!(node, outside);
        visited += 1;
        ControlFlow::Continue(())
    })
    .unwrap();
    assert_eq!(visited, DEPTH);
}

// prepare independent parser mode and doctype evidence for one class query
fn selector_tree(mode: DocumentMode) -> Tree {
    let mut tree = Tree::with_element_limits(
        3,
        0,
        ElementLimits {
            attributes_total: 1,
            attributes_per_element: 1,
            bytes: 64,
        },
    )
    .expect("bounded mode fixture");
    tree.set_document_mode(mode);
    tree
}

// count one uppercase class query from the tree's retained document metadata
fn uppercase_time_markers(mut tree: Tree) -> usize {
    let root = tree.document();
    let marker = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: "",
                local: "i",
            },
            &[Attribute {
                name: QualifiedName {
                    prefix: None,
                    namespace: "",
                    local: "class",
                },
                value: "PM",
            }],
            ElementFlags::default(),
        )
        .expect("class fixture fits");
    tree.append(root, Item::Node(marker))
        .expect("attach class fixture");
    let mut matches = 0;
    visit_matches(&tree, root, Selector::TimeMarker, |_| {
        matches += 1;
        ControlFlow::Continue(())
    })
    .expect("fixed query succeeds");
    matches
}

// use pinned JSDOM doctype presence instead of parser-reported quirks mode
#[test]
fn css_class_matching_reads_tree_doctype_presence() {
    let default_tree = selector_tree(DocumentMode::NoQuirks);
    assert_eq!(default_tree.document_mode(), DocumentMode::NoQuirks);
    assert!(!default_tree.document_has_doctype());
    assert_eq!(uppercase_time_markers(default_tree), 1);

    assert_eq!(
        uppercase_time_markers(selector_tree(DocumentMode::Quirks)),
        1
    );

    let mut legacy_quirks = selector_tree(DocumentMode::Quirks);
    legacy_quirks
        .append_doctype_to_document()
        .expect("doctype callback fits");
    assert_eq!(uppercase_time_markers(legacy_quirks), 0);

    let mut limited_quirks = selector_tree(DocumentMode::LimitedQuirks);
    limited_quirks
        .append_doctype_to_document()
        .expect("doctype callback fits");
    assert_eq!(uppercase_time_markers(limited_quirks), 0);

    let imported_standards = Tree::with_reference_doctype(
        8,
        0,
        ElementLimits {
            attributes_per_element: 1,
            attributes_total: 1,
            bytes: 64,
        },
        true,
    )
    .expect("bounded reference fixture");
    assert_eq!(uppercase_time_markers(imported_standards), 0);
}
