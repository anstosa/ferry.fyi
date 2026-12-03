//! Join the real guarded HTTP and transaction state machines with inert effects.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::{
    super::{
        body_policy::{
            BodyMeta, ContentCoding, DeclaredLength,
            native_checkin_policy::AutomaticCheckinNativeScope,
        },
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        native_access::{
            NativeAccessCode, NativeAccessEffects, NativeAuthenticationContext,
            NativeAuthenticationResult, NativeCredentialDenial, NativePlatform, NativeRateKey,
            NativeRateObservation, authorize_native_body_free,
            revoke::{NativeRevokeEffects, dispatch_native_revoke},
        },
        native_ingress_gate::{
            NativeBodyFreePermit, NativeEndpoint, NativeIngressDecision, NativeIngressHead,
            NativeIngressPolicy, gate_native_ingress,
        },
        rate_limit::{IpPartition, LimitHit, NativeLimit},
    },
    *,
};
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
    native_enrollment_revocation::{
        LockedNativeEnrollment, LockedNativePolicyGeneration, NativeEnrollmentHealth,
        NativeEnrollmentRevocationChanges, NativePolicyGeneration,
    },
};

const ID: &str = "01234567-abcd-4abc-8abc-0123456789ab";
const SUBJECT: &str = "fixture-subject";
const AUTH: &str = "Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";
const LOCKS: &[&str] = &[
    "begin",
    "parent",
    "automatic",
    "allow-parent",
    "allow-automatic",
    "profile",
    "enrollment",
];
const ACCESS: &[&str] = &[
    "ip-burst",
    "ip-daily",
    "verify",
    "enrollment-burst",
    "enrollment-daily",
];

#[derive(Clone, Copy)]
enum Scenario {
    Active,
    AlreadyRevoked,
    Missing,
    Malformed,
    UnknownCommit,
    Denied,
    Throttled,
}

struct Fixture {
    scenario: Scenario,
    trace: Vec<&'static str>,
}

impl NativeEnrollmentRevocationDatabase for Fixture {
    type Error = ();

    /// Record exactly one transaction opening per attempt.
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin");
        Ok(())
    }

    /// Record the parent flag lock.
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        self.trace.push("parent");
        Ok(())
    }

    /// Return a distinct generation from the earlier authenticated context.
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error> {
        self.trace.push("automatic");
        Ok(LockedNativePolicyGeneration::Safe(
            NativePolicyGeneration::new(81).unwrap(),
        ))
    }

    /// Observe the trusted subject at the parent allowlist read.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-parent");
        Ok(false)
    }

    /// Observe the trusted subject at the automatic allowlist read.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-automatic");
        Ok(false)
    }

    /// Lock no profile for a subject without creating one.
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("profile");
        Ok(false)
    }

    /// Return only the subject-bound enrollment selected by the verified identity.
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, Self::Error> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        self.trace.push("enrollment");
        // model deletion or earlier revocation between authorization and this lock
        if matches!(self.scenario, Scenario::Missing) {
            return Ok(vec![]);
        }
        Ok(vec![LockedNativeEnrollment {
            enrollment_id: ID.into(),
            revoked_at: matches!(self.scenario, Scenario::AlreadyRevoked)
                .then(|| EnrollmentCleanupDateMilliseconds::new(5).unwrap()),
        }])
    }

    /// Check the exact committed write intent once.
    fn update_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!(enrollment_id, ID);
        assert!(!changes.detector_enabled);
        assert_eq!(changes.health, NativeEnrollmentHealth::Disabled);
        assert_eq!(changes.health_updated_at.get(), 1000);
        assert_eq!(changes.revoked_at, changes.health_updated_at);
        self.trace.push("update");
        Ok(())
    }

    /// Observe the one transactional generation advance.
    fn update_policy_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        assert_eq!(generation.get(), 82);
        self.trace.push("advance");
        Ok(())
    }

    /// Distinguish a complete commit from an unknown connection outcome.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit");
        // an unknown outcome must not be replayed
        if matches!(self.scenario, Scenario::UnknownCommit) {
            return Err(());
        }
        Ok(())
    }

    /// Observe rollback whenever the enrolled identity is missing.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback");
        Ok(())
    }

    /// The fixture connection error carries no proven rollback SQLSTATE.
    fn is_retryable_transaction_error(_: &Self::Error) -> bool {
        false
    }
}

impl NativeAccessEffects for Fixture {
    /// Keep the real route limiter order while using local observations.
    fn take_slot(&mut self, stage: NativeLimit, _: NativeRateKey<'_>) -> NativeRateObservation {
        let step = match stage {
            NativeLimit::IpBurst => "ip-burst",
            NativeLimit::IpDaily => "ip-daily",
            NativeLimit::EnrollmentBurst => "enrollment-burst",
            NativeLimit::EnrollmentDaily => "enrollment-daily",
        };
        self.trace.push(step);
        let blocked =
            matches!(self.scenario, Scenario::Throttled) && stage == NativeLimit::EnrollmentDaily;
        NativeRateObservation {
            hit: LimitHit {
                limit: 2,
                used: if blocked { 3 } else { 1 },
                reset_at_ms: 10_000,
            },
            now_ms: 0,
            effective_window_ms: 10_000,
            key_digest_prefix: [0; 6],
        }
    }

