use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    future::{Future, Ready, ready},
    pin::Pin,
    rc::Rc,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    jobs::{
        wsf_job_json_async_provider::{WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncHeaderDelivery},
        wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonParser, WsfJobJsonProvider},
        wsf_json_provider::WsfJsonRequest,
        wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection},
        wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    },
    persistence::normal_route_vessel_sql::{
        NORMAL_VESSEL_CREATE_SQL, NormalRouteVesselSqlRow, NormalVesselBind, NormalVesselUpdate,
        NormalVesselWriteRole,
    },
};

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
    /// Store one decoded fixture node.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }

    /// Store one decoded null.
    fn null(&mut self) -> Node {
        self.push(Value::Null)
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
                .map(|(name, node)| (name.to_owned(), node))
                .collect(),
        ))
    }
}

impl Json for Fixture {
    type Node = Node;

    /// Expose one decoded fixture kind.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Null => Kind::Null,
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Read one own object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Object(fields) => fields.get(name).copied(),
            _ => None,
        }
    }

    /// Return one dense array length.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node.0] {
            Value::Array(values) => Some(values.len()),
            _ => None,
        }
    }

    /// Read one dense array item.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Parser {
    documents: HashMap<Vec<u8>, Result<(Fixture, Node), &'static str>>,
}

impl Parser {
    /// Associate one body label with its decoded document.
    fn insert(&mut self, body: &[u8], document: (Fixture, Node)) {
        self.documents.insert(body.to_vec(), Ok(document));
    }
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Decode by inert body label so worker completion order cannot swap documents.
    fn decode<'body>(
        &mut self,
        bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        let (json, root) = self
            .documents
            .remove(bytes)
            .expect("one document per physical body")?;
        Ok(WsfJobJsonDocument::new(json, root))
    }
}

enum Script {
    Response { body: Vec<u8>, gate: Rc<Cell<bool>> },
}

struct RequestFuture {
    body: Option<Vec<u8>>,
    gate: Rc<Cell<bool>>,
}

impl Future for RequestFuture {
    type Output = WsfJobJsonAsyncHeaderDelivery<
        &'static str,
        Ready<WsfJobJsonAsyncBodyDelivery<&'static str>>,
    >;

    /// Retain receipt custody until the selected worker gate opens.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // a closed fixture gate leaves the worker independently pending
        if !self.gate.get() {
            return Poll::Pending;
        }
        Poll::Ready(WsfJobJsonAsyncHeaderDelivery::Response {
            status: 200,
            body: ready(WsfJobJsonAsyncBodyDelivery::Bytes(
                self.body.take().expect("one response body"),
            )),
        })
    }
}

struct Transport {
    scripts: VecDeque<Script>,
    urls: Rc<RefCell<Vec<String>>>,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture = Ready<WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture = RequestFuture;

    /// Capture the physical URL and return its independently gated response.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        self.urls.borrow_mut().push(request.url().to_owned());
        let Script::Response { body, gate } = self.scripts.pop_front().expect("request script");
        Ok(RequestFuture {
            body: Some(body),
            gate,
        })
    }
}

#[derive(Default)]
struct Sql {
    created: Vec<Vec<NormalVesselBind>>,
    deletes: usize,
    fail_execute: bool,
}

impl NormalRouteVesselSqlTransport for Sql {
    type Error = &'static str;
    type UpdateReceipt = Ready<Result<(), Self::Error>>;

