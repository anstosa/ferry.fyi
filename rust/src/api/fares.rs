//! public fare catalog request, cache, and response decisions

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};

use crate::contract::{
    FareCatalog, FareCurrentCatalogResponse, FareCurrentCatalogResponseState,
    FareCurrentQuoteResponse, FareCurrentQuoteResponseState, FareDefaultRates,
    FareLineItemSelection, FareNoFare, FareNoFareResponse, FareNoFareResponseState, FareQuote,
    FareQuoteRequest, FareStaleQuoteResponse, FareStaleQuoteResponseState, FareTripRequest,
    FareUnavailableResponse, FareUnavailableResponseReason, FareUnavailableResponseState,
    HttpMethod, WsfStatus,
};

pub const FARE_CACHE_FRESH_SECONDS: f64 = 6.0 * 60.0 * 60.0;
pub const FARE_CACHE_STALE_SECONDS: f64 = 7.0 * 24.0 * 60.0 * 60.0;
pub const WSDOT_FARE_CALCULATOR_URL: &str = "https://wsdot.wa.gov/ferries/fares/";

/// parse the exact GET catalog query shape and force one-way catalog lookup
pub fn parse_fare_catalog_request(
    departing_terminal_id: Option<&str>,
    arriving_terminal_id: Option<&str>,
    trip_date: Option<&str>,
) -> Option<FareTripRequest> {
    let departing_terminal_id = departing_terminal_id.filter(|value| !value.is_empty())?;
    let arriving_terminal_id = arriving_terminal_id.filter(|value| !value.is_empty())?;
    let trip_date = trip_date.filter(|value| is_javascript_trip_date(value))?;
    Some(FareTripRequest {
        arriving_terminal_id: arriving_terminal_id.into(),
        departing_terminal_id: departing_terminal_id.into(),
        round_trip: false,
        trip_date: trip_date.into(),
    })
}

/// parse the POST quote body shape while retaining line-item values for service validation
pub fn parse_fare_quote_request(
    departing_terminal_id: Option<&str>,
    arriving_terminal_id: Option<&str>,
    trip_date: Option<&str>,
    line_items: Option<&[FareLineItemSelection]>,
) -> Option<FareQuoteRequest> {
    let trip = parse_fare_catalog_request(departing_terminal_id, arriving_terminal_id, trip_date)?;
    Some(FareQuoteRequest {
        arriving_terminal_id: trip.arriving_terminal_id,
        departing_terminal_id: trip.departing_terminal_id,
        line_items: line_items?.to_vec(),
        round_trip: false,
        trip_date: trip.trip_date,
    })
}

/// retain the current regex plus javascript date parsing acceptance boundary
fn is_javascript_trip_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    // require the controller's fixed ascii yyyy-mm-dd shape
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    // reject every non-decimal date position
    for index in [0, 1, 2, 3, 5, 6, 8, 9] {
        if !bytes[index].is_ascii_digit() {
            return false;
        }
    }
    let month = decimal(bytes[5], bytes[6]);
    let day = decimal(bytes[8], bytes[9]);
    // javascript normalizes month-specific overflow but rejects zero or values above 31
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// normalize valid line-item selections exactly for cache identity and comparison
pub fn canonical_fare_selections(
    selections: &[FareLineItemSelection],
) -> Option<Vec<FareLineItemSelection>> {
    let mut normalized: Vec<FareLineItemSelection> = Vec::new();
    // validate and combine every repeated positive selection
    for selection in selections {
        if !selection.fare_line_item_id.is_finite()
            || selection.fare_line_item_id % 1.0 != 0.0
            || selection.fare_line_item_id <= 0.0
            || !selection.quantity.is_finite()
            || selection.quantity % 1.0 != 0.0
            || selection.quantity < 0.0
        {
            return None;
        }
        // zero quantities do not contribute to the canonical key
        if selection.quantity > 0.0 {
            // merge repeated ids without reordering their eventual numeric key
            if let Some(existing) = normalized
                .iter_mut()
                .find(|candidate| candidate.fare_line_item_id == selection.fare_line_item_id)
            {
                existing.quantity += selection.quantity;
            } else {
                normalized.push(selection.clone());
            }
        }
    }
    // match the canonical numeric fare-id order used by the typescript store key
    normalized.sort_by(|left, right| {
        left.fare_line_item_id
            .partial_cmp(&right.fare_line_item_id)
            .expect("validated finite fare ids must be comparable")
    });
    (!normalized.is_empty()).then_some(normalized)
}

