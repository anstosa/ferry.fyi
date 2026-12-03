//! Exact discovery and policy-locked pruning for automatic leaderboard enrollments.

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

pub const AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
pub const AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS: i64 = 12 * 60 * 60 * 1_000;
pub const AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS: u8 = 3;
pub const AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS: i64 = 8_640_000_000_000_000;
const JAVASCRIPT_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// Carry only JavaScript `Date` millisecond values accepted by TimeClip.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct EnrollmentCleanupDateMilliseconds(i64);

impl EnrollmentCleanupDateMilliseconds {
    /// Reject values that the current Node `Date` boundary cannot represent.
    pub const fn new(value: i64) -> Option<Self> {
        // TimeClip accepts both inclusive endpoints
        if value < -AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS
            || value > AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS
        {
            return None;
        }
        Some(Self(value))
    }

    /// Expose the validated millisecond value for driver binds.
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// Require the exact candidate discovery ordering used before policy locks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnrollmentCleanupCandidateOrder {
    SubjectAscending,
    EnrollmentIdAscending,
}

pub const AUTOMATIC_ENROLLMENT_CANDIDATE_ORDER: [EnrollmentCleanupCandidateOrder; 2] = [
    EnrollmentCleanupCandidateOrder::SubjectAscending,
    EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
];

/// Require the exact ordered candidate predicate without exposing optional filters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnrollmentCleanupDiscovery {
    pub cutoff: EnrollmentCleanupDateMilliseconds,
    pub order: [EnrollmentCleanupCandidateOrder; 2],
    pub select_enrollment_id: bool,
    pub select_subject: bool,
}

/// Own the two identity fields projected by candidate discovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnrollmentCleanupCandidate {
    pub enrollment_id: String,
    pub subject: String,
}

/// Preserve the only enrollment facts rechecked under policy locks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedEnrollmentCleanupRow {
    pub enrollment_id: String,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
}

/// Require ordered receipt locks after the enrollment lock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnrollmentCleanupReceiptOrder {
    IdAscending,
}

/// Name every fallible database phase in the global policy lock order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticEnrollmentCleanupPhase {
    DiscoverCandidates,
    BeginPolicyTransaction,
    LockParentFlag,
    LockAutomaticFlag,
    ReadParentAllowlist,
    ReadAutomaticAllowlist,
    LockProfile,
    LockEnrollments,
    LockReceipts,
    DeleteEnrollment,
    Commit,
}

/// Preserve fail-closed errors that occur before driver work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticEnrollmentCleanupPolicyError {
    InvalidDependencyRetention,
    InvalidDiscoveryCutoff,
}

/// Report the exact failed candidate attempt without exposing a partial success count.
#[derive(Debug, Eq, PartialEq)]
pub enum AutomaticEnrollmentCleanupError<E> {
    Policy(AutomaticEnrollmentCleanupPolicyError),
    Driver {
        attempt: u8,
        candidate_index: Option<usize>,
        phase: AutomaticEnrollmentCleanupPhase,
        source: E,
    },
}

/// Expose only the discovery and mandatory global-lock operations used by cleanup.
pub trait AutomaticEnrollmentCleanupDatabase {
    type Error;

    /// Discover candidate identities with the exact unlocked predicate and order.
    fn discover_candidates(
        &mut self,
        discovery: EnrollmentCleanupDiscovery,
    ) -> Result<Vec<EnrollmentCleanupCandidate>, Self::Error>;

    /// Begin one fresh policy transaction attempt.
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error>;

    /// Lock the parent leaderboards feature flag first.
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error>;

    /// Lock the automatic-checkins feature flag second.
    fn lock_automatic_flag(&mut self) -> Result<(), Self::Error>;

    /// Read parent allowlist admission while both feature rows remain locked.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Read automatic allowlist admission after the parent allowlist.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock the optional subject profile without creating it.
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock the requested subject enrollment in ascending enrollment-id order.
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedEnrollmentCleanupRow>, Self::Error>;

