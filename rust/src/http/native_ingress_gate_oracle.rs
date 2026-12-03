//! Compare native guards, scoped auth and receipt behavior without live adapters.

#![forbid(unsafe_code)]

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

pub mod api_policy;
pub mod body_decode_stream;
pub mod body_policy;
pub mod bounded_body_buffer;
pub mod cache;
pub mod early_policy;
pub mod framed_request_body;
pub mod ingress_body_error;
pub mod ingress_body_handoff;
pub mod ingress_dispatch;
pub mod ingress_request_body;
pub mod ingress_webhook_handoff;
pub mod js_safe_integer;
pub mod native_access;
pub mod native_authentication_service;
pub mod native_candidate_receipt_identity;
pub mod native_candidate_receipt_service;
pub mod native_candidate_response;
pub mod native_candidate_semantics;
pub mod native_candidate_service_admission;
pub mod native_config_service_output;
pub mod native_config_service_reads;
pub mod native_config_task_receipt;
pub mod native_configuration;
pub mod native_enrollment_crypto;
pub mod native_ingress_gate;
pub mod native_locked_policy_view;
pub mod native_policy_service_adapter;
pub mod native_policy_status;
pub mod native_revoke_service_adapter;
pub mod native_terminal_candidate_proof_policy;
pub mod native_terminal_candidate_proof_service;
pub mod native_terminal_config_loader;
pub mod native_terminal_config_sql_adapter;
pub mod native_terminal_presence_lock_adapter;
pub mod native_terminal_proof_effects;
pub mod native_terminal_proof_write_sql_adapter;
pub mod probes;
pub mod rate_limit;
pub mod revenue_cat_webhook;

pub use body_policy::native_checkin_policy;

#[path = "../persistence/automatic_enrollment_cleanup.rs"]
pub mod automatic_enrollment_cleanup;
#[path = "../persistence/native_candidate_receipt_sql.rs"]
pub mod native_candidate_receipt_sql;
#[path = "../persistence/native_enrollment_admission.rs"]
pub mod native_enrollment_admission;
#[path = "../persistence/native_enrollment_conflict.rs"]
pub mod native_enrollment_conflict;
#[path = "../persistence/native_enrollment_expiry.rs"]
pub mod native_enrollment_expiry;
#[path = "../persistence/native_enrollment_revocation.rs"]
pub mod native_enrollment_revocation;
#[path = "../persistence/native_enrollment_sql.rs"]
pub mod native_enrollment_sql;
#[path = "../persistence/native_subject_policy_transaction.rs"]
pub mod native_subject_policy_transaction;
#[path = "../persistence/native_terminal_config_read_sql.rs"]
pub mod native_terminal_config_read_sql;
#[path = "../persistence/native_terminal_presence_lock_sql.rs"]
pub mod native_terminal_presence_lock_sql;
#[path = "../persistence/native_terminal_proof_write_sql.rs"]
pub mod native_terminal_proof_write_sql;
#[path = "../persistence/native_unique_enrollment_authentication.rs"]
pub mod native_unique_enrollment_authentication;

/// Expose only the persistence modules reached by the isolated native fixture.
pub mod persistence {
    pub use super::{
        automatic_enrollment_cleanup, native_candidate_receipt_sql, native_enrollment_admission,
        native_enrollment_conflict, native_enrollment_expiry, native_enrollment_revocation,
        native_enrollment_sql, native_subject_policy_transaction, native_terminal_config_read_sql,
        native_terminal_presence_lock_sql, native_terminal_proof_write_sql,
        native_unique_enrollment_authentication,
    };
}

use body_policy::{BodyMeta, ContentCoding, DeclaredLength, NativeWireFailure};
use early_policy::PeerTransport;
use ingress_body_handoff::{IngressBodyAdmission, IngressBodyPlan, prepare_body};
use ingress_dispatch::{IngressRequest, dispatch_bound};
use ingress_webhook_handoff::{IngressWebhookDecision, IngressWebhookFailure, handoff_webhook};
use native_ingress_gate::{
    NativeBodyFreeEndpoint, NativeEndpoint, NativeGateCode, NativeIngressDecision,
    NativeIngressHead, NativeIngressPolicy, gate_native_ingress,
};