/// reviewed collection-policy result supplied by the policy boundary
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FareQuotePolicyDecision {
    Eligible {
        fare_collected: bool,
        policy_version: String,
        round_trip: bool,
    },
    Rejected,
}

/// one stored quote paired with its current policy validation result
#[derive(Clone, Debug, PartialEq)]
pub struct FareQuoteCandidate {
    pub policy: FareQuotePolicyDecision,
    pub quote: Box<FareQuote>,
}

/// quote-store read result at either the current or stale-fallback phase
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteCacheReadOutcome {
    Candidates(Vec<FareQuoteCandidate>),
    Failed,
}

/// exact action after evaluating the current quote cache
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteCacheDecision {
    Current(Box<FareQuote>),
    Stale {
        quote: Box<FareQuote>,
        should_warm: bool,
        stale_at: f64,
    },
    Fetch,
}

/// report whether the service should attempt its first exact quote-store read
pub fn fare_quote_cache_lookup_required(request: &FareQuoteRequest) -> bool {
    canonical_fare_selections(&request.line_items).is_some()
}

/// select the first exact, policy-eligible, usable current-cache candidate
pub fn evaluate_fare_quote_cache(
    request: &FareQuoteRequest,
    outcome: FareQuoteCacheReadOutcome,
    now_ms: u64,
) -> FareQuoteCacheDecision {
    // invalid canonical selections bypass the first cache read entirely
    if !fare_quote_cache_lookup_required(request) {
        return FareQuoteCacheDecision::Fetch;
    }
    let FareQuoteCacheReadOutcome::Candidates(candidates) = outcome else {
        return FareQuoteCacheDecision::Fetch;
    };
    // preserve store order while filtering against the full eligibility closure
    for candidate in candidates {
        // evaluate cache age only after route, selection, and policy identity match
        if candidate_is_exact_and_eligible(&candidate, request) {
            let fetched_at = candidate.quote.freshness.fetched_at;
            let age = (now_ms / 1_000) as f64 - fetched_at;
            // current-cache selection also requires the seven-day usable range
            if (0.0..=FARE_CACHE_STALE_SECONDS).contains(&age) {
                // boundary-aged usable quotes are stale while a refresh is requested
                if age >= FARE_CACHE_FRESH_SECONDS {
                    return FareQuoteCacheDecision::Stale {
                        quote: candidate.quote,
                        should_warm: true,
                        stale_at: fetched_at,
                    };
                }
                return FareQuoteCacheDecision::Current(candidate.quote);
            }
        }
    }
    FareQuoteCacheDecision::Fetch
}

/// live quote provider result before stale-fallback cache work
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteProviderOutcome {
    Quote(Box<FareQuote>),
    NoFare(Box<FareNoFare>),
    Unavailable(FareProviderUnavailableReason),
    Failed,
}

/// public quote result returned to the controller
#[derive(Clone, Debug, PartialEq)]
pub enum PublicFareQuoteOutcome {
    Current(Box<FareQuote>),
    NoFare(Box<FareNoFare>),
    Stale {
        quote: Box<FareQuote>,
        stale_at: f64,
    },
    Unavailable(FareProviderUnavailableReason),
}

/// provider completion and its next effect or persistence decision
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteFetchDecision {
    Completed {
        outcome: PublicFareQuoteOutcome,
        should_persist: bool,
    },
    NeedsStaleFallback,
    Failed,
}

/// reduce a live quote result while preserving the upstream-only fallback rule
pub fn complete_fare_quote_fetch(provider: FareQuoteProviderOutcome) -> FareQuoteFetchDecision {
    match provider {
        FareQuoteProviderOutcome::Quote(quote) => FareQuoteFetchDecision::Completed {
            outcome: PublicFareQuoteOutcome::Current(quote),
            should_persist: true,
        },
        FareQuoteProviderOutcome::NoFare(no_fare) => FareQuoteFetchDecision::Completed {
            outcome: PublicFareQuoteOutcome::NoFare(no_fare),
            should_persist: false,
        },
        FareQuoteProviderOutcome::Unavailable(
            FareProviderUnavailableReason::UpstreamUnavailable,
        ) => FareQuoteFetchDecision::NeedsStaleFallback,
        FareQuoteProviderOutcome::Unavailable(reason) => FareQuoteFetchDecision::Completed {
            outcome: PublicFareQuoteOutcome::Unavailable(reason),
            should_persist: false,
        },
        FareQuoteProviderOutcome::Failed => FareQuoteFetchDecision::Failed,
    }
}

