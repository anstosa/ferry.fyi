use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    future::{Future, Ready, ready},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::wsf_job_json_async_provider::{
    WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncHeaderDelivery,
};
use crate::wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonParser, WsfJobJsonProvider};
use crate::wsf_json_provider::WsfJsonRequest;
use crate::wsf_route_refresh::WsfRouteDetails;

#[derive(Clone, Copy)]
struct Node(usize);

enum Value {
    Null,
    Number(f64),
    String(String),
    Array(Vec<Node>),
    Object(HashMap<String, Node>),
}

#[derive(Default)]
struct Fixture {
    values: Vec<Value>,
}

impl Fixture {
    /// Store one decoded JSON value and return its stable fixture node.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }

    /// Store one decoded number.
    fn number(&mut self, value: f64) -> Node {
        self.push(Value::Number(value))
    }

    /// Store one decoded string.
    fn string(&mut self, value: &str) -> Node {
        self.push(Value::String(value.to_owned()))
    }

    /// Store one dense decoded array.
    fn array(&mut self, values: Vec<Node>) -> Node {
        self.push(Value::Array(values))
    }

    /// Store one own-field-only decoded object.
    fn object(&mut self, fields: Vec<(&str, Node)>) -> Node {
        self.push(Value::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        ))
    }
}

impl Json for Fixture {
    type Node = Node;

    /// Return the scripted decoded kind.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Null => Kind::Null,
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Read one scripted own object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Object(fields) => fields.get(name).copied(),
            Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_) => None,
        }
    }

    /// Return one dense scripted array length.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node.0] {
            Value::Array(values) => Some(values.len()),
            Value::Null | Value::Number(_) | Value::String(_) | Value::Object(_) => None,
        }
    }

    /// Read one dense scripted array item.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            Value::Null | Value::Number(_) | Value::String(_) | Value::Object(_) => None,
        }
    }
}

#[derive(Default)]
struct Parser {
    calls: Vec<Vec<u8>>,
    documents: HashMap<Vec<u8>, Result<(Fixture, Node), &'static str>>,
}

impl Parser {
    /// Associate one physical body label with its decoded document.
    fn insert(&mut self, body: &[u8], document: (Fixture, Node)) {
        self.documents.insert(body.to_vec(), Ok(document));
    }
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Decode by exact body label so out-of-order workers retain their own document.
    fn decode<'body>(
        &mut self,
        bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        self.calls.push(bytes.to_vec());
        let (json, root) = self
            .documents
            .remove(bytes)
            .expect("one decoded document per physical body")?;
        Ok(WsfJobJsonDocument::new(json, root))
    }
}

enum Script {
    Response {
        body: Vec<u8>,
        gate: Rc<Cell<bool>>,
        status: u16,
    },
    Timeout {
        gate: Rc<Cell<bool>>,
    },
}

struct RequestFuture {
    delivery: Option<
        WsfJobJsonAsyncHeaderDelivery<
            &'static str,
            Ready<WsfJobJsonAsyncBodyDelivery<&'static str>>,
        >,
    >,
    gate: Rc<Cell<bool>>,
}

impl Future for RequestFuture {
    type Output = WsfJobJsonAsyncHeaderDelivery<
        &'static str,
        Ready<WsfJobJsonAsyncBodyDelivery<&'static str>>,
    >;

    /// Keep receipt custody pending until the selected worker gate opens.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // a closed gate proves that another worker cannot consume this completion
        if !self.gate.get() {
            return Poll::Pending;
        }
        Poll::Ready(self.delivery.take().expect("one scripted header delivery"))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RequestRecord {
    accept: String,
    method: String,
    timeout_ms: u32,
    url: String,
}

type RequestTrace = Rc<RefCell<Vec<RequestRecord>>>;

struct Transport {
    scripts: VecDeque<Script>,
    trace: RequestTrace,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture = Ready<WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture = RequestFuture;

