//! Fixed-host Google Routes request and privacy-bounded response normalization.

use std::future::Future;

use crate::{
    jobs::google_routes_usage_export::GoogleRoutesSku,
    ssr::snapshot_scalars::{js_number_text::number_to_string, push_json_string},
};

use super::sailing_recommendations::generated_request::{
    RecommendationFailureReason, RecommendationOrigin, TravelMode,
};

pub const GOOGLE_ROUTES_ENDPOINT: &str =
    "https://routes.googleapis.com/directions/v2:computeRoutes";
pub const GOOGLE_ROUTES_TIMEOUT_MS: u64 = 2_500;
pub const GOOGLE_ROUTES_BASE_FIELD_MASK: &str = "routes.duration,routes.staticDuration,routes.warnings,routes.legs.steps.travelMode,routes.legs.steps.navigationInstruction.maneuver,routes.legs.steps.transitDetails.transitLine.vehicle.type,fallbackInfo.routingMode,fallbackInfo.reason";
pub const GOOGLE_ROUTES_ADDRESS_FIELD_MASK: &str = "geocodingResults.origin.geocoderStatus,geocodingResults.origin.partialMatch,geocodingResults.origin.placeId";

use crate::persistence::google_routes_usage::{
    GoogleRoutesUsageDatabase, GoogleRoutesUsageError, GoogleRoutesUsageStore,
    complete_google_routes_usage, open_google_routes_usage,
};
pub use crate::persistence::google_routes_usage::{
    GoogleRoutesUsageHandle, GoogleRoutesUsageOutcome,
};

/// Trusted Pacific month and instant captured at one call boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageInstant {
    pub at_millis: i64,
    pub month: String,
}

/// Supply trusted Pacific projection and settlement timestamps.
pub trait GoogleRoutesUsageClock {
    /// Capture one accounting-open month and instant without crossing calls.
    fn capture_usage_instant(&mut self) -> GoogleRoutesUsageInstant;

    /// Capture the timestamp of one received-response settlement.
    fn settlement_millis(&mut self) -> i64;
}

/// Separate opening transaction failures from completion-store failures.
#[derive(Debug, Eq, PartialEq)]
pub enum GoogleRoutesUsageBridgeError<DatabaseError, StoreError> {
    Open(GoogleRoutesUsageError<DatabaseError>),
    Complete(GoogleRoutesUsageError<StoreError>),
}

/// Bridge provider accounting directly to the canonical SQL owners.
pub struct SqlGoogleRoutesUsageEffects<'a, Database, Store, Clock> {
    pub clock: Clock,
    pub database: &'a mut Database,
    pub store: &'a mut Store,
}

/// Share exact usage-accounting ordering across Routes and Places adapters.
pub trait GoogleRoutesUsageEffects {
    type Error;
    type Instant;

    /// Capture the provider-attempt accounting instant.
    fn usage_instant(&mut self) -> Self::Instant;

    /// Durably open one attempt before physical provider work.
    fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> impl Future<Output = Result<GoogleRoutesUsageHandle, Self::Error>>;

    /// Settle only a definitely received HTTP response.
    fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> impl Future<Output = Result<(), Self::Error>>;
}

impl<Database, Store, Clock> GoogleRoutesUsageEffects
    for SqlGoogleRoutesUsageEffects<'_, Database, Store, Clock>
where
    Database: GoogleRoutesUsageDatabase,
    Store: GoogleRoutesUsageStore,
    Clock: GoogleRoutesUsageClock,
{
    type Error = GoogleRoutesUsageBridgeError<Database::Error, Store::Error>;
    type Instant = GoogleRoutesUsageInstant;

    fn usage_instant(&mut self) -> Self::Instant {
        self.clock.capture_usage_instant()
    }

    async fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        open_google_routes_usage(self.database, &at.month, sku, at.at_millis)
            .await
            .map_err(GoogleRoutesUsageBridgeError::Open)
    }

    async fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        let at_millis = self.clock.settlement_millis();
        complete_google_routes_usage(self.store, handle, outcome, at_millis)
            .await
            .map_err(GoogleRoutesUsageBridgeError::Complete)
    }
}

/// One reviewed terminal access point sent to the provider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GoogleRouteDestination {
    pub latitude: f64,
    pub longitude: f64,
}

/// Canonical rider mode and origin selected by the API boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct GoogleRouteRequest {
    pub mode: TravelMode,
    pub origin: RecommendationOrigin,
}

