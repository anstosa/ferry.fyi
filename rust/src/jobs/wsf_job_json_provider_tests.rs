//! Exercise the endpoint-bound WSF JSON composition over the accepted provider actor.

#![forbid(unsafe_code)]

use crate::wsf_camera_refresh::{
    CameraRefreshRecord, ConfiguredCameraRecord, WsfCameraRefreshEffects, WsfCameraRefreshResult,
    WsfCamerasResponse, refresh_wsf_cameras,
};
use crate::wsf_job_json_provider::{
    WsfJobJsonBodyReceipt, WsfJobJsonCompletion, WsfJobJsonDocument, WsfJobJsonEndpoint,
    WsfJobJsonEndpointField, WsfJobJsonHeaderOutcome, WsfJobJsonLocalStartFailure,
    WsfJobJsonOutcome, WsfJobJsonParser, WsfJobJsonProvider, WsfJobJsonReceipt,
    WsfJobJsonStartOutcome, WsfJobJsonTransport, WsfJobJsonTransportRejection, WsfJobJsonValue,
};
use crate::wsf_json_provider::{
    WsfJsonBodyDelivery, WsfJsonDelivery, WsfJsonDeliveryError, WsfJsonFailure, WsfJsonRequest,
    WsfJsonStartError, WsfJsonTimeout,
};
use js_json_text::{Json, Kind};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Node(usize);

enum Value {
    Null,
    Bool(bool),
    String(String),
    Array(Vec<Node>),
    Object(HashMap<String, Node>),
}

#[derive(Default)]
struct Fixture {
    values: Vec<Value>,
}

impl Fixture {
    /// Store one decoded fixture value.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }

    /// Store an explicit JSON null.
    fn null(&mut self) -> Node {
        self.push(Value::Null)
    }

    /// Store one decoded boolean.
    fn bool(&mut self, value: bool) -> Node {
        self.push(Value::Bool(value))
    }

    /// Store one decoded string.
    fn string(&mut self, value: &str) -> Node {
        self.push(Value::String(value.to_owned()))
    }

    /// Store one dense provider array.
    fn array(&mut self, values: Vec<Node>) -> Node {
        self.push(Value::Array(values))
    }

    /// Store one own-field-only provider object.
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

    /// Expose one decoded JSON kind.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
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

    /// Return only dense array lengths.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node.0] {
            Value::Array(values) => Some(values.len()),
            _ => None,
        }
    }

    /// Read one dense array element.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RequestRecord {
    accept: String,
    logged_url: String,
    method: String,
    timeout_ms: u32,
    url: String,
}

#[derive(Default)]
struct Transport {
    fail: bool,
    receipts: Vec<WsfJobJsonReceipt>,
    requests: Vec<RequestRecord>,
}

impl Transport {
    /// Remove the oldest physical provider receipt.
    fn take_receipt(&mut self) -> WsfJobJsonReceipt {
        self.receipts.remove(0)
    }

    /// Remove one physical receipt to drive deliberately out-of-order delivery.
    fn take_receipt_at(&mut self, index: usize) -> WsfJobJsonReceipt {
        self.receipts.remove(index)
    }
}

impl WsfJobJsonTransport for Transport {
    type Error = &'static str;

    /// Capture exact request metadata without network activity.
    fn start_wsf_job_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJobJsonReceipt,
    ) -> Result<(), WsfJobJsonTransportRejection<Self::Error>> {
        self.requests.push(RequestRecord {
            accept: request.accept().into(),
            logged_url: request.logged_url().into(),
            method: request.method().into(),
            timeout_ms: request.timeout().delay_ms(),
            url: request.url().into(),
        });
        // a selected refusal transfers no receipt custody
        if self.fail {
            return Err(WsfJobJsonTransportRejection::new("refused", receipt));
        }
        self.receipts.push(receipt);
        Ok(())
    }
}