    /// Capture one exact common-provider request and return its independently gated future.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        self.trace.borrow_mut().push(RequestRecord {
            accept: request.accept().to_owned(),
            method: request.method().to_owned(),
            timeout_ms: request.timeout().delay_ms(),
            url: request.url().to_owned(),
        });
        let script = self
            .scripts
            .pop_front()
            .expect("one script per physical request");
        let (gate, delivery) = match script {
            Script::Response { body, gate, status } => (
                gate,
                WsfJobJsonAsyncHeaderDelivery::Response {
                    status,
                    body: ready(WsfJobJsonAsyncBodyDelivery::Bytes(body)),
                },
            ),
            Script::Timeout { gate } => (gate, WsfJobJsonAsyncHeaderDelivery::Timeout),
        };
        Ok(RequestFuture {
            delivery: Some(delivery),
            gate,
        })
    }
}

struct StaticData {
    route_ids: Rc<RefCell<Vec<String>>>,
}

impl WsfRouteStaticDataAuthority for StaticData {
    type StaticData = String;

    /// Record physical completion order while returning canonical fixture metadata.
    fn static_route_data(&mut self, route_id: &str) -> Self::StaticData {
        self.route_ids.borrow_mut().push(route_id.to_owned());
        format!("static-{route_id}")
    }

    /// The scalar fixture is a complete value rather than a partial model object.
    fn merge_existing_static_data(
        &self,
        _previous: &Self::StaticData,
        incoming: Self::StaticData,
    ) -> Self::StaticData {
        incoming
    }
}

struct RouteDates {
    dates: VecDeque<String>,
    samples: Rc<RefCell<Vec<String>>>,
}

impl RouteDates {
    /// Construct an exact per-pair service-date sequence.
    fn new(dates: impl IntoIterator<Item = &'static str>) -> Self {
        Self {
            dates: dates.into_iter().map(str::to_owned).collect(),
            samples: Rc::default(),
        }
    }
}

impl WsfRouteDateAuthority for RouteDates {
    /// Sample one source-defaulted route date at physical pair launch.
    fn current_route_date(&mut self) -> String {
        let date = self.dates.pop_front().expect("one date per route request");
        self.samples.borrow_mut().push(date.clone());
        date
    }
}

/// Construct one terminals-and-mates decoded response in source order.
fn mates_document(pairs: &[(u32, u32)]) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let mut mates = Vec::new();
    // every pair is projected through the actual decoded JSON mapper
    for (departing, arriving) in pairs {
        let departing = json.number(f64::from(*departing));
        let arriving = json.number(f64::from(*arriving));
        mates.push(json.object(vec![
            ("DepartingTerminalID", departing),
            ("ArrivingTerminalID", arriving),
        ]));
    }
    let root = json.array(mates);
    (json, root)
}

/// Construct one decoded route-details response with the requested provider ID.
fn route_document(route_id: u32) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let id = json.number(f64::from(route_id));
    let abbreviation = json.string(&format!("R{route_id}"));
    let description = json.string(&format!("route {route_id}"));
    let crossing = json.number(35.0);
    let route = json.object(vec![
        ("RouteID", id),
        ("RouteAbbrev", abbreviation),
        ("Description", description),
        ("CrossingTime", crossing),
    ]);
    let root = json.array(vec![route]);
    (json, root)
}

/// Construct one syntax-valid document whose root violates the endpoint shape.
fn invalid_route_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.string("not-an-array");
    (json, root)
}

/// Construct one decoded null used by the source's absent-mates branch.
fn null_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.push(Value::Null);
    (json, root)
}

/// Construct a provider and transport around exact response scripts.
fn provider_fixture(scripts: Vec<Script>) -> (WsfJobJsonProvider, Transport, RequestTrace) {
    let trace = RequestTrace::default();
    let mut provider = WsfJobJsonProvider::new();
    provider.set_core_ready(true);
    provider.set_warming(false);
    (
        provider,
        Transport {
            scripts: scripts.into(),
            trace: trace.clone(),
        },
        trace,
    )
}

/// Poll one pinned fixture future once without an async runtime.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// Return the fixed timeout supplied to every physical fixture request.
fn timeout() -> WsfJsonTimeout {
    WsfJsonTimeout::from_number(4_321.0)
}

