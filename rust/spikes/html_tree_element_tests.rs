use super::*;

// construct one borrowed qualified name without hiding its three-part identity
fn name<'a>(prefix: Option<&'a str>, namespace: &'a str, local: &'a str) -> QualifiedName<'a> {
    QualifiedName {
        prefix,
        namespace,
        local,
    }
}

// construct one borrowed attribute for the public mutation boundary
fn attr<'a>(
    prefix: Option<&'a str>,
    namespace: &'a str,
    local: &'a str,
    value: &'a str,
) -> Attribute<'a> {
    Attribute {
        name: name(prefix, namespace, local),
        value,
    }
}

// copy borrowed attribute fields into a stable assertion shape
fn attributes(tree: &Tree, node: NodeId) -> Vec<(Option<String>, String, String, String)> {
    tree.attributes(node)
        .expect("named element")
        .map(|item| {
            (
                item.name.prefix.map(str::to_owned),
                item.name.namespace.to_owned(),
                item.name.local.to_owned(),
                item.value.to_owned(),
            )
        })
        .collect()
}

// provide generous metadata limits for topology-focused cases
fn limits() -> ElementLimits {
    ElementLimits {
        attributes_per_element: 16,
        attributes_total: 32,
        bytes: 512,
    }
}

// preserve selector-relevant raw values, order, and missing-versus-empty behavior
#[test]
fn named_element_retains_raw_selector_data() {
    let mut tree = Tree::with_element_limits(8, 0, limits()).expect("bounded tree");
    let anchor = tree
        .create_named_element(
            name(None, "html", "a"),
            &[
                attr(None, "", "id", "hylVessel-12"),
                attr(None, "", "href", "/?vessel_id=2&raw=%2f"),
                attr(None, "", "class", ""),
            ],
            ElementFlags::default(),
        )
        .expect("named anchor");

    let observed = tree.element_name(anchor).expect("element name");
    assert_eq!(
        (observed.prefix, observed.namespace, observed.local),
        (None, "html", "a")
    );
    assert_eq!(
        tree.attribute(anchor, "", "href").expect("href lookup"),
        Some("/?vessel_id=2&raw=%2f")
    );
    assert_eq!(
        tree.attribute(anchor, "", "class")
            .expect("empty class lookup"),
        Some("")
    );
    assert_eq!(
        tree.attribute(anchor, "", "missing")
            .expect("missing attribute lookup"),
        None
    );
    assert_eq!(
        attributes(&tree, anchor),
        vec![
            (None, "".into(), "id".into(), "hylVessel-12".into()),
            (
                None,
                "".into(),
                "href".into(),
                "/?vessel_id=2&raw=%2f".into(),
            ),
            (None, "".into(), "class".into(), "".into()),
        ]
    );
}

// add only names absent from the pre-merge snapshot while keeping lookup order
#[test]
fn missing_attribute_merge_is_ordered_and_qualified() {
    let mut tree = Tree::with_element_limits(6, 0, limits()).expect("bounded tree");
    let element = tree
        .create_named_element(
            name(None, "html", "a"),
            &[
                attr(Some("x"), "urn:link", "href", "first"),
                attr(None, "", "ID", "upper"),
            ],
            ElementFlags::default(),
        )
        .expect("named element");
    tree.add_attrs_if_missing(
        element,
        &[
            attr(Some("x"), "urn:link", "href", "replacement"),
            attr(Some("y"), "urn:link", "href", "second-prefix"),
            attr(None, "", "id", "lower"),
            attr(None, "", "title", "first-title"),
            attr(None, "", "title", "ignored-title"),
        ],
    )
    .expect("merge missing attributes");

    assert_eq!(
        attributes(&tree, element),
        vec![
            (
                Some("x".into()),
                "urn:link".into(),
                "href".into(),
                "first".into(),
            ),
            (None, "".into(), "ID".into(), "upper".into()),
            (
                Some("y".into()),
                "urn:link".into(),
                "href".into(),
                "second-prefix".into(),
            ),
            (None, "".into(), "id".into(), "lower".into()),
            (None, "".into(), "title".into(), "first-title".into()),
            (None, "".into(), "title".into(), "ignored-title".into()),
        ]
    );
    assert_eq!(
        tree.attribute(element, "urn:link", "href")
            .expect("expanded-name lookup"),
        Some("first")
    );
}

