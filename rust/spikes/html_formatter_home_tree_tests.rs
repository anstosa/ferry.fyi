use std::borrow::Cow;

use super::{Attribute, ElementClass, Error, Event, Kind, Limits, build};

// provide generous bounds for one small synthetic handler transcript
fn limits() -> Limits {
    Limits {
        events: 64,
        nodes: 64,
        bytes: 1024,
        attributes: 32,
        depth: 16,
    }
}

// preserve append-only preorder indices, parents, attributes, and element classes
#[test]
fn builds_preorder_nodes_with_exact_element_metadata() {
    let attributes = [
        Attribute {
            name: "id",
            value: "ferry",
        },
        Attribute {
            name: "class",
            value: "active",
        },
    ];
    let tree = build(
        &[
            Event::Open {
                name: "div",
                attributes: &attributes,
            },
            Event::Text("inside"),
            Event::Open {
                name: "script",
                attributes: &[],
            },
            Event::Close,
            Event::Open {
                name: "style",
                attributes: &[],
            },
            Event::Close,
            Event::Close,
            Event::Eof,
        ],
        limits(),
    )
    .expect("bounded tree");

    let nodes = tree.nodes();
    assert_eq!(nodes.len(), 5);
    assert!(matches!(nodes[0].kind, Kind::Root));
    assert_eq!(nodes[0].parent, None);
    assert_eq!(nodes[1].parent.map(|id| id.index()), Some(0));
    match &nodes[1].kind {
        Kind::Element {
            name,
            attributes,
            class,
        } => {
            assert_eq!(*name, "div");
            assert_eq!(*class, ElementClass::Tag);
            assert_eq!(attributes.len(), 2);
            assert_eq!((attributes[0].name, attributes[0].value), ("id", "ferry"));
            assert_eq!(
                (attributes[1].name, attributes[1].value),
                ("class", "active")
            );
        }
        other => panic!("expected element, got {other:?}"),
    }
    assert_eq!(nodes[2].parent.map(|id| id.index()), Some(1));
    assert!(matches!(
        &nodes[2].kind,
        Kind::Text(Cow::Borrowed("inside"))
    ));
    assert_eq!(nodes[3].parent.map(|id| id.index()), Some(1));
    assert!(matches!(
        &nodes[3].kind,
        Kind::Element {
            name: "script",
            class: ElementClass::Script,
            ..
        }
    ));
    assert_eq!(nodes[4].parent.map(|id| id.index()), Some(1));
    assert!(matches!(
        &nodes[4].kind,
        Kind::Element {
            name: "style",
            class: ElementClass::Style,
            ..
        }
    ));
}

// coalesce only adjacent text and retain borrowing for unmerged chunks
#[test]
fn coalesces_consecutive_text_and_splits_on_opaque_nodes_and_close() {
    let tree = build(
        &[
            Event::Text("a"),
            Event::Text("β"),
            Event::Comment,
            Event::Text("c"),
            Event::Directive,
            Event::Text("d"),
            Event::Open {
                name: "span",
                attributes: &[],
            },
            Event::Text("e"),
            Event::Close,
            Event::Text("f"),
            Event::Eof,
        ],
        limits(),
    )
    .expect("bounded tree");

    let nodes = tree.nodes();
    assert_eq!(nodes.len(), 9);
    assert!(matches!(
        &nodes[1].kind,
        Kind::Text(Cow::Owned(text)) if text == "aβ"
    ));
    assert!(matches!(nodes[2].kind, Kind::Comment));
    assert!(matches!(&nodes[3].kind, Kind::Text(Cow::Borrowed("c"))));
    assert!(matches!(nodes[4].kind, Kind::Directive));
    assert!(matches!(&nodes[5].kind, Kind::Text(Cow::Borrowed("d"))));
    assert!(matches!(&nodes[7].kind, Kind::Text(Cow::Borrowed("e"))));
    assert_eq!(nodes[7].parent.map(|id| id.index()), Some(6));
    assert!(matches!(&nodes[8].kind, Kind::Text(Cow::Borrowed("f"))));
    assert_eq!(nodes[8].parent.map(|id| id.index()), Some(0));
}

// select outer and sibling body tags without descending below a selected body
#[test]
fn default_bases_select_outer_and_sibling_bodies_in_occurrence_order() {
    let tree = build(
        &[
            Event::Open {
                name: "section",
                attributes: &[],
            },
            Event::Open {
                name: "body",
                attributes: &[],
            },
            Event::Open {
                name: "body",
                attributes: &[],
            },
            Event::Close,
            Event::Close,
            Event::Open {
                name: "body",
                attributes: &[],
            },
            Event::Close,
            Event::Close,
            Event::Open {
                name: "script",
                attributes: &[],
            },
            Event::Open {
                name: "body",
                attributes: &[],
            },
            Event::Close,
            Event::Close,
            Event::Eof,
        ],
        limits(),
    )
    .expect("bounded tree");

    let bases = tree.default_bases().expect("bounded base selection");
    assert_eq!(
        bases.into_iter().map(|id| id.index()).collect::<Vec<_>>(),
        vec![2, 4]
    );
}