/// Seed one removed-terminal route so success and failure can distinguish purge publication.
fn seed_removed_route(cache: &mut WsfRouteModelCache<String>) {
    let projection = WsfRouteProjection {
        details: WsfRouteDetails {
            abbreviation: "old".to_owned(),
            crossing_time: 1.0,
            description: "removed".to_owned(),
            route_id: "99".to_owned(),
        },
        static_data: "old-static".to_owned(),
    };
    cache.get_or_create(projection, vec!["19".to_owned(), "5".to_owned()]);
}

/// Prove four initial workers, completion-order cache mutation, refill, purge, and summary order.
#[test]
fn successful_refresh_uses_four_workers_and_publishes_only_after_all_complete() {
    let gates = (0..7)
        .map(|index| Rc::new(Cell::new(index == 0)))
        .collect::<Vec<_>>();
    let mut scripts = vec![Script::Response {
        body: b"mates".to_vec(),
        gate: gates[0].clone(),
        status: 200,
    }];
    // each route response retains an independent gate and body identity
    for (index, gate) in gates.iter().enumerate().skip(1) {
        scripts.push(Script::Response {
            body: format!("route-{index}").into_bytes(),
            gate: gate.clone(),
            status: 200,
        });
    }
    let (mut provider, mut transport, trace) = provider_fixture(scripts);
    let mut parser = Parser::default();
    parser.insert(
        b"mates",
        mates_document(&[(1, 2), (3, 4), (5, 6), (7, 8), (9, 10), (11, 12)]),
    );
    // route IDs are distinct so result order and physical completion order are observable
    for index in 1..=6 {
        parser.insert(
            format!("route-{index}").as_bytes(),
            route_document(100 + index as u32),
        );
    }
    let route_ids = Rc::new(RefCell::new(Vec::new()));
    let mut static_data = StaticData {
        route_ids: route_ids.clone(),
    };
    let mut route_dates = RouteDates::new([
        "2026-11-24",
        "2026-11-24",
        "2026-11-24",
        "2026-11-24",
        "2026-11-24",
        "2026-11-24",
    ]);
    let mut cache = WsfRouteModelCache::new();
    seed_removed_route(&mut cache);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
    let mut refresh = Box::pin(refresh_wsf_routes_async(
        &source,
        &mut cache,
        &mut static_data,
        &mut route_dates,
        "2026-11-24",
    ));

    assert!(poll_once(refresh.as_mut()).is_pending());
    assert_eq!(trace.borrow().len(), 5, "mates plus exactly four workers");
    assert_eq!(
        trace.borrow()[0],
        RequestRecord {
            accept: "application/json".to_owned(),
            method: "GET".to_owned(),
            timeout_ms: 4_321,
            url: "https://www.wsdot.wa.gov/ferries/api/schedule/rest/terminalsandmates/2026-11-24?apiaccesscode=fake%20key".to_owned(),
        }
    );
    assert_eq!(
        trace.borrow()[1].url,
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/1/2?apiaccesscode=fake%20key"
    );

    // worker two settles first and immediately claims the fifth source pair
    gates[3].set(true);
    assert!(poll_once(refresh.as_mut()).is_pending());
    assert_eq!(trace.borrow().len(), 6);
    assert_eq!(route_ids.borrow().as_slice(), ["103"]);
    assert_eq!(
        trace.borrow()[5].url,
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/9/10?apiaccesscode=fake%20key"
    );

    // the same worker refills again only after its fifth pair settles
    gates[5].set(true);
    assert!(poll_once(refresh.as_mut()).is_pending());
    assert_eq!(trace.borrow().len(), 7);
    gates[6].set(true);
    assert!(poll_once(refresh.as_mut()).is_pending());
    gates[1].set(true);
    assert!(poll_once(refresh.as_mut()).is_pending());
    gates[2].set(true);
    assert!(poll_once(refresh.as_mut()).is_pending());
    gates[4].set(true);
    let (fallbacks, summary) = match poll_once(refresh.as_mut()) {
        Poll::Ready(Ok(WsfRouteRefreshAsyncResult::Refreshed {
            fallbacks, summary, ..
        })) => (fallbacks, summary),
        _ => panic!("last worker must settle the successful refresh"),
    };
    assert!(fallbacks.is_empty());
    assert_eq!(summary.active_mates, 6);
    assert_eq!(summary.cached_routes, 6);
    assert_eq!(
        summary.updated_route_ids,
        ["101", "102", "103", "104", "105", "106"]
    );
    assert_eq!(
        route_ids.borrow().as_slice(),
        ["103", "105", "106", "101", "102", "104"]
    );
    drop(refresh);
    assert!(
        cache.get("99").is_none(),
        "success publishes removed-route purge"
    );
    assert_eq!(client.pending_requests(), 0);
    assert_eq!(
        route_dates.samples.borrow().as_slice(),
        [
            "2026-11-24",
            "2026-11-24",
            "2026-11-24",
            "2026-11-24",
            "2026-11-24",
            "2026-11-24",
        ]
    );
    let request_urls = trace
        .borrow()
        .iter()
        .map(|request| {
            request
                .url
                .split_once('?')
                .map_or_else(|| request.url.clone(), |(path, _)| path.to_owned())
        })
        .collect::<Vec<_>>();
    let completed_route_ids = route_ids.borrow().clone();
    let cached_terminal_ids = cache
        .ordered_handles()
        .into_iter()
        .map(|route| {
            let publication = route.publication();
            format!("{}:{}", route.id(), publication.terminal_ids.join(","))
        })
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"route-refresh-composition\",[{:?},{:?},{:?},{}]]",
        request_urls,
        completed_route_ids,
        cached_terminal_ids,
        cache.get("99").is_none()
    );
}

