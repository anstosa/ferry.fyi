//! Exercise ticket document projection with inert trees and local-date fixtures only.

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use super::*;
use crate::html_document_parse::storage::{
    Attribute, ElementFlags, ElementLimits, Item, NodeId, QualifiedName,
};

const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/ticket.ts");
const LUXON_PACKAGE: &str = include_str!("../../../node_modules/luxon/package.json");
const LUXON_TOKEN_SOURCE: &str =
    include_str!("../../../node_modules/luxon/src/impl/tokenParser.js");
const LUXON_DATETIME_SOURCE: &str = include_str!("../../../node_modules/luxon/src/datetime.js");

struct Parser {
    inputs: Rc<RefCell<Vec<String>>>,
    trees: VecDeque<Result<Tree, &'static str>>,
}

impl WsfTicketDocumentParser for Parser {
    type Error = &'static str;

    /// record the exact body before returning one inert tree fixture
    fn parse_ticket_document(&mut self, html: &str) -> Result<Tree, Self::Error> {
        self.inputs.borrow_mut().push(html.to_owned());
        self.trees.pop_front().expect("parser fixture")
    }
}

struct DateAuthority {
    calls: Rc<RefCell<Vec<WsfTicketLocalDate>>>,
    results: VecDeque<Result<f64, &'static str>>,
}

impl WsfTicketLocalDateAuthority for DateAuthority {
    type Error = &'static str;

    /// record the validated date before returning one source-local fixture result
    fn local_midnight_millis(&mut self, date: WsfTicketLocalDate) -> Result<f64, Self::Error> {
        self.calls.borrow_mut().push(date);
        self.results.pop_front().expect("date fixture")
    }
}

type FixtureProjection = WsfTicketDocumentProjection<Parser, DateAuthority>;
type ParserCalls = Rc<RefCell<Vec<String>>>;
type DateCalls = Rc<RefCell<Vec<WsfTicketLocalDate>>>;
type ProjectionFixture = (FixtureProjection, ParserCalls, DateCalls);

/// construct generous inert projection limits
const fn limits(spans: usize, value_bytes: usize) -> WsfTicketDocumentProjectionLimits {
    WsfTicketDocumentProjectionLimits { spans, value_bytes }
}

/// construct one empty caller-owned tree
fn tree() -> Tree {
    Tree::with_element_limits(
        32,
        512,
        ElementLimits {
            attributes_per_element: 4,
            attributes_total: 32,
            bytes: 512,
        },
    )
    .expect("tree fixture")
}

/// append one named HTML element with unqualified attributes
fn element(tree: &mut Tree, parent: NodeId, local: &str, attrs: &[(&str, &str)]) -> NodeId {
    let attributes = attrs
        .iter()
        .map(|(local, value)| Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local,
            },
            value,
        })
        .collect::<Vec<_>>();
    let node = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: HTML_NAMESPACE,
                local,
            },
            &attributes,
            ElementFlags::default(),
        )
        .expect("element fixture");
    tree.append(parent, Item::Node(node))
        .expect("append fixture");
    node
}

/// append one text node to an inert element
fn text(tree: &mut Tree, parent: NodeId, value: &str) {
    tree.append(parent, Item::Text(value))
        .expect("text fixture");
}

/// construct one projection over scripted parser and date results
fn fixture_projection(
    trees: Vec<Result<Tree, &'static str>>,
    dates: Vec<Result<f64, &'static str>>,
    limits: WsfTicketDocumentProjectionLimits,
) -> ProjectionFixture {
    let parser_calls = Rc::new(RefCell::new(Vec::new()));
    let date_calls = Rc::new(RefCell::new(Vec::new()));
    (
        WsfTicketDocumentProjection::new(
            Parser {
                inputs: Rc::clone(&parser_calls),
                trees: trees.into(),
            },
            DateAuthority {
                calls: Rc::clone(&date_calls),
                results: dates.into(),
            },
            limits,
        ),
        parser_calls,
        date_calls,
    )
}

