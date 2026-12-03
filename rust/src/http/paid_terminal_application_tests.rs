use std::{
    cell::Cell,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
    time::Instant,
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        fill_timing::FillTimingObservation,
        google_places_provider::{
            GooglePlacesBodyOutcome, GooglePlacesHttpRequest, GooglePlacesProviderEffects,
            GooglePlacesTelemetry, GooglePlacesTransportOutcome,
        },
        google_routes_provider::{
            GoogleRouteDestination, GoogleRouteResult, GoogleRoutesUsageEffects,
        },
        paid_public_request_json::PaidPublicRequestJson,
        sailing_recommendation_service::{
            SailingProviderAdmissionError, SailingRecommendationTelemetry,
        },
        sailing_recommendations::generated_request::{SailingRecommendationRequest, TravelMode},
    },
    contract::WsfStatus,
    http::{
        body_decode_stream::{BodyDecoder, DecodedChunks},
        body_policy::DeclaredLength,
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink,
            tests::{Event as SinkEvent, Sink},
        },
        coordinated_readiness::ReadinessCoordinator,
        early_policy::PeerTransport,
        framed_request_body::{BodyErrorOutput, BodyOutputReadiness, FramingFailure},
        freshness::{Freshness, HttpIngressResponseContext},
        http_ingress_root_application::{
            HttpIngressHandoffOwner, HttpIngressRootOutcome, execute_http_ingress_root,
        },
        http_ingress_root_execution::{
            HttpIngressPreparation, HttpIngressPrepared, prepare_bound_http_paid,
        },
        http_security::HttpSecurityPolicy,
        ingress_body_handoff::BodyErrorBoundary,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        paid_ingress::{PaidIngressDecodedJson, PaidIngressJsonFailure},
        paid_rate_limits::{PaidProviderPost, SharedPaidRateLimits},
    },
    jobs::{
        google_routes_usage_export::GoogleRoutesSku,
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
    },
    persistence::{
        fill_timing_observation_read::FillTimingObservationReadInput,
        google_routes_usage::{GoogleRoutesUsageHandle, GoogleRoutesUsageOutcome},
    },
};

/// A decoded value that can never reach a paid application fixture.
struct NeverJson;

impl Json for NeverJson {
    type Node = ();

    /// Return the inert object kind required by the decoded-view contract.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        Kind::Object
    }

    /// Return no fields because parser-error fixtures never inspect decoded JSON.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        None
    }

    /// Return no arrays because parser-error fixtures never inspect decoded JSON.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// Return no array items because parser-error fixtures never inspect decoded JSON.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

impl PaidPublicRequestJson for NeverJson {
    /// Return an inert empty-object count for the unreachable decoded view.
    fn object_len(&self, _node: Self::Node) -> Option<usize> {
        Some(0)
    }
}

/// A decoded owner that remains unreachable when the fixture parser rejects input.
struct NeverDecoded(NeverJson);

impl PaidIngressDecodedJson for NeverDecoded {
    type Json = NeverJson;

    /// Borrow the inert decoded view if a broken fixture unexpectedly accepts JSON.
    fn decoded(&self) -> (&Self::Json, ()) {
        (&self.0, ())
    }
}

/// Count the one installed parser call before returning its configured failure.
struct RejectingParser {
    calls: Rc<Cell<usize>>,
}

impl PaidIngressJsonParser for RejectingParser {
    type Decoded<'body> = NeverDecoded;

    /// Reject only the complete fixture representation at the existing parser boundary.
    fn decode<'body>(
        &'body mut self,
        body: &'body [u8],
    ) -> Result<Self::Decoded<'body>, PaidIngressJsonFailure> {
        assert_eq!(body, b"invalid");
        self.calls.set(self.calls.get() + 1);
        Err(PaidIngressJsonFailure::InvalidRequest)
    }
}

/// An identity body never instantiates a compression decoder.
struct IdentityFixture;

