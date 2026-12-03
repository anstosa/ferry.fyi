use std::cell::RefCell;

use super::*;

const SUBJECT: &str = "auth0|subject";
const ENROLLMENT_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
const NONCE_HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Build one accepted JavaScript date value.
fn time(value: i64) -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(value).expect("fixture time")
}

/// Build one accepted opaque digest.
fn digest(value: &'static str) -> NativeInstallationNonceHash<'static> {
    NativeInstallationNonceHash::parse(value).expect("fixture digest")
}

/// Build one validated enrollment identity.
fn enrollment_id() -> NativeEnrollmentId<'static> {
    NativeEnrollmentId::parse(ENROLLMENT_ID).expect("fixture enrollment id")
}

/// Build one complete subject-owned locked row.
fn row() -> SubjectOwnedHealthAckEnrollment<'static> {
    SubjectOwnedHealthAckEnrollment {
        detector_enabled: false,
        enrollment_id: ENROLLMENT_ID,
        expiry_observed_at: None,
        health: AuthenticatedEnrollmentHealth::Pending,
        installation_nonce_hash: digest(NONCE_HASH),
        predecessor_acknowledged_at: None,
        predecessor_token_digest_present: true,
        predecessor_valid_until: Some(time(1_500)),
        revoked_at: None,
        subject: SUBJECT,
        token_expires_at: time(2_000),
        token_rotated_at: Some(time(900)),
    }
}

/// Build one accepted health request after hashing.
fn health_input(hash: &'static str) -> NativeEnrollmentHealthInput<'static> {
    NativeEnrollmentHealthInput {
        detector_enabled: true,
        health: AuthenticatedEnrollmentHealth::Healthy,
        installation_nonce_hash: digest(hash),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Revoke,
    Expiry,
    Health,
    Acknowledge,
    Generation,
}

#[derive(Debug)]
struct Transaction {
    trace: RefCell<Vec<&'static str>>,
    generation: LockedNativePolicyGeneration,
    fail: Option<Failure>,
    revocation: Option<NativeEnrollmentRevocationChanges>,
    expiry: Option<AuthenticatedEnrollmentExpiryChanges>,
    health: Option<NativeEnrollmentHealthChanges>,
    acknowledgement: Option<NativeEnrollmentRotationAcknowledgement>,
}

impl Transaction {
    /// Build one healthy inert transaction at generation seven.
    fn new() -> Self {
        Self {
            trace: RefCell::new(Vec::new()),
            generation: LockedNativePolicyGeneration::Safe(
                NativePolicyGeneration::new(7).expect("fixture generation"),
            ),
            fail: None,
            revocation: None,
            expiry: None,
            health: None,
            acknowledgement: None,
        }
    }

    /// Return the exact observed operation order.
    fn operations(&self) -> Vec<&'static str> {
        self.trace.borrow().clone()
    }
}

impl LockedNativeEnrollmentHealthAckTransaction for Transaction {
    type Error = Failure;

    /// Observe the already locked generation.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration {
        self.trace.borrow_mut().push("generation");
        self.generation
    }

    /// Record one synthetic revocation.
    fn revoke_enrollment(
        &mut self,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("revoke");
        // fail only at the selected inert phase
        if self.fail == Some(Failure::Revoke) {
            return Err(Failure::Revoke);
        }
        self.revocation = Some(changes);
        Ok(())
    }

    /// Record one synthetic first expiry observation.
    fn observe_expiry(
        &mut self,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("expiry");
        // fail only at the selected inert phase
        if self.fail == Some(Failure::Expiry) {
            return Err(Failure::Expiry);
        }
        self.expiry = Some(changes);
        Ok(())
    }

    /// Record one synthetic health update.
    fn update_health(&mut self, changes: NativeEnrollmentHealthChanges) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("health");
        // fail only at the selected inert phase
        if self.fail == Some(Failure::Health) {
            return Err(Failure::Health);
        }
        self.health = Some(changes);
        Ok(())
    }

    /// Record one synthetic first rotation acknowledgement.
    fn acknowledge_rotation(
        &mut self,
        changes: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("acknowledge");
        // fail only at the selected inert phase
        if self.fail == Some(Failure::Acknowledge) {
            return Err(Failure::Acknowledge);
        }
        self.acknowledgement = Some(changes);
        Ok(())
    }

    /// Record one synthetic policy generation update.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("advance");
        // fail only at the selected inert phase
        if self.fail == Some(Failure::Generation) {
            return Err(Failure::Generation);
        }
        self.generation = LockedNativePolicyGeneration::Safe(next);
        Ok(())
    }
}