/// preserve first lookup scope, descendant order, raw attributes, and text content
#[test]
fn exact_ticket_lookup_descendants_are_projected_in_tree_order() {
    let mut document = tree();
    let root = document.document();
    let outside = element(&mut document, root, "span", &[("data-text", "Outside")]);
    text(&mut document, outside, "ignored");
    let lookup = element(&mut document, root, "section", &[("id", "TicketLookup")]);
    let first = element(&mut document, lookup, "span", &[("data-text", "VisualId")]);
    text(&mut document, first, "123");
    let wrapper = element(&mut document, lookup, "div", &[]);
    let second = element(&mut document, wrapper, "span", &[]);
    text(&mut document, second, "nested ");
    let strong = element(&mut document, second, "strong", &[]);
    text(&mut document, strong, "text");
    let later_lookup = element(&mut document, root, "section", &[("id", "TicketLookup")]);
    let ignored = element(
        &mut document,
        later_lookup,
        "span",
        &[("data-text", "Status")],
    );
    text(&mut document, ignored, "ignored");
    let (mut projection, parser_calls, date_calls) =
        fixture_projection(vec![Ok(document)], Vec::new(), limits(4, 32));

    let spans = projection
        .ticket_lookup_spans("fixture body")
        .expect("tree projection")
        .expect("lookup element");

    assert_eq!(*parser_calls.borrow(), ["fixture body"]);
    assert!(date_calls.borrow().is_empty());
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].data_text.as_deref(), Some("VisualId"));
    assert_eq!(spans[0].text_content, "123");
    assert_eq!(spans[1].data_text, None);
    assert_eq!(spans[1].text_content, "nested text");
}

/// distinguish a missing lookup from a present lookup without span descendants
#[test]
fn missing_and_empty_lookup_results_remain_distinct() {
    let missing = tree();
    let mut empty = tree();
    let root = empty.document();
    element(&mut empty, root, "div", &[("id", "TicketLookup")]);
    let (mut projection, _, _) =
        fixture_projection(vec![Ok(missing), Ok(empty)], Vec::new(), limits(1, 8));

    assert_eq!(projection.ticket_lookup_spans("missing"), Ok(None));
    assert_eq!(
        projection.ticket_lookup_spans("empty"),
        Ok(Some(Vec::new()))
    );
}

/// withhold partial span output after count and text bounds fail
#[test]
fn span_and_text_bounds_fail_closed() {
    let mut too_many = tree();
    let root = too_many.document();
    let lookup = element(&mut too_many, root, "div", &[("id", "TicketLookup")]);
    element(&mut too_many, lookup, "span", &[]);
    element(&mut too_many, lookup, "span", &[]);
    let (mut projection, _, _) = fixture_projection(vec![Ok(too_many)], Vec::new(), limits(1, 8));
    assert_eq!(
        projection.ticket_lookup_spans("spans"),
        Err(WsfTicketDocumentProjectionError::SpanLimit)
    );

    let mut oversized = tree();
    let root = oversized.document();
    let lookup = element(&mut oversized, root, "div", &[("id", "TicketLookup")]);
    let span = element(&mut oversized, lookup, "span", &[]);
    text(&mut oversized, span, "12345");
    let (mut projection, _, _) = fixture_projection(vec![Ok(oversized)], Vec::new(), limits(1, 4));
    assert_eq!(
        projection.ticket_lookup_spans("text"),
        Err(WsfTicketDocumentProjectionError::Tree(TreeError::TextLimit))
    );
}

/// preserve parser errors without substituting an empty document
#[test]
fn parser_failure_is_not_a_missing_ticket() {
    let (mut projection, _, _) =
        fixture_projection(vec![Err("parse failure")], Vec::new(), limits(1, 8));

    assert_eq!(
        projection.ticket_lookup_spans("invalid"),
        Err(WsfTicketDocumentProjectionError::Document("parse failure"))
    );
}

