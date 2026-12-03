use super::*;
use crate::{
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        buffered_response::ContentLengthPlan,
    },
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
        native_enrollment_revocation::{
            LockedNativeEnrollment, LockedNativePolicyGeneration, NativeEnrollmentHealth,
            NativeEnrollmentRevocationChanges, NativeEnrollmentRevocationPhase,
            NativePolicyGeneration,
        },
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const ID: &str = "123e4567-e89b-12d3-a456-426614174000";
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
        Poll::Pending => panic!("unexpected pending enrollment fixture"),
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
            method: "DELETE",
            request_url: "https://fixture.invalid/api/leaderboards/automatic/enrollments/id",
        },
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    match decision {
        AuthDecision::User(user) => user,
        _ => panic!("fixture did not produce a user"),
    }
}

#[derive(Clone, Copy)]
enum AdmissionResult {
    Enabled,
    Disabled,
    Failed,
}

struct AdmissionFixture {
    automatic: AdmissionResult,
    parent: AdmissionResult,
    trace: Vec<&'static str>,
}

impl AdmissionFixture {
    /// construct one fully admitted feature fixture
    fn enabled() -> Self {
        Self {
            automatic: AdmissionResult::Enabled,
            parent: AdmissionResult::Enabled,
            trace: Vec::new(),
        }
    }
}

impl AuthenticatedEnrollmentAdmission for AdmissionFixture {
    type Error = &'static str;

    /// return the selected parent decision after recording source order
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("parent");
        ready(match self.parent {
            AdmissionResult::Enabled => Ok(true),
            AdmissionResult::Disabled => Ok(false),
            AdmissionResult::Failed => Err("parent"),
        })
    }

    /// return the selected child decision after parent admission
    fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.push("automatic");
        ready(match self.automatic {
            AdmissionResult::Enabled => Ok(true),
            AdmissionResult::Disabled => Ok(false),
            AdmissionResult::Failed => Err("automatic"),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DatabaseError {
    Permanent,
}

struct DatabaseFixture {
    enrollment: Option<LockedNativeEnrollment>,
    fail_phase: Option<NativeEnrollmentRevocationPhase>,
    trace: Vec<String>,
}

impl DatabaseFixture {
    /// construct one active subject-owned enrollment
    fn active() -> Self {
        Self {
            enrollment: Some(LockedNativeEnrollment {
                enrollment_id: ID.to_owned(),
                revoked_at: None,
            }),
            fail_phase: None,
            trace: Vec::new(),
        }
    }

    /// return the configured inert phase failure
    fn fail(&self, phase: NativeEnrollmentRevocationPhase) -> Result<(), DatabaseError> {
        // fail only the exact selected phase
        if self.fail_phase == Some(phase) {
            return Err(DatabaseError::Permanent);
        }
        Ok(())
    }
}

impl NativeEnrollmentRevocationDatabase for DatabaseFixture {
    type Error = DatabaseError;

    /// record one policy transaction start
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::BeginPolicyTransaction)
    }

    /// record the parent feature lock
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        self.trace.push("lock-parent".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::LockParentFlag)
    }

    /// record the automatic feature lock and return one safe generation
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error> {
        self.trace.push("lock-automatic".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::LockAutomaticFlag)?;
        Ok(LockedNativePolicyGeneration::Safe(
            NativePolicyGeneration::new(7).unwrap(),
        ))
    }

    /// record the parent allowlist read
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-parent".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::ReadParentAllowlist)?;
        Ok(true)
    }

    /// record the automatic allowlist read
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-automatic".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::ReadAutomaticAllowlist)?;
        Ok(true)
    }

    /// record the optional profile lock
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("profile".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::LockProfile)?;
        Ok(true)
    }

    /// return only the selected subject-owned enrollment
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        assert_eq!(enrollment_id, ID);
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        self.trace.push("enrollment".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::LockEnrollments)?;
        Ok(self.enrollment.iter().cloned().collect())
    }

    /// record the exact first-revocation write
    fn update_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        assert_eq!(enrollment_id, ID);
        assert_eq!(
            changes,
            NativeEnrollmentRevocationChanges {
                detector_enabled: false,
                health: NativeEnrollmentHealth::Disabled,
                health_updated_at: NOW,
                revoked_at: NOW,
            }
        );
        self.trace.push("update-enrollment".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::UpdateEnrollment)
    }

    /// record the single policy generation advance
    fn update_policy_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        assert_eq!(generation.get(), 8);
        self.trace.push("generation".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::AdvancePolicyGeneration)
    }

    /// record one successful commit
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit".to_owned());
        self.fail(NativeEnrollmentRevocationPhase::Commit)
    }

    /// record the managed rollback boundary
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback".to_owned());
        Ok(())
    }

    /// keep every inert fixture error nonretryable
    fn is_retryable_transaction_error(_error: &Self::Error) -> bool {
        false
    }
}