    /// Capture deletes and creates without opening a database connection.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [NormalVesselBind],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        // create binds prove the complete inferred assignment reached the accepted adapter
        if sql == NORMAL_VESSEL_CREATE_SQL {
            self.created.push(binds.to_vec());
        } else {
            self.deletes += 1;
        }
        ready(if self.fail_execute {
            Err("sql-execute")
        } else {
            Ok(())
        })
    }

    /// Return real absence so the accepted adapter takes its create path.
    fn find<'a>(
        &'a mut self,
        _sql: &'static str,
        _route_id: &'a str,
        _vessel_id: &'a str,
    ) -> impl Future<Output = Result<Option<NormalRouteVesselSqlRow>, Self::Error>> + Send + 'a
    {
        ready(Ok(None))
    }

    /// Return one deterministic installed model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        1_800_000_000_000
    }

    /// Return an inert owned receipt for an unreachable existing-row branch.
    fn issue_update(
        &mut self,
        _role: NormalVesselWriteRole,
        _statement: Arc<NormalVesselUpdate>,
    ) -> Self::UpdateReceipt {
        ready(Ok(()))
    }
}

struct Authority;

impl WsfNormalRouteDailyAuthority for Authority {
    /// Emit the fixed 28-day source window.
    fn sample_date(&mut self, offset_days: usize) -> String {
        format!("2026-12-{:02}", offset_days + 1)
    }

    /// Return the source-compatible rounded epoch second.
    fn calculated_at_seconds(&mut self) -> i64 {
        1_800_000_000
    }

    /// Use deterministic byte ordering for this ASCII-only fixture.
    fn compare_vessel_names(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
}

/// Build one terminals-and-mates response in source order.
fn mates_document(pairs: &[(u32, u32)]) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let mut rows = Vec::new();
    // each physical mate retains its directed terminal order
    for (departing, arriving) in pairs {
        let departing = json.number(f64::from(*departing));
        let arriving = json.number(f64::from(*arriving));
        rows.push(json.object(vec![
            ("DepartingTerminalID", departing),
            ("ArrivingTerminalID", arriving),
        ]));
    }
    let root = json.array(rows);
    (json, root)
}

/// Build one first-route details response.
fn route_document(route_id: f64) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let route_id = json.number(route_id);
    let row = json.object(vec![("RouteID", route_id)]);
    let root = json.array(vec![row]);
    (json, root)
}

/// Build route discovery data whose unused full-route fields are deliberately malformed.
fn route_document_with_malformed_unused(route_id: f64) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let route_id = json.number(route_id);
    let malformed_abbreviation = json.object(Vec::new());
    let malformed_description = json.array(Vec::new());
    let malformed_crossing = json.string("not-a-number");
    let row = json.object(vec![
        ("RouteID", route_id),
        ("RouteAbbrev", malformed_abbreviation),
        ("Description", malformed_description),
        ("CrossingTime", malformed_crossing),
    ]);
    let root = json.array(vec![row]);
    (json, root)
}

/// Build one normal-route schedule with route membership and vessel identity.
fn schedule_document(route_id: f64, vessel_id: f64, position: f64) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let unmatched_route = json.number(route_id + 0.5);
    let unmatched_routes = json.array(vec![unmatched_route]);
    let malformed_id = json.object(Vec::new());
    // unused fields remain ignored even when the provider returns an explicit null
    let malformed_name = json.null();
    let malformed_position = json.object(Vec::new());
    let ignored = json.object(vec![
        ("Routes", unmatched_routes),
        ("VesselID", malformed_id),
        ("VesselName", malformed_name),
        ("VesselPositionNum", malformed_position),
    ]);
    let route = json.number(route_id);
    let routes = json.array(vec![route]);
    let vessel = json.number(vessel_id);
    let name = json.string("Puyallup");
    let position = json.number(position);
    let sailing = json.object(vec![
        ("Routes", routes),
        ("VesselID", vessel),
        ("VesselName", name),
        ("VesselPositionNum", position),
    ]);
    let times = json.array(vec![ignored, sailing]);
    let combo = json.object(vec![("Times", times)]);
    let combos = json.array(vec![combo]);
    let root = json.object(vec![("TerminalCombos", combos)]);
    (json, root)
}

/// Build one syntax-valid invalid route document.
fn invalid_route_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.string("invalid-route-array");
    (json, root)
}

/// Build one ready response script.
fn response(body: impl Into<Vec<u8>>) -> Script {
    Script::Response {
        body: body.into(),
        gate: Rc::new(Cell::new(true)),
    }
}

