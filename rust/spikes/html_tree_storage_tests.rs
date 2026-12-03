use super::{Item, NodeId, Tree, TreeError};

// retain the count instead of wrapping when its representation is exhausted
#[test]
fn parse_error_count_overflow_is_atomic() {
    let mut tree = Tree::new(1, 0).expect("document only");
    tree.parse_errors = usize::MAX;
    assert_eq!(
        tree.record_parse_error(),
        Err(TreeError::DiagnosticOverflow)
    );
    assert_eq!(tree.parse_errors(), usize::MAX);
}

// derive parsed doctype presence from the exact linked root child
#[test]
fn parsed_doctype_presence_follows_its_root_link() {
    let mut tree = Tree::new(2, 0).expect("one doctype slot");
    let root = tree.document();
    tree.append_doctype_to_document()
        .expect("append parser doctype");
    let leaf = tree.first_child(root).unwrap().unwrap();
    assert!(tree.document_has_doctype());
    tree.detach(leaf).expect("detach opaque doctype leaf");
    assert!(!tree.document_has_doctype());
    assert_eq!(
        tree.append_doctype_to_document(),
        Err(TreeError::DuplicateDoctype)
    );
}

// keep imported compatibility evidence separate from actual parser construction
#[test]
fn imported_doctype_evidence_cannot_receive_a_parser_doctype() {
    let mut tree = Tree::with_reference_doctype(2, 0, Default::default(), false)
        .expect("bounded imported document");
    assert_eq!(
        tree.append_doctype_to_document(),
        Err(TreeError::ImportedDoctype)
    );
    assert_eq!(tree.first_child(tree.document()), Ok(None));
    assert!(!tree.document_has_doctype());
}

// collect one sibling chain without inspecting storage internals
fn children(tree: &Tree, parent: NodeId) -> Vec<NodeId> {
    let mut result = Vec::new();
    let mut current = tree.first_child(parent).expect("valid parent");
    // follow only the public next-sibling relation
    while let Some(node) = current {
        result.push(node);
        current = tree.next_sibling(node).expect("valid child");
    }
    result
}

// compare both ends of one public child chain
fn assert_children(tree: &Tree, parent: NodeId, expected: &[NodeId]) {
    assert_eq!(children(tree, parent), expected);
    assert_eq!(
        tree.last_child(parent).expect("valid parent"),
        expected.last().copied()
    );
}

// preserve order while inserting, moving, detaching and reparenting existing nodes
#[test]
fn ordered_mutations_keep_one_parent_and_stable_handles() {
    let mut tree = Tree::new(16, 64).expect("bounded tree");
    let document = tree.document();
    let source = tree.create_element().expect("source element");
    let destination = tree.create_element().expect("destination element");
    let first = tree.create_element().expect("first child");
    let second = tree.create_element().expect("second child");
    let inserted = tree.create_element().expect("inserted child");
    let existing = tree.create_element().expect("destination child");

    tree.append(document, Item::Node(source))
        .expect("attach source");
    tree.append(document, Item::Node(destination))
        .expect("attach destination");
    tree.append(source, Item::Node(first))
        .expect("append first");
    tree.append(source, Item::Node(second))
        .expect("append second");
    tree.insert_before(second, Item::Node(inserted))
        .expect("insert child");
    assert_children(&tree, source, &[first, inserted, second]);

    tree.append(source, Item::Node(first)).expect("move to end");
    assert_children(&tree, source, &[inserted, second, first]);
    tree.detach(second).expect("detach middle child");
    assert_children(&tree, source, &[inserted, first]);
    assert_eq!(tree.parent(second).expect("valid detached child"), None);

    tree.append(destination, Item::Node(existing))
        .expect("attach existing destination child");
    tree.reparent_children(source, destination)
        .expect("reparent source children");
    assert_children(&tree, source, &[]);
    assert_children(&tree, destination, &[existing, inserted, first]);
    assert_eq!(
        tree.parent(inserted).expect("valid moved child"),
        Some(destination)
    );
    assert_eq!(
        tree.parent(first).expect("valid moved child"),
        Some(destination)
    );
}

// select the insertion point from the element's current attachment state
#[test]
fn foster_parent_branch_inserts_before_attached_element_or_appends_to_previous() {
    let mut tree = Tree::new(16, 64).expect("bounded tree");
    let document = tree.document();
    let previous = tree.create_element().expect("previous element");
    let table = tree.create_element().expect("table element");
    let fostered = tree.create_element().expect("fostered element");
    tree.append(document, Item::Node(previous))
        .expect("attach previous element");
    tree.append(document, Item::Node(table))
        .expect("attach table");

    tree.append_based_on_parent_node(table, previous, Item::Node(fostered))
        .expect("foster before attached table");
    assert_children(&tree, document, &[previous, fostered, table]);

    tree.detach(table).expect("detach table");
    let fallback = tree.create_element().expect("fallback child");
    tree.append_based_on_parent_node(table, previous, Item::Node(fallback))
        .expect("append through detached fallback");
    assert_children(&tree, document, &[previous, fostered]);
    assert_children(&tree, previous, &[fallback]);
}