// skip script and style subtrees while searching but return them in top-level fallback
#[test]
fn default_bases_fall_back_to_all_top_level_nodes_when_only_hidden_bodies_exist() {
    let tree = build(
        &[
            Event::Open {
                name: "script",
                attributes: &[],
            },
            Event::Open {
                name: "body",
                attributes: &[],
            },
            Event::Close,
            Event::Close,
            Event::Open {
                name: "style",
                attributes: &[],
            },
            Event::Open {
                name: "body",
                attributes: &[],
            },
            Event::Close,
            Event::Close,
            Event::Text("top"),
            Event::Comment,
            Event::Directive,
            Event::Eof,
        ],
        limits(),
    )
    .expect("bounded tree");

    let bases = tree.default_bases().expect("bounded fallback selection");
    assert_eq!(
        bases.into_iter().map(|id| id.index()).collect::<Vec<_>>(),
        vec![1, 3, 5, 6, 7]
    );
}

// accept blind closes through the root when no later node needs a parent
#[test]
fn blind_root_and_empty_stack_closes_are_terminally_accepted() {
    let tree =
        build(&[Event::Close, Event::Close, Event::Eof], limits()).expect("close-only transcript");

    assert_eq!(tree.nodes().len(), 1);
    assert!(tree.default_bases().expect("empty bases").is_empty());
}

// reject a later append after a blind close removed the root parent
#[test]
fn append_after_root_close_reports_no_parent() {
    assert_eq!(
        build(&[Event::Close, Event::Text("orphan"), Event::Eof], limits()),
        Err(Error::NoParent)
    );
}

// count eof itself against the event work budget
#[test]
fn rejects_event_limit() {
    assert_eq!(
        build(
            &[Event::Eof],
            Limits {
                events: 0,
                ..limits()
            }
        ),
        Err(Error::EventLimit)
    );
}

// count the root against the retained node budget
#[test]
fn rejects_node_limit() {
    assert_eq!(
        build(
            &[Event::Text("x"), Event::Eof],
            Limits {
                nodes: 1,
                ..limits()
            }
        ),
        Err(Error::NodeLimit)
    );
}

// count decoded utf-8 bytes rather than scalar values
#[test]
fn rejects_byte_limit() {
    assert_eq!(
        build(
            &[Event::Text("é"), Event::Eof],
            Limits {
                bytes: 1,
                ..limits()
            }
        ),
        Err(Error::ByteLimit)
    );
}

// count element and attribute utf-8 bytes against the same retained-byte budget
#[test]
fn byte_limit_counts_element_and_attribute_fields() {
    let attributes = [Attribute {
        name: "x",
        value: "β",
    }];
    let events = [
        Event::Open {
            name: "é",
            attributes: &attributes,
        },
        Event::Eof,
    ];
    assert!(
        build(
            &events,
            Limits {
                bytes: 5,
                ..limits()
            }
        )
        .is_ok()
    );
    assert_eq!(
        build(
            &events,
            Limits {
                bytes: 4,
                ..limits()
            }
        ),
        Err(Error::ByteLimit)
    );
}

// bound retained attributes independently from nodes and bytes
#[test]
fn rejects_attribute_limit() {
    let attributes = [Attribute {
        name: "id",
        value: "x",
    }];
    assert_eq!(
        build(
            &[
                Event::Open {
                    name: "div",
                    attributes: &attributes,
                },
                Event::Eof,
            ],
            Limits {
                attributes: 0,
                ..limits()
            }
        ),
        Err(Error::AttributeLimit)
    );
}

// accumulate the attribute cap across separate retained elements
#[test]
fn attribute_limit_is_global_across_elements() {
    let attributes = [Attribute {
        name: "id",
        value: "x",
    }];
    assert_eq!(
        build(
            &[
                Event::Open {
                    name: "div",
                    attributes: &attributes,
                },
                Event::Close,
                Event::Open {
                    name: "span",
                    attributes: &attributes,
                },
                Event::Eof,
            ],
            Limits {
                attributes: 1,
                ..limits()
            }
        ),
        Err(Error::AttributeLimit)
    );
}

// allow one element level and reject the next nested open
#[test]
fn rejects_depth_limit() {
    assert_eq!(
        build(
            &[
                Event::Open {
                    name: "div",
                    attributes: &[],
                },
                Event::Open {
                    name: "span",
                    attributes: &[],
                },
                Event::Eof,
            ],
            Limits {
                depth: 1,
                ..limits()
            }
        ),
        Err(Error::DepthLimit)
    );
}

// reject eof before the unique terminal position
#[test]
fn rejects_embedded_eof() {
    assert_eq!(
        build(&[Event::Eof, Event::Eof], limits()),
        Err(Error::InvalidSequence)
    );
}

// reject a structurally impossible empty open name
#[test]
fn rejects_empty_element_name() {
    assert_eq!(
        build(
            &[
                Event::Open {
                    name: "",
                    attributes: &[],
                },
                Event::Eof,
            ],
            limits()
        ),
        Err(Error::InvalidSequence)
    );
}

// require explicit eof framing for an empty transcript
#[test]
fn rejects_empty_transcript_without_eof() {
    assert_eq!(build(&[], limits()), Err(Error::MissingEof));
}

// require explicit eof framing after ordinary events
#[test]
fn rejects_nonterminal_transcript_without_eof() {
    assert_eq!(
        build(&[Event::Text("unterminated")], limits()),
        Err(Error::MissingEof)
    );
}