/// Poll a future to completion without a runtime or I/O reactor.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // every fixture future is ready once its explicit gate opens
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Return the fixed timeout supplied to all physical fixture requests.
fn timeout() -> WsfJsonTimeout {
    WsfJsonTimeout::from_number(4_321.0)
}

/// Prove discovery, typed route filtering, 28-day observation order and SQL handoff.
#[test]
fn actual_graph_discovers_observes_and_persists_one_normal_assignment() {
    let mut scripts = vec![response(b"mates".to_vec()), response(b"route".to_vec())];
    let mut parser = Parser::default();
    parser.insert(b"mates", mates_document(&[(3, 4)]));
    parser.insert(b"route", route_document(6.0));
    // each sample date retains a unique provider body and result index
    for index in 0..NORMAL_ROUTE_SAMPLE_DAYS {
        let body = format!("schedule-{index}");
        scripts.push(response(body.as_bytes().to_vec()));
        parser.insert(body.as_bytes(), schedule_document(6.0, 25.5, 1.5));
    }
    let urls = Rc::new(RefCell::new(Vec::new()));
    let mut transport = Transport {
        scripts: scripts.into(),
        urls: urls.clone(),
    };
    let mut provider = WsfJobJsonProvider::new();
    provider.set_core_ready(true);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfNormalRouteDailyProvider::new(&client, "fixture-key", timeout());
    let mut routes = WsfRouteModelCache::new();
    let vessels = WsfVesselModelCache::new();
    let mut sql = Sql::default();
    let mut authority = Authority;
    let result = block_on(refresh_wsf_normal_route_daily_actual(
        &source,
        &mut routes,
        &vessels,
        &mut sql,
        &mut authority,
    ));
    let Ok(result) = result else {
        panic!("ready actual graph must succeed")
    };
    assert_eq!(result.summary.routes_discovered, 1);
    assert_eq!(result.summary.processed_routes, 1);
    assert_eq!(result.summary.normal_assignments, 1);
    assert!(result.fallbacks.is_empty());
    assert_eq!(sql.deletes, 1);
    assert_eq!(sql.created.len(), 1);
    assert!(matches!(sql.created[0][3], NormalVesselBind::Boolean(true)));
    assert!(matches!(
        &sql.created[0][1],
        NormalVesselBind::Text(vessel_id) if vessel_id == "25.5"
    ));
    assert!(matches!(
        &sql.created[0][9],
        NormalVesselBind::JsonPositions(positions) if positions == &[1.5]
    ));
    assert_eq!(urls.borrow().len(), 30);
    assert!(urls.borrow()[2].contains("/schedule/2026-12-01/3/4"));
    assert_eq!(client.pending_requests(), 0);
}

