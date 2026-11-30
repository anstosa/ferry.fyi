use std::{
    cell::RefCell,
    collections::VecDeque,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use crate::{
    api::{
        google_places_provider::{
            GooglePlacesBodyOutcome, GooglePlacesHttpRequest, GooglePlacesTelemetry,
            GooglePlacesTransportOutcome,
        },
        google_routes_provider::{GoogleRouteDestination, GoogleRouteResult},
        sailing_recommendation_service::{
            SailingProviderAdmissionError, SailingRecommendationTelemetry,
        },
        sailing_recommendations::generated_request::{SailingRecommendationRequest, TravelMode},
    },
    jobs::{
        google_routes_usage_export::GoogleRoutesSku,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
    },
    persistence::{
        fill_timing_observation_read::FillTimingObservationReadInput,
        google_routes_usage::{GoogleRoutesUsageHandle, GoogleRoutesUsageOutcome},
    },
};

use super::super::{
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    bounded_body_buffer::BoundedBodyBuffer,
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event as SinkEvent, Sink},
    },
    early_policy::PeerTransport,
    framed_request_body::{BodyOutputReadiness, DrainedBodyOutput},
    ingress_body_handoff::{IngressBodyAdmission, IngressBodyPlan, prepare_body},
    ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
};
use super::*;

#[derive(Clone, Copy)]
enum Item {
    Object(&'static [(&'static str, usize)]),
    String(&'static str),
}

#[derive(Clone)]
struct Graph {
    events: Rc<RefCell<Vec<&'static str>>>,
    items: &'static [Item],
}

impl Json for Graph {
    type Node = usize;

    /// Classify one fixed decoded fixture node.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match self.items[node] {
            Item::Object(_) => Kind::Object,
            Item::String(value) => Kind::String(value),
        }
    }

    /// Read one own field from a fixed object fixture.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        // expose exact limiter ordering only for the source-owned mode projection
        if name == "mode" {
            self.events.borrow_mut().push("mode-projection");
        }
        match self.items[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::String(_) => None,
        }
    }

    /// These request fixtures contain no arrays.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// These request fixtures contain no array items.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

impl PaidPublicRequestJson for Graph {
    /// Return the exact fixed object field count.
    fn object_len(&self, node: Self::Node) -> Option<usize> {
        match self.items[node] {
            Item::Object(fields) => Some(fields.len()),
            Item::String(_) => None,
        }
    }
}

struct Decoded(Graph);

impl PaidIngressDecodedJson for Decoded {
    type Json = Graph;

    /// Borrow the fixed graph and its top-level node.
    fn decoded(&self) -> (&Self::Json, usize) {
        (&self.0, 0)
    }
}

struct Parser {
    events: Rc<RefCell<Vec<&'static str>>>,
}

impl PaidIngressJsonParser for Parser {
    type Decoded<'body> = Decoded;

    /// Decode only complete fixture bytes and record parser ordering.
    fn decode<'body>(
        &'body mut self,
        body: &'body [u8],
    ) -> Result<Self::Decoded<'body>, PaidIngressJsonFailure> {
        self.events.borrow_mut().push("parser");
        match body {
            b"address" => Ok(Decoded(Graph {
                events: Rc::clone(&self.events),
                items: &[Item::Object(&[("input", 1)]), Item::String("Seattle")],
            })),
            b"walk" | b"{\"mode\":\"walk\"}" => Ok(Decoded(Graph {
                events: Rc::clone(&self.events),
                items: &[Item::Object(&[("mode", 1)]), Item::String("walk")],
            })),
            b"{\"mode\":\"bicycle\"}" => Ok(Decoded(Graph {
                events: Rc::clone(&self.events),
                items: &[Item::Object(&[("mode", 1)]), Item::String("bicycle")],
            })),
            b"{\"mode\":\"transit\"}" => Ok(Decoded(Graph {
                events: Rc::clone(&self.events),
                items: &[Item::Object(&[("mode", 1)]), Item::String("transit")],
            })),
            b"invalid" => Err(PaidIngressJsonFailure::InvalidRequest),
            _ => Err(PaidIngressJsonFailure::InternalError),
        }
    }
}

struct Runtime {
    events: Rc<RefCell<Vec<&'static str>>>,
    limit_millis: VecDeque<u64>,
    seconds: VecDeque<f64>,
}

impl Runtime {
    /// Build one inert effect owner with explicit independent clocks.
    fn new(events: Rc<RefCell<Vec<&'static str>>>) -> Self {
        Self {
            events,
            limit_millis: (1_000..2_000).collect(),
            seconds: (0..1_000)
                .map(|value| 10_000.0 + f64::from(value))
                .collect(),
        }
    }
}

impl PaidIngressClock for Runtime {
    /// Record and return the next exact limiter clock observation.
    fn paid_limit_now_ms(&mut self) -> u64 {
        self.events.borrow_mut().push("limit-clock");
        self.limit_millis.pop_front().expect("fixture limit clock")
    }
}

