use super::*;
use crate::{
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        buffered_response::ContentLengthPlan,
    },
    persistence::{
        authenticated_enrollment_account::{
            AuthenticatedEnrollmentAccountPhase, AuthenticatedEnrollmentExpiryChanges,
            AuthenticatedEnrollmentHealth, AuthenticatedEnrollmentPlatform,
            AuthenticatedEnrollmentProfile, LockedAuthenticatedEnrollment,
        },
        automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
        native_enrollment_revocation::{
            LockedNativePolicyGeneration, NativeEnrollmentRevocationChanges, NativePolicyGeneration,
        },
        native_subject_policy_transaction::NativeManagedPolicyDatabase,
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const ID_A: &str = "123e4567-e89b-12d3-a456-426614174000";
const ID_B: &str = "223e4567-e89b-12d3-a456-426614174000";
const NOW: EnrollmentCleanupDateMilliseconds =
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();
const SUBJECT: &str = "auth0|fixture";

/// poll only inert fixture futures that intentionally settle immediately
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending account fixture"),
    }
}

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint one subject only through the actual required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.to_owned()),
            issued_at_seconds: Some(100.0),
            access_token: None,
        }))
    }

    /// retain the inert verified subject as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable authenticated subject proof
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/leaderboards/automatic/enrollments",
        },
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    match decision {
        AuthDecision::User(user) => user,
        _ => panic!("fixture did not produce a user"),
    }
}

struct AdmissionFixture {
    automatic: Result<bool, &'static str>,
    parent: Result<bool, &'static str>,
    trace: Vec<&'static str>,
}

impl AdmissionFixture {
    /// construct one fully admitted feature fixture
    fn enabled() -> Self {
        Self {
            automatic: Ok(true),
            parent: Ok(true),
            trace: Vec::new(),
        }
    }
}

impl AuthenticatedEnrollmentAdmission for AdmissionFixture {
    type Error = &'static str;

    /// return the configured parent decision
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("parent-feature");
        ready(self.parent)
    }

    /// return the configured parent-gated child decision
    fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("automatic-feature");
        ready(self.automatic)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DatabaseError {
    Permanent,
}

struct DatabaseFixture {
    enrollments: Vec<LockedAuthenticatedEnrollment>,
    fail_phase: Option<AuthenticatedEnrollmentAccountPhase>,
    generation: LockedNativePolicyGeneration,
    profile: Option<AuthenticatedEnrollmentProfile>,
    trace: Vec<String>,
}

impl DatabaseFixture {
    /// construct active and newly expired ordered enrollment rows
    fn list_rows() -> Self {
        Self {
            enrollments: vec![
                LockedAuthenticatedEnrollment {
                    detector_enabled: true,
                    enrollment_id: ID_A.to_owned(),
                    expiry_observed_at: None,
                    health: AuthenticatedEnrollmentHealth::Healthy,
                    platform: AuthenticatedEnrollmentPlatform::Android,
                    revoked_at: None,
                    subject: SUBJECT.to_owned(),
                    token_expires_at: EnrollmentCleanupDateMilliseconds::new(NOW.get() + 100)
                        .unwrap(),
                },
                LockedAuthenticatedEnrollment {
                    detector_enabled: true,
                    enrollment_id: ID_B.to_owned(),
                    expiry_observed_at: None,
                    health: AuthenticatedEnrollmentHealth::Degraded,
                    platform: AuthenticatedEnrollmentPlatform::Ios,
                    revoked_at: None,
                    subject: SUBJECT.to_owned(),
                    token_expires_at: EnrollmentCleanupDateMilliseconds::new(NOW.get() - 1)
                        .unwrap(),
                },
            ],
            fail_phase: None,
            generation: LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(7).unwrap()),
            profile: Some(AuthenticatedEnrollmentProfile {
                automatic_checkins_enabled: false,
            }),
            trace: Vec::new(),
        }
    }

    /// construct one enabled profile, one active row, and one revoked row
    fn disable_rows() -> Self {
        let mut fixture = Self::list_rows();
        fixture.profile = Some(AuthenticatedEnrollmentProfile {
            automatic_checkins_enabled: true,
        });
        fixture.enrollments[1].revoked_at = Some(NOW);
        fixture
    }

    /// return the configured inert phase failure
    fn fail(&self, phase: AuthenticatedEnrollmentAccountPhase) -> Result<(), DatabaseError> {
        // fail only the exact selected phase
        if self.fail_phase == Some(phase) {
            return Err(DatabaseError::Permanent);
        }
        Ok(())
    }
}