/// Prove first rejection returns immediately while surviving workers refill and drain.
#[test]
fn first_route_rejection_retains_four_survivors_and_the_unclaimed_tail() {
    let survivor_gates = (0..4)
        .map(|_| Rc::new(Cell::new(false)))
        .collect::<Vec<_>>();
    let tail_gate = Rc::new(Cell::new(false));
    let mut scripts = vec![response(b"mates".to_vec()), response(b"bad-route".to_vec())];
    // four siblings are already admitted when worker zero rejects
    for (index, gate) in survivor_gates.iter().enumerate() {
        scripts.push(Script::Response {
            body: format!("route-{index}").into_bytes(),
            gate: gate.clone(),
        });
    }
    scripts.push(Script::Response {
        body: b"route-tail".to_vec(),
        gate: tail_gate.clone(),
    });
    let mut parser = Parser::default();
    parser.insert(
        b"mates",
        mates_document(&[(1, 2), (3, 4), (5, 6), (7, 8), (9, 10), (11, 12)]),
    );
    parser.insert(b"bad-route", invalid_route_document());
    // every survivor projects a valid route before claiming replacement work
    for index in 0..4 {
        parser.insert(
            format!("route-{index}").as_bytes(),
            route_document_with_malformed_unused(20.0 + index as f64),
        );
    }
    parser.insert(b"route-tail", route_document_with_malformed_unused(30.0));
    let urls = Rc::new(RefCell::new(Vec::new()));
    let mut transport = Transport {
        scripts: scripts.into(),
        urls: urls.clone(),
    };
    let mut provider = WsfJobJsonProvider::new();
    provider.set_core_ready(true);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfNormalRouteDailyProvider::new(&client, "fixture-key", timeout());
    let mut routes = WsfRouteModelCache::new();
    let vessels = WsfVesselModelCache::new();
    let mut sql = Sql::default();
    let mut authority = Authority;
    let rejection = match block_on(refresh_wsf_normal_route_daily_actual(
        &source,
        &mut routes,
        &vessels,
        &mut sql,
        &mut authority,
    )) {
        Ok(_) => panic!("invalid first route must reject"),
        Err(rejection) => rejection,
    };
    let WsfNormalRouteDailyRejection::Draining { drain, .. } = rejection else {
        panic!("four admitted siblings require explicit drain custody")
    };
    assert_eq!(urls.borrow().len(), 6);
    assert_eq!(client.pending_requests(), 4);
    // opening survivors lets one refill the sixth unclaimed source item
    for gate in &survivor_gates {
        gate.set(true);
    }
    tail_gate.set(true);
    let drained = block_on(drain.settle());
    assert!(drained.additional_failures.is_empty());
    assert_eq!(urls.borrow().len(), 7);
    assert_eq!(client.pending_requests(), 0);
}

/// Prove the actual route publication remains visible when the later SQL delete rejects.
#[test]
fn route_capacity_publication_precedes_rejecting_sql_persistence() {
    let mut scripts = vec![response(b"mates".to_vec()), response(b"route".to_vec())];
    let mut parser = Parser::default();
    parser.insert(b"mates", mates_document(&[(3, 4)]));
    parser.insert(b"route", route_document(6.0));
    // every sampled day makes the one cached vessel normal before persistence begins
    for index in 0..NORMAL_ROUTE_SAMPLE_DAYS {
        let body = format!("schedule-fail-{index}");
        scripts.push(response(body.as_bytes().to_vec()));
        parser.insert(body.as_bytes(), schedule_document(6.0, 25.0, 1.5));
    }
    let mut transport = Transport {
        scripts: scripts.into(),
        urls: Rc::default(),
    };
    let mut provider = WsfJobJsonProvider::new();
    provider.set_core_ready(true);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let source = WsfNormalRouteDailyProvider::new(&client, "fixture-key", timeout());
    let mut routes = WsfRouteModelCache::new();
    let route = routes.get_or_create(
        WsfRouteProjection {
            details: WsfRouteDetails {
                abbreviation: "fixture".to_owned(),
                crossing_time: 35.0,
                description: "fixture route".to_owned(),
                route_id: "6".to_owned(),
            },
            static_data: WsfRouteStaticMetadata::default(),
        },
        vec!["3".to_owned(), "4".to_owned()],
    );
    let mut vessels = WsfVesselModelCache::new();
    vessels
        .get_or_create_metadata(vessel_metadata("25", 144.0))
        .expect("normal vessel");
    let mut sql = Sql {
        fail_execute: true,
        ..Sql::default()
    };
    let mut authority = Authority;
    let rejection = match block_on(refresh_wsf_normal_route_daily_actual(
        &source,
        &mut routes,
        &vessels,
        &mut sql,
        &mut authority,
    )) {
        Ok(_) => panic!("rejecting SQL must stop the actual source owner"),
        Err(rejection) => rejection,
    };
    assert!(matches!(
        rejection,
        WsfNormalRouteDailyRejection::Terminal {
            error: WsfNormalRouteDailyError {
                source: WsfNormalRouteDailyFailure::Sql(NormalVesselSqlError::Delete(
                    "sql-execute"
                )),
                ..
            },
            ..
        }
    ));
    let published = route.route.publication();
    assert_eq!(
        published.projection.static_data.normal_vehicle_capacity,
        Some(144.0)
    );
    assert_eq!(
        published.projection.static_data.normal_vehicle_max_capacity,
        Some(144.0)
    );
    assert_eq!(sql.deletes, 1);
    assert!(sql.created.is_empty());
}

