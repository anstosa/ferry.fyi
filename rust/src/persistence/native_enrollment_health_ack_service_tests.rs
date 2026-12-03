use super::*;
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
    native_subject_policy_transaction::{
        ManagedNativePolicyFailure, NativeManagedPolicyDatabase, NativePolicyFlagFacts,
        NativePolicyProfileFacts,
    },
};
use std::{cell::Cell, rc::Rc};

pub(crate) const SUBJECT: &str = "auth0|managed";
pub(crate) const ENROLLMENT_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
pub(crate) const NONCE_HASH: &str =
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Build one accepted JavaScript date value.
fn time(value: i64) -> Time {
    Time::new(value).expect("fixture time")
}

/// Build one validated enrollment identity.
fn enrollment_id() -> NativeEnrollmentId<'static> {
    NativeEnrollmentId::parse(ENROLLMENT_ID).expect("fixture id")
}

/// Build one separate installation-binding identity.
fn nonce_hash(value: &'static str) -> NativeInstallationNonceHash<'static> {
    NativeInstallationNonceHash::parse(value).expect("fixture nonce hash")
}

/// Build one exact validated health input.
fn health_input(value: &'static str) -> NativeEnrollmentHealthInput<'static> {
    NativeEnrollmentHealthInput {
        detector_enabled: true,
        health: AuthenticatedEnrollmentHealth::Healthy,
        installation_nonce_hash: nonce_hash(value),
    }
}

/// Build one active row with a pending predecessor overlap.
fn row() -> NativeEnrollmentHealthAckRow {
    NativeEnrollmentHealthAckRow {
        detector_enabled: false,
        enrollment_id: ENROLLMENT_ID.into(),
        expiry_observed_at: None,
        health: AuthenticatedEnrollmentHealth::Pending,
        installation_nonce_hash: NONCE_HASH.into(),
        platform: AutomaticEnrollmentPlatform::Android,
        predecessor_acknowledged_at: None,
        predecessor_token_digest_present: true,
        predecessor_valid_until: Some(time(2_000)),
        revoked_at: None,
        scopes: vec![AutomaticCheckinNativeScope::StatusRead],
        subject: SUBJECT.into(),
        token_expires_at: time(700_000_000),
        token_rotated_at: Some(time(900)),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Error {
    Retryable,
    Fatal,
}

#[derive(Debug)]
pub(crate) struct Database {
    trace: Vec<&'static str>,
    row: Option<NativeEnrollmentHealthAckRow>,
    generation: LockedNativePolicyGeneration,
    snapshot_row: Option<NativeEnrollmentHealthAckRow>,
    snapshot_generation: LockedNativePolicyGeneration,
    update_failures: u8,
    commit_failures: u8,
    retry_update: bool,
    commit_observer: Option<Rc<Cell<bool>>>,
}

impl Database {
    /// build one admitted policy and active row.
    pub(crate) fn new() -> Self {
        let generation = LockedNativePolicyGeneration::Safe(
            NativePolicyGeneration::new(7).expect("fixture generation"),
        );
        Self {
            trace: Vec::new(),
            row: Some(row()),
            generation,
            snapshot_row: None,
            snapshot_generation: generation,
            update_failures: 0,
            commit_failures: 0,
            retry_update: true,
            commit_observer: None,
        }
    }

    /// expose one test-only successful commit witness to a terminal sink.
    pub(crate) fn observe_commit(&mut self, observer: Rc<Cell<bool>>) {
        self.commit_observer = Some(observer);
    }

    /// Restore the transaction snapshot after a proven rollback.
    fn restore_snapshot(&mut self) {
        self.row = self.snapshot_row.clone();
        self.generation = self.snapshot_generation;
    }
}

impl NativeManagedPolicyDatabase for Database {
    type Error = Error;

    /// Begin a fresh attempt and retain rollback state.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin");
        self.snapshot_row = self.row.clone();
        self.snapshot_generation = self.generation;
        Ok(())
    }

    /// Settle a failed begin without widening this fixture.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-begin");
        Ok(())
    }

    /// Commit unless the fixture schedules one proven rollback-class failure.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit");
        // fail only the selected number of commit attempts
        if self.commit_failures > 0 {
            self.commit_failures -= 1;
            return Err(Error::Retryable);
        }
        // publish the witness only after a successful managed commit.
        if let Some(observer) = &self.commit_observer {
            observer.set(true);
        }
        Ok(())
    }

    /// Discard a failed commit and restore its transaction snapshot.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-commit");
        self.restore_snapshot();
        Ok(())
    }

    /// Roll back an internal callback failure before retry.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback");
        self.restore_snapshot();
        Ok(())
    }

    /// Recognize only the fixture's proven rollback class.
    fn is_retryable_rollback(error: &Self::Error) -> bool {
        *error == Error::Retryable
    }
}