impl PaidPublicRouteStatus for Runtime {
    /// Record the terminal mutable-status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.events.borrow_mut().push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl GoogleRoutesUsageEffects for Runtime {
    type Error = ();
    type Instant = ();

    /// Provider accounting is unreachable in these closed fixtures.
    fn usage_instant(&mut self) -> Self::Instant {
        panic!("provider accounting must stay closed")
    }

    /// Provider accounting is unreachable in these closed fixtures.
    async fn open_usage(
        &mut self,
        _sku: GoogleRoutesSku,
        _at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        panic!("provider accounting must stay closed")
    }

    /// Provider accounting is unreachable in these closed fixtures.
    async fn complete_usage(
        &mut self,
        _handle: &GoogleRoutesUsageHandle,
        _outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        panic!("provider accounting must stay closed")
    }
}

impl GooglePlacesProviderEffects for Runtime {
    type TransportError = ();
    type Body = ();

    /// Places diagnostics are unreachable while the fixture gate is disabled.
    fn now_millis(&mut self) -> i64 {
        panic!("places transport must stay closed")
    }

    /// Places transport is unreachable while the fixture gate is disabled.
    async fn send_google_places(
        &mut self,
        _request: GooglePlacesHttpRequest,
    ) -> GooglePlacesTransportOutcome<Self::TransportError, Self::Body> {
        panic!("places transport must stay closed")
    }

    /// Places decoding is unreachable while the fixture gate is disabled.
    async fn read_google_places_body(
        &mut self,
        _body: Self::Body,
    ) -> GooglePlacesBodyOutcome<Self::TransportError> {
        panic!("places transport must stay closed")
    }

    /// Places telemetry is unreachable while the fixture gate is disabled.
    fn record_google_places(&mut self, _telemetry: GooglePlacesTelemetry) {
        panic!("places transport must stay closed")
    }
}

impl AddressSuggestionRouteEffects for Runtime {
    type RouteError = ();

    /// The wrapper must replace this independently supplied process decision.
    fn admit_address_provider_call(&mut self) -> Result<bool, Self::RouteError> {
        panic!("the shared paid limiter must own process admission")
    }

    /// Keep physical Places work disabled after the shared process admission.
    fn google_places_enabled(&mut self) -> bool {
        self.events.borrow_mut().push("places-enabled");
        false
    }

    /// Retain configuration ordering without supplying a real credential.
    fn google_places_api_key(&mut self) -> String {
        self.events.borrow_mut().push("places-key");
        "configured".to_owned()
    }
}

impl WsfCapacityProjectedTimingClock for Runtime {
    type Error = ();
    type PacificServiceDate = String;

    /// Capacity clocks are unreachable for invalid or disabled fixtures.
    fn local_now_seconds(&mut self) -> f64 {
        panic!("capacity reads must stay closed")
    }

    /// Capacity projections are unreachable for invalid or disabled fixtures.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        panic!("capacity reads must stay closed")
    }
}

impl SailingRecommendationServiceEffects for Runtime {
    type ServiceError = ();

    /// Record each independently sampled process or quota-response clock.
    fn now_seconds(&mut self) -> f64 {
        self.events.borrow_mut().push("seconds");
        self.seconds.pop_front().expect("fixture seconds clock")
    }

    /// Keep the actual service disabled before downstream reads.
    fn routing_enabled(&mut self) -> bool {
        self.events.borrow_mut().push("routing-enabled");
        false
    }

    /// Access-point reads are unreachable while routing is disabled.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn access_point(
        &mut self,
        _terminal_id: &str,
        _mode: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_ {
        async { panic!("routing reads must stay closed") }
    }

    /// Schedule reads are unreachable while routing is disabled.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn schedule(
        &mut self,
        _departure_id: &str,
        _arrival_id: &str,
        _date: &str,
    ) -> impl Future<Output = Result<Option<WsfPublicScheduleRecord>, Self::ServiceError>> + '_
    {
        async { panic!("routing reads must stay closed") }
    }

    /// The wrapper must replace this independently supplied process decision.
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError> {
        panic!("the shared paid limiter must own process admission")
    }

    /// Provider routing is unreachable while routing is disabled.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn route(
        &mut self,
        _request: &SailingRecommendationRequest,
        _destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_ {
        async { panic!("routing provider must stay closed") }
    }

    /// Capacity observations are unreachable while routing is disabled.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn observations(
        &mut self,
        _input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_ {
        async { panic!("capacity reads must stay closed") }
    }

    /// Telemetry is unreachable before the disabled service produces a valid request.
    fn emit_telemetry(
        &mut self,
        _event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError> {
        panic!("service telemetry must stay closed")
    }
}

/// Settle one immediately ready transport-neutral future.
fn settle<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = Pin::from(Box::new(future));
    // no fixture performs physical or delayed work
    match future.as_mut().poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("closed fixture future must settle immediately"),
    }
}