/// Prove the first invalid shape rejects the barrier while admitted workers drain without purge.
#[test]
fn invalid_pair_shape_drains_surviving_workers_without_purge_or_summary() {
    let gates = (0..6)
        .map(|index| Rc::new(Cell::new(index == 0)))
        .collect::<Vec<_>>();
    let mut scripts = vec![Script::Response {
        body: b"mates".to_vec(),
        gate: gates[0].clone(),
        status: 200,
    }];
    // five pairs prove a successful survivor still claims later shared work
    for (index, gate) in gates.iter().enumerate().skip(1) {
        scripts.push(Script::Response {
            body: format!("route-{index}").into_bytes(),
            gate: gate.clone(),
            status: 200,
        });
    }
    let (mut provider, mut transport, trace) = provider_fixture(scripts);
    provider.set_warming(true);
    let mut parser = Parser::default();
    parser.insert(
        b"mates",
        mates_document(&[(1, 2), (3, 4), (5, 6), (7, 8), (9, 10)]),
    );
    parser.insert(b"route-1", invalid_route_document());
    // every later physical response remains valid and must still mutate its cache entry
    for index in 2..=5 {
        parser.insert(
            format!("route-{index}").as_bytes(),
            route_document(200 + index as u32),
        );
    }
    let route_ids = Rc::new(RefCell::new(Vec::new()));
    let mut static_data = StaticData {
        route_ids: route_ids.clone(),
    };
    let mut route_dates = RouteDates::new([
        "2026-11-25",
        "2026-11-25",
        "2026-11-25",
        "2026-11-25",
        "2026-11-26",
    ]);
    let mut cache = WsfRouteModelCache::new();
    seed_removed_route(&mut cache);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
    let mut refresh = Box::pin(refresh_wsf_routes_async(
        &source,
        &mut cache,
        &mut static_data,
        &mut route_dates,
        "2026-11-24",
    ));

    assert!(poll_once(refresh.as_mut()).is_pending());
    assert_eq!(
        trace.borrow()[1].url,
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-25/1/2?apiaccesscode=fake%20key"
    );
    gates[1].set(true);
    let (error, mut drain) = match poll_once(refresh.as_mut()) {
        Poll::Ready(Err(WsfRouteRefreshAsyncRejection::Draining { error, drain })) => {
            (error, drain)
        }
        _ => panic!("Promise-all rejection must transfer the admitted survivors immediately"),
    };
    assert_eq!(
        trace.borrow().len(),
        5,
        "rejected worker claims no replacement"
    );
    assert!(matches!(
        error.source,
        WsfRouteRefreshAsyncFailure::InvalidShape {
            endpoint: WsfRouteRefreshRequestEndpoint::RouteDetails {
                ref departing_terminal_id,
                ref arriving_terminal_id,
                ..
            },
            ..
        } if departing_terminal_id == "1" && arriving_terminal_id == "2"
    ));
    assert_eq!(drain.pending_requests(), 3);
    drain.set_warming(false);
    assert!(!drain.provider_status().warming());
    drop(refresh);
    let mut drain = Box::pin(drain.settle());
    gates[2].set(true);
    assert!(poll_once(drain.as_mut()).is_pending());
    assert_eq!(
        trace.borrow().len(),
        6,
        "a surviving worker claims pair five"
    );
    assert_eq!(
        trace.borrow()[5].url,
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-26/9/10?apiaccesscode=fake%20key"
    );
    gates[3].set(true);
    assert!(poll_once(drain.as_mut()).is_pending());
    gates[4].set(true);
    assert!(poll_once(drain.as_mut()).is_pending());
    gates[5].set(true);
    let Poll::Ready(drain_result) = poll_once(drain.as_mut()) else {
        panic!("all retained workers have settled")
    };
    assert!(drain_result.additional_failures.is_empty());
    assert!(drain_result.fallbacks.is_empty());
    assert!(!drain_result.provider_status.warming());
    assert_eq!(route_ids.borrow().as_slice(), ["202", "203", "204", "205"]);
    drop(drain);
    assert!(cache.get("99").is_some(), "failure cannot publish purge");
    assert_eq!(cache.len(), 5, "four successful survivors remain applied");
    assert_eq!(client.pending_requests(), 0);
}

