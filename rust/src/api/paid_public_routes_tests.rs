use std::{
    collections::VecDeque,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        fill_timing::FillTimingObservation,
        google_places_provider::{
            GooglePlacePrediction, GooglePlacesBodyOutcome, GooglePlacesEntry,
            GooglePlacesHttpRequest, GooglePlacesHttpResponse, GooglePlacesResponse,
            GooglePlacesSuggestions, GooglePlacesTelemetry, GooglePlacesTransportOutcome,
        },
        google_routes_provider::{
            GoogleRouteDestination, GoogleRouteResult, GoogleRoutesUsageEffects,
            GoogleRoutesUsageHandle, GoogleRoutesUsageOutcome,
        },
        sailing_recommendation_service::{
            SailingProviderAdmissionError, SailingRecommendationServiceEffects,
            SailingRecommendationTelemetry,
        },
        sailing_recommendation_wire::write_sailing_recommendation_payload,
        sailing_recommendations::{
            RecommendationOriginCandidate, SailingRecommendationApiEnvelope,
            SailingRecommendationResponseBody,
            generated_request::{
                RecommendationFailureReason, SailingRecommendationRequest, TravelMode,
            },
        },
    },
    jobs::{
        google_routes_usage_export::GoogleRoutesSku,
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
    },
    persistence::fill_timing_observation_read::FillTimingObservationReadInput,
};
use js_json_text::{Json, Kind};

/// retain one ordinary decoded scalar or object in an inert body view
enum JsonItem<'a> {
    Number(f64),
    String(&'a str),
    Object(&'a [(&'a str, usize)]),
}

/// expose a decoded body through the route-owned JSON projection contract
struct JsonGraph<'a>(&'a [JsonItem<'a>]);

impl Json for JsonGraph<'_> {
    type Node = usize;

    /// classify one decoded request node without coercion
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        // retain exact decoded scalar categories
        match self.0[node] {
            JsonItem::Number(value) => Kind::Number(value),
            JsonItem::String(value) => Kind::String(value),
            JsonItem::Object(_) => Kind::Object,
        }
    }

    /// expose one exact own object field
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        // nonobjects have no fields
        match self.0[node] {
            JsonItem::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            _ => None,
        }
    }

    /// reject arrays because these request fixtures contain no arrays
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// reject array access because these request fixtures contain no arrays
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

impl PaidPublicRequestJson for JsonGraph<'_> {
    /// report one decoded object's exact own-field count
    fn object_len(&self, node: Self::Node) -> Option<usize> {
        // nonobjects have no own-field count
        match self.0[node] {
            JsonItem::Object(fields) => Some(fields.len()),
            _ => None,
        }
    }
}

/// panic if address daily admission incorrectly reaches body projection
struct UnreachableJson;

impl Json for UnreachableJson {
    type Node = ();

    /// reject any classification attempted before address daily admission
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        panic!("address daily response must not classify the body")
    }

    /// reject any field lookup attempted before address daily admission
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        panic!("address daily response must not read body fields")
    }

    /// reject any array lookup attempted before address daily admission
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        panic!("address daily response must not read body arrays")
    }

    /// reject any array item attempted before address daily admission
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        panic!("address daily response must not read body array items")
    }
}

impl PaidPublicRequestJson for UnreachableJson {
    /// reject any key count attempted before address daily admission
    fn object_len(&self, _node: Self::Node) -> Option<usize> {
        panic!("address daily response must not count body fields")
    }
}

/// settle one deliberately ready fixture future without a runtime
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// build one exact address body admitted by the installed parser
fn address_candidate() -> AddressSuggestionInputCandidate {
    AddressSuggestionInputCandidate {
        has_unknown_keys: false,
        input: Some("  Seattle  ".into()),
        is_object: true,
        key_count: 1,
    }
}

/// build one exact recommendation body admitted by the canonical direction table
fn recommendation_candidate(mode: &str) -> SailingRecommendationRequestCandidate {
    SailingRecommendationRequestCandidate {
        arriving_terminal_id: Some("5".into()),
        buffer_minutes: Some(5.0),
        departing_terminal_id: Some("14".into()),
        has_unknown_keys: false,
        key_count: 5,
        mode: Some(mode.into()),
        origin: RecommendationOriginCandidate::Address {
            address: Some("  Synthetic origin  ".into()),
            has_unknown_keys: false,
            key_count: 2,
        },
    }
}

