//! Exercise the offline tidal feed through its real prepared-schedule boundary.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    future::Future,
    pin::{Pin, pin},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use html_fixed_selectors::storage::{
    Attribute, ElementFlags, ElementLimits, Item, NodeId, QualifiedName, Tree,
};
use html_ingress_utf8::DecodeLimits;
use ospi_school_window::OffsetSource;
use wsf_tide_projection::ResolvedHref;

use super::*;
use crate::jobs::wsf_tidal_feed::{
    WsfTidalCompletionError, WsfTidalDeliveryError, WsfTidalFeed, WsfTidalFeedError,
    WsfTidalFeedPort, WsfTidalHttpDelivery, WsfTidalHttpReceipt, WsfTidalHttpRequest,
};

const TIDAL_NOW_MS: i64 = 1_795_564_800_000;
const TIDAL_BODY: &str = concat!(
    "<!doctype html><html><body>",
    "<div class=\"leftnavbox\"><h4>November 2026</h4><table>",
    "<tr class=\"addcancelcontent\"><td>11/24</td><td>",
    "<span><div><div class=\"am\">1:30</div><span>4</span></div></span>",
    "<span><div><div class=\"am\">8:30</div><span>1</span></div></span>",
    "<span><div><div class=\"pm\">11:30</div><span>2</span></div></span>",
    "</td><td>",
    "<span><div><div class=\"am\">10:30</div><span>3</span></div></span>",
    "</td></tr></table></div></body></html>"
);
const TIDAL_RESPONSE: &[u8] = concat!(
    "\u{feff}\u{feff}",
    "<!doctype html><html><body>",
    "<div class=\"leftnavbox\"><h4>November 2026</h4><table>",
    "<tr class=\"addcancelcontent\"><td>11/24</td><td>",
    "<span><div><div class=\"am\">1:30</div><span>4</span></div></span>",
    "<span><div><div class=\"am\">8:30</div><span>1</span></div></span>",
    "<span><div><div class=\"pm\">11:30</div><span>2</span></div></span>",
    "</td><td>",
    "<span><div><div class=\"am\">10:30</div><span>3</span></div></span>",
    "</td></tr></table></div></body></html>"
)
.as_bytes();

#[derive(Clone, Copy)]
struct TidalPacific;

impl OffsetSource for TidalPacific {
    /// Return the fixed winter offset used by the bounded November fixture.
    fn offset_seconds(&self, name: &str, _millis: i64) -> Option<i32> {
        assert_eq!(name, "America/Los_Angeles");
        Some(-28_800)
    }
}

struct TidalNoHref;

impl ResolvedHref for TidalNoHref {
    /// Reject link resolution because this fixture contains no vessel legend.
    fn resolved<'a>(&'a self, _node: NodeId, _raw: &'a str) -> Option<Cow<'a, str>> {
        None
    }
}

/// Append one named element to the bounded parser-independent fixture.
fn tidal_element(tree: &mut Tree, parent: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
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
        .expect("bounded fixture element must fit");
    tree.append(parent, Item::Node(node))
        .expect("bounded fixture edge must fit");
    node
}

/// Append one exact text node to the bounded fixture.
fn tidal_text(tree: &mut Tree, parent: NodeId, value: &str) {
    tree.append(parent, Item::Text(value))
        .expect("bounded fixture text must fit");
}

/// Append one cancellation entry using only selectors consumed by the projection.
fn tidal_entry(tree: &mut Tree, cell: NodeId, marker: &str, clock: &str, position: &str) {
    let span = tidal_element(tree, cell, "span", &[]);
    let item = tidal_element(tree, span, "div", &[]);
    let time = tidal_element(tree, item, "div", &[("class", marker)]);
    tidal_text(tree, time, clock);
    let vessel = tidal_element(tree, item, "span", &[]);
    tidal_text(tree, vessel, position);
}

