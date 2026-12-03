use super::*;

// encode trusted fixture strings through the canonical lowercase wire alphabet
fn hex(value: &str) -> String {
    value
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// construct one complete native oracle record set around caller-selected ingress fields
fn fixture(mode: &str, source: &str, raw: &str) -> Vec<u8> {
    format!(
        concat!(
            "DOC\tnative-controls\t{}\t{}\t{}\n",
            "O\t1\t0\n",
            "E\t2\t0\t{}\t{}\t-\t{}\t{}\t-\n",
            "E\t3\t2\t{}\t{}\t-\t-\t-\t-\n",
            "T\t4\t3\t{}\n",
            "Q\t0\tticket-lookup\t2\n",
            "Q\t2\tspan\t3\n",
            "P\t2\tpm\t1\n",
            "R\t3\t2\n",
            "X\t2\t{}\n",
            "END\n"
        ),
        mode,
        source,
        hex(raw),
        hex(HTML_NAMESPACE),
        hex("tr"),
        hex("TicketLookup"),
        hex("pm"),
        hex(HTML_NAMESPACE),
        hex("span"),
        hex("aboard"),
        hex("aboard")
    )
    .into_bytes()
}

// allocate a bounded parsed-tree fixture with exact selector-visible metadata
fn base_tree(doctype: bool, ticket_id: &str, text: &str) -> Tree {
    let mut tree = Tree::with_element_limits(
        16,
        128,
        ElementLimits {
            attributes_per_element: 4,
            attributes_total: 16,
            bytes: 512,
        },
    )
    .expect("bounded native fixture");
    // represent the actual parser callback only when requested
    if doctype {
        tree.append_doctype_to_document()
            .expect("doctype fixture fits");
    }
    let document = tree.document();
    let ticket = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: HTML_NAMESPACE,
                local: "tr",
            },
            &[
                Attribute {
                    name: QualifiedName {
                        prefix: None,
                        namespace: "",
                        local: "id",
                    },
                    value: ticket_id,
                },
                Attribute {
                    name: QualifiedName {
                        prefix: None,
                        namespace: "",
                        local: "class",
                    },
                    value: "pm",
                },
            ],
            ElementFlags::default(),
        )
        .expect("ticket fixture fits");
    tree.append(document, Item::Node(ticket))
        .expect("ticket attaches");
    let span = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: HTML_NAMESPACE,
                local: "span",
            },
            &[],
            ElementFlags::default(),
        )
        .expect("span fixture fits");
    tree.append(ticket, Item::Node(span))
        .expect("span attaches");
    tree.append(span, Item::Text(text)).expect("text attaches");
    tree
}

// accept only the exact wave fixture bytes and source in the synthetic parser
fn parse_wave(bytes: &[u8], source: FixtureSource) -> Result<Tree, &'static str> {
    // the callback proves native replay forwards the exact decoded wire fields
    if bytes != b"<fixture>" || !matches!(source, FixtureSource::Wave2Go) {
        return Err("wrong wave ingress");
    }
    Ok(base_tree(true, "TicketLookup", "aboard"))
}

// accept only the exact tide fixture bytes and source in the synthetic parser
fn parse_tide(bytes: &[u8], source: FixtureSource) -> Result<Tree, &'static str> {
    // the callback proves the tide source remains distinct from wave2go
    if bytes != b"<fixture>" || !matches!(source, FixtureSource::Tide) {
        return Err("wrong tide ingress");
    }
    Ok(base_tree(true, "TicketLookup", "aboard"))
}

// return a tree whose retained descendant text differs from the oracle
fn parse_changed_text(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    Ok(base_tree(true, "TicketLookup", "changed"))
}

// return a tree whose selector-visible id differs from the oracle
fn parse_changed_attribute(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    Ok(base_tree(true, "ticketlookup", "aboard"))
}

// return a tree with the expected descendants missing
fn parse_missing_nodes(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    let mut tree = base_tree(true, "TicketLookup", "aboard");
    let ticket = tree
        .first_child(tree.document())
        .expect("valid fixture")
        .expect("doctype fixture");
    let ticket = tree
        .next_sibling(ticket)
        .expect("valid doctype")
        .expect("ticket fixture");
    let span = tree
        .first_child(ticket)
        .expect("valid ticket")
        .expect("span fixture");
    tree.detach(span).expect("detach span subtree");
    Ok(tree)
}

// return a tree with an extra retained element after the oracle topology
fn parse_extra_node(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    let mut tree = base_tree(true, "TicketLookup", "aboard");
    let extra = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: HTML_NAMESPACE,
                local: "i",
            },
            &[],
            ElementFlags::default(),
        )
        .expect("extra node fits");
    tree.append(tree.document(), Item::Node(extra))
        .expect("extra node attaches");
    Ok(tree)
}

// return a tree whose sibling order differs from a dedicated two-span oracle
fn parse_reversed_nodes(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    let mut tree = base_tree(true, "TicketLookup", "aboard");
    let ticket = tree
        .first_child(tree.document())
        .expect("valid fixture")
        .and_then(|doctype| tree.next_sibling(doctype).expect("valid doctype"))
        .expect("ticket fixture");
    let first = tree
        .first_child(ticket)
        .expect("valid ticket")
        .expect("first span");
    let second = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: HTML_NAMESPACE,
                local: "span",
            },
            &[Attribute {
                name: QualifiedName {
                    prefix: None,
                    namespace: "",
                    local: "id",
                },
                value: "second",
            }],
            ElementFlags::default(),
        )
        .expect("second span fits");
    tree.insert_before(first, Item::Node(second))
        .expect("reverse span order");
    Ok(tree)
}

