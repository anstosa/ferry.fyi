//! Bind ordinary paid ingress to the installed limiter and public-route owners.

use std::future::Future;

use crate::{
    api::{
        address_suggestions::{AddressSuggestionDailyAdmission, AddressSuggestionInputCandidate},
        google_places_provider::{
            GooglePlacesBodyOutcome, GooglePlacesHttpRequest, GooglePlacesProviderEffects,
            GooglePlacesTelemetry, GooglePlacesTransportOutcome,
        },
        google_routes_provider::GoogleRoutesUsageEffects,
        paid_public_request_json::PaidPublicRequestJson,
        paid_public_routes::{
            AddressSuggestionRouteEffects, PaidPublicRouteStatus, PaidPublicWireResponse,
            SailingRecommendationDailyAdmission, serve_address_suggestion_json_route,
            serve_address_suggestion_minute_limit_route, serve_address_suggestion_route,
            serve_sailing_recommendation_daily_limit_json_route,
            serve_sailing_recommendation_daily_limit_route,
            serve_sailing_recommendation_json_route,
            serve_sailing_recommendation_minute_limit_json_route,
            serve_sailing_recommendation_minute_limit_route, serve_sailing_recommendation_route,
            write_address_suggestion_route_response, write_paid_public_api_error,
            write_sailing_recommendation_route_response,
        },
        sailing_recommendation_service::{
            SailingProviderAdmissionError, SailingRecommendationServiceEffects,
            SailingRecommendationTelemetry,
        },
        sailing_recommendations::{
            RecommendationOriginCandidate, SailingRecommendationRequestCandidate,
            generated_request::{SailingRecommendationRequest, TravelMode},
        },
    },
    contract::WsfStatus,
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

use super::{
    api_policy::{
        ApiClass, ApiError, ApiOriginRequest, CorsPreflight, CorsResponse, ErrorHints,
        OriginGuardOutcome, RequestOrigin, ResponseStage, api_error, api_not_found,
        apply_api_origin_policy,
    },
    body_policy::{BodyMeta, BodyProfile},
    bounded_body_buffer::AcceptedBodyRepresentation,
    cache::CachePolicy,
    framed_request_body::DrainedBodyOutput,
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission, IngressBodyPlan,
        IngressBodyRefusal, prepare_body,
    },
    ingress_dispatch::{
        ApiErrorBoundary, BoundIngress, IngressBody, IngressMount, IngressRequest, mounted_path,
    },
    paid_rate_limits::{
        PaidMinuteAdmission, PaidProviderPost, PaidRateLimitError, SailingDailyLimitAdmission,
        SharedPaidRateLimits,
    },
    paid_response::{PaidPostCors, PaidPublicResponse, finalize_paid_response_for_method},
    rate_limit::{Draft8Headers, IpPartition},
};

use crate::api::fill_timing::FillTimingObservation;
use crate::api::google_routes_provider::{GoogleRouteDestination, GoogleRouteResult};

/// the registered post, automatic options or fallback in the paid middleware family
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidIngressRoute {
    AddressSuggestion,
    SailingRecommendationV1,
    SailingRecommendationV2,
    /// answer only the installed router registration after the shared minute admission
    AutomaticOptions {
        family: PaidProviderPost,
        private: bool,
    },
    /// use only the shared minute quota and then the ordinary 404
    Unmatched(PaidProviderPost),
}

impl PaidIngressRoute {
    /// Select the limiter family shared by recommendation protocol aliases.
    const fn limit_route(self) -> PaidProviderPost {
        match self {
            Self::AddressSuggestion => PaidProviderPost::AddressSuggestion,
            Self::SailingRecommendationV1 | Self::SailingRecommendationV2 => {
                PaidProviderPost::SailingRecommendation
            }
            Self::AutomaticOptions { family, .. } | Self::Unmatched(family) => family,
        }
    }
}

/// One complete accepted representation bound to its sealed paid route.
pub struct PaidIngressAcceptedBody<'request> {
    representation: AcceptedBodyRepresentation,
    request: IngressRequest<'request>,
}

/// One parser fallthrough proven by the selected global body capability.
pub struct PaidIngressUnselectedBody<'request> {
    request: IngressRequest<'request>,
}

/// Body state emitted only after the globally selected parser has settled.
pub enum PaidIngressBody<'request> {
    Unowned,
    Unselected(PaidIngressUnselectedBody<'request>),
    Accepted(PaidIngressAcceptedBody<'request>),
}

/// Refuse body state that is absent, belongs elsewhere, or still needs reading.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidIngressBodyBindError {
    NotSelected,
    InconsistentSelection,
    RepresentationRequired,
    Refused(IngressBodyRefusal),
}