const CASES: &str = include_str!("native_ingress_gate_cases.tsv");

/// Verify the shared raw-route capability closes through its actual framing handoff.
fn verify_webhook_framing_owner() {
    let request = IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method: "POST",
        target: "/api/supporter/revenuecat/webhook/production",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    };
    let body = BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(2),
        coding: ContentCoding::Identity,
    };
    let IngressWebhookDecision::Ready(selected) =
        handoff_webhook(dispatch_bound(request), body, || true)
    else {
        panic!("registered raw route must retain its framing owner");
    };
    let (ingress, _, raw) = selected.into_parts();
    let IngressBodyPlan::RouteLocal(capability) = prepare_body(ingress.selection()) else {
        panic!("registered raw route must retain its route-local capability");
    };
    let (pending, budget) = raw
        .into_framing()
        .expect("an unread raw route must transfer its exact framing budget");
    assert_eq!(
        pending.environment(),
        revenue_cat_webhook::WebhookEnvironment::Production
    );
    let mut admitted = capability
        .bind_revenuecat_framing(budget)
        .expect("the selected raw capability must bind its own budget");
    assert_eq!(admitted.profile(), body_policy::BodyProfile::RevenueCatRaw);
    // complete the same budget once without re-admitting the raw representation
    admitted.charge(2).expect("charge the exact raw bytes");
    let (accepted, completed) = admitted
        .finish_owned(b"{}".to_vec())
        .expect("finish one exact raw representation");
    assert_eq!(accepted.bytes, 2);
    assert_eq!(completed.coding(), ContentCoding::Identity);
    assert!(pending.complete(completed).is_some());

    let rejected = handoff_webhook(dispatch_bound(request), body, || false);
    let IngressWebhookDecision::Rejected(rejected) = rejected else {
        panic!("the raw-route limiter must retain terminal refusal custody");
    };
    let (_, refusal) = rejected.into_parts();
    assert!(matches!(
        refusal.failure,
        IngressWebhookFailure::Route(revenue_cat_webhook::WebhookRejection::RateLimited)
    ));
}

/// Interpret one explicitly absent field from the synthetic corpus.
fn optional(value: &str) -> Option<&str> {
    (value != "-").then_some(value)
}