// return an otherwise matching tree without the expected doctype callback
fn parse_without_doctype(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    Ok(base_tree(false, "TicketLookup", "aboard"))
}

// model a candidate parser that refuses the supplied fixture entirely
fn refuse_parse(_bytes: &[u8], _source: FixtureSource) -> Result<Tree, &'static str> {
    Err("candidate refused fixture")
}

// build one template whose owned fragment must precede its ordinary children
fn parse_template(bytes: &[u8], source: FixtureSource) -> Result<Tree, &'static str> {
    // require the exact template fixture before creating synthetic topology
    if bytes != b"<template>" || !matches!(source, FixtureSource::Wave2Go) {
        return Err("wrong template ingress");
    }
    let mut tree = Tree::with_element_limits(
        8,
        64,
        ElementLimits {
            attributes_per_element: 0,
            attributes_total: 0,
            bytes: 64,
        },
    )
    .expect("bounded template fixture");
    let template = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: HTML_NAMESPACE,
                local: "template",
            },
            &[],
            ElementFlags {
                template: true,
                ..ElementFlags::default()
            },
        )
        .expect("template fixture fits");
    tree.append(tree.document(), Item::Node(template))
        .expect("template attaches");
    let contents = tree
        .template_contents(template)
        .expect("valid template")
        .expect("template contents exist");
    tree.append(contents, Item::Text("inside"))
        .expect("fragment text attaches");
    tree.append(template, Item::Text("ordinary"))
        .expect("ordinary text attaches");
    Ok(tree)
}

// retain the template owner fragment and child ordering in the peer projection
fn template_fixture() -> Vec<u8> {
    format!(
        concat!(
            "DOC\ttemplate-controls\tBackCompat\twave2go\t{}\n",
            "E\t1\t0\t{}\t{}\t-\t-\t-\t-\n",
            "F\t2\t1\n",
            "T\t3\t2\t{}\n",
            "T\t4\t1\t{}\n",
            "X\t1\t{}\n",
            "END\n"
        ),
        hex("<template>"),
        hex(HTML_NAMESPACE),
        hex("template"),
        hex("inside"),
        hex("ordinary"),
        hex("ordinary")
    )
    .into_bytes()
}

// add a second identified span so reversed native sibling order is observable
fn ordered_fixture() -> Vec<u8> {
    let mut input = fixture("CSS1Compat", "wave2go", "<fixture>");
    let record = format!(
        "E\t5\t2\t{}\t{}\t-\t{}\t-\t-\n",
        hex(HTML_NAMESPACE),
        hex("span"),
        hex("second")
    );
    let insertion = input
        .windows(2)
        .position(|window| window == b"Q\t")
        .expect("query record exists");
    input.splice(insertion..insertion, record.bytes());
    let text = String::from_utf8(input).expect("fixture is utf-8");
    let text = text.replace("Q\t2\tspan\t3\n", "Q\t2\tspan\t3,5\n");
    input = text.into_bytes();
    input
}

// accept exact native topology for both ingress source variants
#[test]
fn accepts_exact_native_wave_and_tide_documents() {
    let wave = replay_native(&fixture("CSS1Compat", "wave2go", "<fixture>"), parse_wave)
        .expect("exact wave document matches");
    let tide = replay_native(&fixture("CSS1Compat", "tide", "<fixture>"), parse_tide)
        .expect("exact tide document matches");

    assert_eq!(wave.documents, 1);
    assert_eq!(wave.nodes, 4);
    assert_eq!(wave.queries, 2);
    assert_eq!(wave.predicates, 1);
    assert_eq!(wave.rows, 1);
    assert_eq!(wave.text_checks, 1);
    assert_eq!(tide, wave);
}

// reject changed source identity or changed raw bytes before topology can pass
#[test]
fn rejects_source_and_exact_input_byte_mismatches() {
    assert!(replay_native(&fixture("CSS1Compat", "tide", "<fixture>"), parse_wave).is_err());
    assert!(replay_native(&fixture("CSS1Compat", "wave2go", "<changed>"), parse_wave).is_err());
}

// reject exact text and selector-visible attribute differences
#[test]
fn rejects_changed_text_and_attributes() {
    let input = fixture("CSS1Compat", "wave2go", "<fixture>");

    assert!(replay_native(&input, parse_changed_text).is_err());
    assert!(replay_native(&input, parse_changed_attribute).is_err());
}

// reject missing extra and reordered native nodes
#[test]
fn rejects_native_topology_differences() {
    let input = fixture("CSS1Compat", "wave2go", "<fixture>");

    assert!(replay_native(&input, parse_missing_nodes).is_err());
    assert!(replay_native(&input, parse_extra_node).is_err());
    assert!(replay_native(&ordered_fixture(), parse_reversed_nodes).is_err());
}

// require a template fragment immediately after its owner and before normal children
#[test]
fn accepts_template_fragment_ownership_and_projection_order() {
    let counts = replay_native(&template_fixture(), parse_template)
        .expect("template ownership and order match");

    assert_eq!(counts.documents, 1);
    assert_eq!(counts.nodes, 4);
    assert_eq!(counts.text_segments, 2);
    assert_eq!(counts.text_checks, 1);
}

// reject reference doctype evidence that the native tree did not produce
#[test]
fn rejects_doctype_presence_mismatch() {
    assert!(
        replay_native(
            &fixture("CSS1Compat", "wave2go", "<fixture>"),
            parse_without_doctype
        )
        .is_err()
    );
}

// propagate a candidate refusal as a terminal replay failure
#[test]
fn candidate_parse_refusal_is_terminal() {
    assert!(replay_native(&fixture("CSS1Compat", "wave2go", "<fixture>"), refuse_parse).is_err());
}
