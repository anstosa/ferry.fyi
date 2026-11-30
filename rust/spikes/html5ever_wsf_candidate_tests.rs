use super::*;
use composition::ingress::DecodeLimits;
use composition::publication::{BuildError, build};
use composition::selectors::{Selector, first_match, text_content};
use composition::storage::{ElementLimits, TreeError};

// prepare exact fixture budgets without selecting an operational limit
fn limits(nodes: usize, per_element: usize) -> DocumentLimits {
    DocumentLimits {
        decode: DecodeLimits {
            received_bytes: 64,
            text_bytes: 64,
        },
        nodes,
        retained_text_bytes: 64,
        elements: ElementLimits {
            attributes_per_element: per_element,
            attributes_total: 8,
            bytes: 512,
        },
    }
}

// retain distinguishable optional prefixes and exact namespace atoms
fn name(prefix: Option<&str>, ns: &str, local: &str) -> QualName {
    QualName::new(prefix.map(Into::into), ns.into(), local.into())
}

// use parser-owned synthetic attributes, not prebuilt storage records
fn attribute(prefix: Option<&str>, ns: &str, local: &str, value: &str) -> NativeAttribute {
    NativeAttribute {
        name: name(prefix, ns, local),
        value: value.into(),
    }
}

// project every document policy into the pinned parser's native options
#[test]
fn native_options_are_not_the_scripting_and_bom_defaults() {
    parse_body(
        b"",
        HtmlByteSource::Wave2GoStdout,
        limits(1, 0),
        |_, _, profile| {
            let options = native_options(profile);
            assert!(!options.tokenizer.discard_bom);
            assert!(!options.tokenizer.exact_errors);
            assert!(!options.tree_builder.scripting_enabled);
            assert!(!options.tree_builder.exact_errors);
            assert!(!options.tree_builder.iframe_srcdoc);
            assert!(!options.tree_builder.drop_doctype);
            assert_eq!(options.tree_builder.quirks_mode, QuirksMode::NoQuirks);
        },
    )
    .expect("fixed policy passes through the private boundary");
}

// keep native atom lifetime and projected attributes through callbacks and publication
#[test]
fn native_names_attributes_and_foreign_flags_remain_exact() {
    let l = limits(8, 4);
    let tree = Tree::with_element_limits(l.nodes, l.retained_text_bytes, l.elements).unwrap();
    let tree = build(tree, |pass| {
        let sink = Sink {
            nodes: pass.handles(),
        };
        let document = sink.get_document();
        let mut flags = NativeFlags::default();
        flags.mathml_annotation_xml_integration_point = true;
        flags.had_duplicate_attributes = true;
        let node = sink.create_element(
            name(
                Some("m"),
                "http://www.w3.org/1998/Math/MathML",
                "annotation-xml",
            ),
            vec![
                attribute(None, "", "id", "TicketLookup"),
                attribute(Some("a"), "urn:a", "key", "é"),
            ],
            flags,
        );
        let original = sink.elem_name(&node);
        sink.add_attrs_if_missing(
            &node,
            vec![
                attribute(None, "", "id", "replacement"),
                attribute(None, "", "class", "am"),
            ],
        );
        assert!(sink.is_mathml_annotation_xml_integration_point(&node));
        assert!(sink.same_node(&node, &node.clone()));
        assert_eq!(original.prefix.as_deref(), Some("m"));
        assert_eq!(&*original.local, "annotation-xml");
        sink.append_doctype_to_document("html".into(), "".into(), "".into());
        sink.set_quirks_mode(QuirksMode::LimitedQuirks);
        sink.parse_error(Cow::Borrowed("fixture error"));
        sink.append(&document, AppendNode(node));
        sink.finish();
    })
    .unwrap();
    assert_eq!(tree.document_mode(), DocumentMode::LimitedQuirks);
    assert!(tree.document_has_doctype());
    assert_eq!(tree.parse_errors(), 1);
    let node = first_match(&tree, tree.document(), Selector::TicketLookup)
        .unwrap()
        .unwrap();
    let attrs = tree.attributes(node).unwrap().collect::<Vec<_>>();
    assert_eq!(attrs.len(), 3);
    assert_eq!(attrs[0].value, "TicketLookup");
    assert_eq!(attrs[1].name.prefix, Some("a"));
    assert_eq!(attrs[1].name.namespace, "urn:a");
    assert_eq!(attrs[1].value, "é");
    assert_eq!(attrs[2].value, "am");
    assert!(tree.element_flags(node).unwrap().had_duplicate_attributes);
}