impl NativeSubjectPolicyDatabase for Database {
    type Enrollment = NativeEnrollmentHealthAckRow;

    /// Lock the parent feature row first.
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
        self.trace.push("parent");
        Ok(NativePolicyFlagFacts {
            enabled: true,
            kill_switch: false,
        })
    }

    /// Lock the automatic feature row second.
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
        self.trace.push("automatic");
        Ok((
            NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            self.generation,
        ))
    }

    /// Read the parent allowlist under both feature locks.
    fn read_parent_allowlist(&mut self, _subject: &str) -> Result<bool, Self::Error> {
        self.trace.push("parent-allowlist");
        Ok(false)
    }

    /// Read the automatic allowlist after the parent allowlist.
    fn read_automatic_allowlist(&mut self, _subject: &str) -> Result<bool, Self::Error> {
        self.trace.push("automatic-allowlist");
        Ok(false)
    }

    /// Lock the existing profile without creating one.
    fn lock_profile(
        &mut self,
        _subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
        self.trace.push("profile");
        Ok(Some(NativePolicyProfileFacts {
            opted_out: false,
            automatic_checkins_enabled: true,
        }))
    }

    /// Lock the exact row in canonical identity order.
    fn lock_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<Self::Enrollment>, Self::Error> {
        self.trace.push("enrollment");
        assert_eq!(subject, SUBJECT);
        assert_eq!(enrollment_id, ENROLLMENT_ID);
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        Ok(self.row.clone())
    }

    /// Persist first expiry observation on the selected row.
    fn mark_expiry(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), Self::Error> {
        self.trace.push("expiry");
        assert_eq!(subject, SUBJECT);
        assert_eq!(enrollment_id, ENROLLMENT_ID);
        let current = self.row.as_mut().expect("fixture row");
        current.detector_enabled = update.detector_enabled;
        current.expiry_observed_at = Some(update.expiry_observed_at);
        current.health = AuthenticatedEnrollmentHealth::Disabled;
        Ok(())
    }

    /// Persist one safe next generation.
    fn advance_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.push("advance");
        self.generation = LockedNativePolicyGeneration::Safe(generation);
        Ok(())
    }
}

impl NativeEnrollmentHealthAckServiceDatabase for Database {
    /// Revoke the selected fixture row.
    fn revoke_health_ack_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.trace.push("revoke");
        assert_eq!(subject, SUBJECT);
        assert_eq!(enrollment_id, ENROLLMENT_ID);
        let current = self.row.as_mut().expect("fixture row");
        current.detector_enabled = changes.detector_enabled;
        current.health = AuthenticatedEnrollmentHealth::Disabled;
        current.revoked_at = Some(changes.revoked_at);
        Ok(())
    }

    /// Update the selected fixture row or inject one classified failure.
    fn update_health_ack_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentHealthChanges,
    ) -> Result<(), Self::Error> {
        self.trace.push("health");
        assert_eq!(subject, SUBJECT);
        assert_eq!(enrollment_id, ENROLLMENT_ID);
        // fail only the selected number of attempts
        if self.update_failures > 0 {
            self.update_failures -= 1;
            // distinguish proven rollback from unclassified driver failure
            let error = if self.retry_update {
                Error::Retryable
            } else {
                Error::Fatal
            };
            return Err(error);
        }
        let current = self.row.as_mut().expect("fixture row");
        current.detector_enabled = changes.detector_enabled;
        current.health = changes.health;
        Ok(())
    }

    /// End the selected fixture row's predecessor overlap.
    fn acknowledge_health_ack_rotation(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), Self::Error> {
        self.trace.push("acknowledge");
        assert_eq!(subject, SUBJECT);
        assert_eq!(enrollment_id, ENROLLMENT_ID);
        let current = self.row.as_mut().expect("fixture row");
        current.predecessor_acknowledged_at = Some(changes.predecessor_acknowledged_at);
        current.predecessor_valid_until = Some(changes.predecessor_valid_until);
        Ok(())
    }
}