/// Build complete metadata while varying only source vehicle capacity.
fn vessel_metadata(id: &str, capacity: f64) -> VesselMetadataRecord {
    VesselMetadataRecord {
        abbreviation: id.to_owned(),
        beam: "78 feet".to_owned(),
        class_id: "6".to_owned(),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wifi: true,
        horsepower: WsfVesselMetadataNumber::Value(5_000.0),
        id: id.to_owned(),
        in_maintenance: false,
        in_service: true,
        info_ada: None,
        is_ada_accessible: true,
        length: "300 feet".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Value(15.0),
        name: id.to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Value(1_200.0),
        speed: WsfVesselMetadataNumber::Value(18.0),
        tall_vehicle_capacity: WsfVesselMetadataNumber::Value(30.0),
        vessel_watch_url: String::new(),
        vehicle_capacity: capacity,
        weight: WsfVesselMetadataNumber::Value(2_500.0),
        year_built: WsfVesselMetadataNumber::Value(1998.0),
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// Build only assignment fields consumed by cache capacity publication.
fn assignment(vessel_id: &str) -> NormalRouteVesselAssignment {
    NormalRouteVesselAssignment {
        calculated_at: 0,
        days_observed: 28,
        inference_notes: String::new(),
        is_normal: true,
        observed_dates: Vec::new(),
        positions: Vec::new(),
        route_id: "6".to_owned(),
        sailings_observed: 28,
        sample_days: 28,
        sample_end_date: "2026-12-28".to_owned(),
        sample_start_date: "2026-12-01".to_owned(),
        vessel_id: vessel_id.to_owned(),
        vessel_name: vessel_id.to_owned(),
    }
}

/// Prove actual cache publication preserves other static fields and explicitly clears capacity.
#[test]
fn capacity_publication_uses_retained_route_identity_and_repaired_static_update() {
    let mut routes = WsfRouteModelCache::new();
    let route = routes.get_or_create(
        WsfRouteProjection {
            details: WsfRouteDetails {
                abbreviation: "fixture".to_owned(),
                crossing_time: 35.0,
                description: "fixture route".to_owned(),
                route_id: "6".to_owned(),
            },
            static_data: WsfRouteStaticMetadata {
                average_vehicle_capacity: Some(99.0),
                normal_vehicle_capacity: Some(1.0),
                normal_vehicle_max_capacity: Some(2.0),
                ..WsfRouteStaticMetadata::default()
            },
        },
        vec!["3".to_owned(), "4".to_owned()],
    );
    let mut vessels = WsfVesselModelCache::new();
    vessels
        .get_or_create_metadata(vessel_metadata("25", 120.0))
        .expect("first vessel");
    vessels
        .get_or_create_metadata(vessel_metadata("26", 141.0))
        .expect("second vessel");
    publish_normal_capacity(
        &mut routes,
        &vessels,
        "6",
        &[assignment("25"), assignment("26")],
    );
    let published = route.route.publication();
    assert_eq!(
        published.projection.static_data.average_vehicle_capacity,
        Some(99.0)
    );
    assert_eq!(
        published.projection.static_data.normal_vehicle_capacity,
        Some(130.5)
    );
    assert_eq!(
        published.projection.static_data.normal_vehicle_max_capacity,
        Some(141.0)
    );
    assert_eq!(published.terminal_ids.as_ref(), ["3", "4"]);
    publish_normal_capacity(&mut routes, &vessels, "6", &[]);
    let cleared = route.route.publication();
    assert_eq!(cleared.projection.static_data.normal_vehicle_capacity, None);
    assert_eq!(
        cleared.projection.static_data.normal_vehicle_max_capacity,
        None
    );
}
