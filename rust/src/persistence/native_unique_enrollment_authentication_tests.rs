//! Exercise lock ordering and atomic result publication for an isolated credential.

use std::{cell::RefCell, collections::VecDeque};

use super::*;
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
    native_enrollment_expiry::EnrollmentExpiryUpdate,
    native_enrollment_revocation::LockedNativePolicyGeneration,
    native_subject_policy_transaction::{
        ManagedNativePolicyFailure, NativeManagedPolicyDatabase, NativePolicyFlagFacts,
        NativePolicyProfileFacts,
    },
};

const ID: &str = "01234567-abcd-4abc-8abc-0123456789ab";
const SUBJECT: &str = "fixture-subject";
const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SCOPE: AutomaticCheckinNativeScope = AutomaticCheckinNativeScope::StatusRead;
const LOCKS: &[&str] = &[
    "begin",
    "parent",
    "automatic",
    "allow-parent",
    "allow-automatic",
    "profile",
    "enrollment",
];

#[derive(Clone, Copy)]
enum Row {
    Active,
    Revoked,
    Missing,
    Expiring,
    AlreadyObserved,
    Rotated,
    OtherSubject,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Failure {
    Serialization,
    Unknown,
}

struct Database<'a> {
    attempt_open: bool,
    row: Row,
    generation: LockedNativePolicyGeneration,
    effects: &'a RefCell<Vec<&'static str>>,
    faults: VecDeque<(&'static str, Failure)>,
}

impl Database<'_> {
    /// Observe every effect and consume only a fault injected at this phase.
    fn record(&mut self, step: &'static str) -> Result<(), Failure> {
        self.effects.borrow_mut().push(step);
        // fault order forces the test to notice unintended rollbacks or retries
        match self.faults.front() {
            Some(&(phase, fault)) if phase == step => {
                self.faults.pop_front();
                Err(fault)
            }
            _ => Ok(()),
        }
    }
}

impl NativeManagedPolicyDatabase for Database<'_> {
    type Error = Failure;

    /// Start only after the prior attempt has released all connection state.
    fn begin(&mut self) -> Result<(), Self::Error> {
        assert!(!self.attempt_open);
        self.attempt_open = true;
        self.record("begin")
    }

    /// Clear partially opened setup state before a fresh attempt.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        assert!(self.attempt_open);
        self.record("discard-begin")?;
        self.attempt_open = false;
        Ok(())
    }

    /// Inject either a definite or an unknown commit outcome.
    fn commit(&mut self) -> Result<(), Self::Error> {
        assert!(self.attempt_open);
        self.record("commit")?;
        self.attempt_open = false;
        Ok(())
    }

    /// Settle the handle but never issue a rollback after a commit failure.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        assert!(self.attempt_open);
        self.record("discard-commit")?;
        self.attempt_open = false;
        Ok(())
    }

    /// Record whether a callback failure was settled successfully.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        assert!(self.attempt_open);
        self.record("rollback")?;
        self.attempt_open = false;
        Ok(())
    }

    /// Only the test's explicit server rollback may retry.
    fn is_retryable_rollback(error: &Self::Error) -> bool {
        *error == Failure::Serialization
    }
}

impl NativeSubjectPolicyDatabase for Database<'_> {
    type Enrollment = UniqueNativeEnrollmentRow;

    /// Record the first global lock.
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
        self.record("parent")?;
        Ok(NativePolicyFlagFacts {
            enabled: true,
            kill_switch: false,
        })
    }

    /// Return the test's locked automatic flag state.
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
        self.record("automatic")?;
        Ok((
            NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            self.generation,
        ))
    }

    /// Verify the originally discovered subject on every allowlist read.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.record("allow-parent")?;
        Ok(false)
    }

    /// Verify the subject on the second allowlist read.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.record("allow-automatic")?;
        Ok(false)
    }

    /// Verify the subject before the enrollment lock is reached.
    fn lock_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.record("profile")?;
        Ok(None)
    }

    /// Project one fixed row or a race under the exact original identity.
    fn lock_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<UniqueNativeEnrollmentRow>, Self::Error> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        self.record("enrollment")?;
        // capture only the fields necessary for the staged credential decision
        Ok(
            (!matches!(self.row, Row::Missing)).then(|| UniqueNativeEnrollmentRow {
                enrollment_id: ID.into(),
                subject: match self.row {
                    Row::OtherSubject => "other",
                    _ => SUBJECT,
                }
                .into(),
                platform: NativeEnrollmentPlatform::Ios,
                scopes: vec![SCOPE],
                current_token_digest: match self.row {
                    Row::Rotated => "changed",
                    _ => DIGEST,
                }
                .into(),
                predecessor_token_digest: Some("irrelevant".into()),
                predecessor_acknowledged_at: None,
                predecessor_valid_until: None,
                token_expires_at: match self.row {
                    Row::Expiring | Row::AlreadyObserved => time(1000),
                    _ => time(1001),
                },
                revoked_at: matches!(self.row, Row::Revoked).then(|| time(1)),
                expiry_observed_at: matches!(self.row, Row::AlreadyObserved).then(|| time(999)),
            }),
        )
    }

    /// Check that the mutation targets the same locked row and source clock.
    fn mark_expiry(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), Self::Error> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert!(!update.detector_enabled);
        assert_eq!(update.expiry_observed_at, time(1000));
        assert_eq!(update.health_updated_at, time(1000));
        self.record("expiry")
    }

    /// Observe one generation advance for a new expiry.
    fn advance_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        assert_eq!(generation.get(), 8);
        self.record("advance")
    }
}