/// Health response remains unavailable until the exact ordered attempt commits.
#[test]
fn health_update_commits_generated_device_after_canonical_locks() {
    let mut database = Database::new();
    let result = update_managed_native_enrollment_health(
        &mut database,
        SUBJECT,
        enrollment_id(),
        health_input(NONCE_HASH),
        time(1_000),
    )
    .unwrap();
    let CommittedNativeEnrollmentHealth::Updated(result) = result else {
        panic!("expected committed health response")
    };
    assert_eq!(
        database.trace,
        [
            "begin",
            "parent",
            "automatic",
            "parent-allowlist",
            "automatic-allowlist",
            "profile",
            "enrollment",
            "health",
            "advance",
            "commit",
        ]
    );
    assert!(result.enrollment.active);
    assert!(result.enrollment.detector_enabled);
    assert_eq!(
        result.enrollment.health,
        AutomaticEnrollmentDeviceV1Health::Healthy
    );
    assert_eq!(result.enrollment.enrollment_id, ENROLLMENT_ID);
    assert_eq!(result.server_policy_generation, 8.0);
}

/// A mismatch mutation is committed before its fixed rejection can be published.
#[test]
fn nonce_mismatch_commits_revocation_and_fixed_rejection() {
    let mut database = Database::new();
    let result = update_managed_native_enrollment_health(
        &mut database,
        SUBJECT,
        enrollment_id(),
        health_input(OTHER_HASH),
        time(1_000),
    )
    .unwrap();
    assert_eq!(
        result,
        CommittedNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::InstallationMismatch
        )
    );
    assert_eq!(&database.trace[7..], ["revoke", "advance", "commit"]);
    assert!(database.row.as_ref().unwrap().revoked_at.is_some());
}

/// Inclusive expiry observation commits before the fixed expired rejection.
#[test]
fn health_expiry_commits_observation_before_rejection() {
    let mut database = Database::new();
    let current = database.row.as_mut().unwrap();
    current.token_expires_at = time(1_000);
    let result = update_managed_native_enrollment_health(
        &mut database,
        SUBJECT,
        enrollment_id(),
        health_input(NONCE_HASH),
        time(1_000),
    )
    .unwrap();
    assert_eq!(
        result,
        CommittedNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentExpired
        )
    );
    assert_eq!(&database.trace[7..], ["expiry", "advance", "commit"]);
    assert_eq!(
        database.row.as_ref().unwrap().expiry_observed_at,
        Some(time(1_000))
    );
}

/// Missing rows return a committed fixed rejection without a mutation.
#[test]
fn missing_row_rejection_commits() {
    let mut database = Database::new();
    database.row = None;
    let result = acknowledge_managed_native_enrollment_rotation(
        &mut database,
        SUBJECT,
        enrollment_id(),
        nonce_hash(NONCE_HASH),
        time(1_000),
    )
    .unwrap();
    assert_eq!(
        result,
        CommittedNativeEnrollmentAcknowledgement::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentNotFound
        )
    );
    assert_eq!(database.trace.last(), Some(&"commit"));
}