/// Project one admitted request and the exact native wire refusal when present.
fn observe(line: &str) -> (&str, String, &str) {
    let fields: Vec<_> = line.split('\t').collect();
    let &[
        label,
        method,
        target,
        protocol,
        host,
        enforce_https,
        enforce_origin,
        configured,
        origin,
        raw_encoding,
        media,
        size,
        expected,
    ] = fields.as_slice()
    else {
        panic!("invalid native ingress test row");
    };
    let request = IngressRequest {
        // this oracle exercises the native-local gate after the top-level selection
        production: false,
        transport: PeerTransport::Direct {
            tls: protocol == "https",
        },
        method,
        target,
        authority: optional(host),
        hostname: optional(host),
    };
    let head = NativeIngressHead {
        browser_origin: optional(origin),
        content_encoding: match raw_encoding {
            "MIXED" => Some(" \tIdEnTiTy \t"),
            value => optional(value),
        },
        body: BodyMeta {
            has_body: size != "-",
            application_json: media == "json",
            charset: None,
            declared: match size {
                "-" => DeclaredLength::Absent,
                value => DeclaredLength::Decimal(value.parse().unwrap()),
            },
            coding: match raw_encoding {
                "-" | "MIXED" => ContentCoding::Identity,
                "gzip" => ContentCoding::Gzip,
                _ => ContentCoding::Unsupported,
            },
        },
    };
    // the real origin parser rejects paths before producing normalized configuration
    let normalized_origin = optional(configured).filter(|value| {
        value
            .split_once("://")
            .is_some_and(|(_, authority)| !authority.contains('/'))
    });
    let ingress = dispatch_bound(request);
    let decision = gate_native_ingress(
        &ingress,
        head,
        NativeIngressPolicy {
            enforce_https: enforce_https == "1",
            enforce_origin: enforce_origin == "1",
            normalized_origin,
        },
    );
    // no-store and robots apply even to refusals, never to another mount
    if let Some(headers) = decision.headers() {
        assert_eq!(headers.cache.cache_control, Some("no-store"));
        assert_eq!(headers.cache.cdn_cache_control, Some("no-store"));
        assert_eq!(headers.cache.surrogate_control, Some("no-store"));
        assert_eq!(headers.content_type, "application/json");
        assert_eq!(headers.robots, "noindex, noarchive");
    } else {
        assert!(matches!(decision, NativeIngressDecision::NotNative));
    }
    let observed = match decision {
        NativeIngressDecision::NotNative => "no-native".to_owned(),
        NativeIngressDecision::Refused(refusal) => match refusal.code {
            NativeGateCode::CandidateOutcome(code) => {
                format!("{}:candidate:{}", refusal.status, code.as_str())
            }
            NativeGateCode::NativeError(code) => format!("{}:native:{code}", refusal.status),
        },
        NativeIngressDecision::Endpoint(endpoint) => match endpoint {
            NativeEndpoint::BodyFree(permit) => match permit.endpoint() {
                NativeBodyFreeEndpoint::Config => "endpoint:config".into(),
                NativeBodyFreeEndpoint::Status => "endpoint:status".into(),
                NativeBodyFreeEndpoint::Revoke => "endpoint:revoke".into(),
            },
            NativeEndpoint::Candidate(permit) => {
                let IngressBodyPlan::RouteLocal(capability) = prepare_body(ingress.selection())
                else {
                    panic!("native candidate requires the selected local parser");
                };
                match permit.activate_parser(capability).unwrap() {
                    IngressBodyAdmission::Read(_) => "endpoint:candidate".into(),
                    IngressBodyAdmission::Unselected { .. } => {
                        panic!("native candidate parser cannot fall through")
                    }
                    IngressBodyAdmission::Refused(refusal) => {
                        match refusal.reason.native_wire_failure(method, "/candidates") {
                            NativeWireFailure::Candidate { status, outcome } => {
                                format!("{status}:candidate:{}", outcome.as_str())
                            }
                            NativeWireFailure::Native { status, error } => {
                                format!("{status}:native:{error}")
                            }
                        }
                    }
                }
            }
        },
    };
    (label, observed, expected)
}

/// Emit independent current Rust observations for comparison with the actual router.
#[cfg(not(test))]
fn main() {
    verify_webhook_framing_owner();
    // produce one stable row for each synthetic request
    for line in CASES.lines() {
        let (label, observed, expected) = observe(line);
        assert_eq!(observed, expected, "{label}");
        println!("{label}\t{observed}");
    }
}

/// Check exact early failures and confirm only strict candidate paths own parser access.
#[test]
fn native_guard_order_matches_the_fixture_contract() {
    verify_webhook_framing_owner();
    // independently cover transport, origin, coding, query, path and parser scope
    for line in CASES.lines() {
        let (label, actual, expected) = observe(line);
        assert_eq!(actual, expected, "{label}");
    }
}

/// Verify that a trusted ingress hop projects its effective protocol before the native guard.
#[test]
fn transport_projection_does_not_grant_authority_to_a_direct_peer() {
    assert_eq!(
        PeerTransport::Direct { tls: false }.effective_protocol(),
        "http"
    );
    assert_eq!(
        PeerTransport::TrustedProxy {
            tls: false,
            forwarded_proto: Some("https")
        }
        .effective_protocol(),
        "https"
    );
    assert_eq!(
        PeerTransport::TrustedProxy {
            tls: true,
            forwarded_proto: Some("")
        }
        .effective_protocol(),
        "https"
    );
}

