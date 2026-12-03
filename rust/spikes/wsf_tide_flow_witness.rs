//! Emit a small end-to-end tidal refresh trace for direct comparison with Node.

use html_fixed_selectors::storage::{
    Attribute, ElementFlags, ElementLimits, Item, NodeId, QualifiedName, Tree,
};
use html_ingress_utf8::DecodeLimits;
use ospi_school_window::{OffsetSource, Zone};
use std::borrow::Cow;
use std::sync::Arc;
use wsf_tide_cache::{Failure, Request, Step};
use wsf_tide_flow::{BodyState, Flow, Limits, Refresh, Schedule, plan_cached_refresh, select};
use wsf_tide_projection::{Cancellation, ResolvedHref};
use wsf_tide_schedule::Origin;
use wsf_tide_slot::{Projection, Route};

const NOW_MS: i64 = 1_736_971_200_000;
const TTL_MS: i64 = 3_600_000;
const EXISTING_TIME: f64 = 1_736_958_600.0;
const NEW_TIME: f64 = 1_736_962_200.0;
const NEW_ARRIVAL: f64 = 1_736_964_000.0;
const BODY: &str = concat!(
    "<!doctype html><html><body>",
    "<div class=\"leftnavbox\"><h4>January 2025</h4><table>",
    "<tr class=\"addcancelcontent\"><td>01/15</td><td>",
    "<span><div><div class=\"am\">8:30</div><span>1</span></div></span>",
    "<span><div><div class=\"am\">9:30</div><span>1</span></div></span>",
    "<span><div><div class=\"am\">9:30</div><span>2</span></div></span>",
    "</td><td>",
    "<span><div><div class=\"am\">10:30</div><span>3</span></div></span>",
    "</td></tr></table></div></body></html>"
);
const RESPONSE: &[u8] = concat!(
    "\u{feff}\u{feff}",
    "<!doctype html><html><body>",
    "<div class=\"leftnavbox\"><h4>January 2025</h4><table>",
    "<tr class=\"addcancelcontent\"><td>01/15</td><td>",
    "<span><div><div class=\"am\">8:30</div><span>1</span></div></span>",
    "<span><div><div class=\"am\">9:30</div><span>1</span></div></span>",
    "<span><div><div class=\"am\">9:30</div><span>2</span></div></span>",
    "</td><td>",
    "<span><div><div class=\"am\">10:30</div><span>3</span></div></span>",
    "</td></tr></table></div></body></html>"
)
.as_bytes();

struct Pacific;

impl OffsetSource for Pacific {
    // provide the fixed winter offset used by the bounded January fixture
    fn offset_seconds(&self, name: &str, _: i64) -> Option<i32> {
        assert_eq!(name, "America/Los_Angeles");
        Some(-28_800)
    }
}

struct NoHref;

impl ResolvedHref for NoHref {
    // the fixture has no vessel legend anchors to resolve
    fn resolved<'a>(&'a self, _: NodeId, _: &'a str) -> Option<Cow<'a, str>> {
        None
    }
}

// append one named element to the hand-built parser-independent fixture
fn element(tree: &mut Tree, parent: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
    let attributes: Vec<_> = attrs
        .iter()
        .map(|(name, value)| Attribute {
            name: QualifiedName {
                prefix: None,
                namespace: "",
                local: name,
            },
            value,
        })
        .collect();
    let node = tree
        .create_named_element(
            QualifiedName {
                prefix: None,
                namespace: "http://www.w3.org/1999/xhtml",
                local: tag,
            },
            &attributes,
            ElementFlags::default(),
        )
        .unwrap();
    tree.append(parent, Item::Node(node)).unwrap();
    node
}

// append one exact text node to the retained tree
fn text(tree: &mut Tree, parent: NodeId, value: &str) {
    tree.append(parent, Item::Text(value)).unwrap();
}

// append one cancellation entry using only selectors consumed by the projection
fn entry(tree: &mut Tree, cell: NodeId, clock: &str, position: &str) {
    let span = element(tree, cell, "span", &[]);
    let item = element(tree, span, "div", &[]);
    let marker = element(tree, item, "div", &[("class", "am")]);
    text(tree, marker, clock);
    let vessel = element(tree, item, "span", &[]);
    text(tree, vessel, position);
}