/// Prove unavailable mates maps to the source no-op with retained typed evidence.
#[test]
fn mates_timeout_returns_typed_fallback_without_starting_route_workers() {
    let gate = Rc::new(Cell::new(true));
    let (mut provider, mut transport, trace) = provider_fixture(vec![Script::Timeout { gate }]);
    let mut parser = Parser::default();
    let mut cache = WsfRouteModelCache::new();
    let route_ids = Rc::new(RefCell::new(Vec::new()));
    let mut static_data = StaticData {
        route_ids: route_ids.clone(),
    };
    let mut route_dates = RouteDates::new([]);
    let result = {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
        let mut refresh = Box::pin(refresh_wsf_routes_async(
            &source,
            &mut cache,
            &mut static_data,
            &mut route_dates,
            "2026-11-24",
        ));
        let Poll::Ready(result) = poll_once(refresh.as_mut()) else {
            panic!("ready timeout fixture settles")
        };
        let Ok(result) = result else {
            panic!("source unavailability uses endpoint fallback")
        };
        result
    };
    let WsfRouteRefreshAsyncResult::SkippedNoMates {
        fallback: Some(fallback),
        provider_status,
    } = result
    else {
        panic!("mates fallback is absent")
    };
    assert!(provider_status.offline());
    assert!(matches!(
        fallback.failure,
        WsfJobJsonAsyncSourceFailure::Header(_)
    ));
    assert_eq!(trace.borrow().len(), 1);
    assert!(route_ids.borrow().is_empty());
    assert!(cache.ordered_handles().is_empty());
}