/// select an exact eligible historical quote without applying the current-cache age limit
pub fn evaluate_fare_quote_stale_fallback(
    request: &FareQuoteRequest,
    outcome: FareQuoteCacheReadOutcome,
) -> PublicFareQuoteOutcome {
    // failed fallback reads remain typed upstream unavailability
    let FareQuoteCacheReadOutcome::Candidates(candidates) = outcome else {
        return PublicFareQuoteOutcome::Unavailable(
            FareProviderUnavailableReason::UpstreamUnavailable,
        );
    };
    // preserve store order for the first exact eligible historical result
    for candidate in candidates {
        // stale fallback deliberately omits the current-cache age restriction
        if candidate_is_exact_and_eligible(&candidate, request) {
            let stale_at = candidate.quote.freshness.fetched_at;
            return PublicFareQuoteOutcome::Stale {
                quote: candidate.quote,
                stale_at,
            };
        }
    }
    PublicFareQuoteOutcome::Unavailable(FareProviderUnavailableReason::UpstreamUnavailable)
}

/// require exact route, selection, validity, source, and reviewed policy identity
fn candidate_is_exact_and_eligible(
    candidate: &FareQuoteCandidate,
    request: &FareQuoteRequest,
) -> bool {
    let quote = &candidate.quote;
    let freshness = &quote.freshness;
    let candidate_selections = canonical_fare_selections(&quote.request.line_items);
    let requested_selections = canonical_fare_selections(&request.line_items);
    // reject any mismatch before relying on reviewed policy output
    if quote.request.departing_terminal_id != request.departing_terminal_id
        || quote.request.arriving_terminal_id != request.arriving_terminal_id
        || quote.request.trip_date != request.trip_date
        || candidate_selections.is_none()
        || candidate_selections != requested_selections
        || request.trip_date < freshness.valid_from
        || request.trip_date > freshness.valid_through
        || freshness.source_cache_flush_date.is_none()
        || !freshness.fetched_at.is_finite()
    {
        return false;
    }
    let FareQuotePolicyDecision::Eligible {
        fare_collected,
        policy_version,
        round_trip,
    } = &candidate.policy
    else {
        return false;
    };
    *fare_collected
        && *round_trip == quote.request.round_trip
        && *policy_version == freshness.policy_version
}

// reuse the TypeScript-derived cached catalog union
pub use crate::contract::FareCatalogResult;

impl FareCatalogResult {
    /// return the source acquisition timestamp used by cache policy
    pub const fn fetched_at(&self) -> f64 {
        match self {
            Self::Catalog(catalog) => catalog.freshness.fetched_at,
            Self::NoFare(no_fare) => no_fare.freshness.fetched_at,
        }
    }
}

/// cache effect result before any live provider lookup
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogCacheReadOutcome {
    Hit(FareCatalogResult),
    Miss,
    Failed,
}

/// exact action after applying current cache age policy
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogCacheDecision {
    Serve {
        result: FareCatalogResult,
        should_warm: bool,
    },
    Fetch,
}

/// select cached data or a live lookup using current freshness thresholds
pub fn evaluate_fare_catalog_cache(
    outcome: FareCatalogCacheReadOutcome,
    now_ms: u64,
) -> FareCatalogCacheDecision {
    let FareCatalogCacheReadOutcome::Hit(result) = outcome else {
        return FareCatalogCacheDecision::Fetch;
    };
    let fetched_at = result.fetched_at();
    let age_seconds = (now_ms / 1_000) as f64 - fetched_at;
    // reject future, non-finite, and expired cache observations
    if !fetched_at.is_finite() || !(0.0..=FARE_CACHE_STALE_SECONDS).contains(&age_seconds) {
        return FareCatalogCacheDecision::Fetch;
    }
    FareCatalogCacheDecision::Serve {
        result,
        should_warm: age_seconds >= FARE_CACHE_FRESH_SECONDS,
    }
}