/// Build the stable timeout supplied to every composed request fixture.
fn timeout() -> WsfJsonTimeout {
    WsfJsonTimeout::from_number(4_321.0)
}

/// Require physical custody rather than the definite-refusal fallback.
fn start_accepted(
    provider: &mut WsfJobJsonProvider,
    transport: &mut Transport,
    endpoint: WsfJobJsonEndpoint,
    access_code: &str,
) -> crate::wsf_json_provider::WsfJsonRequestStarted {
    match provider
        .start(transport, endpoint, access_code, timeout())
        .expect("valid endpoint")
    {
        WsfJobJsonStartOutcome::Started(started) => started,
        WsfJobJsonStartOutcome::Unavailable(_) => panic!("fixture transport accepts"),
    }
}

#[derive(Default)]
struct Parser {
    calls: Vec<Vec<u8>>,
    documents: VecDeque<Result<(Fixture, Node), &'static str>>,
}

impl Parser {
    /// Queue one syntax-valid decoded document.
    fn push(&mut self, json: Fixture, root: Node) {
        self.documents.push_back(Ok((json, root)));
    }

    /// Queue one syntax failure without a decoded view.
    fn push_syntax_failure(&mut self) {
        self.documents.push_back(Err("syntax"));
    }
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Return one scripted borrowed-parser result and record exact source bytes.
    fn decode<'body>(
        &mut self,
        bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        self.calls.push(bytes.to_vec());
        let (json, root) = self.documents.pop_front().expect("parser document")?;
        Ok(WsfJobJsonDocument::new(json, root))
    }
}

/// Return every closed endpoint in source job order.
fn all_endpoints() -> Vec<WsfJobJsonEndpoint> {
    vec![
        WsfJobJsonEndpoint::ScheduleCacheFlush,
        WsfJobJsonEndpoint::ScheduleValidRange,
        WsfJobJsonEndpoint::SchedulePair {
            date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "2".into(),
        },
        WsfJobJsonEndpoint::NormalRouteSchedule {
            date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "2".into(),
            route_id: 6.0,
        },
        WsfJobJsonEndpoint::TerminalsAndMates {
            date: "2026-11-24".into(),
        },
        WsfJobJsonEndpoint::NormalRouteId {
            date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "2".into(),
        },
        WsfJobJsonEndpoint::RouteDetails {
            date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "2".into(),
        },
        WsfJobJsonEndpoint::Cameras,
        WsfJobJsonEndpoint::VesselCacheFlush,
        WsfJobJsonEndpoint::VerboseVessels,
        WsfJobJsonEndpoint::TerminalCacheFlush,
        WsfJobJsonEndpoint::VerboseTerminals,
        WsfJobJsonEndpoint::Capacity,
        WsfJobJsonEndpoint::VesselLocations,
    ]
}

/// Build exact expected physical URLs for every closed endpoint.
fn endpoint_urls() -> Vec<&'static str> {
    vec![
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/cacheflushdate",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/validdaterange?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/schedule/2026-11-24/1/2?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/schedule/2026-11-24/1/2?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/terminalsandmates/2026-11-24?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/1/2?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/1/2?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/cacheflushdate",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/terminals/rest/cacheflushdate",
        "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalverbose?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalsailingspace?apiaccesscode=fake%20key",
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations?apiaccesscode=fake%20key",
    ]
}