impl BodyDecoder for IdentityFixture {
    /// Reject unexpected compressed-body decoding in an identity fixture.
    fn feed(
        &mut self,
        _input: &[u8],
        _output: &mut DecodedChunks<'_>,
    ) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a decoder")
    }

    /// Reject unexpected compressed-body completion in an identity fixture.
    fn finish(self, _output: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a decoder")
    }
}

/// A compressed fixture fails on its first physical data frame.
struct FailingCodec;

impl BodyDecoder for FailingCodec {
    /// Return the codec failure before any decoded bytes can be exposed.
    fn feed(
        &mut self,
        _input: &[u8],
        _output: &mut DecodedChunks<'_>,
    ) -> Result<(), DecodeFailure> {
        Err(DecodeFailure)
    }

    /// A sticky codec failure must prevent decoder completion.
    fn finish(self, _output: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("failed codec reached completion")
    }
}

/// An inert paid runtime counts only outer-minute and final-status observations.
struct Runtime {
    status_calls: Rc<Cell<usize>>,
    limit_calls: Rc<Cell<usize>>,
}

impl PaidIngressClock for Runtime {
    /// Count the exact outer minute observation without opening a real clock.
    fn paid_limit_now_ms(&mut self) -> u64 {
        self.limit_calls.set(self.limit_calls.get() + 1);
        1_000
    }
}

impl PaidPublicRouteStatus for Runtime {
    /// Record the one final status sample for a pending paid response.
    fn wsf_status(&mut self) -> WsfStatus {
        self.status_calls.set(self.status_calls.get() + 1);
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

    /// Reject unreachable provider accounting after parser failure.
    fn usage_instant(&mut self) -> Self::Instant {
        panic!("parser rejection reached provider accounting")
    }

    /// Reject unreachable provider accounting after parser failure.
    async fn open_usage(
        &mut self,
        _sku: GoogleRoutesSku,
        _at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        panic!("parser rejection reached provider accounting")
    }

    /// Reject unreachable provider accounting completion after parser failure.
    async fn complete_usage(
        &mut self,
        _handle: &GoogleRoutesUsageHandle,
        _outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        panic!("parser rejection reached provider accounting")
    }
}

impl GooglePlacesProviderEffects for Runtime {
    type TransportError = ();
    type Body = ();

    /// Reject unreachable provider diagnostics after parser failure.
    fn now_millis(&mut self) -> i64 {
        panic!("parser rejection reached Places diagnostics")
    }

    /// Reject unreachable provider transport after parser failure.
    async fn send_google_places(
        &mut self,
        _request: GooglePlacesHttpRequest,
    ) -> GooglePlacesTransportOutcome<Self::TransportError, Self::Body> {
        panic!("parser rejection reached Places transport")
    }

    /// Reject unreachable provider decoding after parser failure.
    async fn read_google_places_body(
        &mut self,
        _body: Self::Body,
    ) -> GooglePlacesBodyOutcome<Self::TransportError> {
        panic!("parser rejection reached Places decoding")
    }

    /// Reject unreachable provider telemetry after parser failure.
    fn record_google_places(&mut self, _telemetry: GooglePlacesTelemetry) {
        panic!("parser rejection reached Places telemetry")
    }
}

impl AddressSuggestionRouteEffects for Runtime {
    type RouteError = ();

    /// Reject unreachable process admission after parser failure.
    fn admit_address_provider_call(&mut self) -> Result<bool, Self::RouteError> {
        panic!("parser rejection reached process admission")
    }

    /// Reject unreachable provider configuration after parser failure.
    fn google_places_enabled(&mut self) -> bool {
        panic!("parser rejection reached provider configuration")
    }

    /// Reject unreachable provider credentials after parser failure.
    fn google_places_api_key(&mut self) -> String {
        panic!("parser rejection reached provider credentials")
    }
}

impl WsfCapacityProjectedTimingClock for Runtime {
    type Error = ();
    type PacificServiceDate = String;

    /// Reject unreachable capacity clocks after parser failure.
    fn local_now_seconds(&mut self) -> f64 {
        panic!("parser rejection reached capacity clocks")
    }