/// Prove response-body drainage before entering paid middleware.
fn drained() -> DrainedBodyOutput {
    BodyOutputReadiness::Drained
        .drained()
        .expect("fixture output is drained")
}

/// Read one optional typed output header from the inert sink.
fn output_header(events: &[SinkEvent], name: Name) -> Option<&str> {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            SinkEvent::Set(found, value) | SinkEvent::Append(found, value) if *found == name => {
                Some(value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(values.len() <= 1, "duplicate {name:?}");
    values.first().copied()
}

/// Compare every reviewed paid fallback wire column with the Node oracle.
fn assert_fallback_wire_row(id: &str, sink: &Sink) -> &'static str {
    let row = include_str!("paid_fallback_wire_rows.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing paid fallback oracle row {id}"));
    let columns: Vec<_> = row.split('\t').collect();
    let [
        _,
        status,
        body,
        cache,
        allow_origin,
        robots,
        rate,
        policy,
        retry,
        content_type,
        content_length,
        etag,
        trace,
    ] = columns.as_slice()
    else {
        panic!("paid fallback oracle row schema changed")
    };
    assert_eq!(
        sink.events
            .iter()
            .filter_map(|event| match event {
                SinkEvent::Status(value) => Some(*value),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status.parse::<u16>().expect("oracle status")]
    );
    let bodies: Vec<_> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            SinkEvent::End(Some(value)) => {
                Some(std::str::from_utf8(value).expect("fallback body utf8"))
            }
            SinkEvent::End(None) => Some("-"),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [*body]);
    // compare each installed field with its one typed sink operation
    for (name, expected) in [
        (Name::CacheControl, cache),
        (Name::AccessControlAllowOrigin, allow_origin),
        (Name::XRobotsTag, robots),
        (Name::RateLimit, rate),
        (Name::RateLimitPolicy, policy),
        (Name::RetryAfter, retry),
        (Name::ContentType, content_type),
        (Name::ContentLength, content_length),
        (Name::Etag, etag),
    ] {
        assert_eq!(output_header(&sink.events, name).unwrap_or("-"), *expected);
    }
    trace
}

/// Seal one request through the actual top-level dispatcher.
fn ingress<'a>(method: &'a str, target: &'a str) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Admit and retain one complete ordinary JSON representation.
fn accepted<'request>(ingress: &BoundIngress<'request>, bytes: &[u8]) -> PaidIngressBody<'request> {
    let IngressBodyPlan::Immediate(capability) = prepare_body(ingress.selection()) else {
        panic!("paid fixture needs the global parser")
    };
    let IngressBodyAdmission::Read(budget) = capability.admit(BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(bytes.len() as u64),
        coding: ContentCoding::Identity,
    }) else {
        panic!("paid fixture body must be admitted")
    };
    let mut buffer = BoundedBodyBuffer::new(budget);
    buffer.append_representation(bytes).unwrap();
    bind_paid_ingress_body(ingress, buffer.finish().unwrap()).expect("route-bound body")
}

/// Prove parser fallthrough from the real CommonJson global admission.
fn unselected<'request>(ingress: &BoundIngress<'request>) -> PaidIngressBody<'request> {
    prepare_unselected_paid_ingress_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
    )
    .expect("route-bound parser fallthrough")
}

/// Supply exact same-origin policy inputs without a network request.
fn same_origin() -> RequestOrigin<'static> {
    RequestOrigin {
        origin_header: Some("http://ferry.fyi"),
        trusted_protocol: "http",
        host_header: Some("ferry.fyi"),
        trusted_origins: &[],
    }
}

/// Build the one owner shared by outer, nested, and process admissions.
fn paid_runtime(
    events: Rc<RefCell<Vec<&'static str>>>,
    minute_override: &str,
) -> PaidIngressRuntime<Runtime> {
    PaidIngressRuntime::new(
        SharedPaidRateLimits::new(Some(minute_override), || 0.0),
        Runtime::new(events),
    )
}

/// Earlier terminals and nonpaid API owners stay untouched.
#[test]
fn declines_nonowned_routes_without_parser_or_limit_effects() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "15");
    for (method, target) in [
        ("GET", "/healthz"),
        ("POST", "/api/supporter/revenuecat/webhook/production"),
        ("OPTIONS", "/api/user"),
    ] {
        let selected = ingress(method, target);
        let output = settle(dispatch_paid_ingress(
            drained(),
            &selected,
            PaidIngressBody::Unowned,
            &mut parser,
            same_origin(),
            IpPartition::from_trusted_text("127.0.0.1").unwrap(),
            [0; 6],
            &mut runtime,
        ));
        assert!(matches!(output, PaidIngressDispatch::NotSelected(_)));
    }
    assert!(events.borrow().is_empty());
}

