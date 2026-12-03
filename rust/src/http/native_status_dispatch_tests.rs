//! Join the exact status permit, access sequence and service-output validator.

use super::super::super::{
    body_policy::{
        BodyMeta, ContentCoding, DeclaredLength, native_checkin_policy::AutomaticCheckinNativeScope,
    },
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    native_ingress_gate::{
        NativeBodyFreePermit, NativeEndpoint, NativeIngressDecision, NativeIngressHead,
        NativeIngressPolicy, gate_native_ingress,
    },
    native_policy_status::{
        NativePolicyStatusField, NativePolicyStatusHttpBody, NativePolicyStatusString,
    },
    rate_limit::{LimitHit, NativeLimit},
};
use super::super::{
    NativeAccessCode, NativeAuthenticationContext, NativeAuthenticationResult, NativePlatform,
    NativeRateKey, NativeRateObservation,
};
use super::*;
use std::{
    cell::{Cell, RefCell},
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const BEARER: &str = "Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";

#[derive(Clone, Copy)]
enum Scenario {
    Success,
    Invalid,
    Missing,
    HandlerUnavailable,
    HandlerMalformed,
    HandlerTooLarge,
    AccessUnavailable,
}

struct StatusOutput(Vec<NativePolicyStatusField<'static>>);

impl NativeStatusHandlerResponse for StatusOutput {
    /// Borrow the synthetic service object until dispatch completes validation.
    fn as_status_value(&self) -> NativePolicyStatusValue<'_> {
        NativePolicyStatusValue::Object(&self.0)
    }
}

struct Fixture<'a> {
    scenario: Scenario,
    trace: &'a RefCell<Vec<&'static str>>,
    handler_calls: &'a Cell<u64>,
}

impl NativeAccessEffects for Fixture<'_> {
    /// Record every reached limiter without allocating external state.
    fn take_slot(&mut self, stage: NativeLimit, _: NativeRateKey<'_>) -> NativeRateObservation {
        let step = match stage {
            NativeLimit::IpBurst => "ip-burst",
            NativeLimit::IpDaily => "ip-daily",
            NativeLimit::EnrollmentBurst => "enrollment-burst",
            NativeLimit::EnrollmentDaily => "enrollment-daily",
        };
        self.trace.borrow_mut().push(step);
        NativeRateObservation {
            hit: LimitHit {
                limit: 2,
                used: 1,
                reset_at_ms: 10_000,
            },
            now_ms: 0,
            effective_window_ms: 10_000,
            key_digest_prefix: [0; 6],
        }
    }

    /// Authenticate only the generated status scope with inert context data.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        assert_eq!(scope, AutomaticCheckinNativeScope::StatusRead);
        self.trace.borrow_mut().push("verify");
        // preserve the separate pre-handler authentication outage
        if matches!(self.scenario, Scenario::AccessUnavailable) {
            return ready(NativeAuthenticationResult::Unavailable);
        }
        ready(NativeAuthenticationResult::Authenticated(
            NativeAuthenticationContext {
                enrollment_id: "enrollment".into(),
                limiter_digest: "a".repeat(64),
                platform: Some(NativePlatform::Android),
                scopes: vec![scope],
                server_policy_generation: Some(7.0),
                subject: "subject".into(),
            },
        ))
    }
}

impl NativeStatusEffects for Fixture<'_> {
    type Output = StatusOutput;

    /// Return only synthetic status shapes after consuming verified authorization.
    fn get_status(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativePolicyStatusHandlerFailure>> + Send {
        assert_eq!(authorization.operation(), NativeAccessOperation::Status);
        assert_eq!(authorization.generation(), 7);
        let context = authorization.into_context();
        assert_eq!(context.server_policy_generation, Some(7.0));
        self.handler_calls.set(self.handler_calls.get() + 1);
        self.trace.borrow_mut().push("handler");
        // expose only the source-reviewed typed failure classes
        match self.scenario {
            Scenario::HandlerUnavailable => {
                return ready(Err(NativePolicyStatusHandlerFailure::Unavailable));
            }
            Scenario::HandlerMalformed => {
                return ready(Err(NativePolicyStatusHandlerFailure::MalformedPayload));
            }
            Scenario::HandlerTooLarge => {
                return ready(Err(NativePolicyStatusHandlerFailure::PayloadTooLarge));
            }
            _ => {}
        }
        let text = |value| NativePolicyStatusValue::String(NativePolicyStatusString::Utf8(value));
        let mut fields = vec![
            NativePolicyStatusField {
                key: "automaticEnabled",
                value: NativePolicyStatusValue::Boolean(true),
            },
            NativePolicyStatusField {
                key: "credentialExpiryBucket",
                value: text("seven_days_or_more"),
            },
            NativePolicyStatusField {
                key: "rotateRecommended",
                value: NativePolicyStatusValue::Boolean(false),
            },
            NativePolicyStatusField {
                key: "schemaVersion",
                value: NativePolicyStatusValue::Number(
                    if matches!(self.scenario, Scenario::Invalid) {
                        2.0
                    } else {
                        1.0
                    },
                ),
            },
            NativePolicyStatusField {
                key: "serverPolicyGeneration",
                value: NativePolicyStatusValue::Number(9.0),
            },
        ];
        // missing output remains invalid instead of receiving a default
        if matches!(self.scenario, Scenario::Missing) {
            fields.retain(|field| field.key != "credentialExpiryBucket");
        }
        ready(Ok(StatusOutput(fields)))
    }
}