/// Sanitized provider success consumed by recommendation computation.
#[derive(Clone, Debug, PartialEq)]
pub struct GoogleRouteSuccess {
    pub duration_seconds: f64,
    pub partial_match: bool,
    pub route_requested_at: f64,
    pub static_duration_seconds: Option<f64>,
    pub traffic_aware: bool,
    pub warnings: Vec<String>,
}

/// Hide every provider failure behind the canonical public reason set.
#[derive(Clone, Debug, PartialEq)]
pub enum GoogleRouteResult {
    Completed(GoogleRouteSuccess),
    Failed(RecommendationFailureReason),
}

/// Identify one sanitized decoded-body property traversal that the source throws.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GoogleRouteUnexpectedNormalization;

/// Closed physical request with no caller-selected target or headers.
pub struct GoogleRoutesHttpRequest {
    pub api_key: String,
    pub body: String,
    pub endpoint: &'static str,
    pub field_mask: &'static str,
    pub timeout_ms: u64,
}

/// Keep raw provider warning values out of the normalized response.
#[derive(Clone, Debug, PartialEq)]
pub enum GoogleRouteWarning {
    Text(String),
    Other,
}

/// Defer one ordinary JSON property-access failure until source traversal reaches it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GoogleRouteTraversal {
    #[default]
    Decoded,
    Throws,
}

/// Decoded route step fields needed to rule out ferry recursion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GoogleRouteStep {
    pub maneuver: Option<String>,
    pub traversal: GoogleRouteTraversal,
    pub transit_vehicle_type: Option<String>,
    pub travel_mode: Option<String>,
}

/// Decoded leg with optional steps matching provider JSON optionality.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GoogleRouteLeg {
    pub steps: Option<Vec<GoogleRouteStep>>,
}

/// One decoded route alternative.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GoogleRouteCandidate {
    pub duration: Option<String>,
    pub legs: Option<Vec<GoogleRouteLeg>>,
    pub static_duration: Option<String>,
    pub traversal: GoogleRouteTraversal,
    pub warnings: Option<Vec<GoogleRouteWarning>>,
}

/// Preserve only geocoding statuses that affect manual-origin admission.
#[derive(Clone, Debug, PartialEq)]
pub enum GoogleGeocoderStatus {
    String(String),
    Object { code: Option<f64> },
    Other,
}

/// Decoded manual-origin evidence without retaining the returned place ID.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GoogleManualOriginEvidence {
    pub partial_match: Option<bool>,
    pub status: Option<GoogleGeocoderStatus>,
}

/// Decoded provider payload after the bounded JSON parser boundary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GoogleRoutesResponse {
    pub fallback_routing_mode: Option<String>,
    pub manual_origin: Option<GoogleManualOriginEvidence>,
    pub routes: Option<Vec<GoogleRouteCandidate>>,
}

/// Separate response receipt from JSON syntax or shape decoding.
pub struct GoogleRoutesHttpResponse<Body> {
    pub body: Body,
    pub status: u16,
}

/// Preserve unresolved transport attempts without fabricating a settlement.
pub enum GoogleRoutesTransportOutcome<E, Body> {
    Response(GoogleRoutesHttpResponse<Body>),
    Timeout,
    Failed(E),
}

/// Read and decode a successful body only after durable response settlement.
pub enum GoogleRoutesBodyOutcome<E> {
    Decoded(GoogleRoutesResponse),
    Invalid,
    UnexpectedNormalization,
    Timeout,
    Failed(E),
}

/// Own clocks, durable accounting, and the one fixed-host transport attempt.
pub trait GoogleRoutesProviderEffects: GoogleRoutesUsageEffects {
    type TransportError;
    type Body;

    /// Capture leave-now time immediately after usage accounting opens.
    fn route_requested_at(&mut self) -> f64;

    /// Execute the already-closed fixed-host request exactly once.
    fn send_google_routes(
        &mut self,
        request: GoogleRoutesHttpRequest,
    ) -> impl Future<Output = GoogleRoutesTransportOutcome<Self::TransportError, Self::Body>>;

    /// Await and decode the body after the received status is settled durably.
    fn read_google_routes_body(
        &mut self,
        body: Self::Body,
    ) -> impl Future<Output = GoogleRoutesBodyOutcome<Self::TransportError>>;
}

/// Map the selected rider mode to the exact billed SKU.
pub const fn classify_google_routes_sku(mode: TravelMode) -> GoogleRoutesSku {
    match mode {
        TravelMode::Drive => GoogleRoutesSku::ComputeRoutesPro,
        TravelMode::Bicycle | TravelMode::Transit | TravelMode::Walk => {
            GoogleRoutesSku::ComputeRoutesEssentials
        }
    }
}