/// Prove all retired pairs complete successfully without a route-details request or hang.
#[test]
fn retired_only_mates_purge_and_summarize_without_starting_workers() {
    let gate = Rc::new(Cell::new(true));
    let (mut provider, mut transport, trace) = provider_fixture(vec![Script::Response {
        body: b"mates".to_vec(),
        gate,
        status: 200,
    }]);
    let mut parser = Parser::default();
    parser.insert(b"mates", mates_document(&[(19, 5), (6, 19)]));
    let mut cache = WsfRouteModelCache::new();
    seed_removed_route(&mut cache);
    let route_ids = Rc::new(RefCell::new(Vec::new()));
    let mut static_data = StaticData {
        route_ids: route_ids.clone(),
    };
    let mut route_dates = RouteDates::new([]);
    let result = {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
        let mut refresh = Box::pin(refresh_wsf_routes_async(
            &source,
            &mut cache,
            &mut static_data,
            &mut route_dates,
            "2026-11-24",
        ));
        let Poll::Ready(result) = poll_once(refresh.as_mut()) else {
            panic!("retired-only pool has no pending workers")
        };
        let Ok(result) = result else {
            panic!("retired-only response succeeds")
        };
        result
    };
    let WsfRouteRefreshAsyncResult::Refreshed { summary, .. } = result else {
        panic!("present mates produce a refresh summary")
    };
    assert_eq!(summary.active_mates, 0);
    assert_eq!(summary.cached_routes, 0);
    assert!(summary.updated_route_ids.is_empty());
    assert_eq!(trace.borrow().len(), 1);
    assert!(route_ids.borrow().is_empty());
    assert!(cache.get("99").is_none());
}

/// Prove endpoint validation rejects path-changing input before physical request admission.
#[test]
fn invalid_date_is_local_and_leaves_provider_and_transport_untouched() {
    let (mut provider, mut transport, trace) = provider_fixture(Vec::new());
    let mut parser = Parser::default();
    parser.insert(b"unused", null_document());
    let mut cache = WsfRouteModelCache::new();
    let route_ids = Rc::new(RefCell::new(Vec::new()));
    let mut static_data = StaticData {
        route_ids: route_ids.clone(),
    };
    let mut route_dates = RouteDates::new([]);
    let result = {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
        let mut refresh = Box::pin(refresh_wsf_routes_async(
            &source,
            &mut cache,
            &mut static_data,
            &mut route_dates,
            "2026/11/24",
        ));
        let Poll::Ready(result) = poll_once(refresh.as_mut()) else {
            panic!("local validation is synchronous")
        };
        let Err(WsfRouteRefreshAsyncRejection::Terminal { error, .. }) = result else {
            panic!("noncanonical date is locally rejected")
        };
        error
    };
    assert!(matches!(
        result.source,
        WsfRouteRefreshAsyncFailure::Local {
            endpoint: WsfRouteRefreshRequestEndpoint::TerminalsAndMates { .. },
            source,
        } if matches!(*source, WsfRouteRefreshLocalFailure::Start(_))
    ));
    assert!(trace.borrow().is_empty());
    assert_eq!(provider.pending_requests(), 0);
    assert!(!provider.status().offline());
}

struct RouteAdmissionGate(Cell<bool>);

impl super::super::wsf_job_json_async_provider::WsfJobJsonRequestAdmission for RouteAdmissionGate {
    /// Admit each physical route request only while the fixture operation remains open.
    fn admit_request(
        &self,
        _endpoint: &WsfJobJsonEndpoint,
    ) -> Result<(), super::super::wsf_job_json_async_provider::WsfJobJsonAdmissionError> {
        // admitted workers may settle after this gate closes, but no replacement may start
        if self.0.get() {
            Ok(())
        } else {
            Err(super::super::wsf_job_json_async_provider::WsfJobJsonAdmissionError::OperationClosed)
        }
    }
}

