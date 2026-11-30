//! anonymous sailing recommendation request and controller response boundary

extern crate alloc;

use alloc::string::String;

use crate::contract::WsfStatus;

#[path = "generated_sailing_recommendation_request.rs"]
pub(crate) mod generated_request;

pub use generated_request::{
    RecommendationOrigin, SAILING_RECOMMENDATION_REQUEST_SCHEMA_SHA256,
    SAILING_RECOMMENDATION_REQUEST_SOURCE_SHA256, SailingRecommendationRequest, TravelMode,
};

/// structured body state before exact route validation
#[derive(Clone, Debug, PartialEq)]
pub struct SailingRecommendationRequestCandidate {
    pub arriving_terminal_id: Option<String>,
    pub buffer_minutes: Option<f64>,
    pub departing_terminal_id: Option<String>,
    pub has_unknown_keys: bool,
    pub key_count: usize,
    pub mode: Option<String>,
    pub origin: RecommendationOriginCandidate,
}

/// structured origin state before discriminated-union validation
#[derive(Clone, Debug, PartialEq)]
pub enum RecommendationOriginCandidate {
    Address {
        address: Option<String>,
        has_unknown_keys: bool,
        key_count: usize,
    },
    Coordinates {
        has_unknown_keys: bool,
        key_count: usize,
        latitude: Option<f64>,
        longitude: Option<f64>,
    },
    Place {
        has_unknown_keys: bool,
        key_count: usize,
        place_id: Option<String>,
    },
    Invalid,
}

/// parse one bounded exact request with an injected canonical direction check
pub fn parse_sailing_recommendation_request<Direction>(
    candidate: SailingRecommendationRequestCandidate,
    is_recommendation_direction: Direction,
) -> Option<SailingRecommendationRequest>
where
    Direction: Fn(&str, &str) -> bool,
{
    let validated = validate_candidate(&candidate, &is_recommendation_direction)?;
    let origin = match validated.origin {
        ValidatedOrigin::Address(address) => RecommendationOrigin::Address {
            address: address.into(),
        },
        ValidatedOrigin::Coordinates {
            latitude,
            longitude,
        } => RecommendationOrigin::Coordinates {
            latitude,
            longitude,
        },
        ValidatedOrigin::Place(place_id) => RecommendationOrigin::Place {
            place_id: place_id.into(),
        },
    };
    Some(SailingRecommendationRequest {
        arriving_terminal_id: validated.arriving_terminal_id.into(),
        buffer_minutes: validated.buffer_minutes,
        departing_terminal_id: validated.departing_terminal_id.into(),
        mode: validated.mode,
        origin,
    })
}

/// borrow one fully validated request without copying its transient origin
struct ValidatedRequest<'a> {
    arriving_terminal_id: &'a str,
    buffer_minutes: f64,
    departing_terminal_id: &'a str,
    mode: TravelMode,
    origin: ValidatedOrigin<'a>,
}

/// borrowed normalized origin after exact shape validation
enum ValidatedOrigin<'a> {
    Address(&'a str),
    Coordinates { latitude: f64, longitude: f64 },
    Place(&'a str),
}

/// validate the exact candidate while retaining borrowed private input
fn validate_candidate<'a, Direction>(
    candidate: &'a SailingRecommendationRequestCandidate,
    is_recommendation_direction: &Direction,
) -> Option<ValidatedRequest<'a>>
where
    Direction: Fn(&str, &str) -> bool,
{
    // enforce the exact five-key top-level object
    if candidate.key_count != 5 || candidate.has_unknown_keys {
        return None;
    }
    let departing_terminal_id = candidate.departing_terminal_id.as_deref()?;
    let arriving_terminal_id = candidate.arriving_terminal_id.as_deref()?;
    // retain only one published domestic route direction
    if !is_recommendation_direction(departing_terminal_id, arriving_terminal_id) {
        return None;
    }
    let mode = TravelMode::parse(candidate.mode.as_deref()?)?;
    let buffer_minutes = candidate.buffer_minutes?;
    // match Number.isInteger and the inclusive public buffer range
    if !buffer_minutes.is_finite()
        || !(0.0..=60.0).contains(&buffer_minutes)
        || f64::from(buffer_minutes as u8) != buffer_minutes
    {
        return None;
    }
    let origin = validate_origin(&candidate.origin)?;
    Some(ValidatedRequest {
        arriving_terminal_id,
        buffer_minutes,
        departing_terminal_id,
        mode,
        origin,
    })
}

/// select the limiter response mode or its exact drive fallback
pub fn quota_travel_mode<Direction>(
    candidate: &SailingRecommendationRequestCandidate,
    is_recommendation_direction: Direction,
) -> TravelMode
where
    Direction: Fn(&str, &str) -> bool,
{
    validate_candidate(candidate, &is_recommendation_direction)
        .map_or(TravelMode::Drive, |request| request.mode)
}