/// Treat missing or incorrectly bound rows as the same detail-free removal race.
#[test]
fn rejects_missing_and_wrongly_bound_rows_without_effects() {
    // verify every removal-race representation has the same inert outcome
    for candidate in [
        None,
        Some(SubjectOwnedHealthAckEnrollment {
            subject: "auth0|other",
            ..row()
        }),
        Some(SubjectOwnedHealthAckEnrollment {
            enrollment_id: "223e4567-e89b-12d3-a456-426614174000",
            ..row()
        }),
    ] {
        let mut transaction = Transaction::new();
        let decision = update_locked_native_enrollment_health(
            SUBJECT,
            enrollment_id(),
            candidate,
            health_input(NONCE_HASH),
            time(1_000),
            &mut transaction,
        )
        .unwrap();
        assert_eq!(
            decision,
            PendingNativeEnrollmentHealth::Rejected(
                NativeEnrollmentHealthAckRejection::EnrollmentNotFound
            )
        );
        assert!(transaction.operations().is_empty());
    }
}

/// Revoke a mismatched active installation and advance once before returning 409.
#[test]
fn nonce_mismatch_revokes_then_advances_even_before_state_checks() {
    let mut transaction = Transaction::new();
    let decision = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            token_expires_at: time(900),
            ..row()
        }),
        health_input(OTHER_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert_eq!(
        decision,
        PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::InstallationMismatch
        )
    );
    assert_eq!(
        transaction.operations(),
        ["revoke", "generation", "advance"]
    );
    assert_eq!(
        transaction.revocation,
        Some(NativeEnrollmentRevocationChanges {
            detector_enabled: false,
            health: NativeEnrollmentHealth::Disabled,
            health_updated_at: time(1_000),
            revoked_at: time(1_000),
        })
    );
}

/// Repeat mismatches skip the revocation write but deliberately advance again.
#[test]
fn repeated_nonce_mismatch_still_advances_generation() {
    let mut transaction = Transaction::new();
    let decision = acknowledge_locked_native_enrollment_rotation(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            revoked_at: Some(time(800)),
            predecessor_token_digest_present: false,
            ..row()
        }),
        digest(OTHER_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert_eq!(
        decision,
        PendingNativeEnrollmentAcknowledgement::Rejected(
            NativeEnrollmentHealthAckRejection::InstallationMismatch
        )
    );
    assert_eq!(transaction.operations(), ["generation", "advance"]);
}

/// A matching revoked row wins over an already crossed expiry boundary.
#[test]
fn health_rejects_revocation_before_expiry_without_mutation() {
    let mut transaction = Transaction::new();
    let decision = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            revoked_at: Some(time(800)),
            token_expires_at: time(900),
            ..row()
        }),
        health_input(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert_eq!(
        decision,
        PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentRevoked
        )
    );
    assert!(transaction.operations().is_empty());
}