/// private upstream failure classes before public response reduction
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareProviderUnavailableReason {
    GenerationRace,
    InvalidRequest,
    InvalidSource,
    Policy,
    UpstreamUnavailable,
}

/// live provider effect result for one cache miss
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogProviderOutcome {
    Catalog(Box<FareCatalog>),
    NoFare(Box<FareNoFare>),
    Unavailable(FareProviderUnavailableReason),
    Failed,
}

/// exact public service result returned to the catalog controller
#[derive(Clone, Debug, PartialEq)]
pub enum PublicFareCatalogOutcome {
    Catalog(Box<FareCatalog>),
    NoFare(Box<FareNoFare>),
    Unavailable(FareProviderUnavailableReason),
}

/// provider completion plus its best-effort persistence decision
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogFetchDecision {
    Completed {
        outcome: PublicFareCatalogOutcome,
        should_persist: bool,
    },
    Failed,
}

/// reduce a live lookup without allowing persistence failure to change its response
pub fn complete_fare_catalog_fetch(
    provider: FareCatalogProviderOutcome,
) -> FareCatalogFetchDecision {
    match provider {
        FareCatalogProviderOutcome::Catalog(catalog) => FareCatalogFetchDecision::Completed {
            outcome: PublicFareCatalogOutcome::Catalog(catalog),
            should_persist: true,
        },
        FareCatalogProviderOutcome::NoFare(no_fare) => FareCatalogFetchDecision::Completed {
            outcome: PublicFareCatalogOutcome::NoFare(no_fare),
            should_persist: true,
        },
        FareCatalogProviderOutcome::Unavailable(reason) => FareCatalogFetchDecision::Completed {
            outcome: PublicFareCatalogOutcome::Unavailable(reason),
            should_persist: false,
        },
        FareCatalogProviderOutcome::Failed => FareCatalogFetchDecision::Failed,
    }
}

/// completed controller service work or one private rejected dependency
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogReadOutcome {
    Completed(PublicFareCatalogOutcome),
    Failed,
}

/// canonical catalog API body variants
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogResponseBody {
    Current(Box<FareCurrentCatalogResponse>),
    NoFare(Box<FareNoFareResponse>),
    Unavailable(FareUnavailableResponse),
    InternalError,
}

/// preserve the current wrapper and error-handler field ordering boundaries
#[derive(Clone, Debug, PartialEq)]
pub enum FareCatalogApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: FareCatalogResponseBody,
    },
    ErrorHandler {
        body: FareCatalogResponseBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata for the public catalog route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FareCatalogResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public fare catalog response
#[derive(Clone, Debug, PartialEq)]
pub struct FareCatalogResponse {
    pub envelope: FareCatalogApiEnvelope,
    pub metadata: FareCatalogResponseMetadata,
}

/// completed quote service work or one private rejected dependency
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteReadOutcome {
    Completed(PublicFareQuoteOutcome),
    Failed,
}

/// canonical quote API body variants
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteResponseBody {
    Current(Box<FareCurrentQuoteResponse>),
    NoFare(Box<FareNoFareResponse>),
    Stale(Box<FareStaleQuoteResponse>),
    Unavailable(FareUnavailableResponse),
    InternalError,
}

/// preserve current quote wrapper and shared error-handler ordering
#[derive(Clone, Debug, PartialEq)]
pub enum FareQuoteApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: FareQuoteResponseBody,
    },
    ErrorHandler {
        body: FareQuoteResponseBody,
        wsf_status: WsfStatus,
    },
}

/// one transport-neutral public fare quote response
#[derive(Clone, Debug, PartialEq)]
pub struct FareQuoteResponse {
    pub envelope: FareQuoteApiEnvelope,
    pub metadata: FareCatalogResponseMetadata,
}