struct Limiter<'a>(&'a RefCell<Vec<&'static str>>);

impl NativeEnrollmentLimiterDigestPort for Limiter<'_> {
    type Error = ();

    /// Derive no limiter identity for any denial or expiry side effect.
    fn derive_enrollment_limiter_digest(
        &mut self,
        enrollment_id: &str,
    ) -> Result<NativeEnrollmentLimiterDigest, Self::Error> {
        assert_eq!(enrollment_id, ID);
        self.0.borrow_mut().push("derive");
        NativeEnrollmentLimiterDigest::parse("c".repeat(64)).ok_or(())
    }
}

/// Construct fixed source-compatible clock values for the synthetic transaction.
fn time(ms: i64) -> Time {
    Time::new(ms).unwrap()
}

/// Use one stable safe value before any staged update.
fn generation() -> LockedNativePolicyGeneration {
    LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(7).unwrap())
}

/// Perform verification with the production-selected canonical scope and fixed clock.
fn verify(
    database: &mut Database<'_>,
    subject: &str,
    scope: AutomaticCheckinNativeScope,
) -> Result<CommittedUniqueNativeAuthentication, UniqueEnrollmentTransactionError<Failure, ()>> {
    verify_unique_native_enrollment(
        database,
        &mut Limiter(database.effects),
        subject,
        ID,
        NativeEnrollmentDigest::parse(DIGEST).unwrap(),
        scope,
        time(1000),
    )
}

/// A scoped current credential releases the committed facts only after the locks.
#[test]
fn current_credential_releases_the_committed_identity() {
    let trace = RefCell::new(vec![]);
    let mut database = Database {
        attempt_open: false,
        row: Row::Active,
        generation: generation(),
        effects: &trace,
        faults: VecDeque::new(),
    };
    let outcome = verify(&mut database, SUBJECT, SCOPE)
        .unwrap()
        .into_outcome();
    let UniqueNativeAuthenticationOutcome::Authenticated {
        enrollment_id,
        subject,
        scopes,
        platform,
        limiter_digest,
        generation,
    } = outcome
    else {
        panic!("exact committed authentication expected")
    };
    assert_eq!((enrollment_id.as_str(), subject.as_str()), (ID, SUBJECT));
    assert_eq!(scopes, [SCOPE]);
    assert_eq!(platform, NativeEnrollmentPlatform::Ios);
    assert_eq!(limiter_digest.as_str(), "c".repeat(64));
    assert_eq!(generation.get(), 7);
    assert_eq!(trace.into_inner(), [LOCKS, &["derive", "commit"]].concat());
}

