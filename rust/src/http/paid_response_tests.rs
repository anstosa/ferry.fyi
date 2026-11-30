use std::fmt::Write as _;

use super::*;
use crate::{
    api::{
        address_suggestions::{
            AddressSuggestionDailyAdmission, AddressSuggestionProviderOutcome,
            begin_address_suggestion_daily_admission_with_status,
            complete_post_address_suggestions,
        },
        paid_public_routes::{
            write_address_suggestion_route_response, write_paid_public_api_error,
        },
    },
    contract::WsfStatus,
    http::{
        api_policy::{
            ApiClass, ApiError, ApiOriginRequest, ChallengeHint, ErrorHints, OriginGuardOutcome,
            RequestOrigin, ResponseStage, api_error, apply_api_origin_policy,
        },
        paid_rate_limits::{ADDRESS_SUGGESTION_DAILY_POLICY, PaidLimitMetadata},
        rate_limit::{Draft8Headers, LimitHit, LimitPolicy, ordinary_limit},
    },
};

const NOW_MS: u64 = 1_795_521_600_000;
const PARTITION_DIGEST: [u8; 6] = [0xf1, 0x6d, 0x05, 0xec, 0x6b, 0x29];

// retain the full ordinary mutable status used by the Express fixture
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

// select one ordinary error through the shared response-stage policy
fn ordinary_error(status: Option<f64>, stage: ResponseStage) -> ApiError<'static> {
    api_error(
        ApiClass::PaidProvider,
        stage,
        ErrorHints {
            status,
            status_code: None,
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: ChallengeHint::Nullish,
        },
    )
}

// run the installed policy for one POST origin without synthesizing CORS fields
fn post_origin(origin: Option<&str>) -> (PaidPostCors<'_>, OriginGuardOutcome) {
    let (cors, outcome) = apply_api_origin_policy(ApiOriginRequest {
        method: "POST",
        original_url: "/api/sailing-recommendations/address-suggestions",
        path: "/sailing-recommendations/address-suggestions",
        requested_method: None,
        requested_headers: None,
        origin: RequestOrigin {
            origin_header: origin,
            trusted_protocol: "https",
            host_header: Some("ferry.fyi"),
            trusted_origins: &[],
        },
    });
    (
        PaidPostCors::from_origin_policy(cors).expect("paid POST cannot be a preflight"),
        outcome,
    )
}

// format one paid limit through the canonical draft-8 owner
fn limit_headers(policy: LimitPolicy, used: u64) -> Draft8Headers {
    PaidLimitMetadata {
        policy,
        hit: LimitHit {
            limit: policy.default_limit,
            used,
            reset_at_ms: NOW_MS.saturating_add(policy.window_ms),
        },
        observed_at_ms: NOW_MS,
    }
    .draft8_headers(PARTITION_DIGEST)
}

// produce the exact neutral address response shared by both quota boundaries
fn address_response(available: bool, status: u16) -> PaidPublicWireResponse {
    // successful provider output and quota output use distinct source constructors
    let response = if status == 200 {
        complete_post_address_suggestions(
            AddressSuggestionProviderOutcome::Completed(
                crate::api::address_suggestions::AddressSuggestionsResponse {
                    available,
                    suggestions: Vec::new(),
                },
            ),
            wsf_status(),
        )
    } else {
        begin_address_suggestion_daily_admission_with_status(
            AddressSuggestionDailyAdmission::Limited,
            wsf_status,
        )
        .expect("limited admission sends")
    };
    write_address_suggestion_route_response(&response)
}

// encode response bytes as the lowercase Buffer projection used by Node
fn bytes_hex(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // retain every byte without UTF-8 normalization
    for byte in bytes {
        write!(&mut encoded, "{byte:02x}").expect("string writes cannot fail");
    }
    encoded
}

// join append-only draft-8 values without collapsing their middleware order
fn joined_limits(limits: &[Draft8Headers], field: impl Fn(&Draft8Headers) -> &str) -> String {
    limits.iter().map(field).collect::<Vec<_>>().join("|")
}