/// Equality observes expiry exactly once and advances the locked generation.
#[test]
fn health_observes_inclusive_expiry_once() {
    let mut transaction = Transaction::new();
    let decision = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            token_expires_at: time(1_000),
            ..row()
        }),
        health_input(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert_eq!(
        decision,
        PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentExpired
        )
    );
    assert_eq!(
        transaction.operations(),
        ["expiry", "generation", "advance"]
    );
    assert_eq!(
        transaction.expiry,
        Some(AuthenticatedEnrollmentExpiryChanges {
            detector_enabled: false,
            expiry_observed_at: time(1_000),
            health: NativeEnrollmentHealth::Disabled,
            health_updated_at: time(1_000),
        })
    );
}

/// A repeated expiry observation reads but never advances the generation again.
#[test]
fn health_repeated_expiry_is_read_only() {
    let mut transaction = Transaction::new();
    let decision = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            expiry_observed_at: Some(time(900)),
            token_expires_at: time(900),
            ..row()
        }),
        health_input(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert_eq!(
        decision,
        PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentExpired
        )
    );
    assert_eq!(transaction.operations(), ["generation"]);
}

/// Changed health writes before advancing, while identical health still refreshes time.
#[test]
fn accepted_health_updates_preserve_change_sensitive_generation() {
    let mut changed_transaction = Transaction::new();
    let changed = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(row()),
        health_input(NONCE_HASH),
        time(1_000),
        &mut changed_transaction,
    )
    .unwrap();
    assert!(matches!(
        changed,
        PendingNativeEnrollmentHealth::Updated {
            changed: true,
            server_policy_generation,
        } if server_policy_generation.get() == 8
    ));
    assert_eq!(
        changed_transaction.operations(),
        ["health", "generation", "advance"]
    );

    let mut unchanged_transaction = Transaction::new();
    let unchanged_row = SubjectOwnedHealthAckEnrollment {
        detector_enabled: true,
        health: AuthenticatedEnrollmentHealth::Healthy,
        ..row()
    };
    let unchanged = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(unchanged_row),
        health_input(NONCE_HASH),
        time(1_000),
        &mut unchanged_transaction,
    )
    .unwrap();
    assert!(matches!(
        unchanged,
        PendingNativeEnrollmentHealth::Updated {
            changed: false,
            server_policy_generation,
        } if server_policy_generation.get() == 7
    ));
    assert_eq!(unchanged_transaction.operations(), ["health", "generation"]);
    assert_eq!(
        unchanged_transaction.health,
        Some(NativeEnrollmentHealthChanges {
            detector_enabled: true,
            health: AuthenticatedEnrollmentHealth::Healthy,
            health_updated_at: time(1_000),
        })
    );
}

/// Missing any persisted rotation component returns the same fixed rejection.
#[test]
fn acknowledgement_requires_all_rotation_fields() {
    let cases = [
        SubjectOwnedHealthAckEnrollment {
            predecessor_token_digest_present: false,
            ..row()
        },
        SubjectOwnedHealthAckEnrollment {
            predecessor_valid_until: None,
            ..row()
        },
        SubjectOwnedHealthAckEnrollment {
            token_rotated_at: None,
            ..row()
        },
    ];
    // verify every missing persisted rotation component is indistinguishable
    for candidate in cases {
        let mut transaction = Transaction::new();
        let decision = acknowledge_locked_native_enrollment_rotation(
            SUBJECT,
            enrollment_id(),
            Some(candidate),
            digest(NONCE_HASH),
            time(1_000),
            &mut transaction,
        )
        .unwrap();
        assert_eq!(
            decision,
            PendingNativeEnrollmentAcknowledgement::Rejected(
                NativeEnrollmentHealthAckRejection::RotationNotPending
            )
        );
        assert!(transaction.operations().is_empty());
    }
}

