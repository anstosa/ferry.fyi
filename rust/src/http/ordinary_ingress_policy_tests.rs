use super::*;
use crate::http::{
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
};

/// Construct a normal in-memory request head with the existing ingress selector.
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

/// The fixture origin inherits the sealed request protocol and host.
fn origin() -> OrdinaryApiOriginInput<'static> {
    OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    }
}

/// One inert trusted partition and clock observation.
fn rate() -> OrdinaryApiRateInput {
    OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        now_ms: 1000,
        partition_digest: [0; 6],
    }
}

// Apply the existing per-class quota to ordinary traffic exactly once.
#[test]
fn independent_nonpaid_buckets_preserve_metadata_and_refusal() {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        anonymous_read: Some("1"),
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let read = bound("GET", "/api/terminals");
    let OrdinaryIngressAdmission::Admitted(admitted) =
        admit_ordinary_after_parser(&read, origin(), rate(), &limits)
    else {
        panic!("first read must be admitted");
    };
    assert!(std::ptr::eq(admitted.ingress(), &read));
    assert_eq!(admitted.class, ApiClass::AnonymousRead);
    assert_eq!(admitted.cors.origin, Some("*"));
    let resolution = admitted
        .resolve_application(crate::api::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Other);
    assert!(matches!(
        crate::api::ordinary_application_dispatch::select_ordinary_application(&resolution),
        crate::api::ordinary_application_dispatch::OrdinaryApplicationSelection::Route(_)
    ));
    assert!(
        admitted
            .rate_headers
            .unwrap()
            .rate_limit
            .contains("r=0; t=60")
    );
    let OrdinaryIngressAdmission::RateLimited { headers, .. } =
        admit_ordinary_after_parser(&read, origin(), rate(), &limits)
    else {
        panic!("ordinary read quota must be enforced");
    };
    assert_eq!(headers.retry_after, Some(60));
    let ad = bound("POST", "/api/ads/exposures");
    let OrdinaryIngressAdmission::Admitted(admitted) =
        admit_ordinary_after_parser(&ad, origin(), rate(), &limits)
    else {
        panic!("independent ad quota should admit");
    };
    assert_eq!(admitted.class, ApiClass::AdMeasurement);
    assert!(admitted.rate_headers.unwrap().policy.contains("q=1; w=60"));
}

// Authentication and OTA retain their source-specific owners and no ordinary quota.
#[test]
fn unmetered_classes_preserve_existing_boundaries() {
    let limits = OrdinaryApiRateLimits::default();
    for (method, target, class) in [
        ("GET", "/api/user", ApiClass::Authenticated),
        ("POST", "/api/ota/manifest", ApiClass::Ota),
    ] {
        let ingress = bound(method, target);
        let OrdinaryIngressAdmission::Admitted(admitted) =
            admit_ordinary_after_parser(&ingress, origin(), rate(), &limits)
        else {
            panic!("existing unmetered owner must continue");
        };
        assert_eq!(admitted.class, class);
        assert!(admitted.rate_headers.is_none());
    }
}

// OPTIONS classification is preserved without adoption or consuming a quota.
#[test]
fn preflight_remains_held_before_quota() {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        anonymous_read: Some("1"),
        ..Default::default()
    });
    let preflight = bound("OPTIONS", "/api/terminals");
    let OrdinaryIngressAdmission::PreflightHeld { cors, outcome } =
        admit_ordinary_after_parser(&preflight, origin(), rate(), &limits)
    else {
        panic!("preflight adoption is held");
    };
    assert_eq!(outcome, OriginGuardOutcome::CorsPreflightEnded);
    assert_eq!(cors.terminal_preflight.unwrap().status, 204);
    let read = bound("GET", "/api/terminals");
    assert!(matches!(
        admit_ordinary_after_parser(&read, origin(), rate(), &limits),
        OrdinaryIngressAdmission::Admitted(_)
    ));
}

// Paid routing and other top-level mounts never enter these nonpaid quota buckets.
#[test]
fn paid_and_nonordinary_routes_keep_their_own_owners() {
    let limits = OrdinaryApiRateLimits::default();
    let paid = bound("POST", "/api/sailing-recommendations/v2");
    assert!(matches!(
        admit_ordinary_after_parser(&paid, origin(), rate(), &limits),
        OrdinaryIngressAdmission::PaidIngress
    ));
    let probe = bound("GET", "/healthz");
    assert!(matches!(
        admit_ordinary_after_parser(&probe, origin(), rate(), &limits),
        OrdinaryIngressAdmission::NotOrdinary
    ));
}

// Preserve configured source default when an override is not a positive integer.
#[test]
fn invalid_override_retains_source_default() {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        upstream_refresh: Some("not-a-number"),
        ..Default::default()
    });
    let ingress = bound("POST", "/api/vessels/refresh");
    let OrdinaryIngressAdmission::Admitted(admitted) =
        admit_ordinary_after_parser(&ingress, origin(), rate(), &limits)
    else {
        panic!("normal refresh must be admitted");
    };
    assert!(admitted.rate_headers.unwrap().policy.contains("q=10; w=60"));
}