// merge text only with the node immediately preceding the requested insertion point
#[test]
fn text_coalescing_uses_only_the_exact_predecessor() {
    let mut tree = Tree::new(16, 64).expect("bounded tree");
    let document = tree.document();
    let left = tree
        .append(document, Item::Text("left"))
        .expect("left text");
    let marker = tree.create_element().expect("marker element");
    let right = tree.create_element().expect("right element");
    tree.append(document, Item::Node(marker))
        .expect("attach marker");
    tree.append(document, Item::Node(right))
        .expect("attach right");

    let merged_left = tree
        .insert_before(marker, Item::Text("+"))
        .expect("merge before marker");
    assert_eq!(merged_left, left);
    assert_eq!(tree.text(left).expect("valid text"), Some("left+"));

    let middle = tree
        .insert_before(right, Item::Text("middle"))
        .expect("create middle text");
    assert_ne!(middle, left);
    let merged_middle = tree
        .insert_before(right, Item::Text("+tail"))
        .expect("merge middle text");
    assert_eq!(merged_middle, middle);
    assert_eq!(tree.text(middle).expect("valid text"), Some("middle+tail"));

    let end = tree.append(document, Item::Text("end")).expect("end text");
    let merged_end = tree.append(document, Item::Text("!")).expect("merge end");
    assert_eq!(merged_end, end);
    assert_children(&tree, document, &[left, marker, middle, right, end]);
}

// count UTF-8 bytes and leave merged text unchanged after exhaustion
#[test]
fn unicode_text_budget_fails_atomically() {
    let mut tree = Tree::new(4, 4).expect("bounded tree");
    let document = tree.document();
    let text = tree.append(document, Item::Text("é")).expect("two bytes");
    assert_eq!(tree.append(document, Item::Text("ß")), Ok(text));
    assert_eq!(tree.text(text).expect("valid text"), Some("éß"));

    assert_eq!(
        tree.append(document, Item::Text("x")),
        Err(TreeError::TextLimit)
    );
    assert_eq!(tree.text(text).expect("valid text"), Some("éß"));
    assert_children(&tree, document, &[text]);
}

// allocate template and contents together while keeping contents outside the document tree
#[test]
fn template_contents_are_separate_and_capacity_is_atomic() {
    let mut tree = Tree::new(8, 64).expect("bounded tree");
    let document = tree.document();
    let template = tree.create_template().expect("template pair");
    let contents = tree
        .template_contents(template)
        .expect("valid template")
        .expect("template contents");
    tree.append(document, Item::Node(template))
        .expect("attach template element");
    let child = tree.create_element().expect("template child");
    tree.append(contents, Item::Node(child))
        .expect("append to template contents");

    assert_children(&tree, template, &[]);
    assert_children(&tree, contents, &[child]);
    assert_eq!(tree.parent(contents).expect("valid contents"), None);
    assert_eq!(
        tree.template_contents(child).expect("valid non-template"),
        None
    );

    let mut tight = Tree::new(2, 0).expect("document plus one slot");
    assert_eq!(tight.create_template(), Err(TreeError::NodeLimit));
    assert!(
        tight.create_element().is_ok(),
        "failed pair consumed a node slot"
    );
    assert_eq!(tight.create_element(), Err(TreeError::NodeLimit));
}

// treat the detached contents root as owned ancestry for cycle prevention
#[test]
fn template_owner_cannot_enter_its_contents_subtree() {
    let mut tree = Tree::new(10, 0).expect("bounded tree");
    let document = tree.document();
    let template = tree.create_template().expect("template pair");
    let contents = tree
        .template_contents(template)
        .expect("valid template")
        .expect("template contents");
    let descendant = tree.create_element().expect("contents descendant");
    tree.append(document, Item::Node(template))
        .expect("attach template");
    tree.append(contents, Item::Node(descendant))
        .expect("attach contents child");

    assert_eq!(
        tree.append(contents, Item::Node(template)),
        Err(TreeError::Cycle)
    );
    assert_eq!(
        tree.append(descendant, Item::Node(template)),
        Err(TreeError::Cycle)
    );
    assert_children(&tree, document, &[template]);
    assert_children(&tree, contents, &[descendant]);
    assert_eq!(
        tree.parent(template).expect("valid template"),
        Some(document)
    );
}