// mirror the known markup with a bounded tree without claiming native parsing
fn fixture() -> Tree {
    let mut tree = Tree::with_reference_doctype(
        128,
        4 * 1024,
        ElementLimits {
            attributes_per_element: 2,
            attributes_total: 16,
            bytes: 4 * 1024,
        },
        true,
    )
    .unwrap();
    let document = tree.document();
    let html = element(&mut tree, document, "html", &[]);
    let body = element(&mut tree, html, "body", &[]);
    let month = element(&mut tree, body, "div", &[("class", "leftnavbox")]);
    let heading = element(&mut tree, month, "h4", &[]);
    text(&mut tree, heading, "January 2025");
    let table = element(&mut tree, month, "table", &[]);
    let row = element(&mut tree, table, "tr", &[("class", "addcancelcontent")]);
    let date = element(&mut tree, row, "td", &[]);
    text(&mut tree, date, "01/15");
    let outbound = element(&mut tree, row, "td", &[]);
    entry(&mut tree, outbound, "8:30", "1");
    entry(&mut tree, outbound, "9:30", "1");
    entry(&mut tree, outbound, "9:30", "2");
    let inbound = element(&mut tree, row, "td", &[]);
    entry(&mut tree, inbound, "10:30", "3");
    tree
}

// require an immediate cached publication without changing the fetch count
fn hit(flow: &mut Flow, now_ms: i64) -> Arc<Vec<Cancellation>> {
    // accept only the published cache path
    match flow.begin(now_ms, "17", "11").unwrap().unwrap() {
        Request::Hit(rows) => rows,
        Request::Join(_) | Request::Start(_) => panic!("expected cached rows"),
    }
}

// turn the verified projection into the two observable final slot rows
fn slot_lines(projected: Projection<'_>) -> Vec<String> {
    assert_eq!(projected.actions.len(), 3);
    assert_eq!(projected.slots.len(), 2);
    assert!(
        projected
            .actions
            .iter()
            .all(|action| { action.reason == "tidal" && action.crossing.total_capacity == 0.0 })
    );
    let existing = &projected.slots[0];
    assert_eq!(existing.origin, Origin::Existing(0));
    assert_eq!(existing.last_cancellation, Some(0));
    assert!(existing.metadata.is_none());
    let inserted = &projected.slots[1];
    assert_eq!(inserted.origin, Origin::Synthetic(1));
    assert_eq!(inserted.last_cancellation, Some(2));
    let metadata = inserted.metadata.as_ref().unwrap();
    assert_eq!(metadata.arrival_time, Some(NEW_ARRIVAL));
    assert_eq!(metadata.position, Some(1.0));
    assert_eq!(&metadata.wuid, b"CCC-17-30");
    assert_eq!(projected.actions[0].cancellation, 0);
    assert_eq!(projected.actions[2].cancellation, 2);
    assert_eq!(projected.actions[0].crossing.time, EXISTING_TIME);
    assert_eq!(projected.actions[2].crossing.time, NEW_TIME);
    vec![
        format!(
            "slot\t{}\t1\t77\toriginal\t0\t{}",
            EXISTING_TIME as i64, projected.actions[0].reason
        ),
        format!(
            "slot\t{}\t{}\t1\t{}\t0\t{}",
            NEW_TIME as i64,
            metadata.arrival_time.unwrap() as i64,
            std::str::from_utf8(&metadata.wuid).unwrap(),
            projected.actions[2].reason
        ),
    ]
}