/// Bind one completed global representation to the same sealed paid ingress.
pub fn bind_paid_ingress_body<'request>(
    ingress: &BoundIngress<'request>,
    representation: AcceptedBodyRepresentation,
) -> Result<PaidIngressBody<'request>, PaidIngressBodyBindError> {
    // accept representation custody only for the exact paid owner
    if select_paid_route(ingress).is_none() {
        return Err(PaidIngressBodyBindError::NotSelected);
    }
    let owner = representation.accepted();
    // accept only complete bytes released by the exact ordinary global parser
    if owner.profile != BodyProfile::CommonJson
        || owner.parser_owner != BodyParserOwner::Global
        || owner.error_boundary != BodyErrorBoundary::OrdinaryApi
        || owner.bytes != representation.bytes().len()
    {
        return Err(PaidIngressBodyBindError::InconsistentSelection);
    }
    Ok(PaidIngressBody::Accepted(PaidIngressAcceptedBody {
        representation,
        request: ingress.request(),
    }))
}

/// Mint parser fallthrough only from the actual selected body admission.
pub fn prepare_unselected_paid_ingress_body<'request>(
    ingress: &BoundIngress<'request>,
    meta: BodyMeta<'_>,
) -> Result<PaidIngressBody<'request>, PaidIngressBodyBindError> {
    // other owners cannot use this parser fallthrough token
    if select_paid_route(ingress).is_none() {
        return Err(PaidIngressBodyBindError::NotSelected);
    }
    let IngressBodyPlan::Immediate(capability) = prepare_body(ingress.selection()) else {
        return Err(PaidIngressBodyBindError::InconsistentSelection);
    };
    match capability.admit(meta) {
        IngressBodyAdmission::Unselected {
            profile: BodyProfile::CommonJson,
            parser_owner: BodyParserOwner::Global,
            error_boundary: BodyErrorBoundary::OrdinaryApi,
        } => Ok(PaidIngressBody::Unselected(PaidIngressUnselectedBody {
            request: ingress.request(),
        })),
        IngressBodyAdmission::Unselected { .. } => {
            Err(PaidIngressBodyBindError::InconsistentSelection)
        }
        IngressBodyAdmission::Read(_) => Err(PaidIngressBodyBindError::RepresentationRequired),
        IngressBodyAdmission::Refused(refusal) => Err(PaidIngressBodyBindError::Refused(refusal)),
    }
}

/// One decoded JSON owner and its root handle.
pub trait PaidIngressDecodedJson {
    type Json: PaidPublicRequestJson;

    /// Borrow the parser-owned decoded view without moving transient values.
    fn decoded(&self) -> (&Self::Json, <Self::Json as js_json_text::Json>::Node);
}

/// Fixed parser outcomes that can cross the ordinary API error boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidIngressJsonFailure {
    InvalidRequest,
    InternalError,
}

/// Keep physical JSON syntax parsing outside this transport-neutral composition.
pub trait PaidIngressJsonParser {
    type Decoded<'body>: PaidIngressDecodedJson
    where
        Self: 'body;

    /// Decode only a complete globally admitted representation.
    fn decode<'body>(
        &'body mut self,
        body: &'body [u8],
    ) -> Result<Self::Decoded<'body>, PaidIngressJsonFailure>;
}

/// Supply independent limiter clocks at their exact installed call sites.
pub trait PaidIngressClock {
    /// Sample one trusted wall-clock millisecond observation.
    fn paid_limit_now_ms(&mut self) -> u64;
}

/// Supply the address provider limiter's independent wall-clock observation.
pub trait PaidAddressClock {
    /// Sample one trusted wall-clock second observation after request validation.
    fn paid_address_now_seconds(&mut self) -> f64;
}

impl<T: SailingRecommendationServiceEffects> PaidAddressClock for T {
    /// Reuse the installed paid runtime clock for the full paid composition.
    fn paid_address_now_seconds(&mut self) -> f64 {
        self.now_seconds()
    }
}

/// One wire or policy error awaiting the single physical-response finalizer.
enum PaidIngressTerminalKind {
    Wire(PaidPublicWireResponse),
    ApiError(ApiError<'static>),
}

/// Retain owned limit metadata until the physical writer finishes borrowing it.
pub struct PaidIngressTerminal<'a> {
    method: &'a str,
    cache: CachePolicy,
    cors: PaidPostCors<'a>,
    limits: Vec<Draft8Headers>,
    route: PaidIngressRoute,
    terminal: PaidIngressTerminalKind,
}

impl<'a> PaidIngressTerminal<'a> {
    /// Identify the selected paid route without exposing a second response path.
    pub const fn route(&self) -> PaidIngressRoute {
        self.route
    }