/// parse one exact origin object without retaining undeclared fields
fn validate_origin(candidate: &RecommendationOriginCandidate) -> Option<ValidatedOrigin<'_>> {
    match candidate {
        RecommendationOriginCandidate::Address {
            address,
            has_unknown_keys,
            key_count,
        } => {
            // enforce the exact address object shape
            if *key_count != 2 || *has_unknown_keys {
                return None;
            }
            let address = address.as_deref()?;
            let trimmed = trim_ecmascript_whitespace(address);
            // validate pre-trim length and embedded control values
            if trimmed.is_empty()
                || address.encode_utf16().count() > 200
                || address.chars().any(|character| {
                    let code = u32::from(character);
                    code < 32 || code == 127
                })
            {
                return None;
            }
            Some(ValidatedOrigin::Address(trimmed))
        }
        RecommendationOriginCandidate::Coordinates {
            has_unknown_keys,
            key_count,
            latitude,
            longitude,
        } => {
            // enforce the exact coordinate object shape
            if *key_count != 3 || *has_unknown_keys {
                return None;
            }
            let latitude = *latitude.as_ref()?;
            let longitude = *longitude.as_ref()?;
            // constrain finite fixes to the canonical pacific northwest box
            if !latitude.is_finite()
                || !longitude.is_finite()
                || !(45.0..=50.0).contains(&latitude)
                || !(-125.0..=-119.0).contains(&longitude)
            {
                return None;
            }
            Some(ValidatedOrigin::Coordinates {
                latitude,
                longitude,
            })
        }
        RecommendationOriginCandidate::Place {
            has_unknown_keys,
            key_count,
            place_id,
        } => {
            // enforce the exact selected-place object shape
            if *key_count != 2 || *has_unknown_keys {
                return None;
            }
            let place_id = place_id.as_deref()?;
            // accept only the canonical bounded opaque identifier alphabet
            if place_id.is_empty()
                || place_id.len() > 255
                || !place_id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            {
                return None;
            }
            Some(ValidatedOrigin::Place(place_id))
        }
        RecommendationOriginCandidate::Invalid => None,
    }
}

/// trim exactly the whitespace set used by ecmascript String.trim
fn trim_ecmascript_whitespace(value: &str) -> &str {
    value.trim_matches(is_ecmascript_whitespace)
}

/// identify one ecmascript whitespace or line-terminator code point
fn is_ecmascript_whitespace(character: char) -> bool {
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
}

/// endpoint-owned v1 compatibility or full v2 response projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SailingRecommendationProtocolVersion {
    V1,
    V2,
}

/// derive the protocol selected by the registered express path aliases
pub fn sailing_recommendation_protocol(path: &str) -> SailingRecommendationProtocolVersion {
    // registered v2 aliases retain case-insensitive and trailing-slash matching
    if path
        .as_bytes()
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"/v2"))
    {
        SailingRecommendationProtocolVersion::V2
    } else {
        SailingRecommendationProtocolVersion::V1
    }
}

/// typed input passed to the injected recommendation compute effect
#[derive(Clone, Debug, PartialEq)]
pub struct SailingRecommendationComputeRequest {
    pub request: SailingRecommendationRequest,
    pub version: SailingRecommendationProtocolVersion,
}

/// daily admission result before the route handler executes
#[derive(Clone, Debug, PartialEq)]
pub enum SailingRecommendationAdmission<Payload> {
    Admitted,
    Limited(Payload),
    Failed,
}

/// exact fixed errors owned by the route and shared error handler
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SailingRecommendationErrorBody {
    InternalError,
    InvalidRequest,
}

impl SailingRecommendationErrorBody {
    /// return the exact public error field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::InvalidRequest => "invalid_request",
        }
    }
}

/// typed response body supplied either by compute or a fixed error boundary
#[derive(Clone, Debug, PartialEq)]
pub enum SailingRecommendationResponseBody<Payload> {
    Error(SailingRecommendationErrorBody),
    Recommendation(Payload),
}

/// preserve current route and shared error-handler envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum SailingRecommendationApiEnvelope<Payload> {
    Route {
        wsf_status: WsfStatus,
        body: SailingRecommendationResponseBody<Payload>,
    },
    ErrorHandler {
        body: SailingRecommendationResponseBody<Payload>,
        wsf_status: WsfStatus,
    },
}

/// no-store metadata shared by success, quota, and error responses
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SailingRecommendationResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: &'static str,
}

/// one transport-neutral sailing recommendation response
#[derive(Clone, Debug, PartialEq)]
pub struct SailingRecommendationResponse<Payload> {
    pub envelope: SailingRecommendationApiEnvelope<Payload>,
    pub metadata: SailingRecommendationResponseMetadata,
}