    /// Reject unreachable capacity projection after parser failure.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        panic!("parser rejection reached capacity projection")
    }
}

impl SailingRecommendationServiceEffects for Runtime {
    type ServiceError = ();

    /// Reject unreachable recommendation clocks after parser failure.
    fn now_seconds(&mut self) -> f64 {
        panic!("parser rejection reached recommendation clocks")
    }

    /// Reject unreachable routing configuration after parser failure.
    fn routing_enabled(&mut self) -> bool {
        panic!("parser rejection reached routing configuration")
    }

    /// Reject unreachable access-point reads after parser failure.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn access_point(
        &mut self,
        _terminal_id: &str,
        _mode: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_ {
        async { panic!("parser rejection reached access-point reads") }
    }

    /// Reject unreachable schedule reads after parser failure.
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
        async { panic!("parser rejection reached schedule reads") }
    }

    /// Reject unreachable process admission after parser failure.
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError> {
        panic!("parser rejection reached provider admission")
    }

    /// Reject unreachable routing transport after parser failure.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn route(
        &mut self,
        _request: &SailingRecommendationRequest,
        _destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_ {
        async { panic!("parser rejection reached routing transport") }
    }

    /// Reject unreachable capacity reads after parser failure.
    #[expect(
        clippy::manual_async_fn,
        reason = "explicit RPIT lifetime compiles in the optimized graph"
    )]
    fn observations(
        &mut self,
        _input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_ {
        async { panic!("parser rejection reached capacity reads") }
    }

    /// Reject unreachable recommendation telemetry after parser failure.
    fn emit_telemetry(
        &mut self,
        _event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError> {
        panic!("parser rejection reached recommendation telemetry")
    }
}

/// Seal one request through the actual top-level dispatcher.
fn ingress<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Supply one exact same-origin policy input without a network request.
fn same_origin() -> RequestOrigin<'static> {
    RequestOrigin {
        origin_header: Some("http://ferry.fyi"),
        trusted_protocol: "http",
        host_header: Some("ferry.fyi"),
        trusted_origins: &[],
    }
}

/// Supply body metadata for one identity-encoded JSON fixture.
fn json_meta(bytes: usize) -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(bytes as u64),
        coding: ContentCoding::Identity,
    }
}

/// Freeze all trusted paid metadata before route selection or body framing.
fn intake(ingress: BoundIngress<'static>, body: BodyMeta<'static>) -> PaidTerminalIntake<'static> {
    assemble_paid_terminal_intake(
        ingress,
        PaidTerminalRequestMetadata {
            body,
            origin: same_origin(),
            requested_method: None,
            requested_headers: None,
            trusted_partition: IpPartition::from_trusted_text("127.0.0.1").unwrap(),
            partition_digest: [1, 2, 3, 4, 5, 6],
        },
    )
}

/// select one paid options request at the root and retain the staged output sink
fn root_paid_options(
    target: &'static str,
    origin: RequestOrigin<'static>,
    requested_method: Option<&'static str>,
    requested_headers: Option<&'static str>,
) -> (BoundPaidTerminalRequest<'static>, Sink) {
    let mut sink = Sink::default();
    let outcome = execute_http_ingress_root(
        IngressRequest {
            production: true,
            transport: PeerTransport::Direct { tls: true },
            method: "OPTIONS",
            target,
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        },
        HttpIngressResponseContext {
            accept: Some("application/json"),
            freshness: Freshness::default(),
        },
        &HttpSecurityPolicy::default(),
        &ReadinessCoordinator::new(),
        Instant::now(),
        &mut sink,
    )
    .expect("select paid options root owner");
    let HttpIngressRootOutcome::Selected(selected) = outcome else {
        panic!("paid OPTIONS must retain its root handoff")
    };
    assert_eq!(selected.owner(), HttpIngressHandoffOwner::Paid);
    let prepared = prepare_bound_http_paid(
        selected,
        |_| PaidTerminalRequestMetadata {
            body: BodyMeta {
                has_body: false,
                application_json: false,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
            origin,
            requested_method,
            requested_headers,
            trusted_partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
            partition_digest: [0; 6],
        },
        |_| -> Result<IdentityFixture, DecodeFailure> {
            panic!("body-free paid OPTIONS opened a codec")
        },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: PaidTerminalPreparation::Complete(request),
        context,
    }) = prepared
    else {
        panic!("body-free paid OPTIONS must reach its terminal request")
    };
    assert_eq!(context.accept, Some("application/json"));
    (request, sink)
}

