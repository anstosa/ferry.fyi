use super::*;

// use inert local caps rather than assigning values to the backend
fn limits() -> Limits {
    Limits {
        ingress: ingress::DecodeLimits {
            received_bytes: 4096,
            text_bytes: 4096,
        },
        formatter: formatter::Limits {
            lexer: html_native_lexer::Limits {
                input_bytes: 4096,
                events: 256,
                attributes: 128,
                retained_bytes: 4096,
            },
            postlexical: html_formatter_postlexical::Limits {
                stack: html_text_stack::Limits {
                    tokens: 256,
                    callbacks: 512,
                    input_bytes: 4096,
                    open_tags: 64,
                    foreign_contexts: 16,
                },
                tree: html_formatter_home_tree::Limits {
                    events: 512,
                    nodes: 256,
                    bytes: 4096,
                    attributes: 128,
                    depth: 64,
                },
            },
            document: html_nowrap_document::Limits {
                depth: 64,
                visits: 512,
                layout: html_nowrap_layout::Limits {
                    depth: 64,
                    events: 1024,
                    input_bytes: 4096,
                    output_bytes: 4096,
                },
            },
        },
        matches: 32,
        unique_ranges: 16,
    }
}

// build a valid expected calendar value for assertions
fn date(year: i32, month: u8, day: u8) -> Date {
    Date::new(year, month, day).expect("test date is valid")
}

#[test]
// use first distinct occurrence rather than when a range reached its eventual count
fn majority_ties_follow_first_distinct_range() {
    let text = "4/1-4/4 4/6-4/10 4/6-4/10 4/1-4/4";
    let ranges = official(text, 2025, 4, 2).expect("bounded ranges");
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].start, date(2026, 4, 1));
}

#[test]
// sort equal-start winners by each kind's original insertion order
fn equal_start_order_does_not_depend_on_winning_row_position() {
    let text = "12/22-1/2 2/1/26-2/3/26 2/1/26-1/1/27 2/1/26-1/1/27";
    let ranges = official(text, 2025, 4, 3).expect("bounded ranges");
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start, ranges[1].start);
    assert_eq!(ranges[0].kind, Kind::Winter);
    assert_eq!(ranges[1].kind, Kind::MidWinter);
}

#[test]
// syntactic matches advance the global cursor even when their dates are invalid
fn invalid_match_cannot_expose_an_overlapping_valid_range() {
    assert!(
        official("0/2-2/14-2/15", 2025, 1, 0)
            .expect("bounded ranges")
            .is_empty()
    );
    assert!(matches!(
        official("0/2-2/14-2/15", 2025, 0, 0),
        Err(Error::MatchLimit)
    ));
    assert!(
        official("124/6-4/7", 2025, 1, 0)
            .expect("bounded ranges")
            .is_empty()
    );
    let suffix = official("104/6-4/7/9", 2025, 1, 1).expect("bounded ranges");
    assert_eq!(suffix[0].start, date(2026, 4, 6));
    assert_eq!(suffix[0].end, date(2026, 4, 7));
}

#[test]
// decode exact punctuation, inferred years and leap-day validation
fn preserves_lexical_and_calendar_edge_rules() {
    let text = "2/29/00\u{a0}-\u{feff}3/1 2/29/006-3/1/006 4/1\u{2013}4/2 3/7-3/20";
    let ranges = official(text, 2023, 3, 2).expect("bounded ranges");
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start, date(2024, 2, 29));
    assert_eq!(ranges[0].end, date(2024, 3, 1));
    assert_eq!(ranges[1].end, date(2024, 3, 20));
}

#[test]
// only the whole school year with zero classified matches uses generated dates
fn selects_official_subset_or_all_generated_dates() {
    let official = plan_year(b"<p>4/6/26-4/10/26</p>", 2025, limits()).expect("bounded plan");
    assert_eq!(official.official_count, 1);
    assert_eq!(official.ranges.len(), 1);
    assert_eq!(official.ranges[0].source, Source::Ospi);
    let generated = plan_year(b"<p>No district dates</p>", 2025, limits()).expect("bounded plan");
    assert_eq!(generated.official_count, 0);
    assert_eq!(generated.ranges.len(), 3);
    assert_eq!(generated.ranges[0].start, date(2025, 12, 22));
    assert_eq!(generated.ranges[0].end, date(2026, 1, 2));
    assert_eq!(generated.ranges[1].start, date(2026, 2, 16));
    assert_eq!(generated.ranges[1].end, date(2026, 2, 20));
    assert_eq!(generated.ranges[2].source, Source::Generated);
}

#[test]
// keep formatting and ingress failures distinct from a successful empty extraction
fn translation_failures_do_not_generate_dates() {
    let mut caps = limits();
    caps.ingress.text_bytes = 2;
    assert!(matches!(
        plan_year(&[0xff], 2025, caps),
        Err(Error::Ingress(ingress::DecodeError::TextLimit))
    ));
    assert!(matches!(
        plan_year(b"<ol type=I start=10000><li>row</li></ol>", 2025, limits()),
        Err(Error::Formatter(formatter::Error::Document(
            html_nowrap_document::Error::InvalidListMarker
        )))
    ));
    assert!(matches!(
        plan_year(b"", i32::MAX, limits()),
        Err(Error::InvalidYear)
    ));
}

#[test]
// bound distinct counting without rejecting repeated copies of the same range
fn range_frequency_storage_is_bounded() {
    assert_eq!(
        official("4/1-4/4 4/1-4/4", 2025, 2, 1)
            .expect("one range")
            .len(),
        1
    );
    assert!(matches!(
        official("4/1-4/4 4/2-4/4", 2025, 2, 1),
        Err(Error::UniqueRangeLimit)
    ));
}

#[test]
// preserve complete civil dates over the supported year boundary
fn generated_extreme_years_use_expanded_iso_dates() {
    let early = generated(MIN_COMPLETE_YEAR).expect("early school year");
    assert_eq!(early[0].start.to_string(), "-271821-12-22");
    let late = generated(MAX_COMPLETE_YEAR).expect("late school year");
    assert_eq!(late[2].end.to_string(), "+275760-04-10");
}