// project the Rust finalizer into the direct Express fixture protocol
fn protocol_line(name: &str) -> String {
    let outer = || {
        limit_headers(
            ordinary_limit(ApiClass::PaidProvider).expect("paid policy"),
            1,
        )
    };
    let (wire, cors, limits) = match name {
        "parser-error" => (
            write_paid_public_api_error(
                ordinary_error(Some(400.0), ResponseStage::BeforeApiWrapper),
                wsf_status(),
            ),
            PaidPostCors::before_origin_policy(),
            Vec::new(),
        ),
        "origin-denied" => {
            let (cors, outcome) = post_origin(Some("https://untrusted.invalid"));
            let OriginGuardOutcome::PaidOriginDenied(error) = outcome else {
                panic!("untrusted paid POST must be denied");
            };
            (
                write_paid_public_api_error(error, wsf_status()),
                cors,
                Vec::new(),
            )
        }
        "route-success" => {
            let (cors, outcome) = post_origin(Some("https://ferry.fyi"));
            assert_eq!(outcome, OriginGuardOutcome::Continue);
            (
                address_response(true, 200),
                cors,
                vec![outer(), limit_headers(ADDRESS_SUGGESTION_DAILY_POLICY, 1)],
            )
        }
        "nested-limited" => {
            let (cors, outcome) = post_origin(Some("https://ferry.fyi"));
            assert_eq!(outcome, OriginGuardOutcome::Continue);
            (
                address_response(false, 429),
                cors,
                vec![outer(), limit_headers(ADDRESS_SUGGESTION_DAILY_POLICY, 201)],
            )
        }
        "outer-limited" => {
            let (cors, outcome) = post_origin(None);
            assert_eq!(outcome, OriginGuardOutcome::Continue);
            (
                address_response(false, 429),
                cors,
                vec![limit_headers(
                    ordinary_limit(ApiClass::PaidProvider).expect("paid policy"),
                    16,
                )],
            )
        }
        "nested-store-error" => {
            let (cors, outcome) = post_origin(None);
            assert_eq!(outcome, OriginGuardOutcome::Continue);
            (
                write_paid_public_api_error(
                    ordinary_error(None, ResponseStage::AfterApiWrapper),
                    wsf_status(),
                ),
                cors,
                vec![outer()],
            )
        }
        _ => panic!("unknown paid response fixture"),
    };
    let response = finalize_paid_public_response(wire, cors, limits, CachePolicy::Live);
    let cache = response.headers.cache;
    format!(
        "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        response.status,
        cache.cache_control.unwrap_or(""),
        cache.cdn_cache_control.unwrap_or(""),
        cache.surrogate_control.unwrap_or(""),
        response.headers.x_robots_tag,
        response.headers.content_type.unwrap_or(""),
        response
            .content_length
            .map_or_else(String::new, |value| value.to_string()),
        response.etag.as_deref().unwrap_or(""),
        response.headers.www_authenticate.as_deref().unwrap_or(""),
        response
            .headers
            .cors
            .access_control_allow_origin
            .unwrap_or(""),
        response.headers.cors.vary.unwrap_or(""),
        joined_limits(&response.headers.limits, |headers| &headers.rate_limit),
        joined_limits(&response.headers.limits, |headers| &headers.policy),
        response
            .headers
            .retry_after_seconds()
            .map_or_else(String::new, |value| value.to_string()),
        bytes_hex(response.body.as_deref().unwrap_or_default()),
    )
}

// match status-specific headers, strong tags, bytes, and nested append order
#[test]
fn matches_direct_express_paid_response_oracle() {
    // compare every captured source branch without selecting a default case
    for expected in include_str!("paid_response_cases.tsv").lines() {
        let name = expected.split_once('\t').expect("fixture name").0;
        assert_eq!(protocol_line(name), expected, "{name}");
    }
}

// reject accidental adoption of the held automatic OPTIONS response
#[test]
fn paid_post_cors_rejects_terminal_preflight() {
    let (cors, _) = apply_api_origin_policy(ApiOriginRequest {
        method: "OPTIONS",
        original_url: "/api/sailing-recommendations",
        path: "/sailing-recommendations",
        requested_method: None,
        requested_headers: Some("Content-Type"),
        origin: RequestOrigin {
            origin_header: Some("https://ferry.fyi"),
            trusted_protocol: "https",
            host_header: Some("ferry.fyi"),
            trusted_origins: &[],
        },
    });
    assert_eq!(PaidPostCors::from_origin_policy(cors), None);
}

// retain status-specific ordinary headers on the shared error finalizer
#[test]
fn api_error_bridge_preserves_authentication_challenge() {
    let error = api_error(
        ApiClass::PaidProvider,
        ResponseStage::AfterApiWrapper,
        ErrorHints {
            status: Some(401.0),
            status_code: None,
            canonical_challenge: ChallengeHint::Text("Bearer fixture"),
            lowercase_challenge: ChallengeHint::Nullish,
        },
    );
    let response = finalize_paid_public_api_error(
        error,
        wsf_status(),
        post_origin(None).0,
        Vec::new(),
        CachePolicy::Live,
    );
    assert_eq!(response.status, 401);
    assert_eq!(
        response.headers.www_authenticate.as_deref(),
        Some("Bearer fixture")
    );
    assert_eq!(
        response.body.as_deref(),
        Some(
            br#"{"body":{"error":"unauthorized"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
                .as_slice()
        )
    );
}