/// return one complete decoded Places prediction without external I/O
fn decoded_places() -> GooglePlacesBodyOutcome<()> {
    GooglePlacesBodyOutcome::Decoded(GooglePlacesResponse::Object {
        suggestions: Some(GooglePlacesSuggestions::Array(vec![
            GooglePlacesEntry::Place(GooglePlacePrediction {
                address: Some("A \"quoted\" place".into()),
                place_id: Some("ChIJ_synthetic".into()),
                primary_text: Some("A \"quoted\" place".into()),
                secondary_text: Some("Seattle, WA".into()),
            }),
        ])),
    })
}

/// own inert Places effects and expose their complete route-level order
struct AddressEffects {
    events: Vec<&'static str>,
    process_admitted: Result<bool, ()>,
    requests: Vec<GooglePlacesHttpRequest>,
    transport: VecDeque<GooglePlacesTransportOutcome<(), ()>>,
    bodies: VecDeque<GooglePlacesBodyOutcome<()>>,
}

impl AddressEffects {
    /// construct one successful local-only provider script
    fn successful() -> Self {
        Self {
            events: Vec::new(),
            process_admitted: Ok(true),
            requests: Vec::new(),
            transport: VecDeque::from([GooglePlacesTransportOutcome::Response(
                GooglePlacesHttpResponse {
                    body: (),
                    status: 200,
                },
            )]),
            bodies: VecDeque::from([decoded_places()]),
        }
    }
}

impl GoogleRoutesUsageEffects for AddressEffects {
    type Error = ();
    type Instant = i64;

    /// record accounting-open time after process admission
    fn usage_instant(&mut self) -> Self::Instant {
        self.events.push("usage-instant");
        1
    }

    /// open one inert usage handle before the provider fixture
    fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        _at: Self::Instant,
    ) -> impl Future<Output = Result<GoogleRoutesUsageHandle, Self::Error>> {
        self.events.push("usage-open");
        ready(Ok(GoogleRoutesUsageHandle {
            month: "2026-11".into(),
            sku,
        }))
    }

    /// settle the inert usage handle after response receipt
    fn complete_usage(
        &mut self,
        _handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> impl Future<Output = Result<(), Self::Error>> {
        assert_eq!(outcome, GoogleRoutesUsageOutcome::Success);
        self.events.push("usage-complete");
        ready(Ok(()))
    }
}

impl GooglePlacesProviderEffects for AddressEffects {
    type TransportError = ();
    type Body = ();

    /// advance a deterministic aggregate-only provider clock
    fn now_millis(&mut self) -> i64 {
        self.events.push("clock");
        self.events.len() as i64
    }

    /// return one typed provider fixture without network access
    fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> impl Future<Output = GooglePlacesTransportOutcome<Self::TransportError, Self::Body>> {
        self.events.push("provider-send");
        self.requests.push(request);
        ready(self.transport.pop_front().expect("one transport fixture"))
    }

    /// return one decoded provider fixture after settlement
    fn read_google_places_body(
        &mut self,
        _body: Self::Body,
    ) -> impl Future<Output = GooglePlacesBodyOutcome<Self::TransportError>> {
        self.events.push("provider-body");
        ready(self.bodies.pop_front().expect("one decoded body fixture"))
    }

    /// retain only that aggregate telemetry occurred
    fn record_google_places(&mut self, _telemetry: GooglePlacesTelemetry) {
        self.events.push("provider-telemetry");
    }
}