/// Assign one stable matrix index to every closed endpoint variant.
fn endpoint_index(endpoint: &WsfJobJsonEndpoint) -> usize {
    match endpoint {
        WsfJobJsonEndpoint::ScheduleCacheFlush => 0,
        WsfJobJsonEndpoint::ScheduleValidRange => 1,
        WsfJobJsonEndpoint::SchedulePair { .. } => 2,
        WsfJobJsonEndpoint::NormalRouteSchedule { .. } => 3,
        WsfJobJsonEndpoint::TerminalsAndMates { .. } => 4,
        WsfJobJsonEndpoint::NormalRouteId { .. } => 5,
        WsfJobJsonEndpoint::RouteDetails { .. } => 6,
        WsfJobJsonEndpoint::Cameras => 7,
        WsfJobJsonEndpoint::VesselCacheFlush => 8,
        WsfJobJsonEndpoint::VerboseVessels => 9,
        WsfJobJsonEndpoint::TerminalCacheFlush => 10,
        WsfJobJsonEndpoint::VerboseTerminals => 11,
        WsfJobJsonEndpoint::Capacity => 12,
        WsfJobJsonEndpoint::VesselLocations => 13,
        WsfJobJsonEndpoint::Fare(_) => panic!("fare endpoints use their dedicated matrix"),
    }
}

/// Assert the exact endpoint-specific value produced by decoded null.
fn assert_nullish_value(index: usize, value: &WsfJobJsonValue) {
    assert!(matches!(
        (index, value),
        (0, WsfJobJsonValue::ScheduleCacheFlush(0.0))
            | (1, WsfJobJsonValue::ScheduleValidRange(None))
            | (2, WsfJobJsonValue::SchedulePair(None))
            | (3, WsfJobJsonValue::NormalRouteSchedule(None))
            | (4, WsfJobJsonValue::TerminalsAndMates(None))
            | (5, WsfJobJsonValue::NormalRouteId(None))
            | (6, WsfJobJsonValue::RouteDetails(None))
            | (7, WsfJobJsonValue::Cameras(None))
            | (8, WsfJobJsonValue::VesselCacheFlush(0.0))
            | (9, WsfJobJsonValue::VerboseVessels(None))
            | (10, WsfJobJsonValue::TerminalCacheFlush(0.0))
            | (11, WsfJobJsonValue::VerboseTerminals(None))
            | (12, WsfJobJsonValue::Capacity(None))
            | (13, WsfJobJsonValue::VesselLocations(None))
    ));
}

/// Route every closed endpoint through exact common GET and credential rules.
#[test]
fn all_endpoints_use_exact_common_request_contract() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let started = all_endpoints()
        .into_iter()
        .map(|endpoint| {
            start_accepted(&mut provider, &mut transport, endpoint, "fake key").request_id()
        })
        .collect::<Vec<_>>();
    assert_eq!(started, (1..=14).collect::<Vec<_>>());
    assert_eq!(provider.pending_requests(), 14);
    assert_eq!(transport.requests.len(), 14);
    // inspect every closed endpoint in the same start order
    for (request, expected_url) in transport.requests.iter().zip(endpoint_urls()) {
        assert_eq!(request.method, "GET");
        assert_eq!(request.accept, "application/json");
        assert_eq!(request.timeout_ms, 4_321);
        assert_eq!(request.url, expected_url);
        assert_eq!(
            request.logged_url,
            expected_url.replace("fake%20key", "[redacted]")
        );
    }
    // settle every accepted endpoint through its exact typed null projection
    for index in 0..14 {
        let receipt = transport.take_receipt();
        let WsfJobJsonHeaderOutcome::Body(receipt) = provider
            .deliver_headers(
                receipt,
                WsfJsonDelivery::<&'static str>::Response { status: 200 },
            )
            .expect("endpoint headers")
        else {
            panic!("successful endpoint must retain body custody")
        };
        let mut json = Fixture::default();
        let root = json.null();
        let mut parser = Parser::default();
        parser.push(json, root);
        let completion = provider
            .deliver_body(
                receipt,
                WsfJsonBodyDelivery::<&'static str>::Bytes,
                || b"null",
                &mut parser,
            )
            .expect("endpoint body");
        assert_eq!(endpoint_index(completion.endpoint()), index);
        let WsfJobJsonOutcome::Value(value) = completion.outcome() else {
            panic!("valid null must project")
        };
        assert_nullish_value(index, value);
    }
    // verify every unavailable endpoint retains its distinct job fallback
    for (index, endpoint) in all_endpoints().into_iter().enumerate() {
        let _started = start_accepted(&mut provider, &mut transport, endpoint, "fake key");
        let WsfJobJsonHeaderOutcome::Completion(completion) = provider
            .deliver_headers(
                transport.take_receipt(),
                WsfJsonDelivery::<&'static str>::Timeout,
            )
            .expect("endpoint timeout")
        else {
            panic!("timeout must complete at headers")
        };
        assert_eq!(endpoint_index(completion.endpoint()), index);
        let WsfJobJsonOutcome::Unavailable { fallback, failure } = completion.outcome() else {
            panic!("timeout must retain fallback")
        };
        assert!(matches!(
            failure,
            crate::wsf_json_provider::WsfJsonHeaderFailure::Timeout
        ));
        assert_nullish_value(index, fallback);
    }
    assert_eq!(provider.pending_requests(), 0);
}

