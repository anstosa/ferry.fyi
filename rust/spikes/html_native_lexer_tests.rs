use super::*;

// give the small compatibility vectors explicit nonproduction limits
fn limits() -> Limits {
    Limits {
        input_bytes: 2048,
        events: 128,
        attributes: 32,
        retained_bytes: 2048,
    }
}

// collect only text callback boundaries for concise assertions
fn texts<'a>(lexed: &'a Lexed<'a>) -> Vec<&'a str> {
    lexed
        .events()
        .iter()
        .filter_map(|event| match event {
            Event::Text(text) => Some(text.as_ref()),
            _ => None,
        })
        .collect()
}

#[test]
// literal markup fragments keep bytes but split exactly at possible tags
fn invalid_openers_only_interrupt_text() {
    let parsed = tokenize("a<2b</>c<<X></X>tail", limits()).expect("bounded lexer");
    assert_eq!(texts(&parsed), ["a", "<2b", "</>c", "<", "tail"]);
    assert!(
        parsed
            .events()
            .iter()
            .any(|e| matches!(e, Event::Name(n) if n == "x"))
    );
}

#[test]
// synthetic eof sections match the reference before its tag stack repairs
fn preserve_terminal_code_units_and_special_prefixes() {
    for (input, expected) in [
        ("<div / \t", &["\t"][..]),
        ("<div a=b/", &[][..]),
        ("</a x🚢", &["\u{fffd}"][..]),
        ("<script", &["script"][..]),
        ("<scf", &[][..]),
        ("<plain", &[][..]),
        ("<![CDAT", &["[CDAT"][..]),
    ] {
        assert_eq!(
            texts(&tokenize(input, limits()).expect("bounded lexer")),
            expected,
            "{input}"
        );
    }
}

#[test]
// title and textarea deliberately do not share the same entity policy
fn special_text_matches_end_sequences_and_only_title_decodes() {
    let parsed = tokenize(
        "<title></tit&amp;le>&amp;</tItLe/><A></TITLE>\r\n<textarea>a&amp;<b></textarea>",
        limits(),
    )
    .expect("bounded lexer");
    assert_eq!(
        texts(&parsed),
        ["</tit&amp;le>", "&", "</tItLe/><A>", "\r\n", "a&amp;<b>"]
    );
    assert!(
        parsed
            .events()
            .iter()
            .any(|e| matches!(e, Event::End(n) if n == "title"))
    );
}

#[test]
// preserve first wins, object key order and the inherited string setter behavior
fn normalized_attributes_and_no_value_are_effective() {
    let parsed = tokenize(
        "<A 10=ten 4294967295=sentinel 2='two' Dir=first dIR=second İ='a&amp;b' __proto__=dropped disabled />",
        limits(),
    ).expect("bounded lexer");
    let attrs = parsed
        .attributes()
        .iter()
        .map(|attr| (attr.name.as_ref(), attr.value.as_ref()))
        .collect::<Vec<_>>();
    assert_eq!(
        attrs,
        [
            ("2", "two"),
            ("10", "ten"),
            ("4294967295", "sentinel"),
            ("dir", "first"),
            ("i\u{307}", "a&b"),
            ("disabled", ""),
        ]
    );
    assert_eq!(
        parsed.events()[1],
        Event::EndOpen {
            slash: true,
            attributes: 0..6
        }
    );
}

#[test]
// a delimiter is not eof in the installed attribute entity state
fn attribute_delimiter_preserves_legacy_prefixes() {
    let parsed = tokenize("<a x='&notin' y=&notin z='&notit'>", limits()).expect("bounded lexer");
    let attrs: Vec<_> = parsed
        .attributes()
        .iter()
        .map(|a| a.value.as_ref())
        .collect();
    assert_eq!(attrs, ["¬in", "¬in", "&notit"]);
}

#[test]
// keep unicode expansion fallible and preserve contextual sigma mappings
fn lowercase_respects_budget_and_original_context() {
    assert_eq!(lowered("İ", 2), Err(Error::RetainedLimit));
    assert_eq!(lowered("xİ", 4).as_deref(), Ok("xi\u{307}"));
    assert_eq!(lowered("K", 1).as_deref(), Ok("k"));
    assert_eq!(lowered("AΣ\u{301}", 32).as_deref(), Ok("aς\u{301}"));
    assert_eq!(lowered("AΣ\u{301}B", 32).as_deref(), Ok("aσ\u{301}b"));
    assert_eq!(lowered("Σ", 32).as_deref(), Ok("σ"));
    assert_eq!(lowered("a\u{345}Σ", 32).as_deref(), Ok("a\u{345}ς"));
}

#[test]
// keep separate opaque boundaries even when trailing data is malformed
fn comments_cdata_and_directives_keep_their_own_eof_rules() {
    let parsed = tokenize("a<!-->b<?pi>c<![CDATA[d]]]>e</!>f<!--unfinished", limits())
        .expect("bounded lexer");
    assert_eq!(texts(&parsed), ["a", "b", "c", "e", "f"]);
    assert_eq!(
        parsed
            .events()
            .iter()
            .filter(|event| **event == Event::Comment)
            .count(),
        4
    );
    assert_eq!(
        parsed
            .events()
            .iter()
            .filter(|event| **event == Event::Directive)
            .count(),
        1
    );
}

#[test]
// reject bounded partial work rather than publishing events or incomplete attributes
fn caps_charge_normalized_and_ignored_work() {
    let caps = limits();
    assert_eq!(
        tokenize(
            "long",
            Limits {
                input_bytes: 3,
                ..caps
            }
        ),
        Err(Error::InputLimit)
    );
    assert_eq!(
        tokenize("&amp;", Limits { events: 1, ..caps }),
        Err(Error::EventLimit)
    );
    assert_eq!(
        tokenize(
            "<x a=1 a=2>",
            Limits {
                attributes: 1,
                ..caps
            }
        ),
        Err(Error::AttributeLimit)
    );
    assert_eq!(
        tokenize(
            "<x a='&NotEqualTilde;'>",
            Limits {
                retained_bytes: 5,
                ..caps
            }
        ),
        Err(Error::RetainedLimit)
    );
}