/// read one sole typed terminal header after root security staging
fn terminal_header(events: &[SinkEvent], name: BufferedHeaderName) -> Option<&str> {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            SinkEvent::Set(found, value) | SinkEvent::Append(found, value) if *found == name => {
                Some(value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(values.len() <= 1, "duplicate terminal {name:?}");
    values.first().copied()
}

/// compare the terminal projection with one installed paid options row
fn assert_paid_options_oracle(id: &str, sink: &Sink) -> &'static str {
    let row = include_str!("paid_fallback_wire_rows.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing paid options oracle row {id}"));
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
        panic!("paid options oracle schema changed")
    };
    assert_eq!(
        sink.events
            .iter()
            .filter_map(|event| match event {
                SinkEvent::Status(found) => Some(*found),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status.parse::<u16>().expect("oracle status")]
    );
    let end = sink
        .events
        .iter()
        .find_map(|event| match event {
            SinkEvent::End(Some(bytes)) => Some(std::str::from_utf8(bytes).expect("oracle utf8")),
            SinkEvent::End(None) => Some("-"),
            _ => None,
        })
        .expect("paid options terminal end");
    assert_eq!(end, *body);
    // compare only the reviewed fields present in the shared oracle schema
    for (name, expected) in [
        (BufferedHeaderName::CacheControl, cache),
        (BufferedHeaderName::AccessControlAllowOrigin, allow_origin),
        (BufferedHeaderName::XRobotsTag, robots),
        (BufferedHeaderName::RateLimit, rate),
        (BufferedHeaderName::RateLimitPolicy, policy),
        (BufferedHeaderName::RetryAfter, retry),
        (BufferedHeaderName::ContentType, content_type),
        (BufferedHeaderName::ContentLength, content_length),
        (BufferedHeaderName::Etag, etag),
    ] {
        assert_eq!(
            terminal_header(&sink.events, name).unwrap_or("-"),
            *expected
        );
    }
    trace
}