/// Perform one validated, durably accounted, fixed-host Routes request.
pub async fn get_google_route<E: GoogleRoutesProviderEffects>(
    effects: &mut E,
    api_key: &str,
    request: &GoogleRouteRequest,
    destination: GoogleRouteDestination,
) -> Result<GoogleRouteResult, GoogleRouteUnexpectedNormalization> {
    // configuration and input failures must not open usage or physical I/O
    if api_key.is_empty() {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::ConfigurationUnavailable,
        ));
    }
    if !valid_request(request, destination) {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::InvalidRequest,
        ));
    }
    let at = effects.usage_instant();
    let handle = match effects
        .open_usage(classify_google_routes_sku(request.mode), at)
        .await
    {
        Ok(handle) => handle,
        Err(_) => {
            return Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderUnavailable,
            ));
        }
    };
    // leave-now time is captured only after the durable attempt is open
    let route_requested_at = effects.route_requested_at();
    let http_request = build_http_request(api_key, request, destination);
    let response = match effects.send_google_routes(http_request).await {
        GoogleRoutesTransportOutcome::Response(response) => response,
        GoogleRoutesTransportOutcome::Timeout => {
            return Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderTimeout,
            ));
        }
        GoogleRoutesTransportOutcome::Failed(_) => {
            return Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderUnavailable,
            ));
        }
    };
    // received non-success responses are durably known failures
    if !(200..300).contains(&response.status) {
        if effects
            .complete_usage(&handle, GoogleRoutesUsageOutcome::KnownFailure)
            .await
            .is_err()
        {
            return Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderUnavailable,
            ));
        }
        return Ok(GoogleRouteResult::Failed(if response.status == 429 {
            RecommendationFailureReason::ProviderQuotaUnavailable
        } else {
            RecommendationFailureReason::ProviderUnavailable
        }));
    }
    // every received 2xx settles success before parsing its body
    if effects
        .complete_usage(&handle, GoogleRoutesUsageOutcome::Success)
        .await
        .is_err()
    {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::ProviderUnavailable,
        ));
    }
    let payload = match effects.read_google_routes_body(response.body).await {
        GoogleRoutesBodyOutcome::Decoded(payload) => payload,
        GoogleRoutesBodyOutcome::UnexpectedNormalization => {
            return Err(GoogleRouteUnexpectedNormalization);
        }
        GoogleRoutesBodyOutcome::Timeout => {
            return Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderTimeout,
            ));
        }
        GoogleRoutesBodyOutcome::Invalid | GoogleRoutesBodyOutcome::Failed(_) => {
            return Ok(GoogleRouteResult::Failed(
                RecommendationFailureReason::ProviderUnavailable,
            ));
        }
    };
    normalize_response(request, payload, route_requested_at)
}

/// Close API key, target, field mask, timeout, and serialized request body.
fn build_http_request(
    api_key: &str,
    request: &GoogleRouteRequest,
    destination: GoogleRouteDestination,
) -> GoogleRoutesHttpRequest {
    GoogleRoutesHttpRequest {
        api_key: api_key.to_owned(),
        body: build_request_body(request, destination),
        endpoint: GOOGLE_ROUTES_ENDPOINT,
        field_mask: if matches!(request.origin, RecommendationOrigin::Address { .. }) {
            concat!(
                "routes.duration,routes.staticDuration,routes.warnings,routes.legs.steps.travelMode,routes.legs.steps.navigationInstruction.maneuver,routes.legs.steps.transitDetails.transitLine.vehicle.type,fallbackInfo.routingMode,fallbackInfo.reason",
                ",geocodingResults.origin.geocoderStatus,geocodingResults.origin.partialMatch,geocodingResults.origin.placeId"
            )
        } else {
            GOOGLE_ROUTES_BASE_FIELD_MASK
        },
        timeout_ms: GOOGLE_ROUTES_TIMEOUT_MS,
    }
}