/// parse Luxon's exact token shape and delegate only valid local midnight dates
#[test]
fn local_date_authority_owns_format_and_timezone_semantics() {
    let (mut projection, _, calls) = fixture_projection(
        Vec::new(),
        vec![Ok(1_806_038_400_000.0), Err("calendar")],
        limits(1, 8),
    );

    assert_eq!(
        projection.expiration_millis("July 30, 2026"),
        Ok(1_806_038_400_000.0)
    );
    assert!(
        projection
            .expiration_millis("not a date")
            .expect("invalid Luxon value")
            .is_nan()
    );
    assert_eq!(
        projection.expiration_millis("jULy 3, 2026"),
        Err(WsfTicketDocumentProjectionError::Date("calendar"))
    );
    assert_eq!(
        *calls.borrow(),
        [
            WsfTicketLocalDate {
                year: 2026,
                month: 7,
                day: 30,
            },
            WsfTicketLocalDate {
                year: 2026,
                month: 7,
                day: 3,
            },
        ]
    );
}

/// reject token, spacing, digit, and Gregorian ranges exactly before zone resolution
#[test]
fn invalid_luxon_dates_return_nan_without_calling_the_timezone() {
    let (mut projection, _, calls) = fixture_projection(Vec::new(), Vec::new(), limits(1, 8));

    // each case fails either the anchored token shape or Gregorian validation
    for value in [
        "Jul 3, 2026",
        "July  3, 2026",
        "July 3, 26",
        "July 003, 2026",
        "July 3, ２０２６",
        "July 0, 2026",
        "February 29, 2025",
        "September 31, 2026",
        "July 3, -001",
        " July 3, 2026",
        "July 3, 2026 ",
    ] {
        assert!(
            projection
                .expiration_millis(value)
                .expect("invalid Luxon value")
                .is_nan(),
            "unexpected valid date: {value}"
        );
    }
    assert!(calls.borrow().is_empty());
}

/// retain leap years, year zero, leading day zero, and case-insensitive months
#[test]
fn valid_luxon_dates_reach_the_timezone_as_civil_fields() {
    let (mut projection, _, calls) =
        fixture_projection(Vec::new(), vec![Ok(1.0), Ok(2.0), Ok(3.0)], limits(1, 8));

    assert_eq!(projection.expiration_millis("February 29, 2024"), Ok(1.0));
    assert_eq!(projection.expiration_millis("january 01, 0000"), Ok(2.0));
    assert_eq!(projection.expiration_millis("DECEMBER 9, 9999"), Ok(3.0));
    assert_eq!(
        *calls.borrow(),
        [
            WsfTicketLocalDate {
                year: 2024,
                month: 2,
                day: 29,
            },
            WsfTicketLocalDate {
                year: 0,
                month: 1,
                day: 1,
            },
            WsfTicketLocalDate {
                year: 9999,
                month: 12,
                day: 9,
            },
        ]
    );
}

/// pin the exact TypeScript selector and local-date source expressions
#[test]
fn projection_metadata_matches_typescript_source() {
    assert!(NODE_SOURCE.contains("window.document.querySelector(\"#TicketLookup\")"));
    assert!(NODE_SOURCE.contains("element.querySelectorAll(\"span\")"));
    assert!(NODE_SOURCE.contains("span.getAttribute(\"data-text\")"));
    assert!(NODE_SOURCE.contains("span.textContent ?? \"\""));
    assert!(NODE_SOURCE.contains("DateTime.fromFormat(ticket.expirationDate, \"LLLL d, yyyy\")"));
    assert!(LUXON_PACKAGE.contains("\"version\": \"3.7.2\""));
    assert!(LUXON_TOKEN_SOURCE.contains("case \"LLLL\":"));
    assert!(LUXON_TOKEN_SOURCE.contains("oneOf(loc.months(\"long\", false), 1)"));
    assert!(LUXON_DATETIME_SOURCE.contains("defaultToEN: true"));
}