    /// Finalize once while sampling WSF status only for a pending API error.
    pub fn finalize(self, wsf_status: impl FnOnce() -> WsfStatus) -> PaidPublicResponse<'a> {
        let wire = match self.terminal {
            PaidIngressTerminalKind::Wire(wire) => wire,
            PaidIngressTerminalKind::ApiError(error) => {
                write_paid_public_api_error(error, wsf_status())
            }
        };
        finalize_paid_response_for_method(self.method, wire, self.cors, self.limits, self.cache)
    }
}

/// Transport-neutral terminal selected by the paid ingress composition.
pub enum PaidIngressDispatch<'a> {
    NotSelected(PaidIngressBody<'a>),
    InconsistentBody,
    CorsPreflight {
        route: PaidIngressRoute,
        cors: CorsResponse<'a>,
        preflight: CorsPreflight<'a>,
    },
    RouterOptions {
        family: PaidProviderPost,
        minute: Draft8Headers,
        private: bool,
    },
    Terminal(PaidIngressTerminal<'a>),
}

/// Preserve request preflight headers beside the trusted origin observation.
pub struct PaidIngressOriginInput<'request> {
    pub origin: RequestOrigin<'request>,
    pub requested_method: Option<&'request str>,
    pub requested_headers: Option<&'request str>,
}

impl<'request> From<RequestOrigin<'request>> for PaidIngressOriginInput<'request> {
    /// A direct paid dispatch with no preflight headers retains the original values.
    fn from(origin: RequestOrigin<'request>) -> Self {
        Self {
            origin,
            requested_method: None,
            requested_headers: None,
        }
    }
}

/// Hold the actual limiter owner beside all paid route effects.
pub struct PaidIngressRuntime<R> {
    limits: SharedPaidRateLimits,
    runtime: R,
}

impl<R> PaidIngressRuntime<R> {
    /// Join limiter and route owners without running any request effect.
    pub const fn new(limits: SharedPaidRateLimits, runtime: R) -> Self {
        Self { limits, runtime }
    }

    /// Recover both owners after the physical runtime shuts down.
    pub fn into_parts(self) -> (SharedPaidRateLimits, R) {
        (self.limits, self.runtime)
    }

    /// Borrow the installed route effects for orderly adapter shutdown.
    pub const fn route_effects(&self) -> &R {
        &self.runtime
    }
}

/// Preserve shared limiter failure separately from unused runtime injection errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidIngressAddressRouteError<E> {
    Runtime(E),
    RateLimit(PaidRateLimitError),
}

impl<R: GoogleRoutesUsageEffects> GoogleRoutesUsageEffects for PaidIngressRuntime<R> {
    type Error = R::Error;
    type Instant = R::Instant;

    /// Delegate the accounting clock without changing its instant type.
    fn usage_instant(&mut self) -> Self::Instant {
        self.runtime.usage_instant()
    }

    /// Delegate the durable usage-open transaction before provider work.
    fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> impl Future<Output = Result<GoogleRoutesUsageHandle, Self::Error>> {
        self.runtime.open_usage(sku, at)
    }

    /// Delegate only a definitely settled usage completion.
    fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> impl Future<Output = Result<(), Self::Error>> {
        self.runtime.complete_usage(handle, outcome)
    }
}

impl<R: GooglePlacesProviderEffects> GooglePlacesProviderEffects for PaidIngressRuntime<R> {
    type TransportError = R::TransportError;
    type Body = R::Body;

    /// Delegate the Places diagnostic clock after validation and process admission.
    fn now_millis(&mut self) -> i64 {
        self.runtime.now_millis()
    }

    /// Delegate the already closed fixed-host Places request.
    fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> impl Future<Output = GooglePlacesTransportOutcome<Self::TransportError, Self::Body>> {
        self.runtime.send_google_places(request)
    }

    /// Delegate settled Places body decoding without exposing raw bytes here.
    fn read_google_places_body(
        &mut self,
        body: Self::Body,
    ) -> impl Future<Output = GooglePlacesBodyOutcome<Self::TransportError>> {
        self.runtime.read_google_places_body(body)
    }

    /// Delegate only the privacy-safe Places telemetry object.
    fn record_google_places(&mut self, telemetry: GooglePlacesTelemetry) {
        self.runtime.record_google_places(telemetry);
    }
}

impl<R: PaidPublicRouteStatus> PaidPublicRouteStatus for PaidIngressRuntime<R> {
    /// Sample final WSF status at the same route-owned response boundary.
    fn wsf_status(&mut self) -> WsfStatus {
        self.runtime.wsf_status()
    }
}