// retain parser-reported duplicates and keep their parser-computed flag stable
#[test]
fn initial_duplicates_are_retained_and_not_recomputed_by_merge() {
    let bounded = ElementLimits {
        attributes_per_element: 2,
        attributes_total: 4,
        bytes: 128,
    };
    let mut tree = Tree::with_element_limits(3, 0, bounded).expect("bounded tree");
    let element = tree
        .create_named_element(
            name(None, "", "div"),
            &[
                attr(None, "", "id", "first"),
                attr(None, "", "id", "second"),
            ],
            ElementFlags {
                had_duplicate_attributes: true,
                ..ElementFlags::default()
            },
        )
        .expect("parser-provided duplicate attributes");

    assert_eq!(tree.attribute(element, "", "id"), Ok(Some("first")));
    assert_eq!(
        attributes(&tree, element),
        vec![
            (None, "".into(), "id".into(), "first".into()),
            (None, "".into(), "id".into(), "second".into()),
        ]
    );
    assert!(
        tree.element_flags(element)
            .expect("parser flags")
            .had_duplicate_attributes
    );

    let merged = tree
        .create_named_element(name(None, "", "span"), &[], ElementFlags::default())
        .expect("duplicate-free element");
    tree.add_attrs_if_missing(
        merged,
        &[
            attr(None, "", "class", "first"),
            attr(None, "", "class", "second"),
        ],
    )
    .expect("both snapshot-missing duplicates consume capacity");
    assert_eq!(
        attributes(&tree, merged),
        vec![
            (None, "".into(), "class".into(), "first".into()),
            (None, "".into(), "class".into(), "second".into()),
        ]
    );
    assert!(
        !tree
            .element_flags(merged)
            .expect("unchanged parser flags")
            .had_duplicate_attributes
    );
}

// isolate interleaved element spans while repeated UTF-8 growth moves the arena
#[test]
fn interleaved_elements_keep_names_values_and_attribute_order() {
    let bounded = ElementLimits {
        attributes_per_element: 3,
        attributes_total: 6,
        bytes: 16_384,
    };
    let mut tree = Tree::with_element_limits(3, 0, bounded).expect("bounded tree");
    let first = tree
        .create_named_element(
            name(Some("α"), "urn:一", "first"),
            &[attr(Some("x"), "urn:left", "data-a", "初")],
            ElementFlags::default(),
        )
        .expect("first element");
    let second = tree
        .create_named_element(
            name(None, "urn:二", "second"),
            &[attr(None, "urn:right", "data-b", "β")],
            ElementFlags::default(),
        )
        .expect("second element");
    let first_growth = "航".repeat(257);
    let second_growth = "界".repeat(521);
    let first_tail = "é".repeat(1_025);
    let second_tail = "🙂".repeat(769);

    tree.add_attrs_if_missing(first, &[attr(None, "urn:left", "grown-a", &first_growth)])
        .expect("grow first element");
    tree.add_attrs_if_missing(
        second,
        &[attr(Some("ζ"), "urn:right", "grown-b", &second_growth)],
    )
    .expect("grow second element");
    tree.add_attrs_if_missing(first, &[attr(None, "", "last-a", &first_tail)])
        .expect("extend first element again");
    tree.add_attrs_if_missing(second, &[attr(None, "", "last-b", &second_tail)])
        .expect("extend second element again");

    let first_name = tree.element_name(first).expect("first name");
    assert_eq!(
        (first_name.prefix, first_name.namespace, first_name.local),
        (Some("α"), "urn:一", "first")
    );
    let second_name = tree.element_name(second).expect("second name");
    assert_eq!(
        (second_name.prefix, second_name.namespace, second_name.local,),
        (None, "urn:二", "second")
    );
    assert_eq!(
        attributes(&tree, first),
        vec![
            (
                Some("x".into()),
                "urn:left".into(),
                "data-a".into(),
                "初".into(),
            ),
            (None, "urn:left".into(), "grown-a".into(), first_growth,),
            (None, "".into(), "last-a".into(), first_tail),
        ]
    );
    assert_eq!(
        attributes(&tree, second),
        vec![
            (None, "urn:right".into(), "data-b".into(), "β".into(),),
            (
                Some("ζ".into()),
                "urn:right".into(),
                "grown-b".into(),
                second_growth,
            ),
            (None, "".into(), "last-b".into(), second_tail),
        ]
    );
}