/// paid options apply cors and origin guards before the shared minute limiter
#[test]
fn paid_options_origin_guards_precede_minute_quota() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "1");
    let selected = ingress("OPTIONS", "/api/sailing-recommendations");

    // a trusted preflight terminates at cors without advancing paid accounting
    let trusted = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        unselected(&selected),
        &mut parser,
        PaidIngressOriginInput {
            origin: RequestOrigin {
                origin_header: Some("https://partner.example"),
                trusted_origins: &["https://partner.example"],
                ..same_origin()
            },
            requested_method: Some("POST"),
            requested_headers: Some("content-type"),
        },
        IpPartition::from_trusted_text("127.0.0.1").unwrap(),
        [0; 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::CorsPreflight {
        route,
        cors,
        preflight,
    } = trusted
    else {
        panic!("trusted paid OPTIONS must terminate at cors")
    };
    assert_eq!(
        route,
        PaidIngressRoute::AutomaticOptions {
            family: PaidProviderPost::SailingRecommendation,
            private: false,
        }
    );
    assert_eq!(cors.origin, Some("https://partner.example"));
    assert_eq!(preflight.status, 204);
    assert_eq!(preflight.content_length, 0);
    assert_eq!(preflight.allow_headers, Some("content-type"));
    assert!(events.borrow().is_empty());

    // an untrusted requested POST is denied before the same untouched bucket
    let denied = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        unselected(&selected),
        &mut parser,
        PaidIngressOriginInput {
            origin: RequestOrigin {
                origin_header: Some("https://untrusted.example"),
                trusted_origins: &[],
                ..same_origin()
            },
            requested_method: Some("POST"),
            requested_headers: Some("content-type"),
        },
        IpPartition::from_trusted_text("127.0.0.1").unwrap(),
        [0; 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::Terminal(denied) = denied else {
        panic!("untrusted paid OPTIONS must reach the origin denial terminal")
    };
    assert_eq!(denied.route(), route);
    let response = denied.finalize(|| runtime.wsf_status());
    assert_eq!(response.status, 403);
    assert!(response.headers.limits.is_empty());
    assert_eq!(&*events.borrow(), &["status"]);
}

/// originless paid options use one minute hit and skip every nested paid owner
#[test]
fn paid_options_registered_and_unmatched_paths_use_only_minute_quota() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "15");
    let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();

    // every exact registration returns its router shape after one shared hit
    for (target, family, private) in [
        (
            "/api/sailing-recommendations",
            PaidProviderPost::SailingRecommendation,
            false,
        ),
        (
            "/api/sailing-recommendations/v2",
            PaidProviderPost::SailingRecommendation,
            false,
        ),
        (
            "/api/sailing-recommendations/address-suggestions",
            PaidProviderPost::AddressSuggestion,
            true,
        ),
        (
            "/api/sailing-recommendations/address-suggestions//",
            PaidProviderPost::SailingRecommendation,
            true,
        ),
    ] {
        events.borrow_mut().clear();
        let selected = ingress("OPTIONS", target);
        let output = settle(dispatch_paid_ingress(
            drained(),
            &selected,
            unselected(&selected),
            &mut parser,
            PaidIngressOriginInput {
                origin: RequestOrigin {
                    origin_header: None,
                    ..same_origin()
                },
                requested_method: Some("POST"),
                requested_headers: None,
            },
            partition,
            [1, 2, 3, 4, 5, 6],
            &mut runtime,
        ));
        let PaidIngressDispatch::RouterOptions {
            family: found_family,
            minute,
            private: found_private,
        } = output
        else {
            panic!("registered paid OPTIONS must reach its router response")
        };
        assert_eq!(found_family, family);
        assert_eq!(found_private, private);
        assert!(minute.policy.contains("\"paid-provider\"; q=15; w=60"));
        assert_eq!(&*events.borrow(), &["limit-clock"]);
    }

    // an unregistered child consumes only the minute hit before the shared 404
    events.borrow_mut().clear();
    let selected = ingress("OPTIONS", "/api/sailing-recommendations/missing");
    let output = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        unselected(&selected),
        &mut parser,
        PaidIngressOriginInput {
            origin: RequestOrigin {
                origin_header: None,
                ..same_origin()
            },
            requested_method: Some("POST"),
            requested_headers: None,
        },
        partition,
        [1, 2, 3, 4, 5, 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("unmatched paid OPTIONS must reach the shared fallback")
    };
    assert_eq!(
        terminal.route(),
        PaidIngressRoute::Unmatched(PaidProviderPost::SailingRecommendation)
    );
    assert_eq!(&*events.borrow(), &["limit-clock"]);
    let response = terminal.finalize(|| runtime.wsf_status());
    assert_eq!(response.status, 404);
    assert_eq!(response.headers.limits.len(), 1);
    assert_eq!(&*events.borrow(), &["limit-clock", "status"]);
}