/// A closed operation prevents physical replacement requests while surviving receipts drain.
#[test]
fn authority_loss_rejects_route_refill_without_discarding_workers() {
    let gates = (0..5)
        .map(|index| Rc::new(Cell::new(index == 0)))
        .collect::<Vec<_>>();
    let mut scripts = vec![Script::Response {
        body: b"mates".to_vec(),
        gate: gates[0].clone(),
        status: 200,
    }];
    // only the first four pair responses exist; any unauthorized fifth start would fail the fixture
    for (index, gate) in gates.iter().enumerate().skip(1) {
        scripts.push(Script::Response {
            body: format!("route-{index}").into_bytes(),
            gate: gate.clone(),
            status: 200,
        });
    }
    let (mut provider, mut transport, trace) = provider_fixture(scripts);
    let mut parser = Parser::default();
    parser.insert(
        b"mates",
        mates_document(&[(1, 2), (3, 4), (5, 6), (7, 8), (9, 10)]),
    );
    // retain independent decoded results for each already-admitted pair
    for index in 1..=4 {
        parser.insert(
            format!("route-{index}").as_bytes(),
            route_document(300 + index),
        );
    }
    let gate = RouteAdmissionGate(Cell::new(true));
    let client =
        WsfJobJsonAsyncClient::new_admitted(&mut provider, &mut transport, &mut parser, &gate);
    let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
    let mut cache = WsfRouteModelCache::new();
    seed_removed_route(&mut cache);
    let route_ids = Rc::new(RefCell::new(Vec::new()));
    let mut static_data = StaticData { route_ids };
    let mut route_dates = RouteDates::new(["2026-11-24"; 5]);
    let mut refresh = Box::pin(refresh_wsf_routes_async(
        &source,
        &mut cache,
        &mut static_data,
        &mut route_dates,
        "2026-11-24",
    ));
    assert!(poll_once(refresh.as_mut()).is_pending());
    assert_eq!(client.pending_requests(), 4);
    gate.0.set(false);
    gates[1].set(true);
    let (error, drain) = match poll_once(refresh.as_mut()) {
        Poll::Ready(Err(WsfRouteRefreshAsyncRejection::Draining { error, drain })) => {
            (error, drain)
        }
        _ => panic!("closed gate must reject the replacement and retain other workers"),
    };
    assert!(
        matches!(error.source,WsfRouteRefreshAsyncFailure::Local { source, .. } if matches!(*source,WsfRouteRefreshLocalFailure::Admission { source: super::super::wsf_job_json_async_provider::WsfJobJsonAdmissionError::OperationClosed, .. }))
    );
    assert_eq!(drain.pending_requests(), 3);
    assert_eq!(trace.borrow().len(), 5);
    drop(refresh);
    let mut drain = Box::pin(drain.settle());
    for gate in gates.iter().skip(2) {
        gate.set(true);
    }
    let result = match poll_once(drain.as_mut()) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("all admitted responses settled"),
    };
    assert!(result.additional_failures.is_empty());
    drop(drain);
    assert_eq!(client.pending_requests(), 0);
    assert_eq!(trace.borrow().len(), 5);
    assert_eq!(cache.len(), 5);
    assert!(cache.get("99").is_some());
}

/// A settled final-worker rejection retains every earlier source fallback without purging.
#[test]
fn final_route_worker_failure_retains_earlier_typed_fallback() {
    let ready = Rc::new(Cell::new(true));
    let final_gate = Rc::new(Cell::new(false));
    let (mut provider, mut transport, trace) = provider_fixture(vec![
        Script::Response {
            body: b"mates".to_vec(),
            gate: ready.clone(),
            status: 200,
        },
        Script::Timeout { gate: ready },
        Script::Response {
            body: b"invalid".to_vec(),
            gate: final_gate.clone(),
            status: 200,
        },
    ]);
    let mut parser = Parser::default();
    parser.insert(b"mates", mates_document(&[(1, 2), (3, 4)]));
    parser.insert(b"invalid", invalid_route_document());
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
    let mut cache = WsfRouteModelCache::new();
    seed_removed_route(&mut cache);
    let mut static_data = StaticData {
        route_ids: Rc::new(RefCell::new(Vec::new())),
    };
    let mut dates = RouteDates::new(["2026-11-24"; 2]);
    let mut refresh = Box::pin(refresh_wsf_routes_async(
        &source,
        &mut cache,
        &mut static_data,
        &mut dates,
        "2026-11-24",
    ));
    assert!(poll_once(refresh.as_mut()).is_pending());
    assert_eq!(client.pending_requests(), 1);
    final_gate.set(true);
    let (error, fallbacks) = match poll_once(refresh.as_mut()) {
        Poll::Ready(Err(WsfRouteRefreshAsyncRejection::Terminal { error, fallbacks })) => {
            (error, fallbacks)
        }
        _ => panic!("last worker rejection must retain completed fallback evidence"),
    };
    assert!(matches!(
        error.source,
        WsfRouteRefreshAsyncFailure::InvalidShape { .. }
    ));
    assert_eq!(fallbacks.len(), 1);
    assert!(
        matches!(&fallbacks[0].endpoint,WsfRouteRefreshRequestEndpoint::RouteDetails{departing_terminal_id,arriving_terminal_id,..} if departing_terminal_id=="1" && arriving_terminal_id=="2")
    );
    assert!(matches!(
        fallbacks[0].failure,
        WsfJobJsonAsyncSourceFailure::Header(_)
    ));
    drop(refresh);
    assert_eq!(client.pending_requests(), 0);
    assert_eq!(trace.borrow().len(), 3);
    assert!(cache.get("99").is_some());
}

