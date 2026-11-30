use super::*;
use home::Kind;
use std::borrow::Cow;

// keep both independent stage budgets generous for successful cases
fn limits() -> Limits {
    Limits {
        stack: stack::Limits {
            tokens: 32,
            input_bytes: 256,
            callbacks: 32,
            open_tags: 16,
            foreign_contexts: 16,
        },
        tree: home::Limits {
            events: 32,
            nodes: 16,
            bytes: 256,
            attributes: 32,
            depth: 16,
        },
    }
}

#[test]
// keep the supplied attributes borrowed after implied closes change the parent
fn lexical_payload_reaches_the_corresponding_open() {
    let p = [Attribute {
        name: "id",
        value: "before",
    }];
    let div = [Attribute {
        name: "class",
        value: "next",
    }];
    let tree = parse(
        &[
            Token::Name("p"),
            Token::EndOpen {
                slash: false,
                attributes: &p,
            },
            Token::Name("div"),
            Token::EndOpen {
                slash: false,
                attributes: &div,
            },
            Token::Eof,
        ],
        limits(),
    )
    .expect("complete source tree");
    let nodes = tree.nodes();
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[1].parent, nodes[2].parent);
    let Kind::Element { attributes: a, .. } = nodes[1].kind else {
        panic!("expected p element");
    };
    let Kind::Element { attributes: b, .. } = nodes[2].kind else {
        panic!("expected div element");
    };
    assert!(std::ptr::eq(a, &p[..]));
    assert!(std::ptr::eq(b, &div[..]));
}

#[test]
// synthetically opened p and br cannot inherit a prior lexical tag's attributes
fn repaired_opens_have_empty_attributes() {
    let attrs = [Attribute {
        name: "id",
        value: "earlier",
    }];
    let tree = parse(
        &[
            Token::Name("img"),
            Token::EndOpen {
                slash: false,
                attributes: &attrs,
            },
            Token::End("p"),
            Token::End("br"),
            Token::Eof,
        ],
        limits(),
    )
    .expect("complete source tree");
    let nodes = tree.nodes();
    assert_eq!(nodes.len(), 4);
    // inspect both synthetic repairs in document order
    for (node, expected) in nodes[2..].iter().zip(["p", "br"]) {
        assert!(matches!(
            node.kind,
            Kind::Element { name, attributes: [], .. } if name == expected
        ));
    }
}

#[test]
// preserve coalescing only between genuinely adjacent text callbacks
fn opaque_events_break_text_runs() {
    let tree = parse(
        &[
            Token::Text("a"),
            Token::Text("β"),
            Token::Comment,
            Token::Text("c\r\n"),
            Token::Directive,
            Token::Name("div"),
            Token::Text("/"),
            Token::Eof,
        ],
        limits(),
    )
    .expect("complete source tree");
    let nodes = tree.nodes();
    assert_eq!(nodes.len(), 6);
    assert_eq!(nodes[1].kind, Kind::Text(Cow::Owned("aβ".into())));
    assert_eq!(nodes[2].kind, Kind::Comment);
    assert!(matches!(nodes[3].kind, Kind::Text(Cow::Borrowed("c\r\n"))));
    assert_eq!(nodes[4].kind, Kind::Directive);
    assert!(matches!(nodes[5].kind, Kind::Text(Cow::Borrowed("/"))));
}

#[test]
// reject a malformed lexical tail rather than returning its accepted prefix
fn incomplete_token_input_never_publishes() {
    assert_eq!(
        parse(&[Token::Text("prefix")], limits()),
        Err(Error::Stack(stack::Error::MissingEof))
    );
    assert_eq!(
        parse(&[Token::Text("prefix"), Token::Eof, Token::Eof], limits()),
        Err(Error::Stack(stack::Error::InvalidSequence))
    );
}

#[test]
// charge opaque callbacks and eof to the correct stage budgets
fn event_budgets_are_independent() {
    let mut caps = limits();
    let stream = [Token::Text("a"), Token::Comment, Token::Eof];
    caps.stack.callbacks = 1;
    assert_eq!(
        parse(&stream, caps),
        Err(Error::Stack(stack::Error::CallbackLimit))
    );
    caps.stack.callbacks = 2;
    caps.tree.events = 2;
    assert_eq!(
        parse(&stream, caps),
        Err(Error::Tree(home::Error::EventLimit))
    );
    caps.tree.events = 3;
    assert!(parse(&stream, caps).is_ok());
}

#[test]
// effective attributes count toward the separate tree byte and entry caps
fn attr_payload_limits_stop_publication() {
    let attrs = [Attribute {
        name: "id",
        value: "long",
    }];
    let stream = [
        Token::Name("p"),
        Token::EndOpen {
            slash: false,
            attributes: &attrs[..],
        },
        Token::Eof,
    ];
    let mut caps = limits();
    caps.stack.input_bytes = 1;
    caps.tree.attributes = 0;
    assert_eq!(
        parse(&stream, caps),
        Err(Error::Tree(home::Error::AttributeLimit))
    );
    caps.tree.attributes = 1;
    caps.tree.bytes = 6;
    assert_eq!(
        parse(&stream, caps),
        Err(Error::Tree(home::Error::ByteLimit))
    );
    caps.tree.bytes = 7;
    assert!(parse(&stream, caps).is_ok());
}

#[test]
// a late terminal or ignored tree error must not commit a partial transaction
fn producer_cannot_recover_from_rejected_events() {
    assert_eq!(
        home::build_with(limits().tree, |builder| {
            builder.accept(Event::Text("prefix"))
        }),
        Err(home::Error::MissingEof)
    );
    let mut caps = limits().tree;
    caps.nodes = 1;
    assert_eq!(
        home::build_with(caps, |builder| {
            assert_eq!(
                builder.accept(Event::Text("too many nodes")),
                Err(home::Error::NodeLimit)
            );
            assert_eq!(builder.accept(Event::Eof), Err(home::Error::NodeLimit));
            Ok(())
        }),
        Err(home::Error::NodeLimit)
    );
    assert_eq!(
        home::build_with(caps, |builder| {
            assert_eq!(
                builder.accept(Event::Text("too many nodes")),
                Err(home::Error::NodeLimit)
            );
            Err(home::Error::ByteLimit)
        }),
        Err(home::Error::NodeLimit)
    );
    assert_eq!(
        home::build_with(limits().tree, |builder| {
            builder.accept(Event::Eof)?;
            assert_eq!(
                builder.accept(Event::Comment),
                Err(home::Error::InvalidSequence)
            );
            Ok(())
        }),
        Err(home::Error::InvalidSequence)
    );
}