/// Denials recheck ownership and commit only the actual conditional expiry mutation.
#[test]
fn denies_races_and_marks_only_a_new_current_expiry() {
    use NativeEnrollmentAdmissionOutcome as Outcome;
    // every fixed denial carries the exact committed generation and effect order
    for (row, scope, expected, next, steps) in [
        (
            Row::Missing,
            SCOPE,
            Outcome::AuthenticationFailed,
            7,
            &["commit"][..],
        ),
        (
            Row::OtherSubject,
            SCOPE,
            Outcome::AuthenticationFailed,
            7,
            &["commit"][..],
        ),
        (
            Row::Rotated,
            SCOPE,
            Outcome::AuthenticationFailed,
            7,
            &["commit"][..],
        ),
        (
            Row::Active,
            AutomaticCheckinNativeScope::ConfigRead,
            Outcome::AuthenticationFailed,
            7,
            &["commit"][..],
        ),
        (
            Row::Revoked,
            SCOPE,
            Outcome::EnrollmentRevoked,
            7,
            &["commit"][..],
        ),
        (
            Row::Expiring,
            SCOPE,
            Outcome::EnrollmentExpired,
            8,
            &["expiry", "advance", "commit"][..],
        ),
        (
            Row::AlreadyObserved,
            SCOPE,
            Outcome::EnrollmentExpired,
            7,
            &["commit"][..],
        ),
    ] {
        let trace = RefCell::new(vec![]);
        let mut database = Database {
            attempt_open: false,
            row,
            generation: generation(),
            effects: &trace,
            faults: VecDeque::new(),
        };
        let UniqueNativeAuthenticationOutcome::Denied(denial) =
            verify(&mut database, SUBJECT, scope)
                .unwrap()
                .into_outcome()
        else {
            panic!("exact committed denial expected")
        };
        assert_eq!(denial.outcome, expected);
        assert_eq!(denial.server_policy_generation.get(), next);
        assert_eq!(trace.into_inner(), [LOCKS, steps].concat());
    }
}

/// An empty persisted subject cannot lock another subject's row.
#[test]
fn empty_subject_skips_all_subject_effects() {
    let trace = RefCell::new(vec![]);
    let mut database = Database {
        attempt_open: false,
        row: Row::Active,
        generation: generation(),
        effects: &trace,
        faults: VecDeque::new(),
    };
    assert!(
        matches!(verify(&mut database, "", SCOPE).unwrap().into_outcome(), UniqueNativeAuthenticationOutcome::Denied(denial)
        if denial.outcome == NativeEnrollmentAdmissionOutcome::AuthenticationFailed)
    );
    assert_eq!(
        trace.into_inner(),
        ["begin", "parent", "automatic", "commit"]
    );
}

/// Invalid policy after a staged expiry must roll back rather than release a denial.
#[test]
fn invalid_generation_rolls_back_any_pending_expiry() {
    let trace = RefCell::new(vec![]);
    let mut database = Database {
        attempt_open: false,
        row: Row::Expiring,
        generation: LockedNativePolicyGeneration::Invalid,
        effects: &trace,
        faults: VecDeque::new(),
    };
    assert!(matches!(
        verify(&mut database, SUBJECT, SCOPE),
        Err(UniqueEnrollmentTransactionError {
            attempt: 1,
            failure: ManagedNativePolicyFailure::Callback(UniqueEnrollmentFailure::Expiry(
                EnrollmentExpiryObservationError::InvalidPolicyGeneration
            )),
            cleanup_failure: None,
        })
    ));
    assert_eq!(
        trace.into_inner(),
        [LOCKS, &["expiry", "rollback"]].concat()
    );
}

/// Retry only when the server proves rollback and repeat the exact lock order.
#[test]
fn retry_requires_definite_rollback_and_never_retries_unknown_commit() {
    // cover both callback and COMMIT failures without replaying unknown effects
    for (phase, failure, first, second) in [
        (
            "expiry",
            Failure::Serialization,
            &["expiry", "rollback"][..],
            &["expiry", "advance", "commit"][..],
        ),
        (
            "commit",
            Failure::Serialization,
            &["expiry", "advance", "commit", "discard-commit"][..],
            &["expiry", "advance", "commit"][..],
        ),
        (
            "commit",
            Failure::Unknown,
            &["expiry", "advance", "commit", "discard-commit"][..],
            &[][..],
        ),
    ] {
        let trace = RefCell::new(vec![]);
        let mut database = Database {
            attempt_open: false,
            row: Row::Expiring,
            generation: generation(),
            effects: &trace,
            faults: VecDeque::from([(phase, failure)]),
        };
        let result = verify(&mut database, SUBJECT, SCOPE);
        let expected = match failure {
            Failure::Serialization => [LOCKS, first, LOCKS, second].concat(),
            Failure::Unknown => [LOCKS, first].concat(),
        };
        assert_eq!(result.is_ok(), failure == Failure::Serialization);
        assert_eq!(trace.into_inner(), expected);
    }
}