/// Prepare and finish one exact paid representation through the framed bridge.
fn accepted(target: &'static str, bytes: &'static [u8]) -> BoundPaidTerminalRequest<'static> {
    let selected = ingress("POST", target);
    // the exact paid route must own the reader before any bytes are supplied
    let PaidTerminalPreparation::Read(reader) = prepare_paid_terminal_application(
        intake(selected, json_meta(bytes.len())),
        |_| -> Result<IdentityFixture, DecodeFailure> { panic!("identity body needs no decoder") },
    ) else {
        panic!("paid fixture body must select a reader")
    };
    let reader = match reader.frame(RequestBodyFrame::Data(bytes)) {
        Ok(reader) => reader,
        Err(_) => panic!("complete paid fixture rejected its frame"),
    };
    // clean EOF must retain the selected route with its complete representation
    match reader.end() {
        Ok(request) => request,
        Err(_) => panic!("complete paid fixture failed framing"),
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

/// A sink that preserves the first physical output error without later operations.
#[derive(Default)]
struct RefuseSink {
    status_calls: usize,
}

impl BufferedResponseSink for RefuseSink {
    type Error = &'static str;

    /// Reject the first physical response operation.
    fn status(&mut self, _status: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("output-refused")
    }

    /// Reject unreachable headers after the status failure.
    fn set(
        &mut self,
        _name: BufferedHeaderName,
        _value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("refused sink received a header")
    }

    /// Reject unreachable appended headers after the status failure.
    fn append(
        &mut self,
        _name: BufferedHeaderName,
        _value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("refused sink received an appended header")
    }

    /// Reject unreachable vary writes after the status failure.
    fn vary(&mut self, _value: &str) -> Result<(), Self::Error> {
        panic!("refused sink received vary")
    }

    /// Reject unreachable removals after the status failure.
    fn remove(&mut self, _name: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("refused sink removed a header")
    }

    /// Reject unreachable completion after the status failure.
    fn end(&mut self, _body: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("refused sink ended a response")
    }
}

/// Nonpaid requests remain untouched and never instantiate a body decoder.
#[test]
fn nonpaid_selection_hands_off_the_exact_ingress() {
    let selected = ingress("POST", "/api/alerts");
    let PaidTerminalPreparation::Handoff(returned) = prepare_paid_terminal_application(
        intake(selected, json_meta(7)),
        |_| -> Result<IdentityFixture, DecodeFailure> {
            panic!("nonpaid request selected a decoder")
        },
    ) else {
        panic!("nonpaid request changed ownership")
    };
    assert_eq!(returned.ingress().request().method, "POST");
    assert_eq!(returned.ingress().request().target, "/api/alerts");
    assert_eq!(returned.origin().origin_header, Some("http://ferry.fyi"));
    assert_eq!(
        returned.trusted_partition(),
        IpPartition::from_trusted_text("127.0.0.1").unwrap()
    );
    assert_eq!(returned.partition_digest(), [1, 2, 3, 4, 5, 6]);
}

/// Parser fallthrough is sealed to its selected paid ingress before any effect can run.
#[test]
fn paid_fallthrough_is_route_bound_without_a_reader() {
    let selected = ingress("POST", "/api/sailing-recommendations/v2");
    let PaidTerminalPreparation::Complete(request) = prepare_paid_terminal_application(
        intake(
            selected,
            BodyMeta {
                has_body: false,
                application_json: false,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
        ),
        |_| -> Result<IdentityFixture, DecodeFailure> { panic!("fallthrough selected a decoder") },
    ) else {
        panic!("paid fallthrough was not sealed")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/sailing-recommendations/v2"
    );
}

/// root-selected paid options preserve origin precedence and router output
#[test]
fn paid_options_execute_from_root_without_post_only_effects() {
    // originless exact registrations use one outer minute hit and the nested Allow response
    for (target, family, private, oracle_id) in [
        (
            "/api/sailing-recommendations",
            PaidProviderPost::SailingRecommendation,
            false,
            "options-root-no-origin",
        ),
        (
            "/api/sailing-recommendations/v2",
            PaidProviderPost::SailingRecommendation,
            false,
            "options-v2-no-origin",
        ),
        (
            "/api/sailing-recommendations/address-suggestions",
            PaidProviderPost::AddressSuggestion,
            true,
            "options-address-no-origin",
        ),
        (
            "/api/sailing-recommendations/address-suggestions//",
            PaidProviderPost::SailingRecommendation,
            true,
            "options-address-double-slash-no-origin",
        ),
    ] {
        let (request, mut sink) = root_paid_options(
            target,
            RequestOrigin {
                origin_header: None,
                trusted_protocol: "https",
                host_header: Some("ferry.fyi"),
                trusted_origins: &[],
            },
            Some("POST"),
            None,
        );
        let parser_calls = Rc::new(Cell::new(0));
        let status_calls = Rc::new(Cell::new(0));
        let limit_calls = Rc::new(Cell::new(0));
        let mut parser = RejectingParser {
            calls: Rc::clone(&parser_calls),
        };
        let mut runtime = PaidIngressRuntime::new(
            SharedPaidRateLimits::new(Some("15"), || 0.0),
            Runtime {
                status_calls: Rc::clone(&status_calls),
                limit_calls: Rc::clone(&limit_calls),
            },
        );
        let result = settle(request.execute(
            BodyOutputReadiness::Drained.drained().unwrap(),
            &mut parser,
            &mut runtime,
            &mut sink,
        ))
        .unwrap();
        assert!(matches!(
            result,
            PaidTerminalExecution::Responded(PaidIngressRoute::AutomaticOptions {
                family: found_family,
                private: found_private,
            }) if found_family == family && found_private == private
        ));
        assert_eq!(parser_calls.get(), 0);
        assert_eq!(status_calls.get(), 0);
        assert_eq!(limit_calls.get(), 1);
        assert!(sink.events.contains(&SinkEvent::Status(200)));
        assert_eq!(
            terminal_header(&sink.events, BufferedHeaderName::Allow),
            Some("POST")
        );
        assert_eq!(
            terminal_header(&sink.events, BufferedHeaderName::RateLimit),
            Some("\"paid-provider\"; r=14; t=60")
        );
        assert_eq!(
            terminal_header(&sink.events, BufferedHeaderName::XRobotsTag),
            private.then_some("noindex, noarchive")
        );
        assert_eq!(
            sink.events.last(),
            Some(&SinkEvent::End(Some(b"POST".to_vec())))
        );
        assert!(assert_paid_options_oracle(oracle_id, &sink).ends_with("allow:POST"));
    }

    // trusted cors terminates before parser, minute and status owners
    let (request, mut sink) = root_paid_options(
        "/api/sailing-recommendations",
        RequestOrigin {
            origin_header: Some("https://ferry.fyi"),
            trusted_protocol: "https",
            host_header: Some("ferry.fyi"),
            trusted_origins: &[],
        },
        Some("POST"),
        Some("content-type"),
    );
    let parser_calls = Rc::new(Cell::new(0));
    let status_calls = Rc::new(Cell::new(0));
    let limit_calls = Rc::new(Cell::new(0));
    let mut parser = RejectingParser {
        calls: Rc::clone(&parser_calls),
    };
    let mut runtime = PaidIngressRuntime::new(
        SharedPaidRateLimits::new(Some("15"), || 0.0),
        Runtime {
            status_calls: Rc::clone(&status_calls),
            limit_calls: Rc::clone(&limit_calls),
        },
    );
    let result = settle(request.execute(
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut runtime,
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        result,
        PaidTerminalExecution::Responded(PaidIngressRoute::AutomaticOptions {
            family: PaidProviderPost::SailingRecommendation,
            private: false,
        })
    ));
    assert_eq!(parser_calls.get(), 0);
    assert_eq!(status_calls.get(), 0);
    assert_eq!(limit_calls.get(), 0);
    assert!(sink.events.contains(&SinkEvent::Status(204)));
    assert_eq!(
        terminal_header(&sink.events, BufferedHeaderName::AccessControlAllowOrigin),
        Some("https://ferry.fyi")
    );
    assert_eq!(
        terminal_header(&sink.events, BufferedHeaderName::AccessControlAllowHeaders),
        Some("content-type")
    );
    assert!(terminal_header(&sink.events, BufferedHeaderName::RateLimit).is_none());
    assert!(
        assert_paid_options_oracle("options-root-trusted-origin", &sink)
            .contains("cors-methods:DELETE,GET,HEAD,OPTIONS,POST,PUT")
    );

    // untrusted requested POST receives the paid guard's 403 before quota
    let (request, mut sink) = root_paid_options(
        "/api/sailing-recommendations",
        RequestOrigin {
            origin_header: Some("https://untrusted.example"),
            trusted_protocol: "https",
            host_header: Some("ferry.fyi"),
            trusted_origins: &[],
        },
        Some("POST"),
        Some("content-type"),
    );
    let parser_calls = Rc::new(Cell::new(0));
    let status_calls = Rc::new(Cell::new(0));
    let limit_calls = Rc::new(Cell::new(0));
    let mut parser = RejectingParser {
        calls: Rc::clone(&parser_calls),
    };
    let mut runtime = PaidIngressRuntime::new(
        SharedPaidRateLimits::new(Some("15"), || 0.0),
        Runtime {
            status_calls: Rc::clone(&status_calls),
            limit_calls: Rc::clone(&limit_calls),
        },
    );
    let result = settle(request.execute(
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut runtime,
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        result,
        PaidTerminalExecution::Responded(PaidIngressRoute::AutomaticOptions {
            family: PaidProviderPost::SailingRecommendation,
            private: false,
        })
    ));
    assert_eq!(parser_calls.get(), 0);
    assert_eq!(status_calls.get(), 1);
    assert_eq!(limit_calls.get(), 0);
    assert!(sink.events.contains(&SinkEvent::Status(403)));
    assert!(terminal_header(&sink.events, BufferedHeaderName::RateLimit).is_none());
    assert!(terminal_header(&sink.events, BufferedHeaderName::AccessControlAllowOrigin).is_none());
    assert!(assert_paid_options_oracle("options-root-untrusted-origin", &sink).ends_with("vary:-"));
}

/// Body refusal retains the original paid ingress and exact outer refusal class.
#[test]
fn paid_refusal_retains_outer_error_and_ingress() {
    let selected = ingress("POST", "/api/sailing-recommendations");
    let PaidTerminalPreparation::Refused(failure) = prepare_paid_terminal_application(
        intake(selected, json_meta(100 * 1024 + 1)),
        |_| -> Result<IdentityFixture, DecodeFailure> { panic!("refused body selected a decoder") },
    ) else {
        panic!("oversized paid body was not refused")
    };
    assert_eq!(
        failure.ingress().request().target,
        "/api/sailing-recommendations"
    );
    assert!(matches!(
        failure.failure(),
        PaidTerminalBodyFailure::Bind(PaidIngressBodyBindError::Refused(_))
    ));
    let status_calls = Cell::new(0);
    let mut sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(failure) = failure
        .settle(
            BodyOutputReadiness::DrainRequired,
            || panic!("undrained refusal sampled status"),
            &mut sink,
        )
        .unwrap()
    else {
        panic!("metadata refusal did not wait for drain")
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        failure.settle(
            BodyOutputReadiness::Drained,
            || {
                status_calls.set(status_calls.get() + 1);
                WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false),
                }
            },
            &mut sink,
        ),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(status_calls.get(), 1);
    assert!(matches!(sink.events.first(), Some(SinkEvent::Status(413))));
}

/// Transport interruption retains the route and ordinary body error boundary.
#[test]
fn interrupted_paid_reader_preserves_outer_framing_failure() {
    // create independent failures because each readiness decision consumes custody
    let interrupted = || {
        let selected = ingress("POST", "/api/sailing-recommendations");
        let PaidTerminalPreparation::Read(reader) = prepare_paid_terminal_application(
            intake(selected, json_meta(7)),
            |_| -> Result<IdentityFixture, DecodeFailure> {
                panic!("identity body needs no decoder")
            },
        ) else {
            panic!("paid body did not select its reader")
        };
        reader.interrupted()
    };
    let failure = interrupted();
    assert_eq!(
        failure.ingress().request().target,
        "/api/sailing-recommendations"
    );
    assert_eq!(
        failure.failure(),
        PaidTerminalBodyFailure::Read(RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::Interrupted,
        })
    );
    let mut sink = Sink::default();
    assert!(matches!(
        failure.settle(
            BodyOutputReadiness::DrainRequired,
            || panic!("framing handoff sampled status"),
            &mut sink,
        ),
        Ok(BodyErrorOutput::Handoff(_))
    ));
    assert!(sink.events.is_empty());
    assert!(matches!(
        interrupted().settle(
            BodyOutputReadiness::TransportUnowned,
            || panic!("lost output sampled status"),
            &mut sink,
        ),
        Ok(BodyErrorOutput::TransportUnowned)
    ));
    assert!(sink.events.is_empty());
}

