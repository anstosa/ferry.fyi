use super::*;

const LIMITS: Limits = Limits {
    input_bytes: 128,
    units: 64,
};

// keep a borrowed token and stop before the surrounding grammar
#[test]
fn borrows_utf8_and_stops_at_closing_quote() {
    let input = "\"a🌊é\",null";
    let token = "\"a🌊é\"";
    let limits = Limits {
        input_bytes: token.len(),
        units: 4,
    };
    let (value, consumed) = decode_prefix(input, limits).unwrap();
    assert_eq!(consumed, token.len());
    let StringRef::Utf8(raw) = value.view() else {
        panic!("unescaped token must borrow");
    };
    assert_eq!(raw.as_ptr(), input[1..].as_ptr());
    assert_eq!(
        value.view().units().collect::<Vec<_>>(),
        [97, 0xd83c, 0xdf0a, 233]
    );
    assert!(matches!(
        value.view().project(Projection::Strict, raw.len()),
        Ok(Cow::Borrowed("a🌊é"))
    ));
    assert_eq!(
        decode_token(input, limits).unwrap_err(),
        syntax(token.len(), Syntax::Trailing)
    );
}

// exercise the complete escape alphabet and mixed literal segments
#[test]
fn decodes_all_standard_escapes() {
    let value = decode_token(r#""é\"\\\/\b\f\n\r\t\u0041\u00fF🌊""#, LIMITS).unwrap();
    let plain = "é\"\\/\u{8}\u{c}\n\r\tAÿ🌊";
    assert!(matches!(value.view(), StringRef::Utf16(_)));
    assert!(value.view().equals_utf8(plain));
    assert_eq!(
        value.view().project(Projection::Strict, 128).unwrap(),
        plain
    );
    assert_eq!(
        value.view().quote(128).unwrap(),
        r#""é\"\\/\b\f\n\r\tAÿ🌊""#
    );
}

// distinguish original isolated units from explicit replacement
#[test]
fn preserves_surrogates_until_publication() {
    let value = decode_token(r#""\uD800\uD83C\uDF0A\uDC00\uFFFD\uDBFFz""#, LIMITS).unwrap();
    let view = value.view();
    assert_eq!(
        view.units().collect::<Vec<_>>(),
        [0xd800, 0xd83c, 0xdf0a, 0xdc00, 0xfffd, 0xdbff, 122]
    );
    assert_eq!(
        view.project(Projection::Strict, 128),
        Err(ProjectError::UnpairedSurrogate)
    );
    let replacement = "�🌊���z";
    assert_eq!(view.project(Projection::Lossy, 128).unwrap(), replacement);
    assert!(!view.equals_utf8(replacement));
    let quote = view.quote(128).unwrap();
    assert_eq!(quote, r#""\ud800🌊\udc00�\udbffz""#);
    assert!(
        view.units()
            .eq(decode_token(&quote, LIMITS).unwrap().view().units())
    );
}

// compare decoded keys without normalizing or replacing units
#[test]
fn compares_only_exact_utf16_units() {
    let value = decode_token(r#""\u0065\u0301\uD83C\uDF0A""#, LIMITS).unwrap();
    let view = value.view();
    assert!(view.equals_utf8("e\u{301}🌊"));
    assert!(!view.equals_utf8("é🌊"));
    assert!(!view.equals_utf8("e\u{301}"));
    assert!(!view.equals_utf8("e\u{301}🌊x"));
}

// reject malformed syntax with byte-relative offsets
#[test]
fn rejects_malformed_lexemes() {
    let inputs = [
        ("", 0, Syntax::OpeningQuote),
        (" \"\"", 0, Syntax::OpeningQuote),
        ("\"", 1, Syntax::Unterminated),
        ("\"é", 3, Syntax::Unterminated),
        ("\"\u{1f}\"", 1, Syntax::Control),
        ("\"é\\", 4, Syntax::Escape),
        (r#""\q""#, 2, Syntax::Escape),
        (r#""\u00"#, 5, Syntax::Hex),
        (r#""\u00Q0""#, 5, Syntax::Hex),
        (r#""\uÃ«""#, 3, Syntax::Hex),
        ("\"\" ", 2, Syntax::Trailing),
    ];
    // assert each offset independently
    for (input, offset, kind) in inputs {
        assert_eq!(
            decode_token(input, LIMITS).unwrap_err(),
            syntax(offset, kind),
            "{input:?}"
        );
    }
}

// separate lexeme byte budget from retained units and projected bytes
#[test]
fn caps_input_units_and_each_output_independently() {
    // check borrowed, escaped, and empty tokens against the same policy
    for input in ["\"🌊\"", r#""é\uD800\n🌊""#, "\"\""] {
        // limit at every byte, including incomplete utf8 and escape sequences
        for input_bytes in 0..input.len() {
            assert_eq!(
                decode_token(
                    input,
                    Limits {
                        input_bytes,
                        units: 64
                    }
                )
                .unwrap_err(),
                Error::InputLimit,
                "{input:?} at {input_bytes}"
            );
        }
        assert!(
            decode_token(
                input,
                Limits {
                    input_bytes: input.len(),
                    units: 64
                }
            )
            .is_ok()
        );
    }

    let limits = Limits { units: 1, ..LIMITS };
    assert_eq!(
        decode_token("\"🌊\"", limits).unwrap_err(),
        Error::UnitLimit
    );
    assert_eq!(
        decode_token(r#""\uD83C\uDF0A""#, limits).unwrap_err(),
        Error::UnitLimit
    );
    assert_eq!(
        decode_token(r#""\né""#, limits).unwrap_err(),
        Error::UnitLimit
    );
    let values = [
        decode_token(r#""\uD800""#, limits).unwrap(),
        decode_token("\"é\"", limits).unwrap(),
    ];
    let isolated = values[0].view();
    assert_eq!(isolated.quote(7), Err(ProjectError::ByteLimit));
    assert_eq!(isolated.quote(8).unwrap(), r#""\ud800""#);
    assert_eq!(
        isolated.project(Projection::Lossy, 2),
        Err(ProjectError::ByteLimit)
    );
    assert_eq!(isolated.project(Projection::Lossy, 3).unwrap(), "�");
    assert_eq!(
        values[1].view().project(Projection::Strict, 1),
        Err(ProjectError::ByteLimit)
    );
    let empty = decode_token(
        "\"\"",
        Limits {
            input_bytes: 2,
            units: 0,
        },
    )
    .unwrap();
    assert_eq!(empty.view().project(Projection::Strict, 0).unwrap(), "");
    assert_eq!(empty.view().quote(1), Err(ProjectError::ByteLimit));
    assert_eq!(empty.view().quote(2).unwrap(), "\"\"");
}
