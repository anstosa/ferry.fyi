use super::{Callback, Error, Limits, Token, replay};

// provide generous logical bounds for one small structural fixture
fn limits() -> Limits {
    Limits {
        tokens: 64,
        input_bytes: 1024,
        callbacks: 64,
        open_tags: 16,
        foreign_contexts: 16,
    }
}

// close a tag pushed by its name callback even when its open callback never arrived
#[test]
fn abrupt_eof_after_name_closes_only_the_structural_stack_entry() {
    let actual = replay(&[Token::Name("div"), Token::Eof], limits()).expect("bounded replay");

    assert_eq!(
        actual,
        vec![Callback::Close {
            name: "div",
            implied: true,
        }]
    );
}

// synthesize the special unmatched p and br open-close callback sequences
#[test]
fn unmatched_p_and_br_end_tags_emit_their_html_callbacks() {
    let actual =
        replay(&[Token::End("p"), Token::End("br"), Token::Eof], limits()).expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "p",
                implied: true,
                attributes: (),
            },
            Callback::Close {
                name: "p",
                implied: false,
            },
            Callback::Open {
                name: "br",
                implied: true,
                attributes: (),
            },
            Callback::Close {
                name: "br",
                implied: false,
            },
        ]
    );
}

// close script and head before publishing a newly opened body
#[test]
fn body_open_implies_script_and_head_closure_in_stack_order() {
    let actual = replay(
        &[
            Token::Name("head"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("script"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("body"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Eof,
        ],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "head",
                implied: false,
                attributes: (),
            },
            Callback::Open {
                name: "script",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "script",
                implied: true,
            },
            Callback::Close {
                name: "head",
                implied: true,
            },
            Callback::Open {
                name: "body",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "body",
                implied: true,
            },
        ]
    );
}

// close through the nearest named ancestor and keep void elements off the stack
#[test]
fn named_end_uses_nearest_ancestor_and_void_open_closes_immediately() {
    let actual = replay(
        &[
            Token::Name("div"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("span"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("b"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::End("span"),
            Token::Name("img"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Eof,
        ],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "div",
                implied: false,
                attributes: (),
            },
            Callback::Open {
                name: "span",
                implied: false,
                attributes: (),
            },
            Callback::Open {
                name: "b",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "b",
                implied: true,
            },
            Callback::Close {
                name: "span",
                implied: false,
            },
            Callback::Open {
                name: "img",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "img",
                implied: true,
            },
            Callback::Close {
                name: "div",
                implied: true,
            },
        ]
    );
}

// ignore slash syntax in ordinary html context and close only at eof
#[test]
fn html_self_closing_syntax_does_not_close_a_nonvoid_tag() {
    let actual = replay(
        &[
            Token::Name("div"),
            Token::EndOpen {
                slash: true,
                attributes: (),
            },
            Token::Text("inside"),
            Token::Eof,
        ],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "div",
                implied: false,
                attributes: (),
            },
            Callback::Text("inside"),
            Callback::Close {
                name: "div",
                implied: true,
            },
        ]
    );
}

// retain foreign context after a self-closing foreign root exactly like the source
#[test]
fn foreign_self_close_does_not_pop_the_foreign_context() {
    let actual = replay(
        &[
            Token::Name("svg"),
            Token::EndOpen {
                slash: true,
                attributes: (),
            },
            Token::Name("div"),
            Token::EndOpen {
                slash: true,
                attributes: (),
            },
            Token::Text("after"),
            Token::Eof,
        ],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "svg",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "svg",
                implied: true,
            },
            Callback::Open {
                name: "div",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "div",
                implied: true,
            },
            Callback::Text("after"),
        ]
    );
}

// pop foreign context on a named integration end even without a matching open tag
#[test]
fn unmatched_named_integration_end_pops_foreign_context() {
    let actual = replay(
        &[
            Token::Name("svg"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::End("title"),
            Token::Name("div"),
            Token::EndOpen {
                slash: true,
                attributes: (),
            },
            Token::Text("inside"),
            Token::Eof,
        ],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "svg",
                implied: false,
                attributes: (),
            },
            Callback::Open {
                name: "div",
                implied: false,
                attributes: (),
            },
            Callback::Text("inside"),
            Callback::Close {
                name: "div",
                implied: true,
            },
            Callback::Close {
                name: "svg",
                implied: true,
            },
        ]
    );
}

