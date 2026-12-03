use super::*;
use home::Event as HomeEvent;

// set small explicit budgets without defining production policy
fn limits() -> Limits {
    Limits {
        visits: 64,
        depth: 16,
        layout: layout::Limits {
            events: 128,
            input_bytes: 512,
            output_bytes: 512,
            depth: 16,
        },
    }
}

// build a source-order home tree without needing raw html lexing
fn tree<'a>(events: &[HomeEvent<'a>]) -> Tree<'a> {
    home::build(
        events,
        home::Limits {
            events: 128,
            nodes: 64,
            bytes: 1024,
            attributes: 16,
            depth: 16,
        },
    )
    .expect("bounded source tree")
}

// make an ordinary no-attribute home-tree open
fn open(name: &str) -> HomeEvent<'_> {
    HomeEvent::Open {
        name,
        attributes: &[],
    }
}

#[test]
// traverse each selected body exactly once and skip unrelated siblings
fn walk_respects_base_selection() {
    let tree = tree(&[
        open("ul"),
        open("li"),
        HomeEvent::Text("ignored"),
        HomeEvent::Close,
        HomeEvent::Close,
        open("body"),
        HomeEvent::Text("a"),
        open("body"),
        HomeEvent::Text("b"),
        HomeEvent::Close,
        HomeEvent::Close,
        HomeEvent::Text("outside"),
        open("body"),
        HomeEvent::Text("c"),
        HomeEvent::Close,
        HomeEvent::Eof,
    ]);
    assert_eq!(format(&tree, Mode::Collapse, limits()), Ok("abc".into()));
}

#[test]
// indent all continuation lines and keep list block gaps
fn bullet_rows_align_continued_text() {
    let tree = tree(&[
        HomeEvent::Text("prefix"),
        open("ul"),
        open("li"),
        HomeEvent::Text("value"),
        open("br"),
        HomeEvent::Close,
        HomeEvent::Text("suffix"),
        HomeEvent::Close,
        open("li"),
        HomeEvent::Text("other"),
        HomeEvent::Close,
        HomeEvent::Close,
        HomeEvent::Text("tail"),
        HomeEvent::Eof,
    ]);
    assert_eq!(
        format(&tree, Mode::Collapse, limits()),
        Ok("prefix\n * value\n   suffix\n * other\n\ntail".into())
    );
}

#[test]
// an invalid roman marker fails the private document rather than publishing a prefix
fn reject_invalid_roman_marker() {
    let attributes = [
        Attribute {
            name: "start",
            value: "10000",
        },
        Attribute {
            name: "type",
            value: "I",
        },
    ];
    let tree = tree(&[
        HomeEvent::Text("prefix"),
        HomeEvent::Open {
            name: "ol",
            attributes: &attributes,
        },
        open("li"),
        HomeEvent::Text("value"),
        HomeEvent::Close,
        HomeEvent::Close,
        HomeEvent::Eof,
    ]);
    assert_eq!(
        format(&tree, Mode::Collapse, limits()),
        Err(Error::InvalidListMarker)
    );
}

#[test]
// account for the marker column scan even when list whitespace is discarded
fn filtered_list_rows_are_bounded() {
    let tree = tree(&[
        open("ul"),
        HomeEvent::Text(" \t\u{feff}\u{00a0}"),
        HomeEvent::Close,
        HomeEvent::Eof,
    ]);
    let caps = limits();
    assert_eq!(
        format(&tree, Mode::Collapse, Limits { visits: 1, ..caps }),
        Err(Error::VisitLimit)
    );
    assert_eq!(
        format(&tree, Mode::Collapse, Limits { visits: 2, ..caps }),
        Ok(String::new())
    );
}

#[test]
// measure marker columns in utf-16 but charge all actual appended utf-8 bytes
fn list_indentation_respects_string_width_and_output_cap() {
    let events = [
        Event::Open {
            leading: 1,
            pre: false,
        },
        Event::Inline("a"),
        Event::Break,
        Event::Inline("b"),
        Event::CloseListItem {
            prefix: "é",
            width: 2,
        },
    ];
    let mut caps = limits().layout;
    caps.output_bytes = 7;
    assert_eq!(
        layout::render(&events, Mode::Collapse, caps),
        Err(layout::Error::OutputLimit)
    );
    caps.output_bytes = 8;
    assert_eq!(
        layout::render(&events, Mode::Collapse, caps),
        Ok("é a\n  b".into())
    );
}