/// A streaming codec failure waits for drain before the ordinary 400 wire.
#[test]
fn paid_codec_failure_waits_for_drain_before_global_error() {
    let selected = ingress("POST", "/api/sailing-recommendations");
    let PaidTerminalPreparation::Read(reader) = prepare_paid_terminal_application(
        intake(
            selected,
            BodyMeta {
                coding: ContentCoding::Gzip,
                ..json_meta(7)
            },
        ),
        |_| Ok(FailingCodec),
    ) else {
        panic!("compressed paid body did not select its reader")
    };
    let failure = match reader.frame(RequestBodyFrame::Data(b"invalid")) {
        Err(failure) => failure,
        Ok(_) => panic!("failing codec retained a live reader"),
    };
    assert!(matches!(
        failure.failure(),
        PaidTerminalBodyFailure::Read(RequestBodyFailure::Decode(_))
    ));
    let mut sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(failure) = failure
        .settle(
            BodyOutputReadiness::DrainRequired,
            || panic!("undrained codec failure sampled status"),
            &mut sink,
        )
        .unwrap()
    else {
        panic!("codec failure did not wait for drain")
    };
    assert!(sink.events.is_empty());
    let status_calls = Cell::new(0);
    assert!(matches!(
        failure.settle(
            BodyOutputReadiness::Drained,
            || {
                status_calls.set(status_calls.get() + 1);
                WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false),
                }
            },
            &mut sink,
        ),
        Ok(BodyErrorOutput::Written)
    ));
    assert_eq!(status_calls.get(), 1);
    assert!(matches!(sink.events.first(), Some(SinkEvent::Status(400))));
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, SinkEvent::End(_)))
            .count(),
        1
    );
}