/// Admit one successful response and return its endpoint-bound body receipt.
fn start_body(
    provider: &mut WsfJobJsonProvider,
    transport: &mut Transport,
    endpoint: WsfJobJsonEndpoint,
) -> WsfJobJsonBodyReceipt {
    let _started = start_accepted(provider, transport, endpoint, "fake");
    let receipt = transport.take_receipt();
    let WsfJobJsonHeaderOutcome::Body(receipt) = provider
        .deliver_headers(
            receipt,
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .expect("headers admitted")
    else {
        panic!("successful headers must retain body custody")
    };
    receipt
}

/// Decode one empty array into an endpoint-specific owned value.
fn deliver_empty_array(
    provider: &mut WsfJobJsonProvider,
    receipt: WsfJobJsonBodyReceipt,
) -> WsfJobJsonCompletion<WsfJsonFailure<'static, &'static str, &'static str>> {
    let mut json = Fixture::default();
    let root = json.array(Vec::new());
    let mut parser = Parser::default();
    parser.push(json, root);
    provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"[]",
            &mut parser,
        )
        .expect("body admitted")
}

/// Preserve endpoint association when different requests settle out of order.
#[test]
fn different_endpoints_complete_out_of_order_without_crossing_projections() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let _capacity_started = start_accepted(
        &mut provider,
        &mut transport,
        WsfJobJsonEndpoint::Capacity,
        "fake",
    );
    let _vessels_started = start_accepted(
        &mut provider,
        &mut transport,
        WsfJobJsonEndpoint::VesselLocations,
        "fake",
    );
    let vessel_receipt = transport.take_receipt_at(1);
    let capacity_receipt = transport.take_receipt();
    let WsfJobJsonHeaderOutcome::Body(vessel_body) = provider
        .deliver_headers(
            vessel_receipt,
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .expect("vessel headers")
    else {
        panic!("vessel body")
    };
    let WsfJobJsonHeaderOutcome::Body(capacity_body) = provider
        .deliver_headers(
            capacity_receipt,
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .expect("capacity headers")
    else {
        panic!("capacity body")
    };
    let (endpoint, outcome) = deliver_empty_array(&mut provider, vessel_body).into_parts();
    assert_eq!(endpoint, WsfJobJsonEndpoint::VesselLocations);
    assert!(matches!(
        outcome,
        WsfJobJsonOutcome::Value(WsfJobJsonValue::VesselLocations(Some(values)))
            if values.is_empty()
    ));
    let (endpoint, outcome) = deliver_empty_array(&mut provider, capacity_body).into_parts();
    assert_eq!(endpoint, WsfJobJsonEndpoint::Capacity);
    assert!(matches!(
        outcome,
        WsfJobJsonOutcome::Value(WsfJobJsonValue::Capacity(Some(values)))
            if values.is_empty()
    ));
    assert_eq!(provider.pending_requests(), 0);
    assert!(!provider.status().offline());
}

/// Restore foreign header and body receipts before owner completion without reading bytes.
#[test]
fn foreign_body_receipt_reads_no_body_and_can_return_to_its_owner() {
    let mut owner = WsfJobJsonProvider::new();
    let mut foreign = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let _started = start_accepted(
        &mut owner,
        &mut transport,
        WsfJobJsonEndpoint::Capacity,
        "fake",
    );
    let rejection = foreign
        .deliver_headers(
            transport.take_receipt(),
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .expect_err("foreign headers rejected");
    assert_eq!(rejection.source(), WsfJsonDeliveryError::ForeignReceipt);
    let (_, receipt) = rejection.into_parts();
    let WsfJobJsonHeaderOutcome::Body(receipt) = owner
        .deliver_headers(
            receipt,
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .expect("owner headers")
    else {
        panic!("owner must retain body custody")
    };
    let reads = Cell::new(0);
    let mut parser = Parser::default();
    let rejection = foreign
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || {
                reads.set(reads.get() + 1);
                b"[]"
            },
            &mut parser,
        )
        .expect_err("foreign body rejected");
    assert_eq!(rejection.source(), WsfJsonDeliveryError::ForeignReceipt);
    assert_eq!(reads.get(), 0);
    assert!(parser.calls.is_empty());
    let (_, receipt) = rejection.into_parts();
    let mut json = Fixture::default();
    let root = json.array(Vec::new());
    parser.push(json, root);
    let completion = owner
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || {
                reads.set(reads.get() + 1);
                b"[]"
            },
            &mut parser,
        )
        .expect("owner completes body");
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Value(WsfJobJsonValue::Capacity(Some(values)))
            if values.is_empty()
    ));
    assert_eq!(reads.get(), 1);
    assert_eq!(parser.calls, [b"[]".to_vec()]);
}