#[test]
// keep traversal, layout event, and output bounds distinct
fn enforce_stage_limits() {
    let tree = tree(&[
        open("div"),
        HomeEvent::Text("abc"),
        HomeEvent::Close,
        HomeEvent::Eof,
    ]);
    let caps = limits();
    assert_eq!(
        format(&tree, Mode::Collapse, Limits { visits: 1, ..caps }),
        Err(Error::VisitLimit)
    );
    assert_eq!(
        format(&tree, Mode::Collapse, Limits { depth: 0, ..caps }),
        Err(Error::WalkDepthLimit)
    );
    let mut limited = caps;
    limited.layout.events = 2;
    assert_eq!(
        format(&tree, Mode::Collapse, limited),
        Err(Error::Layout(layout::Error::EventLimit))
    );
    limited.layout.events = 3;
    limited.layout.output_bytes = 2;
    assert_eq!(
        format(&tree, Mode::Collapse, limited),
        Err(Error::Layout(layout::Error::OutputLimit))
    );
}

#[test]
// image and href emissions bypass both heading and anchor word transforms
fn only_normal_heading_words_trigger_bracketed_href() {
    let data = [Attribute {
        name: "href",
        value: "/Path",
    }];
    let alt = [Attribute {
        name: "alt",
        value: "image",
    }];
    let tree = tree(&[
        open("h1"),
        HomeEvent::Open {
            name: "a",
            attributes: &data,
        },
        HomeEvent::Open {
            name: "img",
            attributes: &alt,
        },
        HomeEvent::Close,
        HomeEvent::Close,
        HomeEvent::Text(" "),
        HomeEvent::Open {
            name: "a",
            attributes: &data,
        },
        HomeEvent::Text("straße"),
        HomeEvent::Close,
        HomeEvent::Close,
        HomeEvent::Eof,
    ]);
    assert_eq!(
        format(&tree, Mode::Collapse, limits()),
        Ok("image/Path STRASSE [/Path]".into())
    );
}

#[test]
// count quoted prefixes and expanded heading bytes before publication
fn bounded_transformations_cannot_hide_overflow() {
    let quote = tree(&[open("blockquote"), HomeEvent::Close, HomeEvent::Eof]);
    let heading = tree(&[
        open("h1"),
        HomeEvent::Text("ΐ"),
        HomeEvent::Close,
        HomeEvent::Eof,
    ]);
    let mut caps = limits();
    caps.layout.output_bytes = 1;
    assert_eq!(
        format(&quote, Mode::Collapse, caps),
        Err(Error::Layout(layout::Error::OutputLimit))
    );
    caps.layout.output_bytes = 5;
    assert_eq!(
        format(&heading, Mode::Collapse, caps),
        Err(Error::Layout(layout::Error::OutputLimit))
    );
    caps.layout.output_bytes = 6;
    assert_eq!(
        format(&heading, Mode::Collapse, caps),
        Ok("Ι\u{308}\u{301}".into())
    );
}

#[test]
// an ignored layout rejection cannot produce even a balanced prefix
fn layout_rejection_is_terminal() {
    let mut caps = limits();
    caps.layout.events = 1;
    let mut layout = Layout::new(Mode::Collapse, caps.layout).expect("create layout");
    assert_eq!(layout.accept(Event::Inline("prefix")), Ok(true));
    assert_eq!(layout.accept(Event::Break), Err(layout::Error::EventLimit));
    assert_eq!(layout.finish(), Err(layout::Error::EventLimit));
}

#[test]
// bound fragment traversal and allocation independently of the output
fn joined_inline_requires_bounded_shape_and_bytes() {
    let mut caps = limits().layout;
    caps.input_bytes = 2;
    let mut layout = Layout::new(Mode::Collapse, caps).expect("create layout");
    assert_eq!(
        layout.accept(Event::JoinedInline(&[""; 5])),
        Err(layout::Error::PartLimit)
    );
    let mut layout = Layout::new(Mode::Collapse, caps).expect("create layout");
    assert_eq!(
        layout.accept(Event::JoinedInline(&["[", "x", "]"])),
        Err(layout::Error::InputLimit)
    );
}