    /// Bind the synthetic credential result to the actual requested scope.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        self.trace.push("verify");
        // deny before any storage access when the locked verifier refused the request
        if matches!(self.scenario, Scenario::Denied) {
            return ready(NativeAuthenticationResult::Denied {
                reason: NativeCredentialDenial::Revoked,
                server_policy_generation: Some(7.0),
            });
        }
        let enrollment_id = match self.scenario {
            Scenario::Malformed => "not-a-uuid",
            _ => ID,
        };
        ready(NativeAuthenticationResult::Authenticated(
            NativeAuthenticationContext {
                enrollment_id: enrollment_id.into(),
                limiter_digest: "a".repeat(64),
                platform: Some(NativePlatform::Android),
                scopes: vec![scope],
                server_policy_generation: Some(7.0),
                subject: SUBJECT.into(),
            },
        ))
    }
}

impl NativeRevokeEffects for Fixture {
    type Output = CommittedNativeRevokeResponse;

    /// Run the real transaction synchronously only in this inert fixture.
    fn revoke(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativeRevokeEffectFailure>> + Send {
        assert_eq!(authorization.operation(), NativeAccessOperation::Revoke);
        ready(revoke_authenticated_enrollment(
            self,
            authorization,
            EnrollmentCleanupDateMilliseconds::new(1000).unwrap(),
        ))
    }
}

/// Obtain the real capability via method, hostname, transport and guarded path.
fn permit(method: &str, suffix: &str) -> NativeBodyFreePermit {
    let target = format!("/api/leaderboards/native/{suffix}");
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target: &target,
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
        panic!("fixture permit required")
    };
    permit
}

/// Poll an immediately complete fixture without a runtime or external I/O.
fn complete<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture must complete without external I/O"),
    }
}

/// A committed first write and an idempotent retry both emit true.
#[test]
fn reports_only_the_committed_generation() {
    // both success paths use the same route schema and all reached limiter headers
    for (scenario, generation, mutations) in [
        (Scenario::Active, 82, &["update", "advance", "commit"][..]),
        (Scenario::AlreadyRevoked, 81, &["commit"][..]),
    ] {
        let mut fixture = Fixture {
            scenario,
            trace: vec![],
        };
        let result = complete(dispatch_native_revoke(
            permit("DELETE", "enrollment"),
            IpPartition::from_trusted_text("192.0.2.22").unwrap(),
            Some(AUTH),
            &mut fixture,
        ))
        .unwrap();
        let (result, rate_headers) = result.into_parts();
        let response = result.unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.revoked());
        assert_eq!(response.server_policy_generation, generation);
        assert_eq!(response.schema_version, AUTOMATIC_CHECKIN_SCHEMA_VERSION);
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(fixture.trace, [ACCESS, LOCKS, mutations].concat());
    }
}

/// Preserve exact public statuses without exposing transaction identity or errors.
#[test]
fn denials_and_unknown_commit_cannot_emit_success() {
    use super::super::body_policy::native_checkin_policy::AutomaticCheckinOutcome as Outcome;
    // check both pre-transaction denials and the outcomes after successful authorization
    for (scenario, reached, status, generation, code, effects) in [
        (
            Scenario::UnknownCommit,
            5,
            500,
            Some(7),
            NativeAccessCode::NativeInternalError,
            [LOCKS, &["update", "advance", "commit"]].concat(),
        ),
        (
            Scenario::Missing,
            5,
            500,
            Some(7),
            NativeAccessCode::NativeInternalError,
            [LOCKS, &["rollback"]].concat(),
        ),
        (
            Scenario::Malformed,
            5,
            400,
            None,
            NativeAccessCode::NativeOutcome(Outcome::MalformedPayload),
            vec![],
        ),
        (
            Scenario::Denied,
            3,
            401,
            Some(7),
            NativeAccessCode::NativeOutcome(Outcome::EnrollmentRevoked),
            vec![],
        ),
        (
            Scenario::Throttled,
            5,
            429,
            Some(7),
            NativeAccessCode::NativeOutcome(Outcome::RateLimited),
            vec![],
        ),
    ] {
        let mut fixture = Fixture {
            scenario,
            trace: vec![],
        };
        let dispatch = complete(dispatch_native_revoke(
            permit("DELETE", "enrollment"),
            IpPartition::from_trusted_text("192.0.2.22").unwrap(),
            Some(AUTH),
            &mut fixture,
        ))
        .unwrap();
        let (result, _rate_headers) = dispatch.into_parts();
        let refusal = result.unwrap_err();
        assert_eq!(
            (
                refusal.status,
                refusal.server_policy_generation,
                refusal.code
            ),
            (status, generation, code)
        );
        assert_eq!(
            fixture.trace,
            [&ACCESS[..reached], effects.as_slice()].concat()
        );
    }
}

/// A different authenticated scope cannot invoke the storage adapter directly.
#[test]
fn config_authorization_never_opens_revocation() {
    let mut fixture = Fixture {
        scenario: Scenario::Active,
        trace: vec![],
    };
    let authorized = complete(authorize_native_body_free(
        permit("GET", "config"),
        IpPartition::from_trusted_text("192.0.2.22").unwrap(),
        Some(AUTH),
        &mut fixture,
    ))
    .decision
    .unwrap();
    assert!(matches!(
        revoke_authenticated_enrollment(
            &mut fixture,
            authorized,
            EnrollmentCleanupDateMilliseconds::new(1000).unwrap(),
        ),
        Err(NativeRevokeEffectFailure::Unavailable)
    ));
    assert_eq!(fixture.trace, ACCESS);
}