// send native text and nodes through every position-changing adapter callback
#[test]
fn native_moves_coalesce_text_and_variants_stay_separate() {
    let l = limits(11, 0);
    let tree = Tree::with_element_limits(l.nodes, l.retained_text_bytes, l.elements).unwrap();
    let tree = build(tree, |pass| {
        let sink = Sink {
            nodes: pass.handles(),
        };
        let document = sink.get_document();
        let host = sink.create_element(name(None, "", "span"), Vec::new(), NativeFlags::default());
        let table =
            sink.create_element(name(None, "", "table"), Vec::new(), NativeFlags::default());
        let mut flags = NativeFlags::default();
        flags.template = true;
        let template = sink.create_element(name(None, "", "template"), Vec::new(), flags);
        assert!(!sink.allow_declarative_shadow_roots(&host));
        assert!(!sink.is_mathml_annotation_xml_integration_point(&host));
        sink.append(&document, AppendNode(host.clone()));
        sink.append_based_on_parent_node(&table, &host, AppendText("a".into()));
        sink.append(&host, AppendNode(table.clone()));
        sink.append_based_on_parent_node(&table, &host, AppendText("b".into()));
        sink.append_before_sibling(&table, AppendText("c".into()));
        sink.append(
            &table,
            AppendNode(sink.create_comment("not content".into())),
        );
        sink.append(&table, AppendText("d".into()));
        sink.append(
            &table,
            AppendNode(sink.create_pi("tag".into(), "not content".into())),
        );
        sink.reparent_children(&table, &host);
        sink.remove_from_parent(&table);
        sink.append(
            &sink.get_template_contents(&template),
            AppendText("separate".into()),
        );
        sink.append(&host, AppendNode(template));
        sink.finish();
    })
    .unwrap();
    let host = first_match(&tree, tree.document(), Selector::Span)
        .unwrap()
        .unwrap();
    assert_eq!(text_content(&tree, host, 4), Ok("abcd".into()));
    let first = tree.first_child(host).unwrap().unwrap();
    assert_eq!(tree.text(first), Ok(Some("abc")));
}

// reject a native batch before committing any projected attribute or partial tree
#[test]
fn native_attribute_limit_is_terminal_on_create_and_merge() {
    // exercise each adapter entry independently with a fresh pass
    for merge in [false, true] {
        let l = limits(4, 1);
        let tree = Tree::with_element_limits(l.nodes, l.retained_text_bytes, l.elements).unwrap();
        let result = build(tree, |pass| {
            let sink = Sink {
                nodes: pass.handles(),
            };
            let attrs = vec![
                attribute(None, "", "one", "1"),
                attribute(None, "", "two", "2"),
            ];
            // select only the stage that should hit the callback limit
            if merge {
                let node =
                    sink.create_element(name(None, "", "p"), Vec::new(), NativeFlags::default());
                sink.append(&sink.get_document(), AppendNode(node.clone()));
                sink.add_attrs_if_missing(&node, attrs);
            } else {
                sink.create_element(name(None, "", "p"), attrs, NativeFlags::default());
            }
            sink.finish();
        });
        assert!(matches!(
            result,
            Err(BuildError::Storage(TreeError::AttributeLimit))
        ));
    }
}

// verify the numeric representation boundary without allocating a large tendril
#[test]
fn out_of_range_tendril_configuration_is_rejected_without_starting_the_driver() {
    let mut l = limits(1, 0);
    l.decode.text_bytes = (1usize << 31) + 1;
    assert!(matches!(
        parse_wsf_document(b"", HtmlByteSource::Wave2GoStdout, l),
        Err(CandidateError::DecodedLimitOutsideTendrilRange)
    ));
    l.decode.text_bytes -= 1;
    l.decode.received_bytes = 0;
    assert!(matches!(
        parse_wsf_document(b"x", HtmlByteSource::Wave2GoStdout, l),
        Err(CandidateError::Document(DocumentError::Input(
            composition::ingress::DecodeError::ReceivedLimit
        )))
    ));
}
