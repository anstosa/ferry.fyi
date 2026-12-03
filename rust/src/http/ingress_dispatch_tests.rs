//! Focused invariants for the top-level ingress selector.

use super::*;
use crate::ingress_dispatch::IngressSelection;

/// Build one direct fixture request with no legacy hostname.
fn selected(production: bool, secure: bool, method: &str, target: &str) -> IngressSelection {
    dispatch(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: secure },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

// prove probes terminate before an insecure production redirect
#[test]
fn probe_precedes_https() {
    let result = selected(true, false, "GET", "/healthz");
    assert_eq!(result.transport_path, TransportPath::ProbeFirst);
    assert_eq!(
        result.mount,
        IngressMount::Probe(probes::ProbeRoute::Health)
    );
    assert_eq!(result.body, IngressBody::None);
}

// prove only the canonical production prefix bypasses the global redirect
#[test]
fn native_transport_bypass_remains_case_sensitive() {
    let canonical = selected(true, false, "GET", "/api/leaderboards/native/status");
    assert_eq!(canonical.transport_path, TransportPath::NativeSpecific);
    assert_eq!(canonical.mount, IngressMount::NativeAutomatic);
    let alias = selected(true, false, "GET", "/API/leaderboards/native/status");
    assert_eq!(alias.transport_path, TransportPath::GlobalHttps);
    assert!(matches!(alias.mount, IngressMount::HttpsRedirect { .. }));
}

// prove query rejection occurs before the native candidate parser
#[test]
fn native_query_skips_candidate_body() {
    let clean = selected(false, false, "POST", "/API/LEADERBOARDS/NATIVE/candidates");
    assert_eq!(clean.mount, IngressMount::NativeAutomatic);
    assert_eq!(
        clean.body,
        IngressBody::Verified(BodyProfile::NativeCandidate)
    );
    let queried = selected(
        false,
        false,
        "POST",
        "/api/leaderboards/native/candidates?candidate=1",
    );
    assert_eq!(queried.mount, IngressMount::NativeAutomatic);
    assert_eq!(queried.body, IngressBody::None);
    let trailing = selected(false, false, "POST", "/api/leaderboards/native/candidates/");
    assert_eq!(trailing.mount, IngressMount::NativeAutomatic);
    assert_eq!(trailing.body, IngressBody::None);
    let uppercase = selected(false, false, "POST", "/api/leaderboards/native/CANDIDATES");
    assert_eq!(uppercase.mount, IngressMount::NativeAutomatic);
    assert_eq!(uppercase.body, IngressBody::None);
}

// prove raw webhook bytes are limited to two exact provider posts
#[test]
fn revenuecat_raw_is_route_and_method_specific() {
    let raw = selected(
        false,
        false,
        "POST",
        "/api/supporter/revenuecat/webhook/production",
    );
    assert_eq!(raw.mount, IngressMount::RevenueCatWebhook);
    assert_eq!(raw.body.limit(), Some(256 * 1024));
    let read = selected(
        false,
        false,
        "GET",
        "/api/supporter/revenuecat/webhook/production",
    );
    assert!(matches!(read.mount, IngressMount::OrdinaryApi(_)));
    assert_eq!(read.body, IngressBody::Verified(BodyProfile::CommonJson));
}

// prove the ad mount selects its narrow parser and outer api errors
#[test]
fn ad_json_precedes_common_json() {
    let ad = selected(false, false, "POST", "/API/ADS/exposures");
    assert_eq!(ad.body.limit(), Some(2 * 1024));
    assert_eq!(ad.api_error_boundary, ApiErrorBoundary::Ordinary);
    let similar = selected(false, false, "POST", "/api/ads-extra");
    assert_eq!(similar.body.limit(), Some(100 * 1024));
    assert_eq!(similar.api_error_boundary, ApiErrorBoundary::Ordinary);
}

// prove non-api misses retain the global parser before browser and static fallback
#[test]
fn web_static_fallback_is_segment_strict() {
    let result = selected(false, false, "POST", "/apix");
    assert_eq!(result.mount, IngressMount::WebStaticFallback);
    assert_eq!(result.body, IngressBody::Verified(BodyProfile::CommonJson));
    assert_eq!(result.api_error_boundary, ApiErrorBoundary::None);
}