/// Successful acknowledgement reuses the locked policy view after commit.
#[test]
fn acknowledgement_commits_generated_policy_status() {
    let mut database = Database::new();
    let current = database.row.as_mut().unwrap();
    current.detector_enabled = true;
    current.health = AuthenticatedEnrollmentHealth::Healthy;
    let result = acknowledge_managed_native_enrollment_rotation(
        &mut database,
        SUBJECT,
        enrollment_id(),
        nonce_hash(NONCE_HASH),
        time(1_000),
    )
    .unwrap();
    let CommittedNativeEnrollmentAcknowledgement::Acknowledged(status) = result else {
        panic!("expected committed acknowledgement")
    };
    assert_eq!(&database.trace[7..], ["acknowledge", "commit"]);
    assert!(status.automatic_enabled);
    assert!(!status.rotate_recommended);
    assert_eq!(status.server_policy_generation, 7.0);
}

/// A proven callback rollback restarts the complete lock and mutation attempt.
#[test]
fn retryable_callback_failure_replays_from_fresh_locks() {
    let mut database = Database::new();
    database.update_failures = 1;
    let result = update_managed_native_enrollment_health(
        &mut database,
        SUBJECT,
        enrollment_id(),
        health_input(NONCE_HASH),
        time(1_000),
    )
    .unwrap();
    assert!(matches!(
        result,
        CommittedNativeEnrollmentHealth::Updated(_)
    ));
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|entry| **entry == "begin")
            .count(),
        2
    );
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|entry| **entry == "health")
            .count(),
        2
    );
    assert!(database.trace.contains(&"rollback"));
}

/// An unclassified callback failure rolls back once and is never replayed.
#[test]
fn fatal_callback_failure_does_not_retry() {
    let mut database = Database::new();
    database.update_failures = 1;
    database.retry_update = false;
    let error = update_managed_native_enrollment_health(
        &mut database,
        SUBJECT,
        enrollment_id(),
        health_input(NONCE_HASH),
        time(1_000),
    )
    .unwrap_err();
    assert_eq!(error.attempt, 1);
    assert!(matches!(
        error.failure,
        ManagedNativePolicyFailure::Callback(_)
    ));
    assert_eq!(database.trace.last(), Some(&"rollback"));
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|entry| **entry == "begin")
            .count(),
        1
    );
}

/// A proven failed commit is discarded, never blindly rolled back, before replay.
#[test]
fn retryable_commit_failure_discards_then_replays() {
    let mut database = Database::new();
    database.commit_failures = 1;
    let result = update_managed_native_enrollment_health(
        &mut database,
        SUBJECT,
        enrollment_id(),
        health_input(NONCE_HASH),
        time(1_000),
    )
    .unwrap();
    let CommittedNativeEnrollmentHealth::Updated(result) = result else {
        panic!("expected committed retry response")
    };
    assert_eq!(result.server_policy_generation, 8.0);
    assert!(database.trace.contains(&"discard-commit"));
    assert!(!database.trace.contains(&"rollback"));
    assert_eq!(
        database
            .trace
            .iter()
            .filter(|entry| **entry == "begin")
            .count(),
        2
    );
}

/// Malformed persisted nonce identity rolls back without exposing a fixed rejection.
#[test]
fn malformed_locked_nonce_is_internal_and_not_retried() {
    let mut database = Database::new();
    database.row.as_mut().unwrap().installation_nonce_hash = "malformed".into();
    let error = acknowledge_managed_native_enrollment_rotation(
        &mut database,
        SUBJECT,
        enrollment_id(),
        nonce_hash(NONCE_HASH),
        time(1_000),
    )
    .unwrap_err();
    assert_eq!(error.attempt, 1);
    assert!(matches!(
        error.failure,
        ManagedNativePolicyFailure::Callback(
            NativeEnrollmentHealthAckServiceCallbackError::IncoherentLockedRow
        )
    ));
    assert_eq!(database.trace.last(), Some(&"rollback"));
}