/// A failed rollback is terminal even when the callback was retryable.
#[test]
fn rollback_failure_keeps_an_opaque_terminal_result() {
    let trace = RefCell::new(vec![]);
    let mut database = Database {
        attempt_open: false,
        row: Row::Expiring,
        generation: generation(),
        effects: &trace,
        faults: VecDeque::from([
            ("expiry", Failure::Serialization),
            ("rollback", Failure::Unknown),
        ]),
    };
    assert!(matches!(
        verify(&mut database, SUBJECT, SCOPE),
        Err(UniqueEnrollmentTransactionError {
            attempt: 1,
            failure: ManagedNativePolicyFailure::Callback(UniqueEnrollmentFailure::Expiry(
                EnrollmentExpiryObservationError::EnrollmentUpdate(Failure::Serialization)
            )),
            cleanup_failure: Some(Failure::Unknown),
        })
    ));
    assert_eq!(
        trace.into_inner(),
        [LOCKS, &["expiry", "rollback"]].concat()
    );
}

/// A setup failure may only retry after clearing a partially opened transaction.
#[test]
fn setup_failure_is_disposed_before_retry() {
    // cover both known-clean setup and failed disposal without a second attempt
    for cleanup_succeeds in [true, false] {
        let trace = RefCell::new(vec![]);
        let mut faults = VecDeque::from([("begin", Failure::Serialization)]);
        // an unknown physical cleanup outcome stops the full transaction
        if !cleanup_succeeds {
            faults.push_back(("discard-begin", Failure::Unknown));
        }
        let mut database = Database {
            attempt_open: false,
            row: Row::Active,
            generation: generation(),
            effects: &trace,
            faults,
        };
        let result = verify(&mut database, SUBJECT, SCOPE);
        match result {
            Ok(_) => {
                assert!(cleanup_succeeds);
                assert!(!database.attempt_open);
                assert_eq!(
                    trace.into_inner(),
                    [
                        &["begin", "discard-begin"][..],
                        LOCKS,
                        &["derive", "commit"][..]
                    ]
                    .concat()
                );
            }
            Err(error) => {
                assert!(!cleanup_succeeds);
                assert!(matches!(
                    error.failure,
                    ManagedNativePolicyFailure::Begin(Failure::Serialization)
                ));
                assert_eq!(error.cleanup_failure, Some(Failure::Unknown));
                assert_eq!(error.attempt, 1);
                assert_eq!(trace.into_inner(), ["begin", "discard-begin"]);
            }
        }
    }
}

/// Translate only the committed transaction into scoped controller input.
#[test]
fn service_bridge_preserves_scope_identity_and_failures() {
    use crate::{
        native_access::{NativeAuthenticationResult, NativeCredentialDenial, NativePlatform},
        native_authentication_service::{
            DiscoveredNativeEnrollment, NativeCredentialDigest, verify_unique_native_service_match,
        },
    };

    // cover admitted identity, committed expiry and an ambiguous commit through the same adapter
    for (row, faults, expected) in [
        (Row::Active, VecDeque::new(), "admitted"),
        (Row::Expiring, VecDeque::new(), "expired"),
        (
            Row::Expiring,
            VecDeque::from([("commit", Failure::Unknown)]),
            "unavailable",
        ),
    ] {
        let trace = RefCell::new(vec![]);
        let mut database = Database {
            attempt_open: false,
            row,
            generation: generation(),
            effects: &trace,
            faults,
        };
        let result = verify_unique_native_service_match(
            &mut database,
            &mut Limiter(&trace),
            DiscoveredNativeEnrollment {
                enrollment_id: ID.into(),
                subject: SUBJECT.into(),
            },
            &NativeCredentialDigest::from_hmac([0xaa; 32]),
            SCOPE,
            time(1000),
        );
        match result {
            NativeAuthenticationResult::Authenticated(context) => {
                assert_eq!(expected, "admitted");
                assert_eq!(
                    (context.subject.as_str(), context.enrollment_id.as_str()),
                    (SUBJECT, ID)
                );
                assert_eq!(context.platform, Some(NativePlatform::Ios));
                assert_eq!(context.scopes, [SCOPE]);
                assert_eq!(context.limiter_digest, "c".repeat(64));
                assert_eq!(context.server_policy_generation, Some(7.0));
            }
            NativeAuthenticationResult::Denied {
                reason,
                server_policy_generation,
            } => {
                assert_eq!(expected, "expired");
                assert_eq!(reason, NativeCredentialDenial::Expired);
                assert_eq!(server_policy_generation, Some(8.0));
            }
            NativeAuthenticationResult::Unavailable => assert_eq!(expected, "unavailable"),
        }
        let last = match expected {
            "unavailable" => "discard-commit",
            _ => "commit",
        };
        assert_eq!(trace.borrow().last(), Some(&last));
    }
}