/// The bridge uses existing parser, finalizer, and writer owners exactly once.
#[test]
fn parser_error_finalizes_and_writes_once_without_paid_effects() {
    let request = accepted("/api/sailing-recommendations", b"invalid");
    let parser_calls = Rc::new(Cell::new(0));
    let status_calls = Rc::new(Cell::new(0));
    let mut parser = RejectingParser {
        calls: Rc::clone(&parser_calls),
    };
    let mut runtime = PaidIngressRuntime::new(
        SharedPaidRateLimits::new(Some("15"), || 0.0),
        Runtime {
            status_calls: Rc::clone(&status_calls),
            limit_calls: Rc::new(Cell::new(0)),
        },
    );
    let mut sink = Sink::default();
    let result = settle(request.execute(
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut runtime,
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        result,
        PaidTerminalExecution::Responded(PaidIngressRoute::SailingRecommendationV1)
    ));
    assert_eq!(parser_calls.get(), 1);
    assert_eq!(status_calls.get(), 1);
    assert!(matches!(sink.events.first(), Some(SinkEvent::Status(400))));
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, SinkEvent::End(_)))
            .count(),
        1
    );
}

/// Physical output refusal remains distinct after parser and finalization settle.
#[test]
fn output_failure_is_not_reclassified_as_paid_middleware() {
    let request = accepted("/api/sailing-recommendations", b"invalid");
    let parser_calls = Rc::new(Cell::new(0));
    let status_calls = Rc::new(Cell::new(0));
    let mut parser = RejectingParser {
        calls: Rc::clone(&parser_calls),
    };
    let mut runtime = PaidIngressRuntime::new(
        SharedPaidRateLimits::new(Some("15"), || 0.0),
        Runtime {
            status_calls: Rc::clone(&status_calls),
            limit_calls: Rc::new(Cell::new(0)),
        },
    );
    let mut sink = RefuseSink::default();
    let result = settle(request.execute(
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut runtime,
        &mut sink,
    ));
    // only the existing physical writer may originate this error
    match result {
        Err(PaidTerminalOutputError::Output(error)) => assert_eq!(error, "output-refused"),
        _ => panic!("physical output error changed ownership"),
    }
    assert_eq!(parser_calls.get(), 1);
    assert_eq!(status_calls.get(), 1);
    assert_eq!(sink.status_calls, 1);
}