/// Serialize the allowlisted provider body in TypeScript insertion order.
fn build_request_body(request: &GoogleRouteRequest, destination: GoogleRouteDestination) -> String {
    let mut body = Vec::new();
    body.extend_from_slice(b"{\"destination\":{\"location\":{\"latLng\":{\"latitude\":");
    push_number(&mut body, destination.latitude);
    body.extend_from_slice(b",\"longitude\":");
    push_number(&mut body, destination.longitude);
    body.extend_from_slice(b"}}},\"origin\":");
    match &request.origin {
        RecommendationOrigin::Address { address } => {
            body.extend_from_slice(b"{\"address\":");
            push_json_string(&mut body, address);
            body.push(b'}');
        }
        RecommendationOrigin::Place { place_id } => {
            body.extend_from_slice(b"{\"placeId\":");
            push_json_string(&mut body, place_id);
            body.push(b'}');
        }
        RecommendationOrigin::Coordinates {
            latitude,
            longitude,
        } => {
            body.extend_from_slice(b"{\"location\":{\"latLng\":{\"latitude\":");
            push_number(&mut body, *latitude);
            body.extend_from_slice(b",\"longitude\":");
            push_number(&mut body, *longitude);
            body.extend_from_slice(b"}}}");
        }
    }
    body.extend_from_slice(b",\"travelMode\":");
    push_json_string(
        &mut body,
        request.mode.as_str().to_ascii_uppercase().as_str(),
    );
    match request.mode {
        TravelMode::Drive => body.extend_from_slice(
            b",\"routingPreference\":\"TRAFFIC_AWARE\",\"routeModifiers\":{\"avoidFerries\":true}",
        ),
        TravelMode::Bicycle | TravelMode::Transit | TravelMode::Walk => {
            body.extend_from_slice(b",\"computeAlternativeRoutes\":true");
        }
    }
    // manual addresses use the reviewed country bias
    if matches!(request.origin, RecommendationOrigin::Address { .. }) {
        body.extend_from_slice(b",\"regionCode\":\"us\"");
    }
    body.push(b'}');
    String::from_utf8(body).expect("JSON writer emits valid UTF-8")
}

/// Write one already-validated finite JSON number with ECMAScript formatting.
fn push_number(output: &mut Vec<u8>, value: f64) {
    let number = number_to_string(value).expect("validated provider coordinates are finite");
    output.extend_from_slice(number.as_str().as_bytes());
}

/// Validate all source and destination representations before accounting.
fn valid_request(request: &GoogleRouteRequest, destination: GoogleRouteDestination) -> bool {
    if !valid_coordinates(destination.latitude, destination.longitude) {
        return false;
    }
    match &request.origin {
        RecommendationOrigin::Address { address } => {
            !trim_ecmascript_whitespace(address).is_empty()
        }
        RecommendationOrigin::Place { place_id } => valid_google_place_id(place_id),
        RecommendationOrigin::Coordinates {
            latitude,
            longitude,
        } => valid_coordinates(*latitude, *longitude),
    }
}

/// Trim the exact ECMAScript whitespace and line-terminator set.
pub(crate) fn trim_ecmascript_whitespace(value: &str) -> &str {
    value.trim_matches(|character| {
        matches!(
            character,
            '\u{0009}'
                ..='\u{000D}'
                    | '\u{0020}'
                    | '\u{00A0}'
                    | '\u{1680}'
                    | '\u{2000}'..='\u{200A}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202F}'
                    | '\u{205F}'
                    | '\u{3000}'
                    | '\u{FEFF}'
        )
    })
}

/// Accept the exact geographic coordinate domain used by the TypeScript adapter.
fn valid_coordinates(latitude: f64, longitude: f64) -> bool {
    latitude.is_finite()
        && longitude.is_finite()
        && (-90.0..=90.0).contains(&latitude)
        && (-180.0..=180.0).contains(&longitude)
}

/// Accept the canonical opaque selected-place identifier alphabet.
pub fn valid_google_place_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Normalize a decoded provider response without retaining raw payload fields.
fn normalize_response(
    request: &GoogleRouteRequest,
    response: GoogleRoutesResponse,
    route_requested_at: f64,
) -> Result<GoogleRouteResult, GoogleRouteUnexpectedNormalization> {
    normalize_response_with_traversal(request, response, route_requested_at)
}