#[derive(Default)]
struct StatusFixture {
    calls: usize,
}

impl AuthenticatedEnrollmentRevokeStatusPort for StatusFixture {
    /// record one final status sample
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// prove the actual owner commits before a bodyless 204 without status sampling
#[test]
fn committed_revocation_returns_exact_bodyless_delete_response() {
    let user = verified_user();
    let mut admission = AdmissionFixture::enabled();
    let mut database = DatabaseFixture::active();
    let mut status = StatusFixture::default();
    let response = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();

    assert_eq!(admission.trace, ["parent", "automatic"]);
    assert_eq!(database.trace.last().map(String::as_str), Some("commit"));
    assert_eq!(status.calls, 0);
    assert_eq!(response.metadata().status, 204);
    assert_eq!(response.metadata().content_type, None);
    assert_eq!(response.representation(), None);
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.status, 204);
    assert_eq!(plan.content_length, ContentLengthPlan::Remove);
    assert!(plan.strip_content_type);
    assert!(plan.strip_transfer_encoding);
    assert_eq!(plan.body, None);
}

/// prove repeat revocation stays idempotent without a generation write
#[test]
fn already_revoked_enrollment_still_returns_bodyless_204() {
    let user = verified_user();
    let mut admission = AdmissionFixture::enabled();
    let mut database = DatabaseFixture::active();
    database.enrollment.as_mut().unwrap().revoked_at = Some(NOW);
    let mut status = StatusFixture::default();
    let response = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();

    assert_eq!(response.metadata().status, 204);
    assert!(
        !database
            .trace
            .iter()
            .any(|call| call == "update-enrollment")
    );
    assert!(!database.trace.iter().any(|call| call == "generation"));
    assert_eq!(database.trace.last().map(String::as_str), Some("commit"));
    assert_eq!(status.calls, 0);
}

/// prove fixed lifecycle failures retain route envelope ordering
#[test]
fn lifecycle_rejections_use_exact_status_first_bytes() {
    let user = verified_user();
    let mut admission = AdmissionFixture::enabled();
    let mut database = DatabaseFixture::active();
    let mut status = StatusFixture::default();
    let invalid = settle(revoke_authenticated_enrollment(
        &user,
        "not-a-uuid",
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(invalid.metadata().status, 400);
    assert_eq!(
        invalid.representation(),
        Some(
            br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"invalid_enrollment_request"}}"#.as_slice()
        )
    );
    assert!(database.trace.is_empty());

    let mut admission = AdmissionFixture::enabled();
    let mut database = DatabaseFixture::active();
    database.enrollment = None;
    let missing = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(missing.metadata().status, 404);
    assert_eq!(
        missing.representation(),
        Some(
            br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"enrollment_not_found"}}"#.as_slice()
        )
    );
    assert_eq!(database.trace.last().map(String::as_str), Some("rollback"));
    assert_eq!(status.calls, 2);
}

/// prove both feature middleware gates stop before the transaction owner
#[test]
fn feature_denials_stop_before_database_effects() {
    let user = verified_user();
    let mut admission = AdmissionFixture {
        automatic: AdmissionResult::Enabled,
        parent: AdmissionResult::Disabled,
        trace: Vec::new(),
    };
    let mut database = DatabaseFixture::active();
    let mut status = StatusFixture::default();
    let response = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(admission.trace, ["parent"]);
    assert!(database.trace.is_empty());
    assert_eq!(response.metadata().x_robots_tag, Some("noindex, noarchive"));
    assert_eq!(
        response.representation(),
        Some(
            br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"resource_not_found"}}"#.as_slice()
        )
    );

    let mut admission = AdmissionFixture {
        automatic: AdmissionResult::Disabled,
        parent: AdmissionResult::Enabled,
        trace: Vec::new(),
    };
    let response = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(admission.trace, ["parent", "automatic"]);
    assert!(database.trace.is_empty());
    assert_eq!(response.metadata().status, 404);
}

/// prove admission and database faults use the shared body-first handler bytes
#[test]
fn operational_failures_sample_status_after_failure() {
    let user = verified_user();
    let mut admission = AdmissionFixture {
        automatic: AdmissionResult::Enabled,
        parent: AdmissionResult::Failed,
        trace: Vec::new(),
    };
    let mut database = DatabaseFixture::active();
    let mut status = StatusFixture::default();
    let response = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(
        response.representation(),
        Some(
            br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#.as_slice()
        )
    );
    assert!(database.trace.is_empty());

    let mut admission = AdmissionFixture::enabled();
    database.fail_phase = Some(NativeEnrollmentRevocationPhase::BeginPolicyTransaction);
    let response = settle(revoke_authenticated_enrollment(
        &user,
        ID,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert_eq!(response.metadata().status, 500);
    assert_eq!(database.trace, ["begin"]);
    assert_eq!(status.calls, 2);
}