impl NativeManagedPolicyDatabase for DatabaseFixture {
    type Error = DatabaseError;

    /// begin one fresh managed attempt
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin".to_owned());
        Ok(())
    }

    /// retain no failed-begin state in the inert fixture
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-begin".to_owned());
        Ok(())
    }

    /// commit the complete callback
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit".to_owned());
        Ok(())
    }

    /// retain no failed-commit state in the inert fixture
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-commit".to_owned());
        Ok(())
    }

    /// record one callback rollback
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback".to_owned());
        Ok(())
    }

    /// keep fixture failures nonretryable
    fn is_retryable_rollback(_error: &Self::Error) -> bool {
        false
    }
}

impl AuthenticatedEnrollmentAccountDatabase for DatabaseFixture {
    /// record the first global flag lock
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        self.trace.push("lock-parent".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::LockParentFlag)
    }

    /// record the second global flag lock
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error> {
        self.trace.push("lock-automatic".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::LockAutomaticFlag)?;
        Ok(self.generation)
    }

    /// record the parent allowlist lookup
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-parent".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::ReadParentAllowlist)?;
        Ok(true)
    }

    /// record the automatic allowlist lookup
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-automatic".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::ReadAutomaticAllowlist)?;
        Ok(true)
    }

    /// return the optional existing profile
    fn lock_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<AuthenticatedEnrollmentProfile>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("profile".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::LockProfile)?;
        Ok(self.profile)
    }

    /// return all ordered privacy-minimal rows
    fn lock_enrollments(
        &mut self,
        subject: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedAuthenticatedEnrollment>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        self.trace.push("enrollments".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::LockEnrollments)?;
        Ok(self.enrollments.clone())
    }

    /// record one first expiry observation
    fn observe_expiry(
        &mut self,
        enrollment_id: &str,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!(enrollment_id, ID_B);
        assert!(!changes.detector_enabled);
        assert_eq!(changes.expiry_observed_at, NOW);
        assert_eq!(changes.health_updated_at, NOW);
        self.trace.push(format!("expire:{enrollment_id}"));
        self.fail(AuthenticatedEnrollmentAccountPhase::ObserveExpiry)
    }

    /// record one profile preference disable
    fn disable_profile(&mut self, subject: &str) -> Result<(), Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("disable-profile".to_owned());
        self.fail(AuthenticatedEnrollmentAccountPhase::DisableProfile)
    }

    /// record one active enrollment revocation
    fn revoke_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!(enrollment_id, ID_A);
        assert!(!changes.detector_enabled);
        assert_eq!(changes.health_updated_at, NOW);
        assert_eq!(changes.revoked_at, NOW);
        self.trace.push(format!("revoke:{enrollment_id}"));
        self.fail(AuthenticatedEnrollmentAccountPhase::RevokeEnrollment)
    }

    /// record one monotonic generation advance
    fn advance_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.push(format!("generation:{}", generation.get()));
        self.fail(AuthenticatedEnrollmentAccountPhase::AdvanceGeneration)?;
        self.generation = LockedNativePolicyGeneration::Safe(generation);
        Ok(())
    }
}

#[derive(Default)]
struct StatusFixture {
    calls: usize,
}