/// Exercise the real guarded route to obtain one exact body-free permit.
fn guarded_permit(endpoint: &str) -> NativeBodyFreePermit {
    let target = match endpoint {
        "status" => "/api/leaderboards/native/status",
        "config" => "/api/leaderboards/native/config",
        _ => panic!("fixture endpoint must be body-free"),
    };
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "GET",
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let NativeIngressDecision::Endpoint(NativeEndpoint::BodyFree(permit)) = gate_native_ingress(
        &ingress,
        NativeIngressHead {
            browser_origin: None,
            content_encoding: None,
            body: BodyMeta {
                has_body: false,
                application_json: false,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
        },
        NativeIngressPolicy {
            enforce_https: true,
            enforce_origin: true,
            normalized_origin: Some("https://ferry.fyi"),
        },
    ) else {
        panic!("guarded body-free permit expected");
    };
    permit
}

/// Complete one immediately ready fixture future without a runtime.
fn complete<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture must complete immediately"),
    }
}

/// Run one guarded status scenario with observable effect custody.
fn run(
    endpoint: &str,
    scenario: Scenario,
    trace: &RefCell<Vec<&'static str>>,
    handler_calls: &Cell<u64>,
) -> Result<NativeStatusDispatchReport, WrongNativeStatusEndpoint> {
    let mut fixture = Fixture {
        scenario,
        trace,
        handler_calls,
    };
    complete(dispatch_native_status(
        guarded_permit(endpoint),
        IpPartition::from_trusted_text("192.0.2.22").unwrap(),
        Some(BEARER),
        &mut fixture,
    ))
}

/// Reject another body-free subtype before every access or handler effect.
#[test]
fn wrong_endpoint_has_no_effects() {
    let trace = RefCell::new(vec![]);
    let handler_calls = Cell::new(0);
    assert!(matches!(
        run("config", Scenario::Success, &trace, &handler_calls),
        Err(WrongNativeStatusEndpoint)
    ));
    assert!(trace.borrow().is_empty());
    assert_eq!(handler_calls.get(), 0);
}

/// Return a validated status at 200 after all four access stages.
#[test]
fn exact_success_preserves_service_status_and_reached_headers() {
    let trace = RefCell::new(vec![]);
    let handler_calls = Cell::new(0);
    let report = run("status", Scenario::Success, &trace, &handler_calls).unwrap();
    let (result, rate_headers) = report.into_parts();
    let report = NativeStatusDispatchReport::test_report(result, rate_headers);
    let (result, rate_headers) = report.into_parts();
    let response = result.unwrap();
    assert_eq!(response.status, 200);
    let NativePolicyStatusHttpBody::Status(status) = response.body else {
        panic!("validated status expected");
    };
    assert_eq!(status.server_policy_generation, 9.0);
    assert_eq!(
        status.credential_expiry_bucket.as_str(),
        "seven_days_or_more"
    );
    assert_eq!(rate_headers.iter().flatten().count(), 4);
    assert_eq!(handler_calls.get(), 1);
    assert_eq!(
        *trace.borrow(),
        [
            "ip-burst",
            "ip-daily",
            "verify",
            "enrollment-burst",
            "enrollment-daily",
            "handler"
        ]
    );
}

/// Convert invalid and missing service fields into the fixed authenticated 503.
#[test]
fn invalid_and_missing_output_use_verified_generation() {
    // check both malformed shapes without inventing defaults
    for scenario in [Scenario::Invalid, Scenario::Missing] {
        let trace = RefCell::new(vec![]);
        let handler_calls = Cell::new(0);
        let report = run("status", scenario, &trace, &handler_calls).unwrap();
        let (result, rate_headers) = report.into_parts();
        let response = result.unwrap();
        assert_eq!(response.status, 503);
        let NativePolicyStatusHttpBody::Failure(failure) = response.body else {
            panic!("fixed failure expected");
        };
        assert_eq!(failure.error(), "internal_error");
        assert_eq!(failure.server_policy_generation, Some(7.0));
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(handler_calls.get(), 1);
    }
}

/// Preserve typed 500/400/413 failures without exposing handler details.
#[test]
fn typed_handler_failures_preserve_source_taxonomy() {
    // verify every exact typed handler failure projection
    for (scenario, status, error, generation) in [
        (
            Scenario::HandlerUnavailable,
            500,
            "internal_error",
            Some(7.0),
        ),
        (Scenario::HandlerMalformed, 400, "malformed_payload", None),
        (Scenario::HandlerTooLarge, 413, "payload_too_large", None),
    ] {
        let trace = RefCell::new(vec![]);
        let handler_calls = Cell::new(0);
        let report = run("status", scenario, &trace, &handler_calls).unwrap();
        let (result, rate_headers) = report.into_parts();
        let response = result.unwrap();
        assert_eq!(response.status, status);
        let NativePolicyStatusHttpBody::Failure(failure) = response.body else {
            panic!("typed failure expected");
        };
        assert_eq!(failure.error(), error);
        assert_eq!(failure.server_policy_generation, generation);
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(handler_calls.get(), 1);
    }
}

/// Keep pre-handler authentication outage as a separate access 503.
#[test]
fn access_unavailable_is_not_a_handler_500() {
    let trace = RefCell::new(vec![]);
    let handler_calls = Cell::new(0);
    let report = run(
        "status",
        Scenario::AccessUnavailable,
        &trace,
        &handler_calls,
    )
    .unwrap();
    let (result, rate_headers) = report.into_parts();
    assert!(matches!(result, Err(refusal)
        if refusal.status == 503
            && refusal.code == NativeAccessCode::NativeInternalError
            && refusal.server_policy_generation.is_none()));
    assert_eq!(rate_headers.iter().flatten().count(), 2);
    assert_eq!(*trace.borrow(), ["ip-burst", "ip-daily", "verify"]);
    assert_eq!(handler_calls.get(), 0);
}