impl<R> AddressSuggestionRouteEffects for PaidIngressRuntime<R>
where
    R: AddressSuggestionRouteEffects + PaidAddressClock,
{
    type RouteError = PaidIngressAddressRouteError<R::RouteError>;

    /// Use the same held limiter owner only after route validation succeeds.
    fn admit_address_provider_call(&mut self) -> Result<bool, Self::RouteError> {
        let now_seconds = self.runtime.paid_address_now_seconds();
        self.limits
            .admit_address_provider_call(now_seconds)
            .map_err(PaidIngressAddressRouteError::RateLimit)
    }

    /// Delegate the explicit default-off Places configuration gate.
    fn google_places_enabled(&mut self) -> bool {
        self.runtime.google_places_enabled()
    }

    /// Delegate the server-owned Places credential copy.
    fn google_places_api_key(&mut self) -> String {
        self.runtime.google_places_api_key()
    }
}

impl<R: WsfCapacityProjectedTimingClock> WsfCapacityProjectedTimingClock for PaidIngressRuntime<R> {
    type Error = R::Error;
    type PacificServiceDate = R::PacificServiceDate;

    /// Delegate the capacity model's local clock observation.
    fn local_now_seconds(&mut self) -> f64 {
        self.runtime.local_now_seconds()
    }

    /// Delegate the trusted Pacific service-date projection.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.runtime.pacific_service_date(epoch_seconds)
    }
}