/// Mirror the known response with a bounded inert tree without claiming HTML parsing.
fn tidal_fixture() -> Tree {
    let mut tree = Tree::with_reference_doctype(
        96,
        4 * 1024,
        ElementLimits {
            attributes_per_element: 2,
            attributes_total: 16,
            bytes: 4 * 1024,
        },
        true,
    )
    .expect("bounded tidal tree must construct");
    let document = tree.document();
    let html = tidal_element(&mut tree, document, "html", &[]);
    let body = tidal_element(&mut tree, html, "body", &[]);
    let month = tidal_element(&mut tree, body, "div", &[("class", "leftnavbox")]);
    let heading = tidal_element(&mut tree, month, "h4", &[]);
    tidal_text(&mut tree, heading, "November 2026");
    let table = tidal_element(&mut tree, month, "table", &[]);
    let row = tidal_element(&mut tree, table, "tr", &[("class", "addcancelcontent")]);
    let date = tidal_element(&mut tree, row, "td", &[]);
    tidal_text(&mut tree, date, "11/24");
    let outbound = tidal_element(&mut tree, row, "td", &[]);
    tidal_entry(&mut tree, outbound, "am", "1:30", "4");
    tidal_entry(&mut tree, outbound, "am", "8:30", "1");
    tidal_entry(&mut tree, outbound, "pm", "11:30", "2");
    let inbound = tidal_element(&mut tree, row, "td", &[]);
    tidal_entry(&mut tree, inbound, "am", "10:30", "3");
    tree
}

#[derive(Default)]
struct TidalWake {
    calls: AtomicUsize,
}

impl Wake for TidalWake {
    /// Record a consumed wake without scheduling an executor.
    fn wake(self: Arc<Self>) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }

    /// Record a borrowed wake without scheduling an executor.
    fn wake_by_ref(self: &Arc<Self>) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }
}

/// Poll one pinned future with the retained fixture waker.
fn tidal_poll_once<F: Future>(future: Pin<&mut F>, waker: &Waker) -> Poll<F::Output> {
    let mut context = Context::from_waker(waker);
    future.poll(&mut context)
}

struct TidalTrace {
    clock_calls: Cell<usize>,
    document_failure: Cell<bool>,
    now_ms: Cell<i64>,
    parses: Cell<usize>,
    starts: RefCell<Vec<(String, String, String, WsfTidalHttpReceipt)>>,
}

struct TidalPort {
    trace: Rc<TidalTrace>,
}

impl WsfTidalFeedPort for TidalPort {
    type HttpError = &'static str;
    type DocumentError = &'static str;
    type Links = TidalNoHref;

    /// Return the explicitly controlled instant without consulting a timer.
    fn now_millis(&mut self) -> i64 {
        self.trace.clock_calls.set(self.trace.clock_calls.get() + 1);
        self.trace.now_ms.get()
    }

    /// Capture one HTTP start without contacting the WSF provider.
    fn start_wsf_tidal_html(
        &mut self,
        request: WsfTidalHttpRequest,
        receipt: WsfTidalHttpReceipt,
    ) -> Result<(), Self::HttpError> {
        self.trace.starts.borrow_mut().push((
            request.method.to_owned(),
            request.url.to_owned(),
            request.accept.to_owned(),
            receipt,
        ));
        Ok(())
    }

    /// Validate the decoded source before returning its bounded inert tree.
    fn parse_wsf_tidal_html(
        &mut self,
        source: &str,
    ) -> Result<(Tree, Self::Links), Self::DocumentError> {
        assert_eq!(source, TIDAL_BODY);
        self.trace.parses.set(self.trace.parses.get() + 1);
        // expose the typed document-driver terminal without changing source bytes
        if self.trace.document_failure.get() {
            return Err("document fixture rejected");
        }
        Ok((tidal_fixture(), TidalNoHref))
    }
}

/// Construct one feed and retain only its inert transport trace.
fn tidal_feed() -> (WsfTidalFeed<TidalPort, TidalPacific>, Rc<TidalTrace>) {
    tidal_feed_with_limits(8, 2)
}