/// Keep parser syntax failure unavailable while shape failure stays online and typed.
#[test]
fn syntax_failure_is_offline_but_valid_malformed_shape_is_not() {
    let mut syntax_provider = WsfJobJsonProvider::new();
    let mut syntax_transport = Transport::default();
    let receipt = start_body(
        &mut syntax_provider,
        &mut syntax_transport,
        WsfJobJsonEndpoint::Capacity,
    );
    let mut syntax_parser = Parser::default();
    syntax_parser.push_syntax_failure();
    let completion = syntax_provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"{",
            &mut syntax_parser,
        )
        .expect("syntax outcome");
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::Capacity(None),
            failure: WsfJsonFailure::Decode("syntax"),
        }
    ));
    assert!(syntax_provider.status().offline());

    let mut shape_provider = WsfJobJsonProvider::new();
    let mut shape_transport = Transport::default();
    let receipt = start_body(
        &mut shape_provider,
        &mut shape_transport,
        WsfJobJsonEndpoint::Capacity,
    );
    let mut json = Fixture::default();
    let root = json.bool(true);
    let mut shape_parser = Parser::default();
    shape_parser.push(json, root);
    let completion = shape_provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"true",
            &mut shape_parser,
        )
        .expect("shape outcome");
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::InvalidShape(_)
    ));
    assert!(!shape_provider.status().offline());
}

/// Preserve cache-flush zero and optional None fallbacks with original failure evidence.
#[test]
fn unavailable_fallbacks_retain_endpoint_specific_value_and_failure() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let _cache_started = start_accepted(
        &mut provider,
        &mut transport,
        WsfJobJsonEndpoint::ScheduleCacheFlush,
        "ignored",
    );
    let WsfJobJsonHeaderOutcome::Completion(completion) = provider
        .deliver_headers(
            transport.take_receipt(),
            WsfJsonDelivery::<&'static str>::Timeout,
        )
        .expect("timeout admitted")
    else {
        panic!("timeout must complete at headers")
    };
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::ScheduleCacheFlush(0.0),
            failure: crate::wsf_json_provider::WsfJsonHeaderFailure::Timeout,
        }
    ));

    let _camera_started = start_accepted(
        &mut provider,
        &mut transport,
        WsfJobJsonEndpoint::Cameras,
        "fake",
    );
    let WsfJobJsonHeaderOutcome::Completion(completion) = provider
        .deliver_headers(
            transport.take_receipt(),
            WsfJsonDelivery::Transport("connection"),
        )
        .expect("transport failure admitted")
    else {
        panic!("transport failure must complete at headers")
    };
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::Cameras(None),
            failure: crate::wsf_json_provider::WsfJsonHeaderFailure::Transport("connection"),
        }
    ));
}

