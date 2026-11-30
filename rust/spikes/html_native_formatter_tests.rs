use super::*;

// set conservative spool sizes for a handful of synthetic short documents
fn limits() -> Limits {
    Limits {
        lexer: lexer::Limits {
            input_bytes: 128,
            events: 128,
            attributes: 32,
            retained_bytes: 256,
        },
        postlexical: postlexical::Limits {
            stack: html_text_stack::Limits {
                tokens: 128,
                callbacks: 128,
                input_bytes: 256,
                open_tags: 32,
                foreign_contexts: 32,
            },
            tree: html_formatter_home_tree::Limits {
                events: 128,
                nodes: 64,
                bytes: 256,
                attributes: 32,
                depth: 32,
            },
        },
        document: document::Limits {
            visits: 128,
            depth: 32,
            layout: html_nowrap_layout::Limits {
                events: 256,
                input_bytes: 256,
                output_bytes: 256,
                depth: 32,
            },
        },
    }
}

#[test]
// borrow complete scalars and replace only a terminal split surrogate
fn shorten_at_utf16_boundaries() {
    let raw = "A🚢B";
    assert!(matches!(reference_prefix(raw, 1), Ok(Cow::Borrowed("A"))));
    assert!(matches!(reference_prefix(raw, 2), Ok(Cow::Owned(x)) if x == "A�"));
    assert!(matches!(reference_prefix(raw, 3), Ok(Cow::Borrowed("A🚢"))));
    assert!(matches!(
        reference_prefix(raw, 4),
        Ok(Cow::Borrowed("A🚢B"))
    ));
}

#[test]
// run the truncated reference text through the actual native parser stages
fn truncation_exercises_the_original_lexical_eof() {
    let raw = "<div/>A🚢B";
    assert!(matches!(format_prefix(raw, Mode::Collapse, limits(), 5), Ok(x) if x == "/"));
    assert!(matches!(format_prefix(raw, Mode::Collapse, limits(), 8), Ok(x) if x == "A�"));
    assert!(matches!(format(raw, Mode::Collapse, limits()), Ok(x) if x == "A🚢B"));
}

#[test]
// an accepted prefix cannot bypass the original raw-byte cap
fn input_limit_precedes_reference_truncation() {
    let mut caps = limits();
    caps.lexer.input_bytes = 5;
    assert!(matches!(
        format_prefix("oversize", Mode::Collapse, caps, 1),
        Err(Error::Lexer(lexer::Error::InputLimit))
    ));
}