impl AuthenticatedEnrollmentRevokeStatusPort for StatusFixture {
    /// record one final ordinary status sample
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// prove list observes expiry then emits privacy-minimal rows and HEAD metadata
#[test]
fn list_route_preserves_expiry_effect_and_wire_order() {
    let user = verified_user();
    let mut admission = AdmissionFixture::enabled();
    let mut database = DatabaseFixture::list_rows();
    let mut status = StatusFixture::default();
    let response = settle(list_authenticated_enrollment_route(
        &user,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    let expected = br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"enrollments":[{"active":true,"capabilityVersion":1,"detectorEnabled":true,"enrollmentId":"123e4567-e89b-12d3-a456-426614174000","expiresAtMs":1800000000100,"health":"healthy","platform":"android","revokedAtMs":null},{"active":false,"capabilityVersion":1,"detectorEnabled":false,"enrollmentId":"223e4567-e89b-12d3-a456-426614174000","expiresAtMs":1799999999999,"health":"disabled","platform":"ios","revokedAtMs":null}],"schemaVersion":1,"serverPolicyGeneration":8}}"#;
    assert_eq!(admission.trace, ["parent-feature", "automatic-feature"]);
    assert_eq!(response.representation(), expected);
    assert_eq!(response.metadata().status, 200);
    assert_eq!(status.calls, 1);
    assert_eq!(
        database.trace,
        [
            "begin",
            "lock-parent",
            "lock-automatic",
            "allow-parent",
            "allow-automatic",
            "profile",
            "enrollments",
            &format!("expire:{ID_B}"),
            "generation:8",
            "commit",
        ]
    );
    let head = response.plan(
        AuthenticatedEnrollmentAccountMethod::Head,
        Freshness::default(),
    );
    assert_eq!(head.content_length, ContentLengthPlan::Set(expected.len()));
    assert_eq!(head.body, None);
}

/// prove account-wide disable bypasses rollout admission and advances once
#[test]
fn disable_route_commits_profile_and_active_enrollment_once() {
    let user = verified_user();
    let mut database = DatabaseFixture::disable_rows();
    let mut status = StatusFixture::default();
    let response = disable_authenticated_enrollment_route(
        &user,
        AuthenticatedEnrollmentDisableBody {
            field_count: 1,
            expected_subject: Some(SUBJECT),
        },
        NOW,
        &mut database,
        &mut status,
    )
    .unwrap();
    assert_eq!(
        response.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"disabled":true,"schemaVersion":1,"serverPolicyGeneration":8}}"#
    );
    assert_eq!(
        database.trace,
        [
            "begin",
            "lock-parent",
            "lock-automatic",
            "allow-parent",
            "allow-automatic",
            "profile",
            "enrollments",
            "disable-profile",
            &format!("revoke:{ID_A}"),
            "generation:8",
            "commit",
        ]
    );
    assert_eq!(status.calls, 1);
}

/// prove idempotent disable preserves the locked generation
#[test]
fn disable_noop_commits_without_mutation_or_generation_advance() {
    let user = verified_user();
    let mut database = DatabaseFixture::list_rows();
    database.enrollments[0].revoked_at = Some(NOW);
    database.enrollments[1].revoked_at = Some(NOW);
    let mut status = StatusFixture::default();
    let response = disable_authenticated_enrollment_route(
        &user,
        AuthenticatedEnrollmentDisableBody {
            field_count: 1,
            expected_subject: Some(SUBJECT),
        },
        NOW,
        &mut database,
        &mut status,
    )
    .unwrap();
    assert!(
        !database
            .trace
            .iter()
            .any(|effect| effect.starts_with("generation:") || effect.starts_with("revoke:"))
    );
    assert!(
        database
            .trace
            .iter()
            .all(|effect| effect != "disable-profile")
    );
    assert!(
        response
            .representation()
            .ends_with(br#""serverPolicyGeneration":7}}"#)
    );
}

/// prove exact disable bindings reject before any account transaction
#[test]
fn disable_binding_failures_are_status_first_and_effect_free() {
    let user = verified_user();
    let mut database = DatabaseFixture::disable_rows();
    let mut status = StatusFixture::default();
    let invalid = disable_authenticated_enrollment_route(
        &user,
        AuthenticatedEnrollmentDisableBody {
            field_count: 2,
            expected_subject: Some(SUBJECT),
        },
        NOW,
        &mut database,
        &mut status,
    )
    .unwrap();
    assert_eq!(invalid.metadata().status, 400);
    assert_eq!(
        invalid.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"invalid_cleanup_request"}}"#
    );
    let changed = disable_authenticated_enrollment_route(
        &user,
        AuthenticatedEnrollmentDisableBody {
            field_count: 1,
            expected_subject: Some("auth0|replacement"),
        },
        NOW,
        &mut database,
        &mut status,
    )
    .unwrap();
    assert_eq!(changed.metadata().status, 409);
    assert_eq!(
        changed.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"automatic_cleanup_subject_changed"}}"#
    );
    assert!(database.trace.is_empty());
}

/// prove feature denial and transaction failure retain distinct envelope order
#[test]
fn list_denial_and_database_failure_stop_at_owning_boundaries() {
    let user = verified_user();
    let mut admission = AdmissionFixture {
        automatic: Ok(true),
        parent: Ok(false),
        trace: Vec::new(),
    };
    let mut database = DatabaseFixture::list_rows();
    let mut status = StatusFixture::default();
    let denied = settle(list_authenticated_enrollment_route(
        &user,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(
        denied.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"resource_not_found"}}"#
    );
    assert!(database.trace.is_empty());

    let mut admission = AdmissionFixture::enabled();
    database.fail_phase = Some(AuthenticatedEnrollmentAccountPhase::LockEnrollments);
    let failed = settle(list_authenticated_enrollment_route(
        &user,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(failed.metadata().status, 500);
    assert_eq!(
        failed.representation(),
        br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
    assert_eq!(database.trace.last().map(String::as_str), Some("rollback"));
}