/// Retain the response timeout through body custody without reading or parsing bytes.
#[test]
fn body_timeout_uses_bound_fallback_without_reading_body() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let receipt = start_body(&mut provider, &mut transport, WsfJobJsonEndpoint::Capacity);
    assert_eq!(provider.pending_requests(), 1);
    let reads = Cell::new(0);
    let mut parser = Parser::default();
    let completion = provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Timeout,
            || {
                reads.set(reads.get() + 1);
                b"never"
            },
            &mut parser,
        )
        .expect("body timeout admitted");
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::Capacity(None),
            failure: WsfJsonFailure::Timeout,
        }
    ));
    assert_eq!(reads.get(), 0);
    assert!(parser.calls.is_empty());
    assert_eq!(provider.pending_requests(), 0);
    assert!(provider.status().offline());
}

struct CameraEffects {
    response: Option<WsfCamerasResponse>,
}

impl WsfCameraRefreshEffects for CameraEffects {
    type Camera = ();
    type Error = &'static str;

    /// Return the typed projection supplied by the composed provider.
    fn fetch_cameras(&mut self) -> Result<Option<WsfCamerasResponse>, Self::Error> {
        Ok(self.response.take())
    }

    /// Keep configured records outside this focused composition fixture.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
        Vec::new()
    }

    /// Empty provider responses perform no cache lookup.
    fn find_camera(&mut self, _camera_id: &str) -> Result<Option<Self::Camera>, Self::Error> {
        unreachable!("empty camera response")
    }

    /// Empty provider responses construct no cache entries.
    fn construct_camera(
        &mut self,
        _data: CameraRefreshRecord,
    ) -> Result<Self::Camera, Self::Error> {
        unreachable!("empty camera response")
    }

    /// Empty provider responses update no cache entries.
    fn update_camera(
        &mut self,
        _camera: &mut Self::Camera,
        _data: CameraRefreshRecord,
    ) -> Result<(), Self::Error> {
        unreachable!("empty camera response")
    }

    /// Empty provider responses save no cache entries.
    fn save_camera(&mut self, _camera: &mut Self::Camera) -> Result<(), Self::Error> {
        unreachable!("empty camera response")
    }

    /// Return the unchanged fixture cache size.
    fn cached_camera_count(&mut self) -> usize {
        0
    }
}

/// Feed an actual typed camera projection into the accepted refresh actor.
#[test]
fn typed_camera_projection_is_consumed_by_existing_refresh_actor() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let receipt = start_body(&mut provider, &mut transport, WsfJobJsonEndpoint::Cameras);
    let mut json = Fixture::default();
    let rows = json.array(Vec::new());
    let root = json.object(vec![("FeedContentList", rows)]);
    let mut parser = Parser::default();
    parser.push(json, root);
    let completion = provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || br#"{"FeedContentList":[]}"#,
            &mut parser,
        )
        .expect("camera body");
    let (_, outcome) = completion.into_parts();
    let WsfJobJsonOutcome::Value(WsfJobJsonValue::Cameras(Some(response))) = outcome else {
        panic!("typed camera projection")
    };
    let mut effects = CameraEffects {
        response: Some(response),
    };
    assert_eq!(
        refresh_wsf_cameras(&mut effects).expect("camera refresh"),
        WsfCameraRefreshResult::Refreshed {
            cached_cameras: 0,
            configured_cameras: 0,
            terminal_ids: Vec::new(),
            wsf_cameras: 0,
        }
    );
}