/// Construct one feed with explicit projection and waiter ceilings.
fn tidal_feed_with_limits(
    row_limit: usize,
    max_waiters: usize,
) -> (WsfTidalFeed<TidalPort, TidalPacific>, Rc<TidalTrace>) {
    let trace = Rc::new(TidalTrace {
        clock_calls: Cell::new(0),
        document_failure: Cell::new(false),
        now_ms: Cell::new(TIDAL_NOW_MS),
        parses: Cell::new(0),
        starts: RefCell::new(Vec::new()),
    });
    let limits = wsf_tide_flow::Limits {
        bytes: DecodeLimits {
            received_bytes: TIDAL_RESPONSE.len(),
            text_bytes: TIDAL_BODY.len(),
        },
        rows: wsf_tide_projection::Limits {
            text_bytes: 64,
            legend_entries: 0,
            rows: row_limit,
        },
        max_pending: 2,
    };
    (
        WsfTidalFeed::new(
            TidalPort {
                trace: Rc::clone(&trace),
            },
            TidalPacific,
            limits,
            max_waiters,
            16,
        ),
        trace,
    )
}

/// Clone the opaque receipt captured by the indexed inert HTTP start.
fn tidal_receipt(trace: &TidalTrace, index: usize) -> WsfTidalHttpReceipt {
    trace.starts.borrow()[index].3.clone()
}

/// Deliver one successful bounded fixture response through the adapter event gate.
fn tidal_deliver_success(
    feed: &WsfTidalFeed<TidalPort, TidalPacific>,
    receipt: WsfTidalHttpReceipt,
) {
    feed.deliver(
        receipt,
        WsfTidalHttpDelivery::Response {
            status: 200,
            body: Ok::<_, &'static str>(TIDAL_RESPONSE),
        },
    )
    .expect("matching inert response must settle its exact attempt");
}

/// Decode once, share the in-flight source, and retain Pacific civil-date filtering.
#[test]
fn tidal_feed_shares_pending_decode_and_filters_both_directions_by_civil_date() {
    let (mut feed, trace) = tidal_feed();
    let delivery = feed.clone();
    let outbound = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("supported outbound read must start");
    let inbound = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "11", "17")
        .expect("opposite direction must join");
    assert_eq!(trace.starts.borrow().len(), 1);
    {
        let starts = trace.starts.borrow();
        assert_eq!(starts[0].0, "GET");
        assert_eq!(
            starts[0].1,
            "https://wsdot.com/ferries/schedule/AddCancelBySimpleRoute.aspx?routeid=8"
        );
        assert_eq!(starts[0].2, "text/html");
    }
    let receipt = tidal_receipt(&trace, 0);
    assert!(matches!(
        feed.start_wsf_schedule_tidal_read("2026-11-24", "17", "11"),
        Err(WsfTidalFeedError::WaiterLimit)
    ));
    let mut outbound_feed = feed.clone();
    let mut inbound_feed = feed.clone();
    let outbound_wake = Arc::new(TidalWake::default());
    let inbound_wake = Arc::new(TidalWake::default());
    let outbound_waker = Waker::from(Arc::clone(&outbound_wake));
    let inbound_waker = Waker::from(Arc::clone(&inbound_wake));
    {
        let mut outbound_future = pin!(outbound_feed.finish_wsf_schedule_tidal_read(outbound));
        assert!(matches!(
            tidal_poll_once(outbound_future.as_mut(), &outbound_waker),
            Poll::Pending
        ));
    }
    let replacement_outbound = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("dropped waiter must release its bounded slot");
    let inbound_rows = {
        let mut inbound_future = pin!(inbound_feed.finish_wsf_schedule_tidal_read(inbound));
        assert!(matches!(
            tidal_poll_once(inbound_future.as_mut(), &inbound_waker),
            Poll::Pending
        ));
        tidal_deliver_success(&delivery, receipt);
        assert_eq!(outbound_wake.calls.load(Ordering::SeqCst), 0);
        assert_eq!(inbound_wake.calls.load(Ordering::SeqCst), 1);
        let Poll::Ready(inbound_rows) = tidal_poll_once(inbound_future.as_mut(), &inbound_waker)
        else {
            panic!("supplied response must release the inbound waiter");
        };
        inbound_rows.expect("shared inbound rows must complete")
    };
    let outbound_rows = block_on(feed.finish_wsf_schedule_tidal_read(replacement_outbound))
        .expect("replacement outbound rows must complete");
    assert_eq!(trace.parses.get(), 1);
    assert_eq!(outbound_rows.len(), 3);
    assert_eq!(outbound_rows[0].departure_time, 1_795_512_600.0);
    assert_eq!(outbound_rows[1].departure_time, 1_795_537_800.0);
    assert_eq!(outbound_rows[2].departure_time, 1_795_591_800.0);
    assert_eq!(inbound_rows.len(), 1);
    assert_eq!(inbound_rows[0].departure_time, 1_795_545_000.0);

    let wrong_date = feed
        .start_wsf_schedule_tidal_read("2026-11-25", "17", "11")
        .expect("fresh cached rows must serve a second civil date");
    let wrong_date = block_on(feed.finish_wsf_schedule_tidal_read(wrong_date))
        .expect("cached date selection must complete");
    assert!(wrong_date.is_empty());
    assert_eq!(trace.starts.borrow().len(), 1);
}