/// blocked registered options paths keep their family-specific minute responses
#[test]
fn paid_options_minute_limit_stops_before_nested_quota() {
    struct Case {
        id: &'static str,
        target: &'static str,
        body: Option<&'static [u8]>,
        family: PaidProviderPost,
        private: bool,
        events: &'static [&'static str],
    }

    let cases = [
        Case {
            id: "options-root-minute-blocked-parsed-mode",
            target: "/api/sailing-recommendations",
            body: Some(br#"{"mode":"transit"}"#),
            family: PaidProviderPost::SailingRecommendation,
            private: false,
            events: &[
                "parser",
                "limit-clock",
                "mode-projection",
                "seconds",
                "status",
            ],
        },
        Case {
            id: "options-address-minute-blocked",
            target: "/api/sailing-recommendations/address-suggestions",
            body: None,
            family: PaidProviderPost::AddressSuggestion,
            private: true,
            events: &["limit-clock", "status"],
        },
        Case {
            id: "options-address-double-slash-minute-blocked",
            target: "/api/sailing-recommendations/address-suggestions//",
            body: None,
            family: PaidProviderPost::SailingRecommendation,
            private: true,
            events: &["limit-clock", "seconds", "status"],
        },
    ];
    // each exact path is blocked by only its pathname-selected outer minute family
    for case in cases {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut parser = Parser {
            events: Rc::clone(&events),
        };
        let mut runtime = paid_runtime(Rc::clone(&events), "15");
        let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
        for _ in 0..15 {
            let hit = runtime
                .limits
                .admit_minute(case.family, partition, 1_000)
                .expect("fixture minute limiter");
            assert_eq!(hit.admission, PaidMinuteAdmission::Admitted);
        }
        runtime.runtime.seconds.push_front(1_800_000_000.0);
        let selected = ingress("OPTIONS", case.target);
        let body = match case.body {
            Some(bytes) => accepted(&selected, bytes),
            None => unselected(&selected),
        };
        let blocked = settle(dispatch_paid_ingress(
            drained(),
            &selected,
            body,
            &mut parser,
            PaidIngressOriginInput {
                origin: RequestOrigin {
                    origin_header: None,
                    ..same_origin()
                },
                requested_method: Some("POST"),
                requested_headers: None,
            },
            partition,
            [0; 6],
            &mut runtime,
        ));
        let PaidIngressDispatch::Terminal(blocked) = blocked else {
            panic!("blocked paid OPTIONS must reach its route-family response")
        };
        assert_eq!(
            blocked.route(),
            PaidIngressRoute::AutomaticOptions {
                family: case.family,
                private: case.private,
            }
        );
        let response = blocked.finalize(|| panic!("quota route already sampled status"));
        assert_eq!(response.status, 429);
        assert_eq!(response.headers.limits.len(), 1);
        let mut sink = Sink::default();
        response
            .write(selected.selection().strict_transport_security, &mut sink)
            .expect("inert paid options sink");
        assert!(assert_fallback_wire_row(case.id, &sink).contains("minute:paid-provider"));
        assert_eq!(&*events.borrow(), case.events, "{} ordering", case.id);
    }
}

