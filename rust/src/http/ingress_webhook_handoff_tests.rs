//! Verify webhook selection, limiter order and raw error ownership.

use crate::{
    body_policy::{BodyMeta, BodyProfile, BodyRefusal, ContentCoding, DeclaredLength},
    early_policy::PeerTransport,
    ingress_dispatch::{IngressMount, IngressRequest, dispatch, dispatch_bound},
    ingress_webhook_handoff::{IngressWebhookDecision, IngressWebhookFailure, handoff_webhook},
    revenue_cat_webhook::{WebhookEnvironment, WebhookRejection},
};
use std::cell::Cell;

/// Build one development request with direct transport metadata.
fn request<'a>(method: &'a str, target: &'a str) -> IngressRequest<'a> {
    IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    }
}

/// Build one selected identity application-json body.
fn body(declared: DeclaredLength) -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared,
        coding: ContentCoding::Identity,
    }
}

/// Count limiter effects around one real top-level selection.
fn decide<'a>(
    request: IngressRequest<'a>,
    body: BodyMeta<'a>,
    allowed: bool,
    calls: &Cell<usize>,
) -> IngressWebhookDecision<'a> {
    handoff_webhook(dispatch_bound(request), body, || {
        calls.set(calls.get() + 1);
        allowed
    })
}

// prove exact registered posts bind environment after one limiter effect
#[test]
fn selected_posts_bind_environment_and_raw_reader() {
    let calls = Cell::new(0);
    let decision = decide(
        request("POST", "/API/SUPPORTER/REVENUECAT/WEBHOOK/production/"),
        body(DeclaredLength::Decimal(2)),
        true,
        &calls,
    );
    let IngressWebhookDecision::Ready(selected) = decision else {
        panic!("registered production route must admit raw bytes");
    };
    assert_eq!(selected.environment(), WebhookEnvironment::Production);
    let mut raw = selected.into_raw();
    assert_eq!(raw.coding(), ContentCoding::Identity);
    assert_eq!(raw.append(b"{}"), Ok(()));
    assert_eq!(calls.get(), 1);
}

// prove options, method misses and path misses have no limiter or parser authority
#[test]
fn non_posts_never_consume_limiter() {
    let calls = Cell::new(0);
    let options = request(
        "OPTIONS",
        "/api/supporter/revenuecat/webhook/sandbox?probe=1",
    );
    assert_eq!(dispatch(options).mount, IngressMount::RevenueCatWebhook);
    assert!(matches!(
        decide(
            options,
            body(DeclaredLength::IntegerTooLarge),
            false,
            &calls
        ),
        IngressWebhookDecision::BodyFreeOptions(_)
    ));
    for request in [
        request("GET", "/api/supporter/revenuecat/webhook/production"),
        request("POST", "/api/supporter/revenuecat/webhook/production/child"),
        request("POST", "/api/supporter/revenuecat/webhook-extra/sandbox"),
    ] {
        assert!(matches!(
            decide(
                request,
                body(DeclaredLength::IntegerTooLarge),
                false,
                &calls
            ),
            IngressWebhookDecision::NotSelected(_)
        ));
    }
    assert_eq!(calls.get(), 0);
}

// prove the limiter rejects before an otherwise oversized raw body
#[test]
fn limiter_precedes_raw_admission() {
    let calls = Cell::new(0);
    let decision = decide(
        request("POST", "/api/supporter/revenuecat/webhook/sandbox"),
        body(DeclaredLength::Decimal(
            (BodyProfile::RevenueCatRaw.limit() + 1) as u64,
        )),
        false,
        &calls,
    );
    assert!(matches!(
        decision,
        IngressWebhookDecision::Rejected(refusal)
            if refusal.refusal().environment == WebhookEnvironment::Sandbox
                && refusal.refusal().failure == IngressWebhookFailure::Route(WebhookRejection::RateLimited)
    ));
    assert_eq!(calls.get(), 1);
}