// count UTF-8 metadata bytes exactly and leave capacity reusable after rejection
#[test]
fn element_byte_budget_is_exact_and_create_is_atomic() {
    let exact = ElementLimits {
        attributes_per_element: 1,
        attributes_total: 1,
        bytes: 7,
    };
    let mut accepted = Tree::with_element_limits(2, 0, exact).expect("bounded tree");
    let element = accepted
        .create_named_element(
            name(None, "", "a"),
            &[attr(None, "", "href", "é")],
            ElementFlags::default(),
        )
        .expect("one name byte, four local bytes, and two value bytes");
    assert_eq!(accepted.attribute(element, "", "href"), Ok(Some("é")));

    let tight = ElementLimits {
        attributes_per_element: 1,
        attributes_total: 1,
        bytes: 6,
    };
    let mut rejected = Tree::with_element_limits(2, 0, tight).expect("bounded tree");
    assert_eq!(
        rejected.create_named_element(
            name(None, "", "a"),
            &[attr(None, "", "href", "é")],
            ElementFlags::default(),
        ),
        Err(TreeError::ElementBytesLimit)
    );
    assert!(
        rejected.create_leaf().is_ok(),
        "failed metadata allocation consumed the only node slot"
    );
}

// keep per-element and global attribute limits distinct across retained elements
#[test]
fn attribute_count_limits_fail_without_partial_creation() {
    let bounded = ElementLimits {
        attributes_per_element: 2,
        attributes_total: 2,
        bytes: 128,
    };
    let mut tree = Tree::with_element_limits(4, 0, bounded).expect("bounded tree");
    assert_eq!(
        tree.create_named_element(
            name(None, "", "a"),
            &[
                attr(None, "", "one", "1"),
                attr(None, "", "two", "2"),
                attr(None, "", "three", "3"),
            ],
            ElementFlags::default(),
        ),
        Err(TreeError::AttributeLimit)
    );
    let first = tree
        .create_named_element(
            name(None, "", "a"),
            &[attr(None, "", "one", "1")],
            ElementFlags::default(),
        )
        .expect("one attribute");
    assert_eq!(tree.parent(first), Ok(None));
    assert_eq!(
        tree.create_named_element(
            name(None, "", "b"),
            &[attr(None, "", "two", "2"), attr(None, "", "three", "3"),],
            ElementFlags::default(),
        ),
        Err(TreeError::AttributeLimit)
    );
    assert!(
        tree.create_named_element(
            name(None, "", "b"),
            &[attr(None, "", "two", "2")],
            ElementFlags::default(),
        )
        .is_ok(),
        "failed global reservation retained no attribute"
    );
}

// validate a complete merge before adding any of its new attributes
#[test]
fn missing_attribute_merge_failure_is_atomic() {
    let bounded = ElementLimits {
        attributes_per_element: 2,
        attributes_total: 3,
        bytes: 64,
    };
    let mut tree = Tree::with_element_limits(4, 0, bounded).expect("bounded tree");
    let element = tree
        .create_named_element(
            name(None, "", "a"),
            &[attr(None, "", "id", "old")],
            ElementFlags::default(),
        )
        .expect("one attribute");
    assert_eq!(
        tree.add_attrs_if_missing(
            element,
            &[
                attr(None, "", "id", "ignored"),
                attr(None, "", "href", "new"),
                attr(None, "", "title", "overflow"),
            ],
        ),
        Err(TreeError::AttributeLimit)
    );
    assert_eq!(
        attributes(&tree, element),
        vec![(None, "".into(), "id".into(), "old".into())]
    );
    tree.add_attrs_if_missing(element, &[attr(None, "", "title", "ok")])
        .expect("later bounded merge");
    assert_eq!(tree.attribute(element, "", "href"), Ok(None));
    assert_eq!(tree.attribute(element, "", "title"), Ok(Some("ok")));
}

// reject an oversized multi-attribute merge before committing the prefix that fits
#[test]
fn missing_attribute_byte_failure_is_atomic() {
    let bounded = ElementLimits {
        attributes_per_element: 4,
        attributes_total: 4,
        bytes: 13,
    };
    let mut tree = Tree::with_element_limits(3, 0, bounded).expect("bounded tree");
    let element = tree
        .create_named_element(
            name(None, "", "a"),
            &[attr(None, "", "id", "old")],
            ElementFlags::default(),
        )
        .expect("six metadata bytes");
    assert_eq!(
        tree.add_attrs_if_missing(
            element,
            &[attr(None, "", "href", "new"), attr(None, "", "x", "y"),],
        ),
        Err(TreeError::ElementBytesLimit)
    );
    assert_eq!(tree.attribute(element, "", "href"), Ok(None));
    assert_eq!(tree.attribute(element, "", "x"), Ok(None));
    tree.add_attrs_if_missing(element, &[attr(None, "", "href", "new")])
        .expect("exact remaining byte budget");
    assert_eq!(tree.attribute(element, "", "href"), Ok(Some("new")));
}