impl<R: SailingRecommendationServiceEffects> SailingRecommendationServiceEffects
    for PaidIngressRuntime<R>
{
    type ServiceError = R::ServiceError;

    /// Delegate the route wall clock independently at each source call site.
    fn now_seconds(&mut self) -> f64 {
        self.runtime.now_seconds()
    }

    /// Delegate the default-off routing configuration gate.
    fn routing_enabled(&mut self) -> bool {
        self.runtime.routing_enabled()
    }

    /// Delegate terminal access-point resolution after request validation.
    fn access_point(
        &mut self,
        terminal_id: &str,
        mode: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_ {
        self.runtime.access_point(terminal_id, mode)
    }

    /// Delegate the selected directed schedule read.
    fn schedule(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        date: &str,
    ) -> impl Future<Output = Result<Option<WsfPublicScheduleRecord>, Self::ServiceError>> + '_
    {
        self.runtime.schedule(departure_id, arrival_id, date)
    }

    /// Use the same held limiter owner only after service validation succeeds.
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError> {
        let now_seconds = self.runtime.now_seconds();
        self.limits
            .admit_sailing_provider_call(now_seconds)
            .map_err(|_| SailingProviderAdmissionError)
    }

    /// Delegate the already accounted typed Routes request.
    fn route(
        &mut self,
        request: &SailingRecommendationRequest,
        destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_ {
        self.runtime.route(request, destination)
    }

    /// Delegate capacity observations after the provider result freezes the schedule.
    fn observations(
        &mut self,
        input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_ {
        self.runtime.observations(input)
    }

    /// Delegate only fixed aggregate recommendation telemetry.
    fn emit_telemetry(
        &mut self,
        event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError> {
        self.runtime.emit_telemetry(event)
    }
}

/// Continue only after shared body, origin, and minute admission is complete.
enum PaidRouteContinuation {
    Wire(PaidPublicWireResponse, Vec<Draft8Headers>),
    Failure(Vec<Draft8Headers>),
    NotFound(Vec<Draft8Headers>),
    Inconsistent,
}

/// Run the complete installed route-specific continuation after common paid admission.
async fn complete_full_paid_route<D, R>(
    route: PaidIngressRoute,
    minute: PaidMinuteAdmission,
    decoded: Option<&D>,
    trusted_partition: IpPartition,
    partition_digest: [u8; 6],
    mut limit_headers: Vec<Draft8Headers>,
    runtime: &mut PaidIngressRuntime<R>,
) -> PaidRouteContinuation
where
    D: PaidIngressDecodedJson,
    R: AddressSuggestionRouteEffects + PaidIngressClock + SailingRecommendationServiceEffects,
{
    match minute {
        PaidMinuteAdmission::AddressSuggestionLimited => {
            let response = serve_address_suggestion_minute_limit_route(runtime);
            PaidRouteContinuation::Wire(
                write_address_suggestion_route_response(&response),
                limit_headers,
            )
        }
        PaidMinuteAdmission::SailingRecommendationLimited => {
            match sailing_minute_response(runtime, decoded) {
                Ok(wire) => PaidRouteContinuation::Wire(wire, limit_headers),
                Err(()) => PaidRouteContinuation::Failure(limit_headers),
            }
        }
        PaidMinuteAdmission::Admitted => match route {
            PaidIngressRoute::AddressSuggestion => {
                let daily_now_ms = runtime.runtime.paid_limit_now_ms();
                let daily = match runtime
                    .limits
                    .admit_address_daily(trusted_partition, daily_now_ms)
                {
                    Ok(daily) => daily,
                    Err(_) => return PaidRouteContinuation::Failure(limit_headers),
                };
                limit_headers.push(daily.metadata.draft8_headers(partition_digest));
                match address_response(runtime, decoded, daily.admission).await {
                    Ok(wire) => PaidRouteContinuation::Wire(wire, limit_headers),
                    Err(()) => PaidRouteContinuation::Failure(limit_headers),
                }
            }
            PaidIngressRoute::SailingRecommendationV1
            | PaidIngressRoute::SailingRecommendationV2 => {
                let daily_now_ms = runtime.runtime.paid_limit_now_ms();
                let daily = match runtime
                    .limits
                    .admit_sailing_daily(trusted_partition, daily_now_ms)
                {
                    Ok(daily) => daily,
                    Err(_) => return PaidRouteContinuation::Failure(limit_headers),
                };
                limit_headers.push(daily.metadata.draft8_headers(partition_digest));
                let result = match daily.admission {
                    SailingDailyLimitAdmission::Admitted => {
                        let mounted_path = match route {
                            PaidIngressRoute::SailingRecommendationV2 => "/v2",
                            _ => "/",
                        };
                        sailing_response(
                            runtime,
                            decoded,
                            mounted_path,
                            SailingRecommendationDailyAdmission::Admitted,
                        )
                        .await
                    }
                    SailingDailyLimitAdmission::Limited => {
                        sailing_daily_limit_response(runtime, decoded)
                    }
                };
                match result {
                    Ok(wire) => PaidRouteContinuation::Wire(wire, limit_headers),
                    Err(()) => PaidRouteContinuation::Failure(limit_headers),
                }
            }
            PaidIngressRoute::Unmatched(_) => PaidRouteContinuation::NotFound(limit_headers),
            PaidIngressRoute::AutomaticOptions { .. } => PaidRouteContinuation::Inconsistent,
        },
    }
}

/// Run only the address route-specific continuation after common paid admission.
async fn complete_address_paid_route<D, R>(
    route: PaidIngressRoute,
    minute: PaidMinuteAdmission,
    decoded: Option<&D>,
    trusted_partition: IpPartition,
    partition_digest: [u8; 6],
    mut limit_headers: Vec<Draft8Headers>,
    runtime: &mut PaidIngressRuntime<R>,
) -> PaidRouteContinuation
where
    D: PaidIngressDecodedJson,
    R: AddressSuggestionRouteEffects + PaidAddressClock + PaidIngressClock,
{
    // the shared owner checked this exact route before any body or limiter work
    if route != PaidIngressRoute::AddressSuggestion {
        return PaidRouteContinuation::Inconsistent;
    }
    match minute {
        PaidMinuteAdmission::AddressSuggestionLimited => {
            let response = serve_address_suggestion_minute_limit_route(runtime);
            PaidRouteContinuation::Wire(
                write_address_suggestion_route_response(&response),
                limit_headers,
            )
        }
        PaidMinuteAdmission::Admitted => {
            let daily_now_ms = runtime.runtime.paid_limit_now_ms();
            let daily = match runtime
                .limits
                .admit_address_daily(trusted_partition, daily_now_ms)
            {
                Ok(daily) => daily,
                Err(_) => return PaidRouteContinuation::Failure(limit_headers),
            };
            limit_headers.push(daily.metadata.draft8_headers(partition_digest));
            match address_response(runtime, decoded, daily.admission).await {
                Ok(wire) => PaidRouteContinuation::Wire(wire, limit_headers),
                Err(()) => PaidRouteContinuation::Failure(limit_headers),
            }
        }
        PaidMinuteAdmission::SailingRecommendationLimited => PaidRouteContinuation::Inconsistent,
    }
}

/// Share route selection, body parsing, origin policy, and minute admission exactly once.
macro_rules! dispatch_paid_admission {
    (
        $ingress:ident, $body:ident, $parser:ident, $origin:ident,
        $trusted_partition:ident, $partition_digest:ident, $runtime:ident,
        $owns:expr, $completion:ident
    ) => {{
        let Some(route) = select_paid_route($ingress) else {
            return PaidIngressDispatch::NotSelected($body);
        };
        // a narrow continuation declines before body parsing, origin policy, or quota effects
        if !($owns)(route) {
            return PaidIngressDispatch::NotSelected($body);
        }
        let request = $ingress.request();
        let cache = $ingress.selection().cache;
        let bytes = match $body {
            PaidIngressBody::Unowned => return PaidIngressDispatch::InconsistentBody,
            PaidIngressBody::Unselected(body) => {
                // fallthrough cannot be replayed into a different request head
                if body.request != request {
                    return PaidIngressDispatch::InconsistentBody;
                }
                None
            }
            PaidIngressBody::Accepted(body) => {
                // complete bytes cannot be replayed into another paid head
                if body.request != request {
                    return PaidIngressDispatch::InconsistentBody;
                }
                let (_owner, bytes) = body.representation.into_parts();
                Some(bytes)
            }
        };
        let decoded = match bytes.as_deref() {
            Some(bytes) => match $parser.decode(bytes) {
                Ok(decoded) => Some(decoded),
                Err(failure) => {
                    let status = match failure {
                        PaidIngressJsonFailure::InvalidRequest => 400.0,
                        PaidIngressJsonFailure::InternalError => 500.0,
                    };
                    return api_failure(
                        route,
                        $ingress,
                        PaidPostCors::before_origin_policy(),
                        ResponseStage::BeforeApiWrapper,
                        status,
                        Vec::new(),
                    );
                }
            },
            None => None,
        };
        let origin = $origin.into();
        let (cors, origin_outcome) = apply_api_origin_policy(ApiOriginRequest {
            method: request.method,
            original_url: request.target,
            path: request.target,
            requested_method: origin.requested_method,
            requested_headers: origin.requested_headers,
            origin: origin.origin,
        });
        // the cors adapter and both origin guards precede every paid limiter
        match origin_outcome {
            OriginGuardOutcome::Continue => {}
            OriginGuardOutcome::SensitivePreflightDenied(error)
            | OriginGuardOutcome::PaidOriginDenied(error) => {
                let Some(cors) = PaidPostCors::from_origin_policy(cors) else {
                    return PaidIngressDispatch::InconsistentBody;
                };
                return PaidIngressDispatch::Terminal(PaidIngressTerminal {
                    method: request.method,
                    cache,
                    cors,
                    limits: Vec::new(),
                    route,
                    terminal: PaidIngressTerminalKind::ApiError(error),
                });
            }
            OriginGuardOutcome::CorsPreflightEnded => {
                return PaidIngressDispatch::CorsPreflight {
                    route,
                    cors,
                    preflight: cors
                        .terminal_preflight
                        .expect("enabled paid cors preflight"),
                };
            }
        }
        let Some(cors) = PaidPostCors::from_origin_policy(cors) else {
            return PaidIngressDispatch::InconsistentBody;
        };
        let minute_now_ms = $runtime.runtime.paid_limit_now_ms();
        let minute = match $runtime.limits.admit_minute(
            route.limit_route(),
            $trusted_partition,
            minute_now_ms,
        ) {
            Ok(minute) => minute,
            Err(_) => {
                return api_failure(
                    route,
                    $ingress,
                    cors,
                    ResponseStage::AfterApiWrapper,
                    500.0,
                    Vec::new(),
                );
            }
        };
        let minute_headers = minute.metadata.draft8_headers($partition_digest);
        // the child router's direct options response never runs post-specific middleware
        if let PaidIngressRoute::AutomaticOptions { family, private } = route
            && minute.admission == PaidMinuteAdmission::Admitted
        {
            return PaidIngressDispatch::RouterOptions {
                family,
                minute: minute_headers,
                private,
            };
        }
        match $completion(
            route,
            minute.admission,
            decoded.as_ref(),
            $trusted_partition,
            $partition_digest,
            vec![minute_headers],
            $runtime,
        )
        .await
        {
            PaidRouteContinuation::Wire(wire, limits) => {
                PaidIngressDispatch::Terminal(PaidIngressTerminal {
                    method: request.method,
                    cache,
                    cors,
                    limits,
                    route,
                    terminal: PaidIngressTerminalKind::Wire(wire),
                })
            }
            PaidRouteContinuation::Failure(limits) => api_failure(
                route,
                $ingress,
                cors,
                ResponseStage::AfterApiWrapper,
                500.0,
                limits,
            ),
            PaidRouteContinuation::NotFound(limits) => {
                PaidIngressDispatch::Terminal(PaidIngressTerminal {
                    method: request.method,
                    cache,
                    cors,
                    limits,
                    route,
                    terminal: PaidIngressTerminalKind::ApiError(api_not_found(
                        ApiClass::PaidProvider,
                        ResponseStage::AfterApiWrapper,
                    )),
                })
            }
            PaidRouteContinuation::Inconsistent => PaidIngressDispatch::InconsistentBody,
        }
    }};
}

/// Execute the full paid composition through the shared admission prefix.
#[expect(
    clippy::too_many_arguments,
    reason = "the transport witness and existing bound head, parser and quota owners are explicit"
)]
pub async fn dispatch_paid_ingress<'a, P, R>(
    _drained: DrainedBodyOutput,
    ingress: &BoundIngress<'a>,
    body: PaidIngressBody<'a>,
    parser: &mut P,
    origin: impl Into<PaidIngressOriginInput<'a>>,
    trusted_partition: IpPartition,
    partition_digest: [u8; 6],
    runtime: &mut PaidIngressRuntime<R>,
) -> PaidIngressDispatch<'a>
where
    P: PaidIngressJsonParser,
    R: AddressSuggestionRouteEffects + PaidIngressClock + SailingRecommendationServiceEffects,
{
    dispatch_paid_admission!(
        ingress,
        body,
        parser,
        origin,
        trusted_partition,
        partition_digest,
        runtime,
        |_| true,
        complete_full_paid_route
    )
}

/// Execute only the typed address continuation through the shared admission prefix.
#[expect(
    clippy::too_many_arguments,
    reason = "the transport witness and existing bound head, parser and quota owners are explicit"
)]
pub async fn dispatch_paid_address_ingress<'a, P, R>(
    _drained: DrainedBodyOutput,
    ingress: &BoundIngress<'a>,
    body: PaidIngressBody<'a>,
    parser: &mut P,
    origin: impl Into<PaidIngressOriginInput<'a>>,
    trusted_partition: IpPartition,
    partition_digest: [u8; 6],
    runtime: &mut PaidIngressRuntime<R>,
) -> PaidIngressDispatch<'a>
where
    P: PaidIngressJsonParser,
    R: AddressSuggestionRouteEffects + PaidIngressClock + PaidAddressClock,
{
    dispatch_paid_admission!(
        ingress,
        body,
        parser,
        origin,
        trusted_partition,
        partition_digest,
        runtime,
        |route| matches!(
            route,
            PaidIngressRoute::AddressSuggestion
                | PaidIngressRoute::AutomaticOptions {
                    family: PaidProviderPost::AddressSuggestion,
                    ..
                }
        ),
        complete_address_paid_route
    )
}