/// The source fallback matches the four installed Express wire outcomes.
#[test]
fn paid_fallback_wire_matches_installed_node() {
    /// One deterministic request and its independently captured ordering.
    struct Case {
        id: &'static str,
        method: &'static str,
        target: &'static str,
        body: Option<&'static [u8]>,
        blocked: bool,
        family: PaidProviderPost,
        events: &'static [&'static str],
        trace: &'static str,
    }

    let cases = [
        Case {
            id: "unknown-post-allowed",
            method: "POST",
            target: "/api/sailing-recommendations/unknown",
            body: Some(br#"{"mode":"bicycle"}"#),
            blocked: false,
            family: PaidProviderPost::SailingRecommendation,
            events: &["parser", "limit-clock", "status"],
            trace: "json,minute:paid-provider,not-found",
        },
        Case {
            id: "address-head-allowed",
            method: "HEAD",
            target: "/api/sailing-recommendations/address-suggestions",
            body: None,
            blocked: false,
            family: PaidProviderPost::AddressSuggestion,
            events: &["limit-clock", "status"],
            trace: "json,minute:paid-provider,not-found",
        },
        Case {
            id: "address-head-blocked",
            method: "HEAD",
            target: "/api/sailing-recommendations/address-suggestions",
            body: None,
            blocked: true,
            family: PaidProviderPost::AddressSuggestion,
            events: &["limit-clock", "status"],
            trace: "json,minute:paid-provider",
        },
        Case {
            id: "unknown-post-blocked",
            method: "POST",
            target: "/api/sailing-recommendations/unknown",
            body: Some(br#"{"mode":"walk"}"#),
            blocked: true,
            family: PaidProviderPost::SailingRecommendation,
            events: &[
                "parser",
                "limit-clock",
                "mode-projection",
                "seconds",
                "status",
            ],
            trace: "json,minute:paid-provider",
        },
    ];
    // run each row with fresh limiter and effect owners
    for case in cases {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut parser = Parser {
            events: Rc::clone(&events),
        };
        let mut runtime = paid_runtime(Rc::clone(&events), "15");
        let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
        // prefill only the blocked row without invoking route clocks or providers
        if case.blocked {
            for _ in 0..15 {
                let hit = runtime
                    .limits
                    .admit_minute(case.family, partition, 1_000)
                    .expect("fixture limiter remains available");
                assert_eq!(hit.admission, PaidMinuteAdmission::Admitted);
            }
        }
        // align the only quota payload timestamp with the installed Node clock
        if case.id == "unknown-post-blocked" {
            runtime.runtime.seconds.push_front(1_800_000_000.0);
        }
        let selected = ingress(case.method, case.target);
        let body = match case.body {
            Some(bytes) => accepted(&selected, bytes),
            None => unselected(&selected),
        };
        let output = settle(dispatch_paid_ingress(
            drained(),
            &selected,
            body,
            &mut parser,
            RequestOrigin {
                origin_header: None,
                ..same_origin()
            },
            partition,
            [0; 6],
            &mut runtime,
        ));
        let PaidIngressDispatch::Terminal(terminal) = output else {
            panic!("paid fallback did not reach its terminal for {}", case.id)
        };
        assert_eq!(terminal.route(), PaidIngressRoute::Unmatched(case.family));
        let response = terminal.finalize(|| runtime.wsf_status());
        let mut sink = Sink::default();
        response
            .write(selected.selection().strict_transport_security, &mut sink)
            .expect("inert paid fallback sink");
        assert_eq!(assert_fallback_wire_row(case.id, &sink), case.trace);
        assert_eq!(&*events.borrow(), case.events, "{} ordering", case.id);
    }
}

/// Global decoding precedes paid-origin policy and denial skips every limiter.
#[test]
fn parser_precedes_origin_denial_and_denial_skips_limits() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "15");
    let selected = ingress("POST", "/api/sailing-recommendations");
    let output = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        accepted(&selected, b"walk"),
        &mut parser,
        RequestOrigin {
            origin_header: Some("https://other.invalid"),
            ..same_origin()
        },
        IpPartition::from_trusted_text("127.0.0.1").unwrap(),
        [0; 6],
        &mut runtime,
    ));
    assert_eq!(&*events.borrow(), &["parser"]);
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("origin denial must reach the single terminal")
    };
    let response = terminal.finalize(|| {
        events.borrow_mut().push("status");
        WsfStatus {
            core_ready: None,
            offline: true,
            warming: None,
        }
    });
    assert_eq!(response.status, 403);
    assert!(response.headers.limits.is_empty());
    assert_eq!(&*events.borrow(), &["parser", "status"]);
}

/// Address admission uses minute then daily then the same owner's process bucket.
#[test]
fn address_route_preserves_parser_limit_and_process_order() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "15");
    let selected = ingress(
        "POST",
        "/API/SAILING-RECOMMENDATIONS/ADDRESS-SUGGESTIONS/?q=1",
    );
    let output = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        accepted(&selected, b"address"),
        &mut parser,
        same_origin(),
        IpPartition::from_trusted_text("127.0.0.1").unwrap(),
        [1, 2, 3, 4, 5, 6],
        &mut runtime,
    ));
    assert_eq!(
        &*events.borrow(),
        &[
            "parser",
            "limit-clock",
            "limit-clock",
            "seconds",
            "places-key",
            "places-enabled",
            "status",
        ]
    );
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("address response must reach the single terminal")
    };
    assert_eq!(terminal.route(), PaidIngressRoute::AddressSuggestion);
    let response = terminal.finalize(|| panic!("route already sampled status"));
    assert_eq!(response.status, 200);
    assert_eq!(response.headers.limits.len(), 2);
    assert_eq!(response.headers.cache.cache_control, Some("no-store"));
    assert_eq!(response.headers.cache.cdn_cache_control, None);
    assert_eq!(response.headers.cache.surrogate_control, None);
    assert!(response.headers.limits[0].policy.contains("paid-provider"));
    assert!(
        response.headers.limits[1]
            .policy
            .contains("address-suggestions-daily")
    );
}