    /// Lock all receipts for the locked enrollment identities in ascending id order.
    fn lock_receipts(
        &mut self,
        enrollment_ids: &[String],
        order: EnrollmentCleanupReceiptOrder,
    ) -> Result<u64, Self::Error>;

    /// Delete the exact locked enrollment inside the current policy transaction.
    fn delete_locked_enrollment(&mut self, enrollment_id: &str) -> Result<(), Self::Error>;

    /// Commit one retained or deleted candidate decision.
    fn commit(&mut self) -> Result<(), Self::Error>;

    /// Roll back a failed transaction callback while preserving its original error.
    fn rollback(&mut self) -> Result<(), Self::Error>;

    /// Recognize only the driver's serialization and deadlock transaction errors.
    fn is_retryable_transaction_error(error: &Self::Error) -> bool;
}

/// Validate the receipt-free inclusive retention decision under locked facts.
pub fn automatic_enrollment_cleanup_eligible(
    enrollment: &LockedEnrollmentCleanupRow,
    receipt_count: u64,
    now: EnrollmentCleanupDateMilliseconds,
    dependency_retention_ms: i64,
) -> bool {
    // every locked receipt keeps its enrollment addressable
    if receipt_count != 0 {
        return false;
    }
    // mirror the safe non-negative duration and minimum candidate-retention checks
    if !valid_dependency_retention(dependency_retention_ms) {
        return false;
    }
    let retired_at = enrollment.revoked_at.unwrap_or(enrollment.token_expires_at);
    // f64 addition matches the current JavaScript number comparison at extreme safe values
    retired_at.get() as f64 + dependency_retention_ms as f64 <= now.get() as f64
}

