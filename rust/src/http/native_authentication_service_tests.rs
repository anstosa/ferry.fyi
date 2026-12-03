//! Verify that only the correct discovery branch acquires a policy effect.

use std::{
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::{
    super::native_access::{NativeAuthenticationContext, NativePlatform},
    *,
};

const CASES: &str = include_str!("native_authentication_service_cases.tsv");
const BEARER: &str = "9bcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";
const SCOPE: AutomaticCheckinNativeScope = AutomaticCheckinNativeScope::CandidatesWrite;

struct Effects<'a> {
    case: &'a str,
    calls: Vec<&'static str>,
}

impl NativeAuthenticationServiceEffects for Effects<'_> {
    type Error = ();

    /// Resolve only the inert digest and exact test clock.
    fn prepare_digest(
        &mut self,
        bearer: &str,
    ) -> Result<(NativeCredentialDigest, EnrollmentCleanupDateMilliseconds), Self::Error> {
        self.calls.push("prepare");
        assert_eq!(bearer, BEARER);
        (self.case != "runtime-fault")
            .then(|| {
                (
                    NativeCredentialDigest::from_hmac([47; 32]),
                    EnrollmentCleanupDateMilliseconds::new(1000).unwrap(),
                )
            })
            .ok_or(())
    }

    /// Observe the fixed maximum even when the underlying lookup fails.
    fn discover_digest(
        &mut self,
        digest: &NativeCredentialDigest,
        limit: u8,
    ) -> impl Future<Output = Result<NativeCredentialMatch, Self::Error>> + Send {
        self.calls.push("discover");
        assert_eq!(digest.as_bytes(), &[47; 32]);
        assert_eq!(limit, 2);
        ready(match self.case {
            "lookup-fault" => Err(()),
            "unknown" => Ok(NativeCredentialMatch::None),
            "conflict" | "conflict-fault" => Ok(NativeCredentialMatch::Conflict([
                identity("one", "alpha"),
                identity("two", "zeta"),
            ])),
            _ => Ok(NativeCredentialMatch::Unique(identity("one", "alpha"))),
        })
    }

    /// Recheck one and only one previously discovered scope-bound identity.
    fn verify_unique_match(
        &mut self,
        matched: DiscoveredNativeEnrollment,
        digest: &NativeCredentialDigest,
        required_scope: AutomaticCheckinNativeScope,
        now: EnrollmentCleanupDateMilliseconds,
    ) -> impl Future<Output = Result<NativeAuthenticationResult, Self::Error>> + Send {
        self.calls.push("unique");
        assert_eq!(
            (matched.enrollment_id.as_str(), matched.subject.as_str()),
            ("one", "alpha")
        );
        assert_eq!(digest.as_bytes(), &[47; 32]);
        assert_eq!(required_scope, SCOPE);
        assert_eq!(now.get(), 1000);
        ready(match self.case {
            "unique-fault" => Err(()),
            "unique-revoked" => Ok(NativeAuthenticationResult::Denied {
                reason: NativeCredentialDenial::Revoked,
                server_policy_generation: Some(9.0),
            }),
            _ => Ok(NativeAuthenticationResult::Authenticated(
                NativeAuthenticationContext {
                    enrollment_id: matched.enrollment_id,
                    limiter_digest: "b".repeat(64),
                    platform: Some(NativePlatform::Ios),
                    scopes: vec![SCOPE],
                    server_policy_generation: Some(7.0),
                    subject: matched.subject,
                },
            )),
        })
    }

    /// Pass both preselected identities and the unchanged clock for one retirement.
    fn retire_conflicting_matches(
        &mut self,
        [first, second]: [DiscoveredNativeEnrollment; 2],
        now: EnrollmentCleanupDateMilliseconds,
    ) -> impl Future<Output = Result<NativePolicyGeneration, Self::Error>> + Send {
        self.calls.push("conflict");
        assert_eq!(
            (first.enrollment_id.as_str(), first.subject.as_str()),
            ("one", "alpha")
        );
        assert_eq!(
            (second.enrollment_id.as_str(), second.subject.as_str()),
            ("two", "zeta")
        );
        assert_eq!(now.get(), 1000);
        ready(
            (self.case != "conflict-fault")
                .then(|| NativePolicyGeneration::new(14).unwrap())
                .ok_or(()),
        )
    }
}

/// Own only the row identity used by the downstream transaction.
fn identity(enrollment_id: &str, subject: &str) -> DiscoveredNativeEnrollment {
    DiscoveredNativeEnrollment {
        enrollment_id: enrollment_id.into(),
        subject: subject.into(),
    }
}

/// Print only the finite status and generation from the inert test control.
fn fixture_result(result: NativeAuthenticationResult) -> String {
    match result {
        NativeAuthenticationResult::Unavailable => "unavailable".into(),
        NativeAuthenticationResult::Authenticated(context) => format!(
            "authenticated:{}",
            context.server_policy_generation.unwrap()
        ),
        NativeAuthenticationResult::Denied {
            reason,
            server_policy_generation,
        } => {
            let reason = match reason {
                NativeCredentialDenial::AuthenticationFailed => "denied",
                NativeCredentialDenial::Revoked => "revoked",
                NativeCredentialDenial::Expired => "expired",
            };
            format!(
                "{reason}:{}",
                server_policy_generation.map_or_else(|| "-".into(), |n| n.to_string())
            )
        }
    }
}

/// Compare exact ordering with the live-source TypeScript function under inert effects.
#[test]
fn actual_authentication_entry_fixture() {
    println!("native credential entry oracle begin");
    // compare every complete status/effect trace in the finite corpus
    for row in CASES.lines() {
        let fields = row.split('\t').collect::<Vec<_>>();
        let &[label, expected, trace] = fields.as_slice() else {
            panic!("invalid credential entry fixture")
        };
        let mut effects = Effects {
            case: label,
            calls: vec![],
        };
        let token = match label {
            "malformed" => "not-a-token",
            _ => BEARER,
        };
        let result = {
            let mut future = pin!(authenticate_native_enrollment(token, SCOPE, &mut effects));
            let Poll::Ready(result) = future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("fixture may not use external I/O");
            };
            fixture_result(result)
        };
        let actual_trace = if effects.calls.is_empty() {
            "-".into()
        } else {
            effects.calls.join(",")
        };
        assert_eq!(
            (result.as_str(), actual_trace.as_str()),
            (expected, trace),
            "{label}"
        );
        println!("{label}\t{result}\t{actual_trace}");
    }
    println!("native credential entry oracle end");
}