/// Outer quota projects only a recognized mode and skips daily and process effects.
#[test]
fn outer_minute_limit_uses_mode_only_and_stops_before_daily() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "1");
    let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
    let selected = ingress("POST", "/api/sailing-recommendations");
    let first = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        accepted(&selected, b"walk"),
        &mut parser,
        same_origin(),
        partition,
        [0; 6],
        &mut runtime,
    ));
    assert!(matches!(first, PaidIngressDispatch::Terminal(_)));
    events.borrow_mut().clear();
    let second = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        accepted(&selected, b"walk"),
        &mut parser,
        same_origin(),
        partition,
        [0; 6],
        &mut runtime,
    ));
    assert_eq!(
        &*events.borrow(),
        &[
            "parser",
            "limit-clock",
            "mode-projection",
            "seconds",
            "status",
        ]
    );
    let PaidIngressDispatch::Terminal(terminal) = second else {
        panic!("minute quota must reach the single terminal")
    };
    let response = terminal.finalize(|| panic!("route already sampled status"));
    assert_eq!(response.status, 429);
    assert_eq!(response.headers.limits.len(), 1);
    let body = String::from_utf8(response.body.unwrap()).unwrap();
    assert!(body.contains(r#""mode":"walk""#));
    assert!(body.contains(r#""reason":"provider-quota-unavailable""#));
}

/// Nested quota validates the full candidate mode before sampling response time.
#[test]
fn nested_daily_limit_projects_full_mode_before_clock() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "1000");
    let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
    let selected = ingress("POST", "/api/sailing-recommendations");
    // fill only the shared daily budget while the wider minute override remains open
    for _ in 0..200 {
        let output = settle(dispatch_paid_ingress(
            drained(),
            &selected,
            accepted(&selected, b"walk"),
            &mut parser,
            same_origin(),
            partition,
            [0; 6],
            &mut runtime,
        ));
        assert!(matches!(output, PaidIngressDispatch::Terminal(_)));
    }
    events.borrow_mut().clear();
    let output = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        accepted(&selected, b"walk"),
        &mut parser,
        same_origin(),
        partition,
        [0; 6],
        &mut runtime,
    ));
    assert_eq!(
        &*events.borrow(),
        &[
            "parser",
            "limit-clock",
            "limit-clock",
            "mode-projection",
            "mode-projection",
            "seconds",
            "status",
        ]
    );
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("daily quota must reach the single terminal")
    };
    let response = terminal.finalize(|| panic!("route already sampled status"));
    assert_eq!(response.status, 429);
    assert_eq!(response.headers.limits.len(), 2);
    let body = String::from_utf8(response.body.unwrap()).unwrap();
    assert!(body.contains(r#""mode":"drive""#));
}

/// V1 and V2 share one daily counter while retaining separate protocol selection.
#[test]
fn recommendation_aliases_share_the_nested_daily_owner() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let shared = SharedPaidRateLimits::new(Some("1000"), || 0.0);
    let mut runtime_v1 = PaidIngressRuntime::new(shared.clone(), Runtime::new(Rc::clone(&events)));
    let mut runtime_v2 = PaidIngressRuntime::new(shared, Runtime::new(Rc::clone(&events)));
    let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
    let mut remaining = Vec::new();
    for (target, expected) in [
        (
            "/api/sailing-recommendations",
            PaidIngressRoute::SailingRecommendationV1,
        ),
        (
            "/API/SAILING-RECOMMENDATIONS/V2/?x=1",
            PaidIngressRoute::SailingRecommendationV2,
        ),
    ] {
        let selected = ingress("POST", target);
        let runtime = match expected {
            PaidIngressRoute::SailingRecommendationV1 => &mut runtime_v1,
            PaidIngressRoute::SailingRecommendationV2 => &mut runtime_v2,
            PaidIngressRoute::AddressSuggestion => panic!("fixture contains recommendations"),
            PaidIngressRoute::AutomaticOptions { .. } => {
                panic!("fixture contains recommendation posts")
            }
            PaidIngressRoute::Unmatched(_) => panic!("fixture contains registered aliases"),
        };
        let output = settle(dispatch_paid_ingress(
            drained(),
            &selected,
            unselected(&selected),
            &mut parser,
            same_origin(),
            partition,
            [0; 6],
            runtime,
        ));
        let PaidIngressDispatch::Terminal(terminal) = output else {
            panic!("recommendation alias must reach the terminal")
        };
        assert_eq!(terminal.route(), expected);
        let response = terminal.finalize(|| panic!("route already sampled status"));
        remaining.push(response.headers.limits[1].rate_limit.clone());
    }
    assert!(remaining[0].contains("r=199"));
    assert!(remaining[1].contains("r=198"));
}

