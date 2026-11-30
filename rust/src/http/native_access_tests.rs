//! Exercise every native access gate using an inert route, limiter and verifier fixture.

use super::super::{
    body_policy::{
        BodyMeta, ContentCoding, DeclaredLength,
        native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    },
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    native_candidate_response::{NativeResponseField, NativeResponseValue},
    native_ingress_gate::{
        NativeEndpoint, NativeIngressDecision, NativeIngressHead, NativeIngressPolicy,
        gate_native_ingress,
    },
};
use super::revoke::{
    NativeRevokeDispatch, NativeRevokeEffectFailure, NativeRevokeEffects,
    NativeRevokeHandlerResponse, WrongNativeRevokeEndpoint, dispatch_native_revoke,
};
use super::*;
use std::{
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

const CASES: &str = include_str!("native_access_cases.tsv");
const DIGEST: &str = "a123456789abcdefa123456789abcdefa123456789abcdefa123456789abcdef";
const START: &str = "native access oracle begin";
const END: &str = "native access oracle end";

struct Fixture<'a> {
    scenario: &'a str,
    observed: Vec<String>,
}

struct RevokeOutput(Vec<NativeResponseField<'static>>);

impl NativeRevokeHandlerResponse for RevokeOutput {
    /// Borrow the exact raw output shape selected by the inert service.
    fn as_response_value(&self) -> NativeResponseValue<'_> {
        NativeResponseValue::Object(&self.0)
    }
}

impl NativeRevokeEffects for Fixture<'_> {
    type Output = RevokeOutput;

    /// Accept only the verified subject and enrollment from the revoke scope.
    fn revoke(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativeRevokeEffectFailure>> + Send {
        assert_eq!(authorization.operation(), NativeAccessOperation::Revoke);
        let generation = authorization.generation() as f64;
        let context = authorization.into_context();
        assert_eq!(context.subject, "synthetic-subject");
        assert_eq!(context.enrollment_id, "synthetic-enrollment");
        self.observed.push("handler".into());
        // use explicit typed handler errors for exactly the three known source classes
        match self.scenario {
            "revoke-unavailable" => return ready(Err(NativeRevokeEffectFailure::Unavailable)),
            "revoke-malformed" => return ready(Err(NativeRevokeEffectFailure::MalformedPayload)),
            "revoke-too-large" => return ready(Err(NativeRevokeEffectFailure::PayloadTooLarge)),
            _ => {}
        }
        let mut row = vec![
            NativeResponseField {
                key: "revoked",
                value: NativeResponseValue::Boolean(self.scenario != "revoke-false"),
            },
            NativeResponseField {
                key: "schemaVersion",
                value: NativeResponseValue::Number(
                    f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION)
                        + f64::from(u8::from(self.scenario == "revoke-bad-schema")),
                ),
            },
            NativeResponseField {
                key: "serverPolicyGeneration",
                value: match self.scenario {
                    "revoke-null" => NativeResponseValue::Null,
                    "revoke-unsafe" => NativeResponseValue::Number(9_007_199_254_740_992.0),
                    "revoke-negative-zero" => NativeResponseValue::Number(-0.0),
                    "revoke-committed" => NativeResponseValue::Number(generation + 1.0),
                    _ => NativeResponseValue::Number(generation),
                },
            },
        ];
        // reject leaked or missing service properties instead of filling them
        if self.scenario == "revoke-extra" {
            row.push(NativeResponseField {
                key: "extra",
                value: NativeResponseValue::Boolean(true),
            });
        } else if self.scenario == "revoke-missing" {
            let _missing_generation = row.pop();
        }
        ready(Ok(RevokeOutput(row)))
    }
}

impl NativeAccessEffects for Fixture<'_> {
    /// Count only reached exact route-owned stages and check both key classes.
    fn take_slot(&mut self, stage: NativeLimit, key: NativeRateKey<'_>) -> NativeRateObservation {
        let name = match (stage, key) {
            (NativeLimit::IpBurst, NativeRateKey::Ip(_)) => "ip-burst",
            (NativeLimit::IpDaily, NativeRateKey::Ip(_)) => "ip-daily",
            (NativeLimit::EnrollmentBurst, NativeRateKey::Enrollment(DIGEST)) => "enrollment-burst",
            (NativeLimit::EnrollmentDaily, NativeRateKey::Enrollment(DIGEST)) => "enrollment-daily",
            _ => panic!("incorrect native limiter key class"),
        };
        self.observed.push(name.into());
        NativeRateObservation {
            hit: LimitHit {
                limit: 1,
                used: u64::from(self.scenario == name) + 1,
                reset_at_ms: 4500,
            },
            now_ms: 500,
            effective_window_ms: 4000,
            key_digest_prefix: [7; 6],
        }
    }

    /// Return only synthetic credential results after checking the selected scope.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        token: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        assert_eq!(token, "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq");
        self.observed.push(format!("auth:{}", scope.as_str()));
        let result = match self.scenario {
            "outage" => NativeAuthenticationResult::Unavailable,
            "revoked" => NativeAuthenticationResult::Denied {
                reason: NativeCredentialDenial::Revoked,
                server_policy_generation: Some(7.0),
            },
            "expired-invalid-generation" => NativeAuthenticationResult::Denied {
                reason: NativeCredentialDenial::Expired,
                server_policy_generation: Some(f64::INFINITY),
            },
            _ => NativeAuthenticationResult::Authenticated(NativeAuthenticationContext {
                enrollment_id: "synthetic-enrollment".into(),
                limiter_digest: (if self.scenario == "bad-digest" {
                    "bad"
                } else {
                    DIGEST
                })
                .into(),
                platform: Some(NativePlatform::Ios),
                scopes: if self.scenario == "bad-scope" {
                    vec![]
                } else {
                    vec![scope]
                },
                server_policy_generation: Some(if self.scenario == "bad-generation" {
                    9_007_199_254_740_992.0
                } else {
                    7.0
                }),
                subject: (if self.scenario == "bad-subject" {
                    ""
                } else {
                    "synthetic-subject"
                })
                .into(),
            }),
        };
        ready(result)
    }
}