// keep foreign context active across an implied same-name html close
#[test]
fn implied_close_does_not_pop_foreign_context() {
    let actual = replay(
        &[
            Token::Name("svg"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("p"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("p"),
            Token::EndOpen {
                slash: false,
                attributes: (),
            },
            Token::Name("x"),
            Token::EndOpen {
                slash: true,
                attributes: (),
            },
            Token::Text("after"),
            Token::Eof,
        ],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Open {
                name: "svg",
                implied: false,
                attributes: (),
            },
            Callback::Open {
                name: "p",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "p",
                implied: true,
            },
            Callback::Open {
                name: "p",
                implied: false,
                attributes: (),
            },
            Callback::Open {
                name: "x",
                implied: false,
                attributes: (),
            },
            Callback::Close {
                name: "x",
                implied: true,
            },
            Callback::Text("after"),
            Callback::Close {
                name: "p",
                implied: true,
            },
            Callback::Close {
                name: "svg",
                implied: true,
            },
        ]
    );
}

// preserve each raw text callback including control and multibyte bytes
#[test]
fn text_callbacks_preserve_chunk_boundaries_and_bytes() {
    let actual = replay(
        &[Token::Text(" a\r\n"), Token::Text("\0β "), Token::Eof],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![Callback::Text(" a\r\n"), Callback::Text("\0β ")]
    );
}

// reject streams longer than the token work budget
#[test]
fn rejects_token_limit() {
    let tokens = [Token::Text("a"), Token::Eof];
    assert_eq!(
        replay(
            &tokens,
            Limits {
                tokens: 1,
                ..limits()
            }
        ),
        Err(Error::TokenLimit)
    );
}

// reject decoded bytes beyond the input budget
#[test]
fn rejects_input_limit() {
    let tokens = [Token::Text("a"), Token::Eof];
    assert_eq!(
        replay(
            &tokens,
            Limits {
                input_bytes: 0,
                ..limits()
            }
        ),
        Err(Error::InputLimit)
    );
}

// reject callback output beyond its independent budget
#[test]
fn rejects_callback_limit() {
    assert_eq!(
        replay(
            &[Token::Text("a"), Token::Text("b"), Token::Eof],
            Limits {
                callbacks: 1,
                ..limits()
            }
        ),
        Err(Error::CallbackLimit)
    );
}

// reject nonvoid stack growth beyond its independent budget
#[test]
fn rejects_open_tag_limit() {
    assert_eq!(
        replay(
            &[Token::Name("div"), Token::Eof],
            Limits {
                open_tags: 0,
                ..limits()
            }
        ),
        Err(Error::OpenTagLimit)
    );
}

// count the initial html context when enforcing the foreign-context budget
#[test]
fn rejects_foreign_context_limit() {
    assert_eq!(
        replay(
            &[
                Token::Name("svg"),
                Token::EndOpen {
                    slash: false,
                    attributes: ()
                },
                Token::Eof,
            ],
            Limits {
                foreign_contexts: 1,
                ..limits()
            }
        ),
        Err(Error::ForeignContextLimit)
    );
}

// reject an open terminator without a preceding name
#[test]
fn rejects_end_open_without_name() {
    assert_eq!(
        replay(
            &[
                Token::EndOpen {
                    slash: false,
                    attributes: ()
                },
                Token::Eof
            ],
            limits()
        ),
        Err(Error::InvalidSequence)
    );
}

// reject empty normalized open names
#[test]
fn rejects_empty_open_name() {
    assert_eq!(
        replay(&[Token::Name(""), Token::Eof], limits()),
        Err(Error::InvalidSequence)
    );
}

// reject a second name before the first lexical open is complete
#[test]
fn rejects_name_while_open_is_incomplete() {
    assert_eq!(
        replay(
            &[Token::Name("div"), Token::Name("span"), Token::Eof],
            limits()
        ),
        Err(Error::InvalidSequence)
    );
}

// preserve trailing raw text after a name and close its structural entry at eof
#[test]
fn preserves_trailing_text_after_an_incomplete_open() {
    let actual = replay(
        &[Token::Name("div"), Token::Text("raw"), Token::Eof],
        limits(),
    )
    .expect("bounded replay");

    assert_eq!(
        actual,
        vec![
            Callback::Text("raw"),
            Callback::Close {
                name: "div",
                implied: true,
            },
        ]
    );
}

// reject empty normalized end names
#[test]
fn rejects_empty_end_name() {
    assert_eq!(
        replay(&[Token::End(""), Token::Eof], limits()),
        Err(Error::InvalidSequence)
    );
}

// reject an end event before the pending lexical open is complete
#[test]
fn rejects_end_while_open_is_incomplete() {
    assert_eq!(
        replay(
            &[Token::Name("div"), Token::End("div"), Token::Eof],
            limits()
        ),
        Err(Error::InvalidSequence)
    );
}

// reject eof before the unique terminal position
#[test]
fn rejects_embedded_eof() {
    assert_eq!(
        replay(&[Token::Eof, Token::Eof], limits()),
        Err(Error::InvalidSequence)
    );
}

// require one explicit terminal eof token
#[test]
fn rejects_missing_eof() {
    assert_eq!(
        replay(&[Token::Text("unterminated")], limits()),
        Err(Error::MissingEof)
    );
}