// execute the bounded cache and schedule path before emitting its exact trace
fn main() {
    let offset = Pacific;
    let limits = Limits {
        bytes: DecodeLimits {
            received_bytes: RESPONSE.len(),
            text_bytes: BODY.len(),
        },
        rows: wsf_tide_projection::Limits {
            text_bytes: 64,
            legend_entries: 0,
            rows: 8,
        },
        max_pending: 2,
    };
    let mut flow = Flow::new(limits);
    let mut fetches = 0;
    let mut updates = 0;
    let mut saves = 0;
    let mut errors = 0;

    assert!(flow.begin(NOW_MS, "1", "2").unwrap().is_none());
    println!("unsupported\t0\t0");

    // count only a real transport start
    let started = match flow.begin(NOW_MS, "17", "11").unwrap().unwrap() {
        Request::Start(id) => {
            fetches += 1;
            id
        }
        Request::Hit(_) | Request::Join(_) => panic!("expected first transport"),
    };
    // retain the shared opaque identity
    let joined = match flow.begin(NOW_MS, "11", "17").unwrap().unwrap() {
        Request::Join(id) => id,
        Request::Hit(_) | Request::Start(_) => panic!("expected shared transport"),
    };
    assert_eq!(started, joined);
    assert_eq!(flow.headers(started, Ok(200)).unwrap(), Step::ReadBody);
    let received = flow
        .receive(started, Ok(RESPONSE), &offset, NOW_MS, |decoded| {
            assert_eq!(decoded, BODY);
            Ok::<_, ()>((fixture(), NoHref))
        })
        .unwrap();
    assert_eq!(received, BodyState::Ready);
    let rows = flow.retire(started).unwrap().unwrap();
    let outbound = select(&rows, "2025-01-15", "17", "11", &offset, 16).unwrap();
    let inbound = select(&rows, "2025-01-15", "11", "17", &offset, 16).unwrap();
    assert_eq!((outbound.len(), inbound.len(), fetches), (3, 1, 1));
    println!("shared\t{}\t{}\t{}", outbound.len(), inbound.len(), fetches);

    let cached = hit(&mut flow, NOW_MS);
    assert!(Arc::ptr_eq(&rows, &cached));
    let routes = [Route {
        terminal_ids: &["17", "11"],
        crossing_minutes: Some(30.0),
    }];
    let existing = [EXISTING_TIME];
    let applied = plan_cached_refresh(
        Ok(&cached),
        Schedule {
            date: "2025-01-15",
            departure_id: "17",
            arrival_id: "11",
            zone: Zone::FixedSeconds(0),
            vessels: &[],
            routes: &routes,
            slots: &existing,
        },
        &offset,
        || NOW_MS,
        32,
        slot_lines,
    )
    .unwrap();
    // simulate writes only for a produced plan
    let lines = match applied {
        Refresh::Planned(lines) => {
            updates += 1;
            saves += 1;
            lines
        }
        Refresh::Unchanged | Refresh::ProviderFailure(_) => panic!("expected applied refresh"),
    };
    println!("applied\t{updates}\t{saves}\t{fetches}");
    // preserve ascending slot order
    lines.into_iter().for_each(|line| println!("{line}"));

    let cached = hit(&mut flow, NOW_MS);
    let wrong = select(&cached, "2025-01-16", "17", "11", &offset, 16).unwrap();
    assert!(wrong.is_empty());
    let unchanged = plan_cached_refresh(
        Ok(&cached),
        Schedule {
            date: "2025-01-16",
            departure_id: "17",
            arrival_id: "11",
            zone: Zone::FixedSeconds(0),
            vessels: &[],
            routes: &routes,
            slots: &existing,
        },
        &offset,
        || NOW_MS,
        32,
        |_| panic!("wrong date must not produce a write plan"),
    )
    .unwrap();
    assert_eq!(unchanged, Refresh::Unchanged);
    println!("wrong_date\t{}\t{fetches}", wrong.len());

    // require expiry to start one new transport
    let failed = match flow.begin(NOW_MS + TTL_MS, "17", "11").unwrap().unwrap() {
        Request::Start(id) => {
            fetches += 1;
            id
        }
        Request::Hit(_) | Request::Join(_) => panic!("expected expired transport"),
    };
    assert_eq!(flow.headers(failed, Ok(503)).unwrap(), Step::Ready);
    let failure = flow.retire(failed).unwrap().unwrap_err();
    assert_eq!(failure, Failure::Http(503));
    let provider = plan_cached_refresh(
        Err(failure),
        Schedule {
            date: "2025-01-15",
            departure_id: "17",
            arrival_id: "11",
            zone: Zone::FixedSeconds(0),
            vessels: &[],
            routes: &routes,
            slots: &existing,
        },
        &offset,
        || NOW_MS,
        32,
        |_| panic!("provider failure must not produce a write plan"),
    )
    .unwrap();
    assert_eq!(provider, Refresh::ProviderFailure(Failure::Http(503)));
    errors += 1;
    println!("failed\t{updates}\t{saves}\t{fetches}\t{errors}");
}