/// route decision before an admitted recommendation compute effect
#[derive(Clone, Debug, PartialEq)]
pub enum SailingRecommendationRequestDecision<Payload> {
    Compute(SailingRecommendationComputeRequest),
    Respond(SailingRecommendationResponse<Payload>),
}

/// preserve the eager-status compatibility entry used by decision parity callers
pub fn begin_post_sailing_recommendation<Payload, Direction>(
    candidate: SailingRecommendationRequestCandidate,
    path: &str,
    admission: SailingRecommendationAdmission<Payload>,
    is_recommendation_direction: Direction,
    wsf_status: WsfStatus,
) -> SailingRecommendationRequestDecision<Payload>
where
    Direction: Fn(&str, &str) -> bool,
{
    begin_post_sailing_recommendation_with_status(
        candidate,
        path,
        admission,
        is_recommendation_direction,
        || wsf_status,
    )
}

/// preserve limiter and parsing order while sampling WSF status only to send
pub fn begin_post_sailing_recommendation_with_status<Payload, Direction>(
    candidate: SailingRecommendationRequestCandidate,
    path: &str,
    admission: SailingRecommendationAdmission<Payload>,
    is_recommendation_direction: Direction,
    mut wsf_status: impl FnMut() -> WsfStatus,
) -> SailingRecommendationRequestDecision<Payload>
where
    Direction: Fn(&str, &str) -> bool,
{
    match admission {
        SailingRecommendationAdmission::Limited(payload) => {
            SailingRecommendationRequestDecision::Respond(route_response(
                payload,
                429,
                wsf_status(),
            ))
        }
        SailingRecommendationAdmission::Failed => {
            SailingRecommendationRequestDecision::Respond(failed_response(wsf_status()))
        }
        SailingRecommendationAdmission::Admitted => {
            match parse_sailing_recommendation_request(candidate, is_recommendation_direction) {
                Some(request) => SailingRecommendationRequestDecision::Compute(
                    SailingRecommendationComputeRequest {
                        request,
                        version: sailing_recommendation_protocol(path),
                    },
                ),
                None => SailingRecommendationRequestDecision::Respond(invalid_request_response(
                    wsf_status(),
                )),
            }
        }
    }
}

/// completed compute payload or one unexpected rejected effect
#[derive(Clone, Debug, PartialEq)]
pub enum SailingRecommendationComputeOutcome<Payload> {
    Completed(Payload),
    Failed,
}

/// preserve the eager-status compatibility entry used by decision parity callers
pub fn complete_post_sailing_recommendation<Payload>(
    outcome: SailingRecommendationComputeOutcome<Payload>,
    wsf_status: WsfStatus,
) -> SailingRecommendationResponse<Payload> {
    complete_post_sailing_recommendation_with_status(outcome, || wsf_status)
}

/// sample WSF status only after the compute effect reaches a terminal outcome
pub fn complete_post_sailing_recommendation_with_status<Payload>(
    outcome: SailingRecommendationComputeOutcome<Payload>,
    mut wsf_status: impl FnMut() -> WsfStatus,
) -> SailingRecommendationResponse<Payload> {
    match outcome {
        SailingRecommendationComputeOutcome::Completed(payload) => {
            route_response(payload, 200, wsf_status())
        }
        SailingRecommendationComputeOutcome::Failed => failed_response(wsf_status()),
    }
}

/// build one successful or rate-limited route response
fn route_response<Payload>(
    payload: Payload,
    status: u16,
    wsf_status: WsfStatus,
) -> SailingRecommendationResponse<Payload> {
    SailingRecommendationResponse {
        envelope: SailingRecommendationApiEnvelope::Route {
            wsf_status,
            body: SailingRecommendationResponseBody::Recommendation(payload),
        },
        metadata: metadata(status),
    }
}

/// build the controller-owned fixed validation error
fn invalid_request_response<Payload>(
    wsf_status: WsfStatus,
) -> SailingRecommendationResponse<Payload> {
    SailingRecommendationResponse {
        envelope: SailingRecommendationApiEnvelope::Route {
            wsf_status,
            body: SailingRecommendationResponseBody::Error(
                SailingRecommendationErrorBody::InvalidRequest,
            ),
        },
        metadata: metadata(400),
    }
}

/// hide one rejected limiter or compute effect behind the shared error handler
fn failed_response<Payload>(wsf_status: WsfStatus) -> SailingRecommendationResponse<Payload> {
    SailingRecommendationResponse {
        envelope: SailingRecommendationApiEnvelope::ErrorHandler {
            body: SailingRecommendationResponseBody::Error(
                SailingRecommendationErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500),
    }
}

/// bind explicit controller privacy headers and outer live-api cache headers
const fn metadata(status: u16) -> SailingRecommendationResponseMetadata {
    SailingRecommendationResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag: "noindex, noarchive",
    }
}