/// select the exact paid post or the middleware-only fallback
fn select_paid_route(ingress: &BoundIngress<'_>) -> Option<PaidIngressRoute> {
    let selection = ingress.selection();
    // reject earlier terminals and every non-paid ordinary policy owner
    if selection.mount != IngressMount::OrdinaryApi(ApiClass::PaidProvider)
        || selection.body != IngressBody::Verified(BodyProfile::CommonJson)
        || selection.api_error_boundary != ApiErrorBoundary::Ordinary
    {
        return None;
    }
    let request = ingress.request();
    // match the mount-local router paths before the post-only operation registry
    if request.method == "OPTIONS" {
        let family = paid_fallback_family(request.target);
        return Some(match automatic_paid_options(request.target) {
            Some(private) => PaidIngressRoute::AutomaticOptions { family, private },
            None => PaidIngressRoute::Unmatched(family),
        });
    }
    // canonical public operations own both documented paid endpoints
    if let Some(operation) =
        crate::api::operation_match::match_public_operation(request.method, request.target)
    {
        match operation.operation_id {
            "suggestStartingAddress" => return Some(PaidIngressRoute::AddressSuggestion),
            "recommendSailing" => return Some(PaidIngressRoute::SailingRecommendationV1),
            _ => {}
        }
    }
    // the installed v2 alias shares the canonical recommendation operation owner
    if request.method.eq_ignore_ascii_case("POST")
        && route_path_eq(request.target, "/api/sailing-recommendations/v2")
        && crate::api::operation_match::match_public_operation(
            "POST",
            "/api/sailing-recommendations",
        )
        .is_some_and(|operation| operation.operation_id == "recommendSailing")
    {
        return Some(PaidIngressRoute::SailingRecommendationV2);
    }
    Some(PaidIngressRoute::Unmatched(paid_fallback_family(
        request.target,
    )))
}