/// map one quote service outcome to the canonical POST API response
pub fn handle_post_fare_quote(
    outcome: FareQuoteReadOutcome,
    wsf_status: WsfStatus,
) -> FareQuoteResponse {
    match outcome {
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Current(quote)) => {
            quote_route_response(
                FareQuoteResponseBody::Current(Box::new(FareCurrentQuoteResponse {
                    quote: *quote,
                    state: FareCurrentQuoteResponseState::Current,
                })),
                wsf_status,
            )
        }
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::NoFare(no_fare)) => {
            quote_route_response(
                FareQuoteResponseBody::NoFare(Box::new(FareNoFareResponse {
                    default_rates: None,
                    no_fare: *no_fare,
                    state: FareNoFareResponseState::NoFare,
                })),
                wsf_status,
            )
        }
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Stale { quote, stale_at }) => {
            quote_route_response(
                FareQuoteResponseBody::Stale(Box::new(FareStaleQuoteResponse {
                    calculator_url: WSDOT_FARE_CALCULATOR_URL.into(),
                    quote: *quote,
                    stale_at,
                    state: FareStaleQuoteResponseState::Stale,
                })),
                wsf_status,
            )
        }
        FareQuoteReadOutcome::Completed(PublicFareQuoteOutcome::Unavailable(reason)) => {
            quote_route_response(
                FareQuoteResponseBody::Unavailable(unavailable_response(reason)),
                wsf_status,
            )
        }
        FareQuoteReadOutcome::Failed => FareQuoteResponse {
            envelope: FareQuoteApiEnvelope::ErrorHandler {
                body: FareQuoteResponseBody::InternalError,
                wsf_status,
            },
            metadata: metadata(500, Some("noindex, noarchive")),
        },
    }
}

/// build one successful registered quote route response
fn quote_route_response(body: FareQuoteResponseBody, wsf_status: WsfStatus) -> FareQuoteResponse {
    FareQuoteResponse {
        envelope: FareQuoteApiEnvelope::Route { wsf_status, body },
        metadata: metadata(200, None),
    }
}

impl FareCatalogResponse {
    /// preserve express implicit head while retaining semantic response metadata
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// map one public service outcome to the canonical catalog API response
pub fn handle_get_fare_catalog(
    outcome: FareCatalogReadOutcome,
    default_rates: Option<FareDefaultRates>,
    wsf_status: WsfStatus,
) -> FareCatalogResponse {
    match outcome {
        FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::Catalog(catalog)) => {
            route_response(
                FareCatalogResponseBody::Current(Box::new(FareCurrentCatalogResponse {
                    catalog: *catalog,
                    default_rates,
                    state: FareCurrentCatalogResponseState::Current,
                })),
                wsf_status,
            )
        }
        FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::NoFare(no_fare)) => {
            route_response(
                FareCatalogResponseBody::NoFare(Box::new(FareNoFareResponse {
                    default_rates,
                    no_fare: *no_fare,
                    state: FareNoFareResponseState::NoFare,
                })),
                wsf_status,
            )
        }
        FareCatalogReadOutcome::Completed(PublicFareCatalogOutcome::Unavailable(reason)) => {
            route_response(
                FareCatalogResponseBody::Unavailable(unavailable_response(reason)),
                wsf_status,
            )
        }
        FareCatalogReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// build one successful registered fare route response
fn route_response(body: FareCatalogResponseBody, wsf_status: WsfStatus) -> FareCatalogResponse {
    FareCatalogResponse {
        envelope: FareCatalogApiEnvelope::Route { wsf_status, body },
        metadata: metadata(200, None),
    }
}

/// reduce private provider or service failures through the shared error handler
fn failed_response(wsf_status: WsfStatus) -> FareCatalogResponse {
    FareCatalogResponse {
        envelope: FareCatalogApiEnvelope::ErrorHandler {
            body: FareCatalogResponseBody::InternalError,
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// map private adapter failure detail to the canonical public reason
fn unavailable_response(reason: FareProviderUnavailableReason) -> FareUnavailableResponse {
    let reason = match reason {
        FareProviderUnavailableReason::InvalidRequest => {
            FareUnavailableResponseReason::InvalidRequest
        }
        FareProviderUnavailableReason::Policy => FareUnavailableResponseReason::Policy,
        FareProviderUnavailableReason::GenerationRace
        | FareProviderUnavailableReason::InvalidSource
        | FareProviderUnavailableReason::UpstreamUnavailable => {
            FareUnavailableResponseReason::Unavailable
        }
    };
    FareUnavailableResponse {
        calculator_url: WSDOT_FARE_CALCULATOR_URL.into(),
        reason,
        state: FareUnavailableResponseState::Unavailable,
    }
}

/// bind ordinary live-api response metadata
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> FareCatalogResponseMetadata {
    FareCatalogResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}

/// decode two ascii decimal digits
const fn decimal(tens: u8, ones: u8) -> u16 {
    (tens - b'0') as u16 * 10 + (ones - b'0') as u16
}