/// Discover ordered candidates, recheck each under global locks, and count committed deletes.
pub fn cleanup_automatic_enrollments<D: AutomaticEnrollmentCleanupDatabase>(
    database: &mut D,
    now: EnrollmentCleanupDateMilliseconds,
    dependency_retention_ms: i64,
) -> Result<u64, AutomaticEnrollmentCleanupError<D::Error>> {
    // reject unsafe lifecycle policy before candidate discovery
    if !valid_dependency_retention(dependency_retention_ms) {
        return Err(AutomaticEnrollmentCleanupError::Policy(
            AutomaticEnrollmentCleanupPolicyError::InvalidDependencyRetention,
        ));
    }
    let cutoff = time_clip(now.get() as f64 - dependency_retention_ms as f64).ok_or(
        AutomaticEnrollmentCleanupError::Policy(
            AutomaticEnrollmentCleanupPolicyError::InvalidDiscoveryCutoff,
        ),
    )?;
    let discovery = EnrollmentCleanupDiscovery {
        cutoff,
        order: AUTOMATIC_ENROLLMENT_CANDIDATE_ORDER,
        select_enrollment_id: true,
        select_subject: true,
    };
    let candidates = database.discover_candidates(discovery).map_err(|source| {
        AutomaticEnrollmentCleanupError::Driver {
            attempt: 0,
            candidate_index: None,
            phase: AutomaticEnrollmentCleanupPhase::DiscoverCandidates,
            source,
        }
    })?;
    let mut removed = 0_u64;
    // preserve database collation order by processing the discovered vector unchanged
    for (candidate_index, candidate) in candidates.iter().enumerate() {
        let deleted = run_candidate_policy_transaction(
            database,
            candidate_index,
            candidate,
            now,
            dependency_retention_ms,
        )?;
        // increment only after the deleting transaction has committed successfully
        if deleted {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Run one candidate through the retry-bounded global policy transaction.
fn run_candidate_policy_transaction<D: AutomaticEnrollmentCleanupDatabase>(
    database: &mut D,
    candidate_index: usize,
    candidate: &EnrollmentCleanupCandidate,
    now: EnrollmentCleanupDateMilliseconds,
    dependency_retention_ms: i64,
) -> Result<bool, AutomaticEnrollmentCleanupError<D::Error>> {
    // every retry starts a fresh transaction and repeats the complete lock order
    for attempt in 1..=AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS {
        match run_candidate_attempt(database, candidate, now, dependency_retention_ms) {
            Ok(deleted) => return Ok(deleted),
            Err(failure) => {
                // retry only recognized transaction states before the fixed final attempt
                if !failure.retryable
                    || attempt == AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS
                {
                    return Err(AutomaticEnrollmentCleanupError::Driver {
                        attempt,
                        candidate_index: Some(candidate_index),
                        phase: failure.phase,
                        source: failure.source,
                    });
                }
            }
        }
    }
    unreachable!("the fixed positive retry bound always returns")
}

/// Acquire the complete cleanup lock prefix and commit one rechecked decision.
fn run_candidate_attempt<D: AutomaticEnrollmentCleanupDatabase>(
    database: &mut D,
    candidate: &EnrollmentCleanupCandidate,
    now: EnrollmentCleanupDateMilliseconds,
    dependency_retention_ms: i64,
) -> Result<bool, AttemptFailure<D::Error>> {
    if let Err(source) = database.begin_policy_transaction() {
        return Err(attempt_failure(
            database,
            AutomaticEnrollmentCleanupPhase::BeginPolicyTransaction,
            source,
            false,
        ));
    }
    callback_step(
        database,
        AutomaticEnrollmentCleanupPhase::LockParentFlag,
        |db| db.lock_parent_flag(),
    )?;
    callback_step(
        database,
        AutomaticEnrollmentCleanupPhase::LockAutomaticFlag,
        |db| db.lock_automatic_flag(),
    )?;
    callback_step(
        database,
        AutomaticEnrollmentCleanupPhase::ReadParentAllowlist,
        |db| db.read_parent_allowlist(&candidate.subject).map(|_| ()),
    )?;
    callback_step(
        database,
        AutomaticEnrollmentCleanupPhase::ReadAutomaticAllowlist,
        |db| db.read_automatic_allowlist(&candidate.subject).map(|_| ()),
    )?;
    callback_step(
        database,
        AutomaticEnrollmentCleanupPhase::LockProfile,
        |db| db.lock_profile(&candidate.subject).map(|_| ()),
    )?;
    let enrollments = callback_value_step(
        database,
        AutomaticEnrollmentCleanupPhase::LockEnrollments,
        |db| {
            db.lock_enrollments(
                &candidate.subject,
                &candidate.enrollment_id,
                EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
            )
        },
    )?;
    let enrollment_ids: Vec<String> = enrollments
        .iter()
        .map(|enrollment| enrollment.enrollment_id.clone())
        .collect();
    // the global helper skips the receipt query when no enrollment is addressable
    let receipt_count = if enrollment_ids.is_empty() {
        0
    } else {
        callback_value_step(
            database,
            AutomaticEnrollmentCleanupPhase::LockReceipts,
            |db| db.lock_receipts(&enrollment_ids, EnrollmentCleanupReceiptOrder::IdAscending),
        )?
    };
    let enrollment = enrollments
        .iter()
        .find(|enrollment| enrollment.enrollment_id == candidate.enrollment_id);
    // retain rows removed, changed, referenced or not old enough after discovery
    let deleted = if let Some(enrollment) = enrollment {
        if automatic_enrollment_cleanup_eligible(
            enrollment,
            receipt_count,
            now,
            dependency_retention_ms,
        ) {
            callback_step(
                database,
                AutomaticEnrollmentCleanupPhase::DeleteEnrollment,
                |db| db.delete_locked_enrollment(&candidate.enrollment_id),
            )?;
            true
        } else {
            false
        }
    } else {
        false
    };
    // commit failures are classified for retry without inventing a rollback call
    if let Err(source) = database.commit() {
        return Err(attempt_failure(
            database,
            AutomaticEnrollmentCleanupPhase::Commit,
            source,
            false,
        ));
    }
    Ok(deleted)
}

/// Carry one retry classification after callback rollback behavior is resolved.
#[derive(Debug)]
struct AttemptFailure<E> {
    phase: AutomaticEnrollmentCleanupPhase,
    retryable: bool,
    source: E,
}

/// Execute one callback phase and roll back its original error.
fn callback_step<D: AutomaticEnrollmentCleanupDatabase>(
    database: &mut D,
    phase: AutomaticEnrollmentCleanupPhase,
    step: impl FnOnce(&mut D) -> Result<(), D::Error>,
) -> Result<(), AttemptFailure<D::Error>> {
    callback_value_step(database, phase, step)
}

/// Execute one value-returning callback phase and roll back its original error.
fn callback_value_step<D: AutomaticEnrollmentCleanupDatabase, T>(
    database: &mut D,
    phase: AutomaticEnrollmentCleanupPhase,
    step: impl FnOnce(&mut D) -> Result<T, D::Error>,
) -> Result<T, AttemptFailure<D::Error>> {
    // only callback failures enter managed-transaction rollback
    match step(database) {
        Ok(value) => Ok(value),
        Err(source) => Err(attempt_failure(database, phase, source, true)),
    }
}

/// Classify a driver error before optional rollback consumes the active transaction.
fn attempt_failure<D: AutomaticEnrollmentCleanupDatabase>(
    database: &mut D,
    phase: AutomaticEnrollmentCleanupPhase,
    source: D::Error,
    rollback: bool,
) -> AttemptFailure<D::Error> {
    let retryable = D::is_retryable_transaction_error(&source);
    // preserve the callback error even when managed rollback also fails
    if rollback {
        let _ = database.rollback();
    }
    AttemptFailure {
        phase,
        retryable,
        source,
    }
}

/// Validate the cleanup-specific portion of the resolved token policy.
const fn valid_dependency_retention(value: i64) -> bool {
    value >= AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS
        && value <= JAVASCRIPT_MAX_SAFE_INTEGER
}

/// Match JavaScript `new Date(number)` TimeClip for an integral arithmetic result.
fn time_clip(value: f64) -> Option<EnrollmentCleanupDateMilliseconds> {
    // reject non-finite and out-of-range dates before truncation toward zero
    if !value.is_finite() || value.abs() > AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS as f64 {
        return None;
    }
    // the bounded float-to-integer cast truncates toward zero like TimeClip
    EnrollmentCleanupDateMilliseconds::new(value as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENROLLMENT_MODEL: &str =
        include_str!("../../../server/models/LeaderboardAutomaticEnrollment.ts");
    const ENROLLMENT_SOURCE: &str =
        include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
    const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");
    const RECEIPT_FK_MIGRATION: &str = include_str!(
        "../../../server/migrations/20260817000800-restrict-automatic-receipt-enrollment-deletion.js"
    );
    const SHARED_CONTRACT: &str = include_str!("../../../shared/contracts/leaderboards.ts");
    const SOURCE_TEST: &str =
        include_str!("../../../tests/server/leaderboard-automatic-enrollment-lifecycle.test.ts");
    const NOW: EnrollmentCleanupDateMilliseconds =
        EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();

    // prove candidate discovery preserves the inclusive retired predicate and database order
    #[test]
    fn discovery_uses_exact_cutoff_projection_and_order() {
        let candidate = candidate("subject-b", "enrollment-2");
        let mut database = FakeDatabase::new(vec![candidate]);
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Ok(1)
        );
        let Call::Discover(discovery) = database.calls[0] else {
            panic!("candidate discovery must be first");
        };
        assert_eq!(
            discovery.cutoff.get(),
            NOW.get() - AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS
        );
        assert_eq!(discovery.order, AUTOMATIC_ENROLLMENT_CANDIDATE_ORDER);
        assert!(discovery.select_enrollment_id);
        assert!(discovery.select_subject);
        assert!(ENROLLMENT_SOURCE.contains("{ revokedAt: { [Op.lte]: cutoff } }"));
        assert!(ENROLLMENT_SOURCE.contains("tokenExpiresAt: { [Op.lte]: cutoff }"));
        assert!(ENROLLMENT_SOURCE.contains("[\"subject\", \"ASC\"]"));
        assert!(ENROLLMENT_SOURCE.contains("[\"enrollmentId\", \"ASC\"]"));
    }

    // prove every candidate repeats the mandatory global lock prefix in source order
    #[test]
    fn candidate_recheck_uses_complete_global_lock_order() {
        let candidates = vec![
            candidate("subject-a", "enrollment-1"),
            candidate("subject-b", "enrollment-2"),
        ];
        let mut database = FakeDatabase::new(candidates);
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Ok(2)
        );
        assert_eq!(database.calls[0], Call::Discover(expected_discovery()));
        assert_eq!(
            &database.calls[1..11],
            &expected_deleted_attempt("subject-a", "enrollment-1")
        );
        assert_eq!(
            &database.calls[11..21],
            &expected_deleted_attempt("subject-b", "enrollment-2")
        );
        assert!(POLICY_SOURCE.contains("/** locks policy state in the one global order */"));
        assert!(POLICY_SOURCE.contains("const parentFlag = await lockFeatureFlag"));
        assert!(POLICY_SOURCE.contains("const automaticFlag = await lockFeatureFlag("));
        assert!(POLICY_SOURCE.contains("const enrollments = await lockEnrollments"));
        assert!(POLICY_SOURCE.contains("const receipts = await lockReceipts"));
    }

    // prove a racing receipt retains the enrollment after all identity locks are held
    #[test]
    fn locked_receipt_recheck_prevents_delete() {
        let mut database = FakeDatabase::new(vec![candidate("subject-a", "enrollment-1")]);
        database.receipt_count = 1;
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Ok(0)
        );
        assert!(
            !database
                .calls
                .iter()
                .any(|call| matches!(call, Call::Delete(_)))
        );
        assert_eq!(database.calls.last(), Some(&Call::Commit));
        assert!(
            SOURCE_TEST
                .contains("retains racing receipts and deletes only after lock-ordered recheck")
        );
        assert!(RECEIPT_FK_MIGRATION.contains("onDelete: \"RESTRICT\""));
    }

    // prove equality is eligible while one millisecond before the boundary is retained
    #[test]
    fn retention_boundary_is_inclusive_and_receipt_safe() {
        let retired = EnrollmentCleanupDateMilliseconds::new(
            NOW.get() - AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
        )
        .unwrap();
        let row = locked_row("enrollment-1", Some(retired), retired);
        assert!(automatic_enrollment_cleanup_eligible(
            &row,
            0,
            NOW,
            AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
        ));
        let before = EnrollmentCleanupDateMilliseconds::new(NOW.get() - 1).unwrap();
        assert!(!automatic_enrollment_cleanup_eligible(
            &row,
            0,
            before,
            AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
        ));
        assert!(!automatic_enrollment_cleanup_eligible(
            &row,
            1,
            NOW,
            AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
        ));
        let expired_without_revocation = locked_row("enrollment-1", None, retired);
        assert!(automatic_enrollment_cleanup_eligible(
            &expired_without_revocation,
            0,
            NOW,
            AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
        ));
    }

    // prove changed or removed locked rows commit a retained decision without deletion
    #[test]
    fn missing_locked_enrollment_skips_receipt_query_and_delete() {
        let mut database = FakeDatabase::new(vec![candidate("subject-a", "enrollment-1")]);
        database.locked_enrollments.clear();
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Ok(0)
        );
        assert!(
            !database
                .calls
                .iter()
                .any(|call| matches!(call, Call::LockReceipts(_)))
        );
        assert!(
            !database
                .calls
                .iter()
                .any(|call| matches!(call, Call::Delete(_)))
        );
        assert_eq!(database.calls.last(), Some(&Call::Commit));
    }

    // prove only a committed deletion increments the returned total
    #[test]
    fn commit_failure_returns_error_without_counting_delete() {
        let mut database = FakeDatabase::new(vec![candidate("subject-a", "enrollment-1")]);
        database.fail_phase = Some(AutomaticEnrollmentCleanupPhase::Commit);
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Err(AutomaticEnrollmentCleanupError::Driver {
                attempt: 1,
                candidate_index: Some(0),
                phase: AutomaticEnrollmentCleanupPhase::Commit,
                source: FakeError::Permanent,
            })
        );
        assert!(
            database
                .calls
                .iter()
                .any(|call| matches!(call, Call::Delete(_)))
        );
        assert!(!database.calls.contains(&Call::Rollback));
    }

    // prove retryable callback failure rolls back and replays the complete lock order
    #[test]
    fn retryable_lock_failure_restarts_fresh_transaction() {
        let mut database = FakeDatabase::new(vec![candidate("subject-a", "enrollment-1")]);
        database.fail_phase = Some(AutomaticEnrollmentCleanupPhase::LockReceipts);
        database.retryable_failures_remaining = 1;
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Ok(1)
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Begin)
                .count(),
            2
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::LockParentFlag)
                .count(),
            2
        );
        assert_eq!(
            database
                .calls
                .iter()
                .filter(|call| **call == Call::Rollback)
                .count(),
            1
        );
        assert!(POLICY_SOURCE.contains("value === \"40001\" || value === \"40P01\""));
        assert!(POLICY_SOURCE.contains("LEADERBOARD_AUTOMATIC_TRANSACTION_MAX_ATTEMPTS = 3"));
    }

    // prove invalid policy and cutoff fail before unlocked candidate discovery
    #[test]
    fn invalid_policy_or_cutoff_cannot_reach_discovery() {
        let mut database = FakeDatabase::new(Vec::new());
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                NOW,
                AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS - 1,
            ),
            Err(AutomaticEnrollmentCleanupError::Policy(
                AutomaticEnrollmentCleanupPolicyError::InvalidDependencyRetention
            ))
        );
        assert!(database.calls.is_empty());
        let minimum =
            EnrollmentCleanupDateMilliseconds::new(-AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS)
                .unwrap();
        assert_eq!(
            cleanup_automatic_enrollments(
                &mut database,
                minimum,
                AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            ),
            Err(AutomaticEnrollmentCleanupError::Policy(
                AutomaticEnrollmentCleanupPolicyError::InvalidDiscoveryCutoff
            ))
        );
        assert!(database.calls.is_empty());
    }

    // prove constants, model fields, and lock options stay tied to canonical sources
    #[test]
    fn policy_and_schema_contracts_match_sources() {
        assert!(SHARED_CONTRACT.contains(
            "export const AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS = 12 * 60 * 60 * 1000;"
        ));
        assert!(
            ENROLLMENT_SOURCE.contains(
                "export const AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS = ONE_WEEK_MS;"
            )
        );
        assert!(ENROLLMENT_SOURCE.contains("enrollmentId: candidate.enrollmentId"));
        assert!(ENROLLMENT_SOURCE.contains("lockReceipts: true"));
        assert!(ENROLLMENT_SOURCE.contains("subject: candidate.subject"));
        assert!(
            ENROLLMENT_SOURCE
                .contains("await enrollment.destroy({ transaction: policy.transaction })")
        );
        assert!(ENROLLMENT_MODEL.contains("tableName: \"LeaderboardAutomaticEnrollments\""));
        assert!(ENROLLMENT_MODEL.contains("fields: [\"tokenExpiresAt\", \"revokedAt\"]"));
        assert_eq!(AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS, 604_800_000);
        assert_eq!(
            AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS,
            43_200_000
        );
        assert_eq!(AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS, 3);
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Discover(EnrollmentCleanupDiscovery),
        Begin,
        LockParentFlag,
        LockAutomaticFlag,
        ReadParentAllowlist(String),
        ReadAutomaticAllowlist(String),
        LockProfile(String),
        LockEnrollments(String, String, EnrollmentCleanupCandidateOrder),
        LockReceipts(EnrollmentCleanupReceiptOrder),
        Delete(String),
        Commit,
        Rollback,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum FakeError {
        Permanent,
        Retryable,
    }

    #[derive(Debug)]
    struct FakeDatabase {
        calls: Vec<Call>,
        candidates: Vec<EnrollmentCleanupCandidate>,
        fail_phase: Option<AutomaticEnrollmentCleanupPhase>,
        locked_enrollments: Vec<LockedEnrollmentCleanupRow>,
        receipt_count: u64,
        retryable_failures_remaining: u8,
    }

    impl FakeDatabase {
        /// Construct an old, receipt-free enrollment for every discovered candidate.
        fn new(candidates: Vec<EnrollmentCleanupCandidate>) -> Self {
            let locked_enrollments = candidates
                .iter()
                .map(|candidate| {
                    let retired = EnrollmentCleanupDateMilliseconds::new(
                        NOW.get() - AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
                    )
                    .unwrap();
                    locked_row(&candidate.enrollment_id, Some(retired), retired)
                })
                .collect();
            Self {
                calls: Vec::new(),
                candidates,
                fail_phase: None,
                locked_enrollments,
                receipt_count: 0,
                retryable_failures_remaining: 0,
            }
        }

        /// Fail the selected phase with its scripted retry classification.
        fn phase_result(
            &mut self,
            phase: AutomaticEnrollmentCleanupPhase,
        ) -> Result<(), FakeError> {
            // a positive retry counter consumes one retryable failure
            if self.fail_phase == Some(phase) && self.retryable_failures_remaining > 0 {
                self.retryable_failures_remaining -= 1;
                // clear the scripted phase after its final retryable failure
                if self.retryable_failures_remaining == 0 {
                    self.fail_phase = None;
                }
                return Err(FakeError::Retryable);
            }
            // a selected phase without retry budget fails permanently
            if self.fail_phase == Some(phase) {
                return Err(FakeError::Permanent);
            }
            Ok(())
        }
    }

    impl AutomaticEnrollmentCleanupDatabase for FakeDatabase {
        type Error = FakeError;

        /// Record the exact unlocked discovery contract and return its ordered fixtures.
        fn discover_candidates(
            &mut self,
            discovery: EnrollmentCleanupDiscovery,
        ) -> Result<Vec<EnrollmentCleanupCandidate>, Self::Error> {
            self.calls.push(Call::Discover(discovery));
            self.phase_result(AutomaticEnrollmentCleanupPhase::DiscoverCandidates)?;
            Ok(self.candidates.clone())
        }

        /// Record a fresh policy transaction attempt.
        fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Begin);
            self.phase_result(AutomaticEnrollmentCleanupPhase::BeginPolicyTransaction)
        }

        /// Record the first feature-row lock.
        fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::LockParentFlag);
            self.phase_result(AutomaticEnrollmentCleanupPhase::LockParentFlag)
        }

        /// Record the second feature-row lock.
        fn lock_automatic_flag(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::LockAutomaticFlag);
            self.phase_result(AutomaticEnrollmentCleanupPhase::LockAutomaticFlag)
        }

        /// Record the parent allowlist read under feature locks.
        fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls
                .push(Call::ReadParentAllowlist(String::from(subject)));
            self.phase_result(AutomaticEnrollmentCleanupPhase::ReadParentAllowlist)?;
            Ok(false)
        }

        /// Record the automatic allowlist read after its parent counterpart.
        fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls
                .push(Call::ReadAutomaticAllowlist(String::from(subject)));
            self.phase_result(AutomaticEnrollmentCleanupPhase::ReadAutomaticAllowlist)?;
            Ok(false)
        }

        /// Record the non-creating profile lock.
        fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
            self.calls.push(Call::LockProfile(String::from(subject)));
            self.phase_result(AutomaticEnrollmentCleanupPhase::LockProfile)?;
            Ok(true)
        }

        /// Return only locked rows belonging to the requested candidate identity.
        fn lock_enrollments(
            &mut self,
            subject: &str,
            enrollment_id: &str,
            order: EnrollmentCleanupCandidateOrder,
        ) -> Result<Vec<LockedEnrollmentCleanupRow>, Self::Error> {
            self.calls.push(Call::LockEnrollments(
                String::from(subject),
                String::from(enrollment_id),
                order,
            ));
            self.phase_result(AutomaticEnrollmentCleanupPhase::LockEnrollments)?;
            Ok(self
                .locked_enrollments
                .iter()
                .filter(|row| row.enrollment_id == enrollment_id)
                .cloned()
                .collect())
        }

        /// Record ordered receipt locking for the already locked enrollment ids.
        fn lock_receipts(
            &mut self,
            _enrollment_ids: &[String],
            order: EnrollmentCleanupReceiptOrder,
        ) -> Result<u64, Self::Error> {
            self.calls.push(Call::LockReceipts(order));
            self.phase_result(AutomaticEnrollmentCleanupPhase::LockReceipts)?;
            Ok(self.receipt_count)
        }

        /// Record one transaction-local deletion after the locked recheck.
        fn delete_locked_enrollment(&mut self, enrollment_id: &str) -> Result<(), Self::Error> {
            self.calls.push(Call::Delete(String::from(enrollment_id)));
            self.phase_result(AutomaticEnrollmentCleanupPhase::DeleteEnrollment)
        }

        /// Record the commit that makes a deletion countable.
        fn commit(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Commit);
            self.phase_result(AutomaticEnrollmentCleanupPhase::Commit)
        }

        /// Record callback rollback without replacing the original driver error.
        fn rollback(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Rollback);
            Ok(())
        }

        /// Classify only the fake serialization/deadlock equivalent as retryable.
        fn is_retryable_transaction_error(error: &Self::Error) -> bool {
            *error == FakeError::Retryable
        }
    }

    /// Build one candidate identity without adding cleanup facts.
    fn candidate(subject: &str, enrollment_id: &str) -> EnrollmentCleanupCandidate {
        EnrollmentCleanupCandidate {
            enrollment_id: String::from(enrollment_id),
            subject: String::from(subject),
        }
    }

    /// Build one locked row with exact retirement facts.
    fn locked_row(
        enrollment_id: &str,
        revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
        token_expires_at: EnrollmentCleanupDateMilliseconds,
    ) -> LockedEnrollmentCleanupRow {
        LockedEnrollmentCleanupRow {
            enrollment_id: String::from(enrollment_id),
            revoked_at,
            token_expires_at,
        }
    }

    /// Return the exact discovery request used by the default policy fixture.
    fn expected_discovery() -> EnrollmentCleanupDiscovery {
        EnrollmentCleanupDiscovery {
            cutoff: EnrollmentCleanupDateMilliseconds::new(
                NOW.get() - AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
            )
            .unwrap(),
            order: AUTOMATIC_ENROLLMENT_CANDIDATE_ORDER,
            select_enrollment_id: true,
            select_subject: true,
        }
    }

    /// Return one complete successful global-lock and deletion attempt.
    fn expected_deleted_attempt(subject: &str, enrollment_id: &str) -> [Call; 10] {
        [
            Call::Begin,
            Call::LockParentFlag,
            Call::LockAutomaticFlag,
            Call::ReadParentAllowlist(String::from(subject)),
            Call::ReadAutomaticAllowlist(String::from(subject)),
            Call::LockProfile(String::from(subject)),
            Call::LockEnrollments(
                String::from(subject),
                String::from(enrollment_id),
                EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
            ),
            Call::LockReceipts(EnrollmentCleanupReceiptOrder::IdAscending),
            Call::Delete(String::from(enrollment_id)),
            Call::Commit,
        ]
    }
}