/// Keep unsupported pairs local and expire a successful publication at exactly one hour.
#[test]
fn tidal_feed_uses_exact_ttl_and_never_dispatches_unsupported_routes() {
    let (mut feed, trace) = tidal_feed();
    let unsupported = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "1", "2")
        .expect("unsupported routes are successful empty reads");
    assert!(
        block_on(feed.finish_wsf_schedule_tidal_read(unsupported))
            .expect("unsupported route must remain local")
            .is_empty()
    );
    assert!(trace.starts.borrow().is_empty());
    assert_eq!(trace.clock_calls.get(), 0);

    let first = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("first supported read must start");
    trace.now_ms.set(TIDAL_NOW_MS + 5_000);
    tidal_deliver_success(&feed.clone(), tidal_receipt(&trace, 0));
    assert_eq!(
        block_on(feed.finish_wsf_schedule_tidal_read(first))
            .expect("first response must select rows")
            .len(),
        3
    );
    trace.now_ms.set(TIDAL_NOW_MS + 3_600_000 - 1);
    let fresh = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("sub-hour read must hit cache");
    assert_eq!(
        block_on(feed.finish_wsf_schedule_tidal_read(fresh))
            .expect("fresh cached response must complete")
            .len(),
        3
    );
    assert_eq!(trace.starts.borrow().len(), 1);

    trace.now_ms.set(TIDAL_NOW_MS + 3_600_000);
    let expired = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("exact-hour read must refresh");
    assert_eq!(trace.starts.borrow().len(), 2);
    tidal_deliver_success(&feed.clone(), tidal_receipt(&trace, 1));
    assert_eq!(
        block_on(feed.finish_wsf_schedule_tidal_read(expired))
            .expect("exact-hour refresh must complete")
            .len(),
        3
    );
}