impl PaidPublicRouteStatus for AddressEffects {
    /// sample status only after every admitted provider effect has completed
    fn wsf_status(&mut self) -> WsfStatus {
        self.events.push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl AddressSuggestionRouteEffects for AddressEffects {
    type RouteError = ();

    /// execute the process bucket independently of daily admission
    fn admit_address_provider_call(&mut self) -> Result<bool, Self::RouteError> {
        self.events.push("process-admission");
        self.process_admitted
    }

    /// enable the inert typed provider fixture
    fn google_places_enabled(&mut self) -> bool {
        self.events.push("provider-enabled");
        true
    }

    /// supply only a synthetic server-side key to the inert fixture
    fn google_places_api_key(&mut self) -> String {
        self.events.push("provider-key");
        "fixture-key".into()
    }
}

/// own the disabled-service path and expose final status order
struct RecommendationEffects {
    events: Vec<&'static str>,
}

impl WsfCapacityProjectedTimingClock for RecommendationEffects {
    type Error = Infallible;
    type PacificServiceDate = &'static str;

    /// provide an inert clock for unused capacity projection methods
    fn local_now_seconds(&mut self) -> f64 {
        2_000_000_000.0
    }

    /// provide an inert service date for unused capacity projection methods
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        Ok("fixture-date")
    }
}

impl SailingRecommendationServiceEffects for RecommendationEffects {
    type ServiceError = ();

    /// freeze one request time before feature evaluation
    fn now_seconds(&mut self) -> f64 {
        self.events.push("service-now");
        2_000_000_000.0
    }

    /// exercise the actual default-off service boundary
    fn routing_enabled(&mut self) -> bool {
        self.events.push("service-enabled");
        false
    }

    /// keep the disabled path free of booth lookup work
    fn access_point(
        &mut self,
        _terminal_id: &str,
        _mode: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_ {
        panic!("disabled service must not resolve an access point");
        #[allow(unreachable_code)]
        ready(Ok(None))
    }

    /// keep the disabled path free of schedule reads
    fn schedule(
        &mut self,
        _departure_id: &str,
        _arrival_id: &str,
        _date: &str,
    ) -> impl Future<Output = Result<Option<WsfPublicScheduleRecord>, Self::ServiceError>> + '_
    {
        panic!("disabled service must not read schedules");
        #[allow(unreachable_code)]
        ready(Ok(None))
    }

    /// keep the disabled path free of process provider admission
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError> {
        panic!("disabled service must not admit provider work")
    }

    /// keep the disabled path free of provider work
    fn route(
        &mut self,
        _request: &SailingRecommendationRequest,
        _destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_ {
        panic!("disabled service must not call the provider");
        #[allow(unreachable_code)]
        ready(Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::ProviderUnavailable,
        )))
    }