/// The first acknowledgement collapses overlap without changing policy generation.
#[test]
fn first_acknowledgement_ends_predecessor_overlap() {
    let mut transaction = Transaction::new();
    let decision = acknowledge_locked_native_enrollment_rotation(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            revoked_at: Some(time(800)),
            token_expires_at: time(900),
            ..row()
        }),
        digest(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert!(matches!(
        decision,
        PendingNativeEnrollmentAcknowledgement::Acknowledged {
            changed: true,
            server_policy_generation,
        } if server_policy_generation.get() == 7
    ));
    assert_eq!(transaction.operations(), ["acknowledge", "generation"]);
    assert_eq!(
        transaction.acknowledgement,
        Some(NativeEnrollmentRotationAcknowledgement {
            predecessor_acknowledged_at: time(1_000),
            predecessor_valid_until: time(1_000),
        })
    );
}

/// Repeated acknowledgement remains idempotent and reads current generation only.
#[test]
fn repeated_acknowledgement_does_not_rewrite_overlap() {
    let mut transaction = Transaction::new();
    let decision = acknowledge_locked_native_enrollment_rotation(
        SUBJECT,
        enrollment_id(),
        Some(SubjectOwnedHealthAckEnrollment {
            predecessor_acknowledged_at: Some(time(950)),
            predecessor_valid_until: Some(time(950)),
            ..row()
        }),
        digest(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap();
    assert!(matches!(
        decision,
        PendingNativeEnrollmentAcknowledgement::Acknowledged {
            changed: false,
            server_policy_generation,
        } if server_policy_generation.get() == 7
    ));
    assert_eq!(transaction.operations(), ["generation"]);
}

/// Driver failures retain their exact phase without becoming lifecycle rejections.
#[test]
fn retains_secret_free_driver_failure_phase() {
    let mut transaction = Transaction::new();
    transaction.fail = Some(Failure::Health);
    let error = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(row()),
        health_input(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap_err();
    assert_eq!(
        error,
        NativeEnrollmentHealthAckError::Driver {
            phase: NativeEnrollmentHealthAckPhase::UpdateHealth,
            source: Failure::Health,
        }
    );
    assert_eq!(transaction.operations(), ["health"]);
}

/// Invalid persisted generation fails closed after the row write remains pending rollback.
#[test]
fn rejects_invalid_generation_without_generation_write() {
    let mut transaction = Transaction::new();
    transaction.generation = LockedNativePolicyGeneration::Invalid;
    let error = update_locked_native_enrollment_health(
        SUBJECT,
        enrollment_id(),
        Some(row()),
        health_input(NONCE_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap_err();
    assert_eq!(
        error,
        NativeEnrollmentHealthAckError::InvalidPolicyGeneration
    );
    assert_eq!(transaction.operations(), ["health", "generation"]);
}

/// Exhausted JavaScript-safe generation never wraps or persists another value.
#[test]
fn rejects_generation_exhaustion_after_mismatch_revocation() {
    let mut transaction = Transaction::new();
    transaction.generation = LockedNativePolicyGeneration::Safe(
        NativePolicyGeneration::new(9_007_199_254_740_991).expect("maximum safe integer"),
    );
    let error = acknowledge_locked_native_enrollment_rotation(
        SUBJECT,
        enrollment_id(),
        Some(row()),
        digest(OTHER_HASH),
        time(1_000),
        &mut transaction,
    )
    .unwrap_err();
    assert_eq!(
        error,
        NativeEnrollmentHealthAckError::PolicyGenerationExhausted
    );
    assert_eq!(transaction.operations(), ["revoke", "generation"]);
}

/// Fixed errors retain exact public literals and statuses.
#[test]
fn rejection_contract_is_fixed_and_data_free() {
    assert_eq!(
        NativeEnrollmentHealthAckRejection::EnrollmentNotFound.code(),
        "enrollment_not_found"
    );
    assert_eq!(
        NativeEnrollmentHealthAckRejection::InstallationMismatch.status(),
        409
    );
    assert_eq!(
        NativeEnrollmentHealthAckRejection::EnrollmentExpired.status(),
        410
    );
    assert_eq!(
        NativeEnrollmentHealthAckRejection::RotationNotPending.code(),
        "rotation_not_pending"
    );
}