/// Fence foreign receipts while sharing one typed failure and permitting a clean retry.
#[test]
fn tidal_feed_fans_out_typed_failure_retries_and_denies_foreign_receipts() {
    let (mut feed, trace) = tidal_feed();
    let (mut foreign, foreign_trace) = tidal_feed();
    let first = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("first failed read must start");
    let joined = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "11", "17")
        .expect("second failed read must join");
    let foreign_pending = foreign
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("foreign feed must retain its own generation-one attempt");
    let receipt = tidal_receipt(&trace, 0);
    let replay = receipt.clone();
    assert_eq!(
        foreign.deliver(
            receipt.clone(),
            WsfTidalHttpDelivery::Transport("foreign transport")
        ),
        Err(WsfTidalDeliveryError::ForeignReceipt)
    );
    tidal_deliver_success(&foreign, tidal_receipt(&foreign_trace, 0));
    assert_eq!(
        block_on(foreign.finish_wsf_schedule_tidal_read(foreign_pending))
            .expect("foreign receipt denial cannot drift its own attempt")
            .len(),
        3
    );
    feed.deliver(receipt, WsfTidalHttpDelivery::Transport("fixture offline"))
        .expect("matching source failure must settle all joined waiters");
    assert_eq!(
        feed.deliver(
            replay,
            WsfTidalHttpDelivery::Transport("duplicate transport")
        ),
        Err(WsfTidalDeliveryError::MissingAttempt)
    );
    let first_error = block_on(feed.finish_wsf_schedule_tidal_read(first))
        .expect_err("first waiter must retain the source failure");
    let joined_error = block_on(feed.finish_wsf_schedule_tidal_read(joined))
        .expect_err("joined waiter must retain the source failure");
    let WsfTidalFeedError::Completion(first_completion) = &first_error else {
        panic!("first waiter must expose a shared completion");
    };
    let WsfTidalFeedError::Completion(joined_completion) = &joined_error else {
        panic!("joined waiter must expose a shared completion");
    };
    assert!(Rc::ptr_eq(first_completion, joined_completion));
    assert!(matches!(
        first_completion.as_ref(),
        WsfTidalCompletionError::Source("fixture offline")
    ));

    let http = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("transport failure must retire before HTTP retry");
    assert_eq!(trace.starts.borrow().len(), 2);
    feed.deliver(
        tidal_receipt(&trace, 1),
        WsfTidalHttpDelivery::Response {
            status: 503,
            body: Ok::<_, &'static str>(TIDAL_RESPONSE),
        },
    )
    .expect("HTTP terminal must settle without reading its body");
    let http = block_on(feed.finish_wsf_schedule_tidal_read(http))
        .expect_err("HTTP terminal must remain typed");
    assert!(matches!(
        http,
        WsfTidalFeedError::Completion(source)
            if matches!(source.as_ref(), WsfTidalCompletionError::Provider(
                wsf_tide_cache::Failure::Http(503)
            ))
    ));

    let body = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("HTTP failure must retire before body retry");
    feed.deliver(
        tidal_receipt(&trace, 2),
        WsfTidalHttpDelivery::Response {
            status: 200,
            body: Err("body fixture rejected"),
        },
    )
    .expect("body terminal must settle its exact attempt");
    let body = block_on(feed.finish_wsf_schedule_tidal_read(body))
        .expect_err("body terminal must remain typed");
    assert!(matches!(
        body,
        WsfTidalFeedError::Completion(source)
            if matches!(source.as_ref(), WsfTidalCompletionError::Source(
                "body fixture rejected"
            ))
    ));

    trace.document_failure.set(true);
    let document = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("body failure must retire before document retry");
    tidal_deliver_success(&feed.clone(), tidal_receipt(&trace, 3));
    let document = block_on(feed.finish_wsf_schedule_tidal_read(document))
        .expect_err("document terminal must remain typed");
    assert!(matches!(
        document,
        WsfTidalFeedError::Completion(source)
            if matches!(source.as_ref(), WsfTidalCompletionError::Document(
                "document fixture rejected"
            ))
    ));
    trace.document_failure.set(false);

    let decode = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("document failure must retire before decode retry");
    let oversized_body = vec![b'x'; TIDAL_RESPONSE.len() + 1];
    feed.deliver(
        tidal_receipt(&trace, 4),
        WsfTidalHttpDelivery::Response {
            status: 200,
            body: Ok::<_, &'static str>(&oversized_body),
        },
    )
    .expect("local decode terminal must settle its exact attempt");
    let decode = block_on(feed.finish_wsf_schedule_tidal_read(decode))
        .expect_err("decode terminal must remain typed");
    assert!(matches!(
        decode,
        WsfTidalFeedError::Completion(source)
            if matches!(source.as_ref(), WsfTidalCompletionError::Local(
                wsf_tide_flow::LocalFailure::Decode(
                    html_ingress_utf8::DecodeError::ReceivedLimit
                )
            ))
    ));

    let retry = feed
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("local decode failure must permit a successful retry");
    assert_eq!(trace.starts.borrow().len(), 6);
    tidal_deliver_success(&feed.clone(), tidal_receipt(&trace, 5));
    assert_eq!(
        block_on(feed.finish_wsf_schedule_tidal_read(retry))
            .expect("successful retry must publish rows")
            .len(),
        3
    );

    let (mut extraction, extraction_trace) = tidal_feed_with_limits(3, 2);
    let overflow = extraction
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("bounded extraction attempt must start");
    tidal_deliver_success(&extraction, tidal_receipt(&extraction_trace, 0));
    let overflow = block_on(extraction.finish_wsf_schedule_tidal_read(overflow))
        .expect_err("fourth projected row must exceed the three-row envelope");
    assert!(matches!(
        overflow,
        WsfTidalFeedError::Completion(source)
            if matches!(source.as_ref(), WsfTidalCompletionError::Local(
                wsf_tide_flow::LocalFailure::Extraction(
                    wsf_tide_projection::Error::RowLimit
                )
            ))
    ));
    let retired_retry = extraction
        .start_wsf_schedule_tidal_read("2026-11-24", "17", "11")
        .expect("extraction hold must retire before another physical attempt");
    assert_eq!(extraction_trace.starts.borrow().len(), 2);
    extraction
        .deliver(
            tidal_receipt(&extraction_trace, 1),
            WsfTidalHttpDelivery::Transport("extraction cleanup"),
        )
        .expect("retry cleanup must settle its own attempt");
    assert!(
        block_on(extraction.finish_wsf_schedule_tidal_read(retired_retry)).is_err(),
        "cleanup transport must release retry custody"
    );
}