/// The native guard cannot substitute an insecure alias or a different Host for the selected head.
#[test]
fn native_gate_uses_the_same_top_level_transport_and_authority() {
    let secure = IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target: "/API/leaderboards/native/candidates",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    };
    let selected = dispatch_bound(secure);
    let redirected = dispatch_bound(IngressRequest {
        transport: PeerTransport::Direct { tls: false },
        ..secure
    });
    let bad_host = dispatch_bound(IngressRequest {
        authority: Some("other.invalid"),
        hostname: Some("other.invalid"),
        ..secure
    });
    // use identical body metadata while the bound route and host policy differ
    let gate = |route: &ingress_dispatch::BoundIngress<'_>| {
        gate_native_ingress(
            route,
            NativeIngressHead {
                browser_origin: None,
                content_encoding: None,
                body: BodyMeta {
                    has_body: true,
                    application_json: true,
                    charset: None,
                    declared: DeclaredLength::Decimal(3),
                    coding: ContentCoding::Identity,
                },
            },
            NativeIngressPolicy {
                enforce_https: true,
                enforce_origin: true,
                normalized_origin: Some("https://ferry.fyi"),
            },
        )
    };
    assert!(matches!(
        gate(&redirected),
        NativeIngressDecision::NotNative
    ));
    assert!(matches!(
        gate(&bad_host),
        NativeIngressDecision::Refused(refusal) if refusal.status == 403
    ));
    assert!(matches!(
        gate(&selected),
        NativeIngressDecision::Endpoint(NativeEndpoint::Candidate(_))
    ));
}

/// Only the selected native budget can receive an independently guarded candidate.
#[test]
fn native_body_permit_cannot_activate_a_different_route_owner() {
    let request = IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target: "/api/leaderboards/native/candidates",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    };
    let selection = dispatch_bound(request);
    // mint fresh permits through the same exact admitted request only
    let permit = || {
        let NativeIngressDecision::Endpoint(NativeEndpoint::Candidate(permit)) =
            gate_native_ingress(
                &selection,
                NativeIngressHead {
                    browser_origin: None,
                    content_encoding: None,
                    body: BodyMeta {
                        has_body: true,
                        application_json: true,
                        charset: None,
                        declared: DeclaredLength::Decimal(3),
                        coding: ContentCoding::Identity,
                    },
                },
                NativeIngressPolicy {
                    enforce_https: true,
                    enforce_origin: true,
                    normalized_origin: Some("https://ferry.fyi"),
                },
            )
        else {
            panic!("strict admitted endpoint must mint a native parser permit");
        };
        permit
    };
    let revenue = dispatch_bound(IngressRequest {
        target: "/api/supporter/revenuecat/webhook/sandbox",
        ..request
    });
    let IngressBodyPlan::RouteLocal(wrong) = prepare_body(revenue.selection()) else {
        panic!("revenuecat retains its own separate parser gate");
    };
    assert!(permit().activate_parser(wrong).is_err());
    let IngressBodyPlan::RouteLocal(right) = prepare_body(selection.selection()) else {
        panic!("native candidate selection must not give direct parser access");
    };
    let IngressBodyAdmission::Read(budget) = permit().activate_parser(right).unwrap() else {
        panic!("selected native request owns a bounded body reader");
    };
    let mut body = bounded_body_buffer::BoundedBodyBuffer::new(budget);
    body.append_representation(b"{ ").unwrap();
    body.append_representation(b"}").unwrap();
    let (accepted, bytes) = body.finish().unwrap().into_parts();
    assert_eq!(accepted.profile, body_policy::BodyProfile::NativeCandidate);
    assert_eq!(bytes, b"{ }");
}