/// Exercise the guarded URI and transport rather than fabricating a body-free permit.
fn guarded_permit(endpoint: &str) -> NativeBodyFreePermit {
    let (method, target) = match endpoint {
        "config" => ("GET", "/api/leaderboards/native/config"),
        "status" => ("GET", "/api/leaderboards/native/status"),
        "revoke" => ("DELETE", "/api/leaderboards/native/enrollment"),
        _ => panic!("fixture needs an exact body-free endpoint"),
    };
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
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
        panic!("expected guarded body-free endpoint");
    };
    permit
}

/// Inert fixtures complete without a scheduler or fake network runtime.
fn complete<T>(future: impl Future<Output = T>) -> T {
    let mut pinned = pin!(future);
    match pinned
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}

/// Run an exact terminal branch and emit a redacted common fixture row.
fn observe(line: &str) -> String {
    let cols: Vec<_> = line.split('\t').collect();
    let [id, endpoint, credential, scenario] = cols.as_slice() else {
        panic!("bad native access fixture");
    };
    let authorization = match *credential {
        "valid" => Some("Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq"),
        "lower" => Some("bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq"),
        "padding" => Some("Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq="),
        "short" => Some("Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnop"),
        "missing" => None,
        _ => panic!("unknown fixture credential mode"),
    };
    let mut fixture = Fixture {
        scenario,
        observed: vec![],
    };
    let ip = IpPartition::from_trusted_text("192.0.2.20").unwrap();
    // test the common access core for candidates before wiring their separate semantic permit
    let (terminal, headers) = if *endpoint == "revoke" {
        let report = complete(dispatch_native_revoke(
            guarded_permit(endpoint),
            ip,
            authorization,
            &mut fixture,
        ))
        .expect("exact revoke fixture permit");
        let (result, rate_headers) = report.into_parts();
        let report = NativeRevokeDispatch::test_report(result, rate_headers);
        let (result, rate_headers) = report.into_parts();
        (
            result.map(|success| {
                assert!(success.revoked());
                assert_eq!(success.schema_version, AUTOMATIC_CHECKIN_SCHEMA_VERSION);
                format!(
                    "{}:handled:{}:-",
                    success.status(),
                    success.server_policy_generation
                )
            }),
            rate_headers,
        )
    } else {
        let result = if *endpoint == "candidate" {
            complete(authorize_access(
                NativeAccessOperation::Candidate,
                ip,
                authorization,
                &mut fixture,
            ))
        } else {
            complete(authorize_native_body_free(
                guarded_permit(endpoint),
                ip,
                authorization,
                &mut fixture,
            ))
        };
        let terminal = result.decision.map(|access| {
            fixture.observed.push("handler".into());
            assert_eq!(access.generation(), 7);
            "200:handled:7:-".to_owned()
        });
        (terminal, result.rate_headers)
    };
    let reached = fixture
        .observed
        .iter()
        .filter(|step| !step.starts_with("auth:") && step.as_str() != "handler")
        .count();
    assert_eq!(headers.iter().flatten().count(), reached);
    // each observed contribution uses the effective clock and window, not static configuration
    for headers in headers.iter().flatten() {
        assert!(headers.policy.contains("; q=1; w=4;"));
        assert!(headers.rate_limit.ends_with("; t=4"));
    }
    let terminal = match terminal {
        Ok(wire) => wire,
        Err(refusal) => {
            let (envelope, code) = match refusal.code {
                NativeAccessCode::Candidate(outcome) => ("candidate", outcome.as_str()),
                NativeAccessCode::NativeOutcome(outcome) => ("native", outcome.as_str()),
                NativeAccessCode::NativeInternalError => ("native", "internal_error"),
            };
            format!(
                "{}:{envelope}:{code}:{}:{}",
                refusal.status,
                refusal
                    .server_policy_generation
                    .map_or_else(|| "-".into(), |value| value.to_string()),
                if refusal.bearer_challenge {
                    "Bearer"
                } else {
                    "-"
                }
            )
        }
    };
    format!("{id}\t{terminal}\t{}", fixture.observed.join(","))
}

/// Emit exact rows for the independent current Node-router comparison.
#[test]
fn actual_router_fixture() {
    println!("{START}");
    // read every synthetic scenario in shared fixture order
    for line in CASES.lines() {
        println!("{}", observe(line));
    }
    println!("{END}");
}

/// A different guarded body-free route gives no authorization or revoke effects.
#[test]
fn native_revoke_rejects_config_permit_before_effects() {
    let mut fixture = Fixture {
        scenario: "ok",
        observed: vec![],
    };
    let ip = IpPartition::from_trusted_text("192.0.2.20").unwrap();
    assert!(matches!(
        complete(dispatch_native_revoke(
            guarded_permit("config"),
            ip,
            None,
            &mut fixture
        )),
        Err(WrongNativeRevokeEndpoint)
    ));
    assert!(fixture.observed.is_empty());
}