/// Carry one real prepared lookup through admitted tide awaiting and exact merge publication.
#[test]
fn tidal_feed_prepared_lookup_merges_only_after_exact_post_await_lease_gate() {
    let cache = WsfPublicScheduleCache::default();
    let mut effects = PreparedEffects::single(144);
    let (ownership, mut inputs, mut database, mut children, mut state) =
        start_manual_prepared(211, 0xa1, &mut effects);
    let ready = effects.finish_pair();
    let (mut feed, trace) = tidal_feed();
    let delivery = feed.clone();
    let WsfPreparedSchedulePairTidalStart::Started(pending) =
        ready.start_tidal_startup(&mut children, &ownership, &state, &mut feed)
    else {
        panic!("live prepared pair must admit the real tidal adapter");
    };
    assert_eq!(trace.starts.borrow().len(), 1);
    assert_eq!(effects.published_capacity(&cache), None);
    let receipt = tidal_receipt(&trace, 0);
    let tidal_receipt = {
        let mut future = pin!(pending.finish(&mut feed));
        assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
        assert_eq!(effects.published_capacity(&cache), None);
        tidal_deliver_success(&delivery, receipt);
        let Poll::Ready(receipt) = poll_once(future.as_mut()) else {
            panic!("supplied tide response must release the admitted pair");
        };
        receipt
    };
    assert!(tidal_receipt.diagnostic().is_none());
    assert_eq!(effects.published_capacity(&cache), None);
    let (completion, diagnostic) = tidal_receipt.into_parts();
    assert!(diagnostic.is_none());
    assert!(matches!(
        completion.observe_startup(
            &mut children,
            &ownership,
            &mut state,
            &cache,
            &mut effects,
        ),
        WsfStartupSchedulePairObservation::Completed { ref result, .. }
            if result.slot_counts == [4]
    ));
    let snapshot = cache
        .get("17-11-2026-11-24")
        .expect("exact callback must publish the captured schedule")
        .snapshot();
    assert_eq!(snapshot.slots.len(), 4);
    assert_eq!(snapshot.slots[0].time, 100.0);
    assert_eq!(snapshot.slots[1].time, 1_795_512_600.0);
    assert_eq!(snapshot.slots[2].time, 1_795_537_800.0);
    assert_eq!(snapshot.slots[3].time, 1_795_591_800.0);
    assert_eq!(
        snapshot.slots[1].cancellation_reason,
        Some(WsfScheduleCancellationReason::Tidal.into())
    );
    assert_eq!(
        snapshot.slots[2].cancellation_reason,
        Some(WsfScheduleCancellationReason::Tidal.into())
    );
    assert_eq!(
        snapshot.slots[3].cancellation_reason,
        Some(WsfScheduleCancellationReason::Tidal.into())
    );
    assert_eq!(effects.legacy_tidal_merges, 0);
    assert_eq!(trace.parses.get(), 1);

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("published tidal merge must expose terminal lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut state)
        .expect("exact tidal publication must finish its original lease");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}