/// An unmatched HEAD consumes the exact address-family minute quota.
#[test]
fn unmatched_head_shares_the_address_minute_limit_with_registered_posts() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "1");
    let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
    let unmatched = ingress(
        "HEAD",
        "/API/SAILING-RECOMMENDATIONS/ADDRESS-SUGGESTIONS/?unused=1",
    );
    let output = settle(dispatch_paid_ingress(
        drained(),
        &unmatched,
        unselected(&unmatched),
        &mut parser,
        same_origin(),
        partition,
        [1, 2, 3, 4, 5, 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("unmatched address request must reach the paid terminal")
    };
    assert_eq!(
        terminal.route(),
        PaidIngressRoute::Unmatched(PaidProviderPost::AddressSuggestion)
    );
    let response = terminal.finalize(|| runtime.wsf_status());
    assert_eq!(response.status, 404);
    assert_eq!(response.headers.limits.len(), 1);
    assert!(response.etag.is_some());
    assert!(response.content_length.is_some_and(|length| length > 0));
    assert!(response.body.is_none());

    events.borrow_mut().clear();
    let registered = ingress("POST", "/api/sailing-recommendations/address-suggestions");
    let output = settle(dispatch_paid_ingress(
        drained(),
        &registered,
        accepted(&registered, b"address"),
        &mut parser,
        same_origin(),
        partition,
        [1, 2, 3, 4, 5, 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("shared address quota must terminate the registered request")
    };
    assert_eq!(terminal.route(), PaidIngressRoute::AddressSuggestion);
    let response = terminal.finalize(|| panic!("address limit already sampled status"));
    assert_eq!(response.status, 429);
    assert_eq!(response.headers.limits.len(), 1);
    assert!(response.body.is_some());
    assert_eq!(&*events.borrow(), &["parser", "limit-clock", "status"]);
}

/// A generic unmatched request consumes the recommendation-family minute quota.
#[test]
fn unmatched_path_shares_the_recommendation_minute_limit_with_registered_posts() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "1");
    let partition = IpPartition::from_trusted_text("127.0.0.1").unwrap();
    let issued = ingress("GET", "/api/sailing-recommendations/first-missing");
    let unmatched = ingress("GET", "/api/sailing-recommendations/missing");
    let replay = settle(dispatch_paid_ingress(
        drained(),
        &unmatched,
        unselected(&issued),
        &mut parser,
        same_origin(),
        partition,
        [0; 6],
        &mut runtime,
    ));
    assert!(matches!(replay, PaidIngressDispatch::InconsistentBody));
    assert!(events.borrow().is_empty());
    let output = settle(dispatch_paid_ingress(
        drained(),
        &unmatched,
        unselected(&unmatched),
        &mut parser,
        same_origin(),
        partition,
        [0; 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("unmatched recommendation request must reach the paid terminal")
    };
    assert_eq!(
        terminal.route(),
        PaidIngressRoute::Unmatched(PaidProviderPost::SailingRecommendation)
    );
    let response = terminal.finalize(|| runtime.wsf_status());
    assert_eq!(response.status, 404);
    assert_eq!(response.headers.limits.len(), 1);
    assert!(response.body.is_some());

    events.borrow_mut().clear();
    let registered = ingress("POST", "/api/sailing-recommendations");
    let output = settle(dispatch_paid_ingress(
        drained(),
        &registered,
        accepted(&registered, b"walk"),
        &mut parser,
        same_origin(),
        partition,
        [0; 6],
        &mut runtime,
    ));
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("shared recommendation quota must terminate the registered request")
    };
    assert_eq!(terminal.route(), PaidIngressRoute::SailingRecommendationV1);
    let response = terminal.finalize(|| panic!("recommendation limit already sampled status"));
    assert_eq!(response.status, 429);
    assert_eq!(response.headers.limits.len(), 1);
    assert!(response.body.is_some());
    assert_eq!(
        &*events.borrow(),
        &[
            "parser",
            "limit-clock",
            "mode-projection",
            "seconds",
            "status"
        ]
    );
}

/// Parser fallthrough remains explicit and reaches normal validation after both limits.
#[test]
fn unselected_body_is_not_fabricated_as_decoded_json() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "15");
    let selected = ingress("POST", "/api/sailing-recommendations/v2");
    let output = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        unselected(&selected),
        &mut parser,
        same_origin(),
        IpPartition::from_trusted_text("127.0.0.1").unwrap(),
        [0; 6],
        &mut runtime,
    ));
    assert_eq!(&*events.borrow(), &["limit-clock", "limit-clock", "status"]);
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("validation response must reach the terminal")
    };
    let response = terminal.finalize(|| panic!("route already sampled status"));
    assert_eq!(response.status, 400);
    assert_eq!(response.headers.limits.len(), 2);
    assert_eq!(response.headers.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.headers.cache.surrogate_control, Some("no-store"));
    assert!(matches!(
        prepare_unselected_paid_ingress_body(
            &selected,
            BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Decimal(2),
                coding: ContentCoding::Identity,
            },
        ),
        Err(PaidIngressBodyBindError::RepresentationRequired)
    ));
}

/// Parser errors stay before API-origin headers and every limiter effect.
#[test]
fn parser_failure_uses_the_before_wrapper_error_boundary() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut parser = Parser {
        events: Rc::clone(&events),
    };
    let mut runtime = paid_runtime(Rc::clone(&events), "15");
    let selected = ingress("POST", "/api/sailing-recommendations");
    let output = settle(dispatch_paid_ingress(
        drained(),
        &selected,
        accepted(&selected, b"invalid"),
        &mut parser,
        same_origin(),
        IpPartition::from_trusted_text("127.0.0.1").unwrap(),
        [0; 6],
        &mut runtime,
    ));
    assert_eq!(&*events.borrow(), &["parser"]);
    let PaidIngressDispatch::Terminal(terminal) = output else {
        panic!("parser error must reach the single terminal")
    };
    let response = terminal.finalize(|| WsfStatus {
        core_ready: None,
        offline: true,
        warming: None,
    });
    assert_eq!(response.status, 400);
    assert_eq!(response.headers.cors.access_control_allow_origin, None);
    assert!(response.headers.limits.is_empty());
}