// prove raw parser failures retain the outer ordinary api envelope
#[test]
fn parser_refusal_uses_ordinary_api_boundary() {
    let calls = Cell::new(0);
    let decision = decide(
        request("POST", "/api/supporter/revenuecat/webhook/production"),
        body(DeclaredLength::IntegerTooLarge),
        true,
        &calls,
    );
    assert!(matches!(
        decision,
        IngressWebhookDecision::Rejected(refusal)
            if refusal.refusal().failure
                == IngressWebhookFailure::OrdinaryApi(BodyRefusal::PayloadTooLarge)
    ));
    assert_eq!(calls.get(), 1);
}

// prove unselected media remains a route-owned invalid-body response
#[test]
fn unselected_media_is_route_owned() {
    let calls = Cell::new(0);
    let decision = decide(
        request("POST", "/api/supporter/revenuecat/webhook/production"),
        BodyMeta {
            application_json: false,
            ..body(DeclaredLength::IntegerTooLarge)
        },
        true,
        &calls,
    );
    assert!(matches!(
        decision,
        IngressWebhookDecision::Rejected(refusal)
            if refusal.refusal().failure == IngressWebhookFailure::Route(WebhookRejection::InvalidBody)
    ));
    assert_eq!(calls.get(), 1);
}

// prove a detached head cannot replace the selected transport, host or environment
#[test]
fn dispatch_binds_original_transport_host_and_provider_environment() {
    let mut request = IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        target: "/api/supporter/revenuecat/webhook/sandbox",
        ..request("POST", "")
    };
    let selected = dispatch_bound(request);
    request.transport = PeerTransport::Direct { tls: false };
    request.authority = None;
    request.hostname = None;
    request.target = "/api/supporter/revenuecat/webhook/production";
    let calls = Cell::new(0);
    assert_eq!(dispatch(request).mount, IngressMount::InvalidRedirectInput);
    assert_eq!(selected.request().authority, Some("ferry.fyi"));
    assert_eq!(selected.request().hostname, Some("ferry.fyi"));
    assert_eq!(selected.request().transport.effective_protocol(), "https");
    assert!(matches!(
        handoff_webhook(selected, body(DeclaredLength::Decimal(2)), || {
            calls.set(calls.get() + 1);
            true
        }),
        IngressWebhookDecision::Ready(raw) if raw.environment() == WebhookEnvironment::Sandbox
    ));
    assert_eq!(calls.get(), 1);
}

// prove production redirect outcomes terminate before provider route effects
#[test]
fn early_https_terminals_never_consume_limiter() {
    let calls = Cell::new(0);
    let redirected = IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: false },
        method: "POST",
        target: "/api/supporter/revenuecat/webhook/production",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    };
    assert!(matches!(
        dispatch(redirected).mount,
        IngressMount::HttpsRedirect { .. }
    ));
    assert!(matches!(
        decide(
            redirected,
            body(DeclaredLength::IntegerTooLarge),
            false,
            &calls,
        ),
        IngressWebhookDecision::NotSelected(_)
    ));
    let invalid = IngressRequest {
        authority: None,
        hostname: None,
        ..redirected
    };
    assert_eq!(dispatch(invalid).mount, IngressMount::InvalidRedirectInput);
    assert!(matches!(
        decide(
            invalid,
            body(DeclaredLength::IntegerTooLarge),
            false,
            &calls,
        ),
        IngressWebhookDecision::NotSelected(_)
    ));
    assert_eq!(calls.get(), 0);
}

// prove body-free options requires the exact route, including under a copied head
#[test]
fn unmatched_options_do_not_use_provider_body_policy() {
    let calls = Cell::new(0);
    let boundary_miss = request(
        "OPTIONS",
        "/api/supporter/revenuecat/webhook/production/child",
    );
    assert!(matches!(
        decide(
            boundary_miss,
            body(DeclaredLength::IntegerTooLarge),
            false,
            &calls,
        ),
        IngressWebhookDecision::NotSelected(_)
    ));
    assert_eq!(calls.get(), 0);
}