// allocate template contents and metadata together or publish neither side
#[test]
fn named_template_creation_is_atomic_under_node_and_metadata_limits() {
    let mut nodes = Tree::with_element_limits(2, 0, limits()).expect("document and one slot");
    assert_eq!(
        nodes.create_named_element(
            name(None, "html", "template"),
            &[],
            ElementFlags {
                template: true,
                ..ElementFlags::default()
            },
        ),
        Err(TreeError::NodeLimit)
    );
    assert!(nodes.create_leaf().is_ok(), "failed pair consumed no node");

    let no_attributes = ElementLimits {
        attributes_per_element: 0,
        attributes_total: 0,
        bytes: 64,
    };
    let mut metadata =
        Tree::with_element_limits(3, 0, no_attributes).expect("document plus template pair");
    assert_eq!(
        metadata.create_named_element(
            name(None, "html", "template"),
            &[attr(None, "", "id", "x")],
            ElementFlags {
                template: true,
                ..ElementFlags::default()
            },
        ),
        Err(TreeError::AttributeLimit)
    );
    let template = metadata
        .create_named_element(
            name(None, "html", "template"),
            &[],
            ElementFlags {
                template: true,
                ..ElementFlags::default()
            },
        )
        .expect("failed metadata reservation consumed no template slot");
    assert!(
        metadata
            .template_contents(template)
            .expect("template lookup")
            .is_some()
    );
    assert!(
        metadata
            .element_flags(template)
            .expect("template flags")
            .template
    );
}

// keep parser flags and metadata attached to stable handles across topology changes
#[test]
fn element_metadata_survives_detach_and_reparent() {
    let mut tree = Tree::with_element_limits(8, 0, limits()).expect("bounded tree");
    let document = tree.document();
    let source = tree.create_element().expect("source");
    let destination = tree.create_element().expect("destination");
    let math = tree
        .create_named_element(
            name(None, "math", "annotation-xml"),
            &[attr(None, "", "encoding", "text/html")],
            ElementFlags {
                mathml_annotation_xml_integration_point: true,
                ..ElementFlags::default()
            },
        )
        .expect("math element");
    tree.append(document, Item::Node(source))
        .expect("source root");
    tree.append(document, Item::Node(destination))
        .expect("destination root");
    tree.append(source, Item::Node(math)).expect("attach math");
    tree.detach(math).expect("detach math");
    tree.append(source, Item::Node(math))
        .expect("reattach math");
    tree.reparent_children(source, destination)
        .expect("move source children");

    let observed = tree.element_flags(math).expect("element flags");
    assert!(observed.mathml_annotation_xml_integration_point);
    assert!(!observed.template);
    let observed_name = tree.element_name(math).expect("element name");
    assert_eq!(
        (
            observed_name.prefix,
            observed_name.namespace,
            observed_name.local,
        ),
        (None, "math", "annotation-xml")
    );
    assert_eq!(tree.attribute(math, "", "encoding"), Ok(Some("text/html")));
    assert_eq!(tree.parent(math), Ok(Some(destination)));
}

// reject element-only queries on valid non-elements and out-of-range handles distinctly
#[test]
fn element_queries_reject_non_elements_and_invalid_handles() {
    let mut tree = Tree::with_element_limits(5, 8, limits()).expect("bounded tree");
    let document = tree.document();
    let leaf = tree.create_leaf().expect("leaf");
    let text = tree.append(document, Item::Text("x")).expect("text");
    // exercise every valid node kind without element metadata
    for node in [document, leaf, text] {
        assert!(matches!(
            tree.element_name(node),
            Err(TreeError::MissingElementData)
        ));
        assert!(matches!(
            tree.element_flags(node),
            Err(TreeError::MissingElementData)
        ));
        assert_eq!(
            tree.attribute(node, "", "id"),
            Err(TreeError::MissingElementData)
        );
        assert_eq!(
            tree.add_attrs_if_missing(node, &[]),
            Err(TreeError::MissingElementData)
        );
    }

    let mut larger = Tree::with_element_limits(12, 0, limits()).expect("larger tree");
    let mut foreign = larger.document();
    // obtain a handle beyond every slot in the smaller tree
    for _ in 0..8 {
        foreign = larger.create_element().expect("foreign handle");
    }
    assert!(matches!(
        tree.element_name(foreign),
        Err(TreeError::InvalidNode)
    ));
    assert!(matches!(
        tree.attributes(foreign),
        Err(TreeError::InvalidNode)
    ));
}