/// Daily inferred fields survive an actual provider-pair refresh with a partial static object.
#[test]
fn provider_refresh_preserves_daily_capacity_publication() {
    use super::super::wsf_route_static_authority::{
        WsfRouteStaticAuthority, WsfRouteStaticMetadata,
    };

    let ready_gate = Rc::new(Cell::new(true));
    let (mut provider, mut transport, _) = provider_fixture(vec![
        Script::Response {
            body: b"mates".to_vec(),
            gate: ready_gate.clone(),
            status: 200,
        },
        Script::Response {
            body: b"route".to_vec(),
            gate: ready_gate,
            status: 200,
        },
    ]);
    let mut parser = Parser::default();
    parser.insert(b"mates", mates_document(&[(14, 5)]));
    parser.insert(b"route", route_document(7));
    let mut authority = WsfRouteStaticAuthority;
    let mut cache = WsfRouteModelCache::new();
    let route = cache
        .get_or_create(
            WsfRouteProjection {
                details: WsfRouteDetails {
                    route_id: "7".into(),
                    abbreviation: "old".into(),
                    crossing_time: 20.0,
                    description: "old".into(),
                },
                static_data: authority.static_route_data("7"),
            },
            vec!["14".into(), "5".into()],
        )
        .route;
    let original = route.publication();
    let inferred = WsfRouteStaticMetadata {
        normal_vehicle_capacity: Some(120.5),
        normal_vehicle_max_capacity: Some(140.0),
        ..original.projection.static_data
    };
    cache.update_static_data(&route, inferred);
    cache.save(&route);
    let before_refresh = route.publication();
    assert!(Rc::ptr_eq(
        &original.terminal_ids,
        &before_refresh.terminal_ids
    ));
    assert_eq!(
        original.projection.static_data.normal_vehicle_capacity,
        None
    );
    let mut dates = RouteDates::new(["2026-11-24"]);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfRouteRefreshProvider::new(&client, "fake key", timeout());
    {
        let mut refresh = Box::pin(refresh_wsf_routes_async(
            &source,
            &mut cache,
            &mut authority,
            &mut dates,
            "2026-11-24",
        ));
        assert!(matches!(
            poll_once(refresh.as_mut()),
            Poll::Ready(Ok(WsfRouteRefreshAsyncResult::Refreshed { .. }))
        ));
    }
    let after_refresh = cache.get("7").unwrap();
    assert!(after_refresh.same_object(&route));
    let after = after_refresh.publication();
    assert_eq!(
        after.projection.static_data.normal_vehicle_capacity,
        Some(120.5)
    );
    assert_eq!(
        after.projection.static_data.normal_vehicle_max_capacity,
        Some(140.0)
    );
    assert_eq!(after.terminal_ids.as_ref(), ["14", "5"]);
    assert_ne!(
        after.projection.details.abbreviation,
        before_refresh.projection.details.abbreviation
    );
    assert_eq!(before_refresh.projection.details.abbreviation, "old");
}