/// The outer limiter uses the original path, not a selected nested router.
fn paid_fallback_family(target: &str) -> PaidProviderPost {
    // match the same single trailing slash removed by the source limiter
    if route_path_eq(target, "/api/sailing-recommendations/address-suggestions") {
        PaidProviderPost::AddressSuggestion
    } else {
        PaidProviderPost::SailingRecommendation
    }
}

/// Find one of the mounted paid post registrations offered automatically by the router.
fn automatic_paid_options(target: &str) -> Option<bool> {
    use super::ingress_dispatch::route_path_eq as local_eq;
    let path = crate::api::operation_match::request_path(target)?;
    let api = mounted_path(path, "/api")?;
    // the address child has a private-policy middleware before its root registration
    if mounted_path(api, "/sailing-recommendations/address-suggestions")
        .is_some_and(|local| local_eq(local, "/"))
    {
        return Some(true);
    }
    mounted_path(api, "/sailing-recommendations")
        .filter(|local| local_eq(local, "/") || local_eq(local, "/v2"))
        .map(|_| false)
}

/// Compare one origin-form target with Express's case and trailing-slash aliases.
fn route_path_eq(target: &str, expected: &str) -> bool {
    let path = target.split_once('?').map_or(target, |(path, _query)| path);
    let path = if path.len() > 1 {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    path.eq_ignore_ascii_case(expected)
}

/// Execute the address route from either decoded JSON or explicit parser fallthrough.
async fn address_response<D, R>(
    runtime: &mut PaidIngressRuntime<R>,
    decoded: Option<&D>,
    daily: AddressSuggestionDailyAdmission,
) -> Result<PaidPublicWireResponse, ()>
where
    D: PaidIngressDecodedJson,
    R: AddressSuggestionRouteEffects + PaidAddressClock,
{
    let response = match decoded {
        Some(decoded) => {
            let (json, root) = decoded.decoded();
            serve_address_suggestion_json_route(runtime, json, root, daily).await
        }
        None => {
            let candidate = AddressSuggestionInputCandidate {
                has_unknown_keys: false,
                input: None,
                is_object: false,
                key_count: 0,
            };
            serve_address_suggestion_route(runtime, &candidate, daily).await
        }
    };
    Ok(write_address_suggestion_route_response(&response))
}

/// Execute the selected recommendation protocol from decoded JSON or parser fallthrough.
async fn sailing_response<D, R>(
    runtime: &mut PaidIngressRuntime<R>,
    decoded: Option<&D>,
    mounted_path: &'static str,
    daily: SailingRecommendationDailyAdmission,
) -> Result<PaidPublicWireResponse, ()>
where
    D: PaidIngressDecodedJson,
    R: AddressSuggestionRouteEffects + SailingRecommendationServiceEffects,
{
    let response = match decoded {
        Some(decoded) => {
            let (json, root) = decoded.decoded();
            serve_sailing_recommendation_json_route(runtime, json, root, mounted_path, daily).await
        }
        None => {
            let candidate = SailingRecommendationRequestCandidate {
                arriving_terminal_id: None,
                buffer_minutes: None,
                departing_terminal_id: None,
                has_unknown_keys: false,
                key_count: 0,
                mode: None,
                origin: RecommendationOriginCandidate::Invalid,
            };
            serve_sailing_recommendation_route(runtime, candidate, mounted_path, daily).await
        }
    };
    write_sailing_recommendation_route_response(&response).map_err(|_| ())
}

/// Build the outer minute response from only its source-owned body mode projection.
fn sailing_minute_response<D, R>(
    runtime: &mut PaidIngressRuntime<R>,
    decoded: Option<&D>,
) -> Result<PaidPublicWireResponse, ()>
where
    D: PaidIngressDecodedJson,
    R: AddressSuggestionRouteEffects + SailingRecommendationServiceEffects,
{
    let response = match decoded {
        Some(decoded) => {
            let (json, root) = decoded.decoded();
            serve_sailing_recommendation_minute_limit_json_route(runtime, json, root)
        }
        None => {
            let mode = TravelMode::Drive;
            let observed_at = runtime.now_seconds();
            serve_sailing_recommendation_minute_limit_route(runtime, mode, observed_at)
        }
    };
    write_sailing_recommendation_route_response(&response).map_err(|_| ())
}

/// Build the nested quota response only after its full mode projection.
fn sailing_daily_limit_response<D, R>(
    runtime: &mut PaidIngressRuntime<R>,
    decoded: Option<&D>,
) -> Result<PaidPublicWireResponse, ()>
where
    D: PaidIngressDecodedJson,
    R: AddressSuggestionRouteEffects + SailingRecommendationServiceEffects,
{
    let response = match decoded {
        Some(decoded) => {
            let (json, root) = decoded.decoded();
            serve_sailing_recommendation_daily_limit_json_route(runtime, json, root)
        }
        None => {
            let candidate = SailingRecommendationRequestCandidate {
                arriving_terminal_id: None,
                buffer_minutes: None,
                departing_terminal_id: None,
                has_unknown_keys: false,
                key_count: 0,
                mode: None,
                origin: RecommendationOriginCandidate::Invalid,
            };
            serve_sailing_recommendation_daily_limit_route(runtime, candidate)
        }
    };
    write_sailing_recommendation_route_response(&response).map_err(|_| ())
}

/// Normalize one parser or serialization failure through the ordinary API policy.
fn api_failure<'a>(
    route: PaidIngressRoute,
    ingress: &BoundIngress<'a>,
    cors: PaidPostCors<'a>,
    stage: ResponseStage,
    status: f64,
    limits: Vec<Draft8Headers>,
) -> PaidIngressDispatch<'a> {
    PaidIngressDispatch::Terminal(PaidIngressTerminal {
        method: ingress.request().method,
        cache: ingress.selection().cache,
        cors,
        route,
        terminal: PaidIngressTerminalKind::ApiError(api_error(
            ApiClass::PaidProvider,
            stage,
            ErrorHints {
                status: Some(status),
                status_code: None,
                canonical_challenge: super::api_policy::ChallengeHint::Nullish,
                lowercase_challenge: super::api_policy::ChallengeHint::Nullish,
            },
        )),
        limits,
    })
}

#[cfg(test)]
#[path = "paid_ingress_tests.rs"]
mod tests;