/// Expose deferred source traversal only to same-crate differential validation.
pub(crate) fn normalize_response_with_traversal(
    request: &GoogleRouteRequest,
    response: GoogleRoutesResponse,
    route_requested_at: f64,
) -> Result<GoogleRouteResult, GoogleRouteUnexpectedNormalization> {
    // manual addresses require complete geocoding evidence
    if matches!(request.origin, RecommendationOrigin::Address { .. })
        && !usable_manual_origin(response.manual_origin.as_ref())
    {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::OriginNeedsCorrection,
        ));
    }
    let routes = response.routes.unwrap_or_default();
    // an empty source array returns no-route before alternative traversal
    if routes.is_empty() {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::NoRoute,
        ));
    }
    let mut selected = None;
    // preserve find's left-to-right short circuit and deferred property failures
    for route in routes {
        match is_land_only_route(&route, request.mode) {
            Ok(true) => {
                selected = Some(route);
                break;
            }
            Ok(false) => {}
            Err(()) => return Err(GoogleRouteUnexpectedNormalization),
        }
    }
    let Some(route) = selected else {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::FerryRouteRecursion,
        ));
    };
    let Some(duration_seconds) = route.duration.as_deref().and_then(parse_duration_seconds) else {
        return Ok(GoogleRouteResult::Failed(
            RecommendationFailureReason::ProviderUnavailable,
        ));
    };
    let warnings = route
        .warnings
        .unwrap_or_default()
        .into_iter()
        .filter_map(|warning| match warning {
            GoogleRouteWarning::Text(value) => Some(value),
            GoogleRouteWarning::Other => None,
        })
        .collect();
    let fallback = response.fallback_routing_mode.as_deref();
    Ok(GoogleRouteResult::Completed(GoogleRouteSuccess {
        duration_seconds,
        partial_match: false,
        route_requested_at,
        static_duration_seconds: route
            .static_duration
            .as_deref()
            .and_then(parse_duration_seconds),
        traffic_aware: request.mode == TravelMode::Drive
            && !matches!(
                fallback,
                Some("TRAFFIC_UNAWARE" | "FALLBACK_TRAFFIC_UNAWARE")
            ),
        warnings,
    }))
}

/// Determine whether the provider fully resolved one manual address.
fn usable_manual_origin(origin: Option<&GoogleManualOriginEvidence>) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    if origin.partial_match == Some(true) {
        return false;
    }
    matches!(
        origin.status.as_ref(),
        Some(GoogleGeocoderStatus::String(value)) if value == "OK"
    ) || matches!(
        origin.status,
        Some(GoogleGeocoderStatus::Object {
            code: None | Some(0.0)
        })
    )
}

/// Iterate typed steps in the exact flattened leg order without allocating.
fn route_steps(route: &GoogleRouteCandidate) -> impl Iterator<Item = &GoogleRouteStep> {
    route
        .legs
        .as_deref()
        .unwrap_or_default()
        .iter()
        .flat_map(|leg| leg.steps.as_deref().unwrap_or_default())
}

/// Reject routes that include or cannot rule out ferry recursion.
fn is_land_only_route(route: &GoogleRouteCandidate, mode: TravelMode) -> Result<bool, ()> {
    // a null route or malformed legs access throws only when find reaches it
    if route.traversal == GoogleRouteTraversal::Throws {
        return Err(());
    }
    // the source rejects an empty flattened step list without reading a step
    if route_steps(route).next().is_none() {
        return Ok(false);
    }
    // transit some short-circuits after its first positive travel-mode match
    if mode == TravelMode::Transit {
        let mut has_transit = false;
        // preserve left-to-right property access and a positive some result
        for step in route_steps(route) {
            // a null step throws when the transit predicate reaches it
            if step.traversal == GoogleRouteTraversal::Throws {
                return Err(());
            }
            // some stops reading later steps after its first transit match
            if step.travel_mode.as_deref() == Some("TRANSIT") {
                has_transit = true;
                break;
            }
        }
        // a complete scan with no transit evidence rejects the alternative
        if !has_transit {
            return Ok(false);
        }
    }
    // inspect every step until rejection or a deferred property failure
    for step in route_steps(route) {
        // a null step throws when the main inspection reaches it
        if step.traversal == GoogleRouteTraversal::Throws {
            return Err(());
        }
        // positive ferry evidence rejects before any later malformed step
        if matches!(step.maneuver.as_deref(), Some("FERRY" | "FERRY_TRAIN")) {
            return Ok(false);
        }
        // ambiguous transit evidence rejects before any later malformed step
        if step.travel_mode.as_deref() == Some("TRANSIT")
            && matches!(
                step.transit_vehicle_type.as_deref(),
                None | Some("FERRY" | "OTHER" | "TRANSIT_VEHICLE_TYPE_UNSPECIFIED")
            )
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Parse one nonnegative protobuf-duration JSON string and round up.
fn parse_duration_seconds(value: &str) -> Option<f64> {
    let seconds = value.strip_suffix('s')?;
    if seconds.is_empty()
        || !seconds
            .bytes()
            .enumerate()
            .all(|(index, byte)| byte.is_ascii_digit() || (byte == b'.' && index > 0))
        || seconds.bytes().filter(|byte| *byte == b'.').count() > 1
        || seconds.ends_with('.')
    {
        return None;
    }
    let seconds: f64 = seconds.parse().ok()?;
    seconds.is_finite().then(|| seconds.ceil())
}

#[cfg(test)]
#[path = "google_routes_provider_tests.rs"]
mod tests;