/// Convert definite transport refusal into the bound fallback with original evidence.
#[test]
fn local_transport_refusal_returns_typed_unavailable_completion() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport {
        fail: true,
        ..Transport::default()
    };
    let outcome = provider
        .start(
            &mut transport,
            WsfJobJsonEndpoint::Capacity,
            "fake",
            timeout(),
        )
        .expect("canonical endpoint");
    let WsfJobJsonStartOutcome::Unavailable(completion) = outcome else {
        panic!("definite refusal must return source fallback")
    };
    assert_eq!(completion.endpoint(), &WsfJobJsonEndpoint::Capacity);
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::Capacity(None),
            failure: WsfJsonStartError::Transport("refused"),
        }
    ));
    assert!(transport.receipts.is_empty());
    assert_eq!(transport.requests.len(), 1);
    assert_eq!(provider.pending_requests(), 0);
    assert!(provider.status().offline());
}

/// Reject every dynamic field before request construction or shared status mutation.
#[test]
fn invalid_dynamic_endpoint_fields_never_reach_physical_transport() {
    let cases = [
        (
            WsfJobJsonEndpoint::TerminalsAndMates {
                date: "2026/11/24".into(),
            },
            WsfJobJsonEndpointField::Date,
        ),
        (
            WsfJobJsonEndpoint::SchedulePair {
                date: "2026-11-24".into(),
                departing_terminal_id: "1/2".into(),
                arriving_terminal_id: "3".into(),
            },
            WsfJobJsonEndpointField::DepartingTerminalId,
        ),
        (
            WsfJobJsonEndpoint::NormalRouteSchedule {
                date: "2026-11-24?changed".into(),
                departing_terminal_id: "1".into(),
                arriving_terminal_id: "3".into(),
                route_id: 6.0,
            },
            WsfJobJsonEndpointField::Date,
        ),
        (
            WsfJobJsonEndpoint::RouteDetails {
                date: "2026-11-24".into(),
                departing_terminal_id: "1".into(),
                arriving_terminal_id: "".into(),
            },
            WsfJobJsonEndpointField::ArrivingTerminalId,
        ),
    ];
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    // each invalid component must fail before the accepted provider is entered
    for (endpoint, expected_field) in cases {
        let failure = provider
            .start(&mut transport, endpoint, "fake", timeout())
            .expect_err("invalid endpoint");
        let (_, source) = failure.into_parts();
        assert!(matches!(
            source,
            WsfJobJsonLocalStartFailure::Endpoint(error)
                if error.field() == expected_field
        ));
    }
    assert!(transport.requests.is_empty());
    assert!(transport.receipts.is_empty());
    assert_eq!(provider.pending_requests(), 0);
    assert!(!provider.status().offline());
}

/// Project scalar cache evidence and null optional metadata through bound endpoints.
#[test]
fn endpoint_bound_scalar_and_null_values_keep_their_exact_types() {
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    let receipt = start_body(
        &mut provider,
        &mut transport,
        WsfJobJsonEndpoint::ScheduleCacheFlush,
    );
    let mut json = Fixture::default();
    let root = json.string("/Date(1000000-0700)/");
    let mut parser = Parser::default();
    parser.push(json, root);
    let completion = provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || br#""/Date(1000000-0700)/""#,
            &mut parser,
        )
        .expect("cache body");
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Value(WsfJobJsonValue::ScheduleCacheFlush(1000.0))
    ));

    let receipt = start_body(
        &mut provider,
        &mut transport,
        WsfJobJsonEndpoint::VerboseVessels,
    );
    let mut json = Fixture::default();
    let root = json.null();
    parser.push(json, root);
    let completion = provider
        .deliver_body(
            receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"null",
            &mut parser,
        )
        .expect("null metadata body");
    assert!(matches!(
        completion.outcome(),
        WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseVessels(None))
    ));
}