    /// keep the disabled path free of capacity reads
    fn observations(
        &mut self,
        _input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_ {
        panic!("disabled service must not read observations");
        #[allow(unreachable_code)]
        ready(Ok(Vec::new()))
    }

    /// record the aggregate service event before status is sampled
    fn emit_telemetry(
        &mut self,
        _event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError> {
        self.events.push("service-telemetry");
        Ok(())
    }
}

impl PaidPublicRouteStatus for RecommendationEffects {
    /// sample final mutable status at the send boundary
    fn wsf_status(&mut self) -> WsfStatus {
        self.events.push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

#[test]
fn address_route_preserves_both_admissions_provider_order_and_final_status() {
    let mut effects = AddressEffects::successful();
    let response = settle(serve_address_suggestion_route(
        &mut effects,
        &address_candidate(),
        AddressSuggestionDailyAdmission::Admitted,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        effects.events,
        [
            "process-admission",
            "provider-key",
            "provider-enabled",
            "clock",
            "usage-instant",
            "usage-open",
            "provider-send",
            "usage-complete",
            "provider-body",
            "clock",
            "provider-telemetry",
            "status",
        ]
    );
    assert_eq!(effects.requests.len(), 1);
    let wire = write_address_suggestion_route_response(&response);
    assert_eq!(wire.status, 200);
    assert_eq!(wire.cache_control, "no-store");
    assert_eq!(wire.cdn_cache_control, "no-store");
    assert_eq!(wire.content_type, "application/json; charset=utf-8");
    assert_eq!(wire.surrogate_control, "no-store");
    assert_eq!(wire.x_robots_tag, "noindex, noarchive");
    assert_eq!(
        wire.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"available":true,"suggestions":[{"address":"A \"quoted\" place","placeId":"ChIJ_synthetic","primaryText":"A \"quoted\" place","secondaryText":"Seattle, WA"}]}}"#
    );
}

#[test]
fn address_daily_and_process_buckets_stop_at_their_own_boundaries() {
    let mut daily = AddressEffects::successful();
    let daily_response = settle(serve_address_suggestion_route(
        &mut daily,
        &address_candidate(),
        AddressSuggestionDailyAdmission::Limited,
    ));
    assert_eq!(daily_response.metadata.status, 429);
    assert_eq!(daily.events, ["status"]);

    let mut process = AddressEffects::successful();
    process.process_admitted = Ok(false);
    let process_response = settle(serve_address_suggestion_route(
        &mut process,
        &address_candidate(),
        AddressSuggestionDailyAdmission::Admitted,
    ));
    assert_eq!(process_response.metadata.status, 429);
    assert_eq!(process.events, ["process-admission", "status"]);
    assert_eq!(
        write_address_suggestion_route_response(&process_response).representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"available":false,"suggestions":[]}}"#
    );
}

#[test]
fn address_error_handler_retains_body_before_status() {
    let mut effects = AddressEffects::successful();
    let response = settle(serve_address_suggestion_route(
        &mut effects,
        &address_candidate(),
        AddressSuggestionDailyAdmission::Failed,
    ));
    assert_eq!(effects.events, ["status"]);
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        write_address_suggestion_route_response(&response).representation(),
        br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

#[test]
fn recommendation_route_samples_status_after_the_actual_service() {
    let mut effects = RecommendationEffects { events: Vec::new() };
    let response = settle(serve_sailing_recommendation_route(
        &mut effects,
        recommendation_candidate("drive"),
        "/v2",
        SailingRecommendationDailyAdmission::Admitted,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        effects.events,
        [
            "service-now",
            "service-enabled",
            "service-telemetry",
            "status"
        ]
    );
    let payload = match &response.envelope {
        SailingRecommendationApiEnvelope::Route {
            body: SailingRecommendationResponseBody::Recommendation(payload),
            ..
        } => write_sailing_recommendation_payload(payload).expect("canonical payload"),
        _ => panic!("service response should be a route payload"),
    };
    let mut expected =
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":"#.to_vec();
    expected.extend_from_slice(&payload);
    expected.push(b'}');
    let wire = write_sailing_recommendation_route_response(&response).expect("route wire");
    assert_eq!(wire.representation(), expected);
}

#[test]
fn recommendation_paths_share_daily_identity_and_skip_service_when_limited() {
    let candidate = recommendation_candidate("transit");
    let mut v1_effects = RecommendationEffects { events: Vec::new() };
    let v1 = settle(serve_sailing_recommendation_route(
        &mut v1_effects,
        candidate.clone(),
        "/",
        SailingRecommendationDailyAdmission::Limited {
            observed_at: 2_000_000_000.0,
        },
    ));
    let mut v2_effects = RecommendationEffects { events: Vec::new() };
    let v2 = settle(serve_sailing_recommendation_route(
        &mut v2_effects,
        candidate,
        "/v2",
        SailingRecommendationDailyAdmission::Limited {
            observed_at: 2_000_000_000.0,
        },
    ));
    assert_eq!(v1_effects.events, ["status"]);
    assert_eq!(v2_effects.events, ["status"]);
    assert_eq!(v1.metadata.status, 429);
    assert_eq!(v2.metadata.status, 429);
    assert_eq!(v1.envelope, v2.envelope);
    assert_eq!(
        write_sailing_recommendation_route_response(&v1)
            .expect("v1 quota wire")
            .representation(),
        write_sailing_recommendation_route_response(&v2)
            .expect("v2 quota wire")
            .representation()
    );
}

#[test]
fn recommendation_fixed_errors_preserve_route_and_handler_order() {
    let mut invalid_effects = RecommendationEffects { events: Vec::new() };
    let mut invalid = recommendation_candidate("drive");
    invalid.has_unknown_keys = true;
    invalid.key_count = 6;
    let invalid_response = settle(serve_sailing_recommendation_route(
        &mut invalid_effects,
        invalid,
        "/",
        SailingRecommendationDailyAdmission::Admitted,
    ));
    assert_eq!(invalid_effects.events, ["status"]);
    assert_eq!(
        write_sailing_recommendation_route_response(&invalid_response)
            .expect("invalid wire")
            .representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"invalid_request"}}"#
    );

    let mut failed_effects = RecommendationEffects { events: Vec::new() };
    let failed_response = settle(serve_sailing_recommendation_route(
        &mut failed_effects,
        recommendation_candidate("drive"),
        "/",
        SailingRecommendationDailyAdmission::Failed,
    ));
    assert_eq!(failed_effects.events, ["status"]);
    assert_eq!(
        write_sailing_recommendation_route_response(&failed_response)
            .expect("failed wire")
            .representation(),
        br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

// decoded JSON entrypoints project directly into the actual provider and service routes
#[test]
fn decoded_json_entrypoints_use_the_route_owned_projection() {
    let mut daily_effects = AddressEffects::successful();
    let daily_response = settle(serve_address_suggestion_json_route(
        &mut daily_effects,
        &UnreachableJson,
        (),
        AddressSuggestionDailyAdmission::Limited,
    ));
    assert_eq!(daily_response.metadata.status, 429);
    assert_eq!(daily_effects.events, ["status"]);

    let mut failed_recommendation_effects = RecommendationEffects { events: Vec::new() };
    let failed_recommendation = settle(serve_sailing_recommendation_json_route(
        &mut failed_recommendation_effects,
        &UnreachableJson,
        (),
        "/v2",
        SailingRecommendationDailyAdmission::Failed,
    ));
    assert_eq!(failed_recommendation.metadata.status, 500);
    assert_eq!(failed_recommendation_effects.events, ["status"]);

    let address = JsonGraph(&[
        JsonItem::Object(&[("input", 1)]),
        JsonItem::String(" Seattle "),
    ]);
    let mut address_effects = AddressEffects::successful();
    let address_response = settle(serve_address_suggestion_json_route(
        &mut address_effects,
        &address,
        0,
        AddressSuggestionDailyAdmission::Admitted,
    ));
    assert_eq!(address_response.metadata.status, 200);
    assert_eq!(address_effects.events.last(), Some(&"status"));
    assert_eq!(address_effects.requests.len(), 1);
    assert!(
        write_address_suggestion_route_response(&address_response)
            .representation()
            .starts_with(br#"{"wsfStatus":{"#)
    );

    let recommendation = JsonGraph(&[
        JsonItem::Object(&[
            ("arrivingTerminalId", 1),
            ("bufferMinutes", 2),
            ("departingTerminalId", 3),
            ("mode", 4),
            ("origin", 5),
        ]),
        JsonItem::String("5"),
        JsonItem::Number(5.0),
        JsonItem::String("14"),
        JsonItem::String("transit"),
        JsonItem::Object(&[("kind", 6), ("address", 7)]),
        JsonItem::String("address"),
        JsonItem::String(" Synthetic origin "),
    ]);
    let mut limited_recommendation_effects = RecommendationEffects { events: Vec::new() };
    let limited_recommendation = settle(serve_sailing_recommendation_json_route(
        &mut limited_recommendation_effects,
        &recommendation,
        0,
        "/v2",
        SailingRecommendationDailyAdmission::Limited {
            observed_at: 2_000_000_000.0,
        },
    ));
    // limited calls still project the canonical mode for their quota body
    match limited_recommendation.envelope {
        SailingRecommendationApiEnvelope::Route {
            body: SailingRecommendationResponseBody::Recommendation(payload),
            ..
        } => assert_eq!(payload.mode, TravelMode::Transit),
        _ => panic!("limited decoded route should return one quota payload"),
    }
    assert_eq!(limited_recommendation_effects.events, ["status"]);

    let mut recommendation_effects = RecommendationEffects { events: Vec::new() };
    let recommendation_response = settle(serve_sailing_recommendation_json_route(
        &mut recommendation_effects,
        &recommendation,
        0,
        "/v2",
        SailingRecommendationDailyAdmission::Admitted,
    ));
    assert_eq!(recommendation_response.metadata.status, 200);
    assert_eq!(
        recommendation_effects.events,
        [
            "service-now",
            "service-enabled",
            "service-telemetry",
            "status"
        ]
    );
    assert!(
        write_sailing_recommendation_route_response(&recommendation_response)
            .expect("decoded route wire")
            .representation()
            .starts_with(br#"{"wsfStatus":{"#)
    );
}
