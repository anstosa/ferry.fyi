use super::*;

// choose inert test limits without creating a production policy
fn limits() -> Limits {
    Limits {
        events: 16,
        input_bytes: 128,
        output_bytes: 128,
        depth: 4,
    }
}

// distinguish converter separators from other unicode whitespace
#[test]
fn joins_inline_words_across_event_boundaries() {
    let input = [
        Event::Inline(" a"),
        Event::Inline("b\u{200b}"),
        Event::Inline("\u{00a0}c"),
        Event::Inline(" d\u{0085}e "),
    ];
    assert_eq!(
        render(&input, Mode::Collapse, limits()),
        Ok("ab \u{00a0}c d\u{0085}e".into())
    );
}

// preserve newline-only additions without consuming the pending block gap
#[test]
fn snapshot_newlines_and_later_block_gap_remain_distinct() {
    let input = [
        Event::Open {
            leading: 2,
            pre: false,
        },
        Event::Inline("a"),
        Event::Close { trailing: 2 },
        Event::Inline("\n \n"),
        Event::Inline("b"),
    ];
    assert_eq!(
        render(&input, Mode::Snapshot, limits()),
        Ok("a\n\n\n\nb".into())
    );
    assert_eq!(
        render(&input, Mode::Collapse, limits()),
        Ok("a\n\nb".into())
    );
}

// keep raw pre text and trim only the snapshot result's outer edges
#[test]
fn pre_text_and_snapshot_trim_are_independent() {
    let input = [
        Event::Open {
            leading: 2,
            pre: true,
        },
        Event::Inline("\r\n\u{feff} a\rb \u{00a0}"),
        Event::Break,
        Event::Close { trailing: 2 },
    ];
    assert_eq!(
        render(&input, Mode::Collapse, limits()),
        Ok("\r\n\u{feff} a\rb \u{00a0}\n".into())
    );
    assert_eq!(render(&input, Mode::Snapshot, limits()), Ok("a\rb".into()));
}

// count all live text before trimming and reject before publishing any partial value
#[test]
fn logical_output_limit_counts_nested_frames_and_explicit_breaks() {
    let input = [
        Event::Inline("a"),
        Event::Open {
            leading: 1,
            pre: false,
        },
        Event::Inline("b"),
        Event::Close { trailing: 9 },
    ];
    let mut l = limits();
    l.output_bytes = 2;
    assert_eq!(render(&input, Mode::Collapse, l), Err(Error::OutputLimit));
    l.output_bytes = 3;
    assert_eq!(render(&input, Mode::Collapse, l), Ok("a\nb".into()));
}

// reject invalid nesting and enforce event and input limits independently
#[test]
fn bounded_event_stream_never_returns_an_unclosed_block() {
    let open = Event::Open {
        leading: 1,
        pre: false,
    };
    let mut l = limits();
    assert_eq!(
        render(&[Event::Close { trailing: 2 }], Mode::Collapse, l),
        Err(Error::Unbalanced)
    );
    assert_eq!(render(&[open], Mode::Collapse, l), Err(Error::Unbalanced));
    l.depth = 0;
    assert_eq!(render(&[open], Mode::Collapse, l), Err(Error::DepthLimit));
    l.input_bytes = 1;
    assert_eq!(
        render(&[Event::Inline("  ")], Mode::Collapse, l),
        Err(Error::InputLimit)
    );
    l.events = 0;
    assert_eq!(
        render(&[Event::Inline("")], Mode::Collapse, l),
        Err(Error::EventLimit)
    );
}

// do not lose a whitespace-only inline span in preserve mode
#[test]
fn inline_space_without_a_line_feed_still_separates_words() {
    let input = [
        Event::Inline("north"),
        Event::Inline(" \t"),
        Event::Inline("south"),
    ];
    assert_eq!(
        render(&input, Mode::Snapshot, limits()),
        Ok("north south".into())
    );
}