// reject foreign handles, invalid parents, detached siblings and cycles without mutation
#[test]
fn invalid_topology_requests_leave_the_original_tree_intact() {
    let mut tree = Tree::new(12, 32).expect("bounded tree");
    let document = tree.document();
    let parent = tree.create_element().expect("parent element");
    let child = tree.create_element().expect("child element");
    let leaf = tree.create_leaf().expect("leaf node");
    let detached = tree.create_element().expect("detached sibling");
    tree.append(document, Item::Node(parent))
        .expect("attach parent");
    tree.append(parent, Item::Node(child))
        .expect("attach child");
    tree.append(document, Item::Node(leaf))
        .expect("attach leaf");

    assert_eq!(
        tree.append(leaf, Item::Text("x")),
        Err(TreeError::InvalidParent)
    );
    assert_eq!(tree.detach(document), Err(TreeError::InvalidChild));
    assert_eq!(
        tree.insert_before(detached, Item::Text("x")),
        Err(TreeError::DetachedSibling)
    );
    assert_eq!(
        tree.append(child, Item::Node(parent)),
        Err(TreeError::Cycle)
    );

    let mut other = Tree::new(16, 0).expect("larger fixture tree");
    let mut foreign = other.document();
    // construct an opaque handle beyond this tree's retained arena
    for _ in 0..8 {
        foreign = other.create_element().expect("larger-tree node");
    }
    assert_eq!(tree.parent(foreign), Err(TreeError::InvalidNode));
    assert_eq!(
        tree.append(parent, Item::Node(foreign)),
        Err(TreeError::InvalidNode)
    );
    assert_children(&tree, document, &[parent, leaf]);
    assert_children(&tree, parent, &[child]);
}

// reject a move before validating the destination without detaching the child first
#[test]
fn failed_move_keeps_the_child_at_its_old_position() {
    let mut tree = Tree::new(8, 16).expect("bounded tree");
    let document = tree.document();
    let parent = tree.create_element().expect("parent element");
    let child = tree.create_element().expect("child element");
    let leaf = tree.create_leaf().expect("leaf node");
    tree.append(document, Item::Node(parent))
        .expect("attach parent");
    tree.append(parent, Item::Node(child))
        .expect("attach child");
    tree.append(document, Item::Node(leaf))
        .expect("attach leaf");

    assert_eq!(
        tree.append(leaf, Item::Node(child)),
        Err(TreeError::InvalidParent)
    );
    assert_children(&tree, parent, &[child]);
    assert_eq!(tree.parent(child).expect("valid child"), Some(parent));
}

// handle a bounded long sibling chain without losing order during one move
#[test]
fn bounded_sibling_chain_retains_every_handle() {
    let mut tree = Tree::new(129, 0).expect("bounded tree");
    let document = tree.document();
    let mut expected = Vec::new();
    // allocate and append each handle exactly once
    for _ in 0..128 {
        let child = tree.create_element().expect("bounded child");
        tree.append(document, Item::Node(child))
            .expect("append child");
        expected.push(child);
    }
    let first = expected.remove(0);
    expected.push(first);
    tree.append(document, Item::Node(first))
        .expect("move first to end");
    assert_children(&tree, document, &expected);
    assert_eq!(tree.create_element(), Err(TreeError::NodeLimit));
}

// keep logical limits independent of eager physical allocation
#[test]
fn large_logical_limits_do_not_require_eager_capacity() {
    let mut tree = Tree::new(usize::MAX, usize::MAX).expect("one document allocation");
    assert!(tree.create_element().is_ok());
}

// keep existing text identities when transferring a whole child list
#[test]
fn reparent_preserves_adjacent_existing_text_nodes() {
    let mut tree = Tree::new(5, 2).expect("bounded tree");
    let from = tree.create_element().expect("source");
    let to = tree.create_element().expect("destination");
    let before = tree.append(to, Item::Text("a")).expect("destination text");
    let moved = tree.append(from, Item::Text("b")).expect("moved text");
    tree.reparent_children(from, to).expect("move text node");
    assert_children(&tree, from, &[]);
    assert_children(&tree, to, &[before, moved]);
    assert_eq!(tree.text(before), Ok(Some("a")));
    assert_eq!(tree.text(moved), Ok(Some("b")));
}

// avoid recursing through a deep tree and reject an actual descendant move
#[test]
fn deep_insertion_preserves_ancestry_and_rejects_cycles() {
    const DEPTH: usize = 4_096;
    let mut tree = Tree::new(DEPTH + 1, 0).expect("bounded tree");
    let root = tree.document();
    let first = tree.create_element().expect("first element");
    tree.append(root, Item::Node(first)).expect("attach first");
    let mut parent = first;
    // add fresh empty nodes without needing to scan their parents
    for _ in 1..DEPTH {
        let child = tree.create_element().expect("next element");
        tree.append(parent, Item::Node(child))
            .expect("attach child");
        parent = child;
    }
    assert_eq!(
        tree.append(parent, Item::Node(parent)),
        Err(TreeError::Cycle)
    );
    assert_eq!(
        tree.append(parent, Item::Node(first)),
        Err(TreeError::Cycle)
    );
    assert_children(&tree, root, &[first]);
    assert_children(&tree, parent, &[]);
    assert_eq!(tree.create_element(), Err(TreeError::NodeLimit));
}
