use std::cell::Cell;

use super::*;
use crate::http::{
    api_policy::{ApiErrorCode, CorsOrigin, cors_response},
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ordinary_ingress_policy::{
        OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
        OrdinaryApiRateLimits, admit_ordinary_after_parser,
    },
    rate_limit::IpPartition,
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Construct one inert request head through the real top-level selector.
fn bound<'a>(method: &'a str, target: &'a str) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Supply a same-origin observation without reading process configuration.
fn origin() -> OrdinaryApiOriginInput<'static> {
    OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    }
}

/// Supply a documentation-only partition and fixed trusted clock.
fn rate() -> OrdinaryApiRateInput {
    OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.10").expect("fixture IP is valid"),
        now_ms: 1_000,
        partition_digest: [0; 6],
    }
}

/// Extract one expected terminal result without hiding another handoff state.
fn terminal<'head, 'request>(
    result: Result<OrdinaryIngressPolicyWire<'head, 'request>, ScheduleWireError>,
) -> OrdinaryIngressPolicyResponse<'request> {
    match result.expect("fixed error JSON must encode") {
        OrdinaryIngressPolicyWire::Terminal(response) => response,
        OrdinaryIngressPolicyWire::Handoff(_) => panic!("expected terminal response"),
    }
}

/// Preserve the real limiter result, exact wrapper order, and all terminal metadata.
#[test]
fn rate_limit_uses_the_buffered_ordinary_error_contract() {
    let ingress = bound("GET", "/api/terminals");
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        anonymous_read: Some("1"),
        ..Default::default()
    });
    assert!(matches!(
        admit_ordinary_after_parser(&ingress, origin(), rate(), &limits),
        OrdinaryIngressAdmission::Admitted(_)
    ));
    let admission = admit_ordinary_after_parser(&ingress, origin(), rate(), &limits);
    let response = terminal(finalize_ordinary_ingress_policy(
        &ingress,
        admission,
        || STATUS,
    ));
    assert_eq!(response.status, 429);
    assert_eq!(
        response.body.as_deref(),
        Some(
            br#"{"body":{"error":"rate_limited"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
                .as_slice()
        )
    );
    assert_eq!(
        response.content_length,
        response.body.as_ref().map(Vec::len)
    );
    assert!(
        response
            .etag
            .as_deref()
            .is_some_and(|etag| etag.starts_with('"'))
    );
    assert_eq!(
        response.headers.content_type,
        Some("application/json; charset=utf-8")
    );
    assert_eq!(response.headers.cache.cache_control, Some("no-store"));
    assert_eq!(response.headers.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.headers.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.headers.access_control_allow_origin, Some("*"));
    assert_eq!(response.headers.vary_append, None);
    assert_eq!(response.headers.retry_after_seconds(), Some(60));
    assert_eq!(response.headers.x_robots_tag, "noindex, noarchive");
    assert!(
        response
            .headers
            .rate
            .as_ref()
            .is_some_and(|headers| headers.rate_limit.contains("r=0; t=60"))
    );
}

/// Map explicit origin denial and accounting failure through their fixed public codes.
#[test]
fn denial_and_accounting_failure_keep_exact_error_codes() {
    let ingress = bound("POST", "/api/vessels/refresh");
    let denied = OrdinaryIngressAdmission::OriginDenied {
        cors: cors_response("POST", CorsOrigin::Disabled, None),
        error: ApiError {
            status: 403,
            code: ApiErrorCode::OriginNotAllowed,
            envelope: ErrorEnvelope::WithWsfStatus,
            www_authenticate: None,
        },
    };
    let denied = terminal(finalize_ordinary_ingress_policy(&ingress, denied, || {
        STATUS
    }));
    assert_eq!(denied.status, 403);
    assert_eq!(
        denied.body.as_deref(),
        Some(
            br#"{"body":{"error":"origin_not_allowed"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
                .as_slice()
        )
    );
    assert_eq!(denied.headers.access_control_allow_origin, None);
    assert_eq!(denied.headers.rate, None);

    let failed = OrdinaryIngressAdmission::AccountingFailed {
        cors: cors_response("POST", CorsOrigin::Echo("https://ferry.fyi"), None),
        error: OrdinaryApiLimitError::Poisoned,
    };
    let failed = terminal(finalize_ordinary_ingress_policy(&ingress, failed, || {
        STATUS
    }));
    assert_eq!(failed.status, 500);
    assert_eq!(
        failed.body.as_deref(),
        Some(
            br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
                .as_slice()
        )
    );
    assert_eq!(
        failed.headers.access_control_allow_origin,
        Some("https://ferry.fyi")
    );
    assert_eq!(failed.headers.vary_append, Some("Origin"));
    assert_eq!(failed.headers.retry_after_seconds(), None);
}

/// Keep held OPTIONS and the exact admitted request outside the terminal writer.
#[test]
fn preflight_and_admitted_requests_remain_nonterminal() {
    let calls = Cell::new(0);
    let limits = OrdinaryApiRateLimits::default();
    let preflight = bound("OPTIONS", "/api/terminals");
    let admission = admit_ordinary_after_parser(&preflight, origin(), rate(), &limits);
    let result = finalize_ordinary_ingress_policy(&preflight, admission, || {
        calls.set(calls.get() + 1);
        STATUS
    })
    .expect("handoff cannot serialize");
    assert!(matches!(
        result,
        OrdinaryIngressPolicyWire::Handoff(OrdinaryIngressAdmission::PreflightHeld { .. })
    ));
    assert_eq!(calls.get(), 0);

    let ingress = bound("GET", "/api/terminals");
    let admission = admit_ordinary_after_parser(&ingress, origin(), rate(), &limits);
    let result = finalize_ordinary_ingress_policy(&ingress, admission, || {
        calls.set(calls.get() + 1);
        STATUS
    })
    .expect("handoff cannot serialize");
    let OrdinaryIngressPolicyWire::Handoff(OrdinaryIngressAdmission::Admitted(admitted)) = result
    else {
        panic!("ordinary admission must remain a handoff")
    };
    assert!(std::ptr::eq(admitted.ingress(), &ingress));
    assert_eq!(calls.get(), 0);
}

/// Keep paid-provider dispatch outside the nonpaid terminal response owner.
#[test]
fn paid_ingress_remains_with_its_existing_owner() {
    let ingress = bound("POST", "/api/sailing-recommendations/v2");
    let admission = OrdinaryIngressAdmission::PaidIngress;
    let result = finalize_ordinary_ingress_policy(&ingress, admission, || {
        panic!("paid handoff cannot sample ordinary WSF status")
    })
    .expect("paid handoff cannot serialize");
    assert!(matches!(
        result,
        OrdinaryIngressPolicyWire::Handoff(OrdinaryIngressAdmission::PaidIngress)
    ));
}
