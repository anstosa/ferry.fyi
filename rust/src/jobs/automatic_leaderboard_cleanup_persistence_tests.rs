// verify sealed cleanup actors reach the owning persistence helpers without widening effects

use crate::{
    automatic_leaderboard_cleanup_persistence::{
        AutomaticLeaderboardCleanupPersistenceAdvance, AutomaticLeaderboardCleanupPersistencePorts,
        AutomaticLeaderboardCleanupTransactionBoundary,
        AutomaticLeaderboardCleanupTransactionEvidence,
        advance_automatic_leaderboard_cleanup_persistence,
    },
    persistence::{
        automatic_enrollment_cleanup::{
            AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS, AutomaticEnrollmentCleanupDatabase,
            EnrollmentCleanupCandidate, EnrollmentCleanupCandidateOrder,
            EnrollmentCleanupDateMilliseconds, EnrollmentCleanupDiscovery,
            EnrollmentCleanupReceiptOrder, LockedEnrollmentCleanupRow,
        },
        automatic_leaderboard_cleanup_sql::{
            AutomaticLeaderboardCleanupDatabase, ReceiptDatabaseClock,
        },
    },
};

const AUTOMATIC_CLEANUP_PERSISTENCE_RECEIPT_NOW_MS: i64 = 1_800_000_000_000;
const AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS: i64 =
    AUTOMATIC_CLEANUP_PERSISTENCE_RECEIPT_NOW_MS + 10_000;
const AUTOMATIC_CLEANUP_PERSISTENCE_CONFIG_NOW_MS: i64 =
    AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS + 20_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AutomaticCleanupPersistenceError {
    Clock,
    PermanentKnownClosed,
    RetryableCallback,
    RetryableCommitKnownClosed,
    RetryableCommitUnknown,
    RollbackUnknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum AutomaticCleanupPersistenceTrace {
    BorrowEnrollment,
    BorrowReceiptConfig,
    SampleTime(AutomaticLeaderboardCleanupUnit, i64),
    ReceiptConfigBegin,
    ReadReceiptClock,
    DeleteReceipts(i64),
    LockTerminalConfigs,
    SelectCurrentTerminalConfig,
    DeleteTerminalConfigs(i64, i64),
    ReceiptConfigCommit,
    ReceiptConfigRollback,
    Discover(EnrollmentCleanupDiscovery),
    EnrollmentBegin,
    LockParentFlag,
    LockAutomaticFlag,
    ReadParentAllowlist(String),
    ReadAutomaticAllowlist(String),
    LockProfile(String),
    LockEnrollments(String, String, EnrollmentCleanupCandidateOrder),
    LockReceipts(Vec<String>, EnrollmentCleanupReceiptOrder),
    DeleteEnrollment(String),
    EnrollmentCommit,
    EnrollmentRollback,
    BoundaryEvidence(
        AutomaticLeaderboardCleanupTransactionBoundary,
        AutomaticCleanupPersistenceError,
    ),
}

type AutomaticCleanupPersistenceSharedTrace =
    std::rc::Rc<std::cell::RefCell<Vec<AutomaticCleanupPersistenceTrace>>>;

struct AutomaticCleanupPersistenceReceiptConfigDatabase {
    closed_evidence: Vec<(
        AutomaticLeaderboardCleanupTransactionBoundary,
        AutomaticCleanupPersistenceError,
    )>,
    commit_error: Option<AutomaticCleanupPersistenceError>,
    confirmed_idle: bool,
    current_generation: Option<i64>,
    receipt_clock: ReceiptDatabaseClock,
    receipt_delete_count: u64,
    rollback_error: Option<AutomaticCleanupPersistenceError>,
    terminal_config_delete_count: u64,
    trace: AutomaticCleanupPersistenceSharedTrace,
}

impl AutomaticLeaderboardCleanupTransactionEvidence
    for AutomaticCleanupPersistenceReceiptConfigDatabase
{
    type Error = AutomaticCleanupPersistenceError;

    /// Return only the fixture's explicit initial-session evidence.
    fn session_is_confirmed_idle(&self) -> bool {
        self.confirmed_idle
    }

    /// Record and resolve only explicitly scripted no-effect boundary evidence.
    fn failed_boundary_is_closed(
        &self,
        boundary: AutomaticLeaderboardCleanupTransactionBoundary,
        error: &Self::Error,
    ) -> bool {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::BoundaryEvidence(
                boundary, *error,
            ));
        self.closed_evidence.contains(&(boundary, *error))
    }
}

impl AutomaticLeaderboardCleanupDatabase for AutomaticCleanupPersistenceReceiptConfigDatabase {
    type Error = AutomaticCleanupPersistenceError;

    /// Record one real receipt or config transaction begin.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::ReceiptConfigBegin);
        Ok(())
    }

    /// Return the transaction-owned receipt clock.
    fn read_receipt_database_clock(&mut self) -> Result<ReceiptDatabaseClock, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::ReadReceiptClock);
        Ok(self.receipt_clock)
    }

    /// Record the exact inclusive receipt cutoff bind.
    fn delete_receipts_expiring_at_or_before(
        &mut self,
        db_now_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::DeleteReceipts(db_now_ms));
        Ok(self.receipt_delete_count)
    }

    /// Record the mandatory config lock before selection.
    fn lock_terminal_configs_exclusive(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::LockTerminalConfigs);
        Ok(())
    }

    /// Return the scripted current generation under its recorded lock.
    fn select_current_terminal_config_generation(&mut self) -> Result<Option<i64>, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::SelectCurrentTerminalConfig);
        Ok(self.current_generation)
    }

    /// Record the current-generation and independently sampled config time binds.
    fn delete_retained_terminal_configs_before_current(
        &mut self,
        current_generation: i64,
        retain_through_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::DeleteTerminalConfigs(
                current_generation,
                retain_through_ms,
            ));
        Ok(self.terminal_config_delete_count)
    }

    /// Commit unless the fixture exposes one exact failed boundary.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::ReceiptConfigCommit);
        // a scripted commit error carries no implicit closure evidence
        if let Some(error) = self.commit_error {
            return Err(error);
        }
        Ok(())
    }

    /// Roll back once and expose any scripted closure ambiguity.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::ReceiptConfigRollback);
        // a failed rollback leaves the guard unable to admit another begin
        if let Some(error) = self.rollback_error {
            return Err(error);
        }
        Ok(())
    }
}

struct AutomaticCleanupPersistenceEnrollmentDatabase {
    candidates: Vec<EnrollmentCleanupCandidate>,
    closed_evidence: Vec<(
        AutomaticLeaderboardCleanupTransactionBoundary,
        AutomaticCleanupPersistenceError,
    )>,
    commit_attempt: usize,
    commit_failure: Option<(usize, AutomaticCleanupPersistenceError)>,
    confirmed_idle: bool,
    durable_deletes: Vec<String>,
    locked_enrollments: Vec<LockedEnrollmentCleanupRow>,
    lock_receipt_failures_remaining: u8,
    pending_delete: Option<String>,
    rollback_error: Option<AutomaticCleanupPersistenceError>,
    trace: AutomaticCleanupPersistenceSharedTrace,
}

impl AutomaticLeaderboardCleanupTransactionEvidence
    for AutomaticCleanupPersistenceEnrollmentDatabase
{
    type Error = AutomaticCleanupPersistenceError;

    /// Return only the fixture's explicit initial-session evidence.
    fn session_is_confirmed_idle(&self) -> bool {
        self.confirmed_idle
    }

    /// Record and resolve only exact independently scripted closure evidence.
    fn failed_boundary_is_closed(
        &self,
        boundary: AutomaticLeaderboardCleanupTransactionBoundary,
        error: &Self::Error,
    ) -> bool {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::BoundaryEvidence(
                boundary, *error,
            ));
        self.closed_evidence.contains(&(boundary, *error))
    }
}

impl AutomaticEnrollmentCleanupDatabase for AutomaticCleanupPersistenceEnrollmentDatabase {
    type Error = AutomaticCleanupPersistenceError;

    /// Record the exact unlocked candidate discovery projection.
    fn discover_candidates(
        &mut self,
        discovery: EnrollmentCleanupDiscovery,
    ) -> Result<Vec<EnrollmentCleanupCandidate>, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::Discover(discovery));
        Ok(self.candidates.clone())
    }

    /// Record each physical policy transaction begin.
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::EnrollmentBegin);
        Ok(())
    }

    /// Record the first global feature lock.
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::LockParentFlag);
        Ok(())
    }

    /// Record the second global feature lock.
    fn lock_automatic_flag(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::LockAutomaticFlag);
        Ok(())
    }

    /// Record the parent allowlist read under both locks.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::ReadParentAllowlist(
                String::from(subject),
            ));
        Ok(false)
    }

    /// Record the automatic allowlist read after its parent.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::ReadAutomaticAllowlist(
                String::from(subject),
            ));
        Ok(false)
    }

    /// Record the optional profile lock without creating a row.
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::LockProfile(String::from(
                subject,
            )));
        Ok(true)
    }

    /// Return only the requested locked enrollment row.
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedEnrollmentCleanupRow>, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::LockEnrollments(
                String::from(subject),
                String::from(enrollment_id),
                order,
            ));
        Ok(self
            .locked_enrollments
            .iter()
            .filter(|row| row.enrollment_id == enrollment_id)
            .cloned()
            .collect())
    }

    /// Record the exact locked enrollment ids and ordered receipt query.
    fn lock_receipts(
        &mut self,
        enrollment_ids: &[String],
        order: EnrollmentCleanupReceiptOrder,
    ) -> Result<u64, Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::LockReceipts(
                enrollment_ids.to_vec(),
                order,
            ));
        // consume only the requested retryable callback failures
        if self.lock_receipt_failures_remaining != 0 {
            self.lock_receipt_failures_remaining -= 1;
            return Err(AutomaticCleanupPersistenceError::RetryableCallback);
        }
        Ok(0)
    }

    /// Stage one delete until its transaction commit succeeds.
    fn delete_locked_enrollment(&mut self, enrollment_id: &str) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::DeleteEnrollment(
                String::from(enrollment_id),
            ));
        self.pending_delete = Some(String::from(enrollment_id));
        Ok(())
    }

    /// Make only a successful pending deletion durably observable.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.commit_attempt += 1;
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::EnrollmentCommit);
        // the selected failed commit does not invent a durable result
        if let Some((attempt, error)) = self.commit_failure
            && attempt == self.commit_attempt
        {
            self.pending_delete = None;
            return Err(error);
        }
        // a successful commit proves this exact candidate deletion
        if let Some(enrollment_id) = self.pending_delete.take() {
            self.durable_deletes.push(enrollment_id);
        }
        Ok(())
    }

    /// Clear staged work only after the fake rollback succeeds.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::EnrollmentRollback);
        // an ambiguous rollback retains unknown transaction state
        if let Some(error) = self.rollback_error {
            return Err(error);
        }
        self.pending_delete = None;
        Ok(())
    }

    /// Recognize only the fixture errors representing retryable transaction failures.
    fn is_retryable_transaction_error(error: &Self::Error) -> bool {
        matches!(
            error,
            AutomaticCleanupPersistenceError::RetryableCallback
                | AutomaticCleanupPersistenceError::RetryableCommitKnownClosed
                | AutomaticCleanupPersistenceError::RetryableCommitUnknown
        )
    }
}

struct AutomaticCleanupPersistencePortsFixture {
    clock_error: Option<AutomaticCleanupPersistenceError>,
    clocks: VecDeque<EnrollmentCleanupDateMilliseconds>,
    enrollment: AutomaticCleanupPersistenceEnrollmentDatabase,
    receipt_config: AutomaticCleanupPersistenceReceiptConfigDatabase,
    trace: AutomaticCleanupPersistenceSharedTrace,
}

impl AutomaticLeaderboardCleanupPersistencePorts for AutomaticCleanupPersistencePortsFixture {
    type ClockError = AutomaticCleanupPersistenceError;
    type EnrollmentDatabase = AutomaticCleanupPersistenceEnrollmentDatabase;
    type ReceiptConfigDatabase = AutomaticCleanupPersistenceReceiptConfigDatabase;

    /// Record and borrow the one database shared by receipts and configs.
    fn receipt_config_database(&mut self) -> &mut Self::ReceiptConfigDatabase {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::BorrowReceiptConfig);
        &mut self.receipt_config
    }

    /// Record and borrow the enrollment policy transaction database.
    fn enrollment_database(&mut self) -> &mut Self::EnrollmentDatabase {
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::BorrowEnrollment);
        &mut self.enrollment
    }

    /// Sample exactly one frozen Date for the enrollment or config aggregate.
    fn sample_cleanup_time(
        &mut self,
        unit: AutomaticLeaderboardCleanupUnit,
    ) -> Result<EnrollmentCleanupDateMilliseconds, Self::ClockError> {
        // a clock failure precedes every database accessor for this unit
        if let Some(error) = self.clock_error {
            return Err(error);
        }
        let now = self
            .clocks
            .pop_front()
            .expect("the fixture must provide one clock per timed aggregate");
        self.trace
            .borrow_mut()
            .push(AutomaticCleanupPersistenceTrace::SampleTime(
                unit,
                now.get(),
            ));
        Ok(now)
    }
}

/// Build one old receipt-free enrollment candidate.
fn automatic_cleanup_persistence_candidate(
    subject: &str,
    enrollment_id: &str,
) -> (EnrollmentCleanupCandidate, LockedEnrollmentCleanupRow) {
    let retired_at = EnrollmentCleanupDateMilliseconds::new(
        AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS
            - AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
    )
    .unwrap();
    (
        EnrollmentCleanupCandidate {
            enrollment_id: String::from(enrollment_id),
            subject: String::from(subject),
        },
        LockedEnrollmentCleanupRow {
            enrollment_id: String::from(enrollment_id),
            revoked_at: Some(retired_at),
            token_expires_at: retired_at,
        },
    )
}

/// Build a successful fixture with the requested ordered enrollment candidates.
fn automatic_cleanup_persistence_ports(
    candidates: &[(&str, &str)],
) -> AutomaticCleanupPersistencePortsFixture {
    let trace = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut candidate_rows = Vec::new();
    let mut locked_enrollments = Vec::new();
    // preserve the caller's candidate order in discovery and locked rows
    for (subject, enrollment_id) in candidates {
        let (candidate, locked) = automatic_cleanup_persistence_candidate(subject, enrollment_id);
        candidate_rows.push(candidate);
        locked_enrollments.push(locked);
    }
    AutomaticCleanupPersistencePortsFixture {
        clock_error: None,
        clocks: VecDeque::from([
            EnrollmentCleanupDateMilliseconds::new(AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS)
                .unwrap(),
            EnrollmentCleanupDateMilliseconds::new(AUTOMATIC_CLEANUP_PERSISTENCE_CONFIG_NOW_MS)
                .unwrap(),
        ]),
        enrollment: AutomaticCleanupPersistenceEnrollmentDatabase {
            candidates: candidate_rows,
            closed_evidence: Vec::new(),
            commit_attempt: 0,
            commit_failure: None,
            confirmed_idle: true,
            durable_deletes: Vec::new(),
            locked_enrollments,
            lock_receipt_failures_remaining: 0,
            pending_delete: None,
            rollback_error: None,
            trace: trace.clone(),
        },
        receipt_config: AutomaticCleanupPersistenceReceiptConfigDatabase {
            closed_evidence: Vec::new(),
            commit_error: None,
            confirmed_idle: true,
            current_generation: Some(5),
            receipt_clock: ReceiptDatabaseClock::DateMilliseconds(
                AUTOMATIC_CLEANUP_PERSISTENCE_RECEIPT_NOW_MS,
            ),
            receipt_delete_count: 4,
            rollback_error: None,
            terminal_config_delete_count: 2,
            trace: trace.clone(),
        },
        trace,
    }
}

/// Count only physical enrollment begins forwarded into the fake database.
fn automatic_cleanup_persistence_enrollment_begin_count(
    trace: &[AutomaticCleanupPersistenceTrace],
) -> usize {
    trace
        .iter()
        .filter(|call| **call == AutomaticCleanupPersistenceTrace::EnrollmentBegin)
        .count()
}

/// Advance one actor unit and require a certain ordered step result.
fn automatic_cleanup_persistence_advance_step(
    actor: &mut AutomaticLeaderboardCleanupAsync,
    ownership: &SchedulerOwnership,
    ports: &mut AutomaticCleanupPersistencePortsFixture,
    expected_unit: AutomaticLeaderboardCleanupUnit,
    expected_count: u64,
    expected_outcome: AutomaticLeaderboardCleanupOutcome,
) {
    let AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
        AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted { result, unit },
    ) = advance_automatic_leaderboard_cleanup_persistence(actor, ownership, ports)
    else {
        panic!("persistence unit must produce one certain ordered observation");
    };
    assert_eq!(unit, expected_unit);
    assert_eq!(result.count, expected_count);
    assert_eq!(result.outcome, expected_outcome);
}

/// Daily and deferred sources execute the same exact persistence policy and counts.
#[test]
fn automatic_cleanup_persistence_daily_and_deferred_complete_real_transitions() {
    let invocations = [
        CleanupInvocation::DailySchedule,
        CleanupInvocation::DeferredStartup,
    ];
    // prove both sealed source lifetimes reach the same persistence sequence
    for (offset, invocation) in invocations.into_iter().enumerate() {
        let (ownership, mut actor) = selected_automatic_cleanup(1_300 + offset as u64, invocation);
        let mut ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);

        automatic_cleanup_persistence_advance_step(
            &mut actor,
            &ownership,
            &mut ports,
            AutomaticLeaderboardCleanupUnit::Receipts,
            4,
            AutomaticLeaderboardCleanupOutcome::Completed,
        );
        automatic_cleanup_persistence_advance_step(
            &mut actor,
            &ownership,
            &mut ports,
            AutomaticLeaderboardCleanupUnit::Enrollments,
            1,
            AutomaticLeaderboardCleanupOutcome::Completed,
        );
        let AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
            AutomaticLeaderboardCleanupAsyncObservation::Completed {
                invocation: completed_invocation,
                result,
            },
        ) = advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports)
        else {
            panic!("configuration persistence must complete the aggregate actor");
        };
        assert_eq!(completed_invocation, invocation);
        assert_eq!(result.receipts.count, 4);
        assert_eq!(result.enrollments.count, 1);
        assert_eq!(result.configs.count, 2);
        assert_eq!(
            ports.enrollment.durable_deletes,
            vec![String::from("enrollment-1")]
        );
        let trace = ports.trace.borrow();
        assert_eq!(
            trace.as_slice(),
            &[
                AutomaticCleanupPersistenceTrace::BorrowReceiptConfig,
                AutomaticCleanupPersistenceTrace::ReceiptConfigBegin,
                AutomaticCleanupPersistenceTrace::ReadReceiptClock,
                AutomaticCleanupPersistenceTrace::DeleteReceipts(
                    AUTOMATIC_CLEANUP_PERSISTENCE_RECEIPT_NOW_MS,
                ),
                AutomaticCleanupPersistenceTrace::ReceiptConfigCommit,
                AutomaticCleanupPersistenceTrace::SampleTime(
                    AutomaticLeaderboardCleanupUnit::Enrollments,
                    AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS,
                ),
                AutomaticCleanupPersistenceTrace::BorrowEnrollment,
                AutomaticCleanupPersistenceTrace::Discover(EnrollmentCleanupDiscovery {
                    cutoff: EnrollmentCleanupDateMilliseconds::new(
                        AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS
                            - AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
                    )
                    .unwrap(),
                    order: [
                        EnrollmentCleanupCandidateOrder::SubjectAscending,
                        EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
                    ],
                    select_enrollment_id: true,
                    select_subject: true,
                }),
                AutomaticCleanupPersistenceTrace::EnrollmentBegin,
                AutomaticCleanupPersistenceTrace::LockParentFlag,
                AutomaticCleanupPersistenceTrace::LockAutomaticFlag,
                AutomaticCleanupPersistenceTrace::ReadParentAllowlist(String::from("subject-a",)),
                AutomaticCleanupPersistenceTrace::ReadAutomaticAllowlist(
                    String::from("subject-a",)
                ),
                AutomaticCleanupPersistenceTrace::LockProfile(String::from("subject-a")),
                AutomaticCleanupPersistenceTrace::LockEnrollments(
                    String::from("subject-a"),
                    String::from("enrollment-1"),
                    EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
                ),
                AutomaticCleanupPersistenceTrace::LockReceipts(
                    vec![String::from("enrollment-1")],
                    EnrollmentCleanupReceiptOrder::IdAscending,
                ),
                AutomaticCleanupPersistenceTrace::DeleteEnrollment(String::from("enrollment-1",)),
                AutomaticCleanupPersistenceTrace::EnrollmentCommit,
                AutomaticCleanupPersistenceTrace::SampleTime(
                    AutomaticLeaderboardCleanupUnit::Configurations,
                    AUTOMATIC_CLEANUP_PERSISTENCE_CONFIG_NOW_MS,
                ),
                AutomaticCleanupPersistenceTrace::BorrowReceiptConfig,
                AutomaticCleanupPersistenceTrace::ReceiptConfigBegin,
                AutomaticCleanupPersistenceTrace::LockTerminalConfigs,
                AutomaticCleanupPersistenceTrace::SelectCurrentTerminalConfig,
                AutomaticCleanupPersistenceTrace::DeleteTerminalConfigs(
                    5,
                    AUTOMATIC_CLEANUP_PERSISTENCE_CONFIG_NOW_MS,
                ),
                AutomaticCleanupPersistenceTrace::ReceiptConfigCommit,
            ]
        );
    }
}

/// Lost ownership denies clocks and every database borrow before the first handoff.
#[test]
fn automatic_cleanup_persistence_owner_failure_denies_clock_and_database() {
    let (mut ownership, mut actor) =
        selected_automatic_cleanup(1_302, CleanupInvocation::DailySchedule);
    ownership.lose_owner(OwnerEpoch::new(1_302)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_302))
        .unwrap();
    ownership.activate(OwnerEpoch::new(1_303)).unwrap();
    let mut ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);

    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports,),
        AutomaticLeaderboardCleanupPersistenceAdvance::AuthorityLost(
            AdmissionError::EpochMismatch { .. }
        )
    ));
    assert!(ports.trace.borrow().is_empty());
    assert_eq!(ports.clocks.len(), 2);
}

/// A retryable callback reopens only after its rollback certainly closes.
#[test]
fn automatic_cleanup_persistence_known_rollback_allows_one_safe_retry() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_304, CleanupInvocation::DailySchedule);
    let mut ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);
    ports.enrollment.lock_receipt_failures_remaining = 1;

    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Enrollments,
        1,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    let trace = ports.trace.borrow();
    assert_eq!(
        automatic_cleanup_persistence_enrollment_begin_count(trace.as_slice()),
        2
    );
    assert_eq!(
        trace
            .iter()
            .filter(|call| **call == AutomaticCleanupPersistenceTrace::EnrollmentRollback)
            .count(),
        1
    );
    assert_eq!(
        ports.enrollment.durable_deletes,
        vec![String::from("enrollment-1")]
    );
}

/// An ambiguous rollback blocks the helper retry and every later aggregate unit.
#[test]
fn automatic_cleanup_persistence_ambiguous_rollback_blocks_physical_retry() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_305, CleanupInvocation::DailySchedule);
    let mut ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);
    ports.enrollment.lock_receipt_failures_remaining = 1;
    ports.enrollment.rollback_error = Some(AutomaticCleanupPersistenceError::RollbackUnknown);

    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports,),
        AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
            AutomaticLeaderboardCleanupAsyncObservation::ResultFailed {
                unit: AutomaticLeaderboardCleanupUnit::Enrollments,
            }
        )
    ));
    let calls_after_failure = ports.trace.borrow().len();
    assert_eq!(
        automatic_cleanup_persistence_enrollment_begin_count(ports.trace.borrow().as_slice(),),
        1
    );
    assert!(ports.enrollment.durable_deletes.is_empty());
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports,),
        AutomaticLeaderboardCleanupPersistenceAdvance::NotReady(
            AutomaticLeaderboardCleanupAsyncPhase::Terminal
        )
    ));
    assert_eq!(ports.trace.borrow().len(), calls_after_failure);
    assert_eq!(ports.clocks.len(), 1);
}

/// Exact commit-abort evidence permits one fresh same-candidate transaction.
#[test]
fn automatic_cleanup_persistence_known_commit_abort_retries_same_candidate() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_306, CleanupInvocation::DailySchedule);
    let mut ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);
    ports.enrollment.commit_failure = Some((
        1,
        AutomaticCleanupPersistenceError::RetryableCommitKnownClosed,
    ));
    ports.enrollment.closed_evidence.push((
        AutomaticLeaderboardCleanupTransactionBoundary::Commit,
        AutomaticCleanupPersistenceError::RetryableCommitKnownClosed,
    ));

    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Enrollments,
        1,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    let trace = ports.trace.borrow();
    assert_eq!(
        automatic_cleanup_persistence_enrollment_begin_count(trace.as_slice()),
        2
    );
    assert_eq!(
        trace
            .iter()
            .filter(|call| {
                **call
                    == AutomaticCleanupPersistenceTrace::LockEnrollments(
                        String::from("subject-a"),
                        String::from("enrollment-1"),
                        EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
                    )
            })
            .count(),
        2
    );
    assert!(
        trace.contains(&AutomaticCleanupPersistenceTrace::BoundaryEvidence(
            AutomaticLeaderboardCleanupTransactionBoundary::Commit,
            AutomaticCleanupPersistenceError::RetryableCommitKnownClosed,
        ))
    );
    assert_eq!(
        ports.enrollment.durable_deletes,
        vec![String::from("enrollment-1")]
    );
}

/// A certain aggregate failure retains proven earlier commits and permits config cleanup.
#[test]
fn automatic_cleanup_persistence_certain_failure_retains_proven_durable_prefix() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_307, CleanupInvocation::DeferredStartup);
    let mut ports = automatic_cleanup_persistence_ports(&[
        ("subject-a", "enrollment-1"),
        ("subject-b", "enrollment-2"),
    ]);
    ports.enrollment.commit_failure =
        Some((2, AutomaticCleanupPersistenceError::PermanentKnownClosed));
    ports.enrollment.closed_evidence.push((
        AutomaticLeaderboardCleanupTransactionBoundary::Commit,
        AutomaticCleanupPersistenceError::PermanentKnownClosed,
    ));

    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Enrollments,
        0,
        AutomaticLeaderboardCleanupOutcome::Failed,
    );
    assert_eq!(
        ports.enrollment.durable_deletes,
        vec![String::from("enrollment-1")]
    );
    let AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
        AutomaticLeaderboardCleanupAsyncObservation::Completed { result, .. },
    ) = advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports)
    else {
        panic!("known-closed enrollment failure must permit config cleanup");
    };
    assert_eq!(result.enrollments.count, 0);
    assert_eq!(
        result.enrollments.outcome,
        AutomaticLeaderboardCleanupOutcome::Failed
    );
    assert_eq!(result.configs.count, 2);
    assert!(
        ports
            .trace
            .borrow()
            .contains(&AutomaticCleanupPersistenceTrace::BoundaryEvidence(
                AutomaticLeaderboardCleanupTransactionBoundary::Commit,
                AutomaticCleanupPersistenceError::PermanentKnownClosed,
            ))
    );
}

/// An ambiguous commit preserves only earlier proven commits and blocks retry and successor.
#[test]
fn automatic_cleanup_persistence_ambiguous_commit_blocks_retry_and_successor() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_308, CleanupInvocation::DeferredStartup);
    let mut ports = automatic_cleanup_persistence_ports(&[
        ("subject-a", "enrollment-1"),
        ("subject-b", "enrollment-2"),
    ]);
    ports.enrollment.commit_failure =
        Some((2, AutomaticCleanupPersistenceError::RetryableCommitUnknown));

    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports,),
        AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
            AutomaticLeaderboardCleanupAsyncObservation::ResultFailed {
                unit: AutomaticLeaderboardCleanupUnit::Enrollments,
            }
        )
    ));
    assert_eq!(
        ports.enrollment.durable_deletes,
        vec![String::from("enrollment-1")]
    );
    assert_eq!(
        automatic_cleanup_persistence_enrollment_begin_count(ports.trace.borrow().as_slice(),),
        2
    );
    assert!(
        ports
            .trace
            .borrow()
            .contains(&AutomaticCleanupPersistenceTrace::BoundaryEvidence(
                AutomaticLeaderboardCleanupTransactionBoundary::Commit,
                AutomaticCleanupPersistenceError::RetryableCommitUnknown,
            ))
    );
    let calls_after_failure = ports.trace.borrow().len();
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(&mut actor, &ownership, &mut ports,),
        AutomaticLeaderboardCleanupPersistenceAdvance::NotReady(
            AutomaticLeaderboardCleanupAsyncPhase::Terminal
        )
    ));
    assert_eq!(ports.trace.borrow().len(), calls_after_failure);
    assert_eq!(ports.clocks.len(), 1);
}

/// Missing initial-idle evidence holds every unit before any physical database operation.
#[test]
fn automatic_cleanup_persistence_unconfirmed_idle_blocks_all_physical_operations() {
    let (ownership, mut receipt_actor) =
        selected_automatic_cleanup(1_309, CleanupInvocation::DailySchedule);
    let mut receipt_ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);
    receipt_ports.receipt_config.confirmed_idle = false;
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(
            &mut receipt_actor,
            &ownership,
            &mut receipt_ports,
        ),
        AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
            AutomaticLeaderboardCleanupAsyncObservation::ResultFailed {
                unit: AutomaticLeaderboardCleanupUnit::Receipts,
            }
        )
    ));
    assert_eq!(
        receipt_ports.trace.borrow().as_slice(),
        &[AutomaticCleanupPersistenceTrace::BorrowReceiptConfig]
    );

    let (enrollment_ownership, mut enrollment_actor) =
        selected_automatic_cleanup(1_310, CleanupInvocation::DailySchedule);
    let mut enrollment_ports =
        automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);
    automatic_cleanup_persistence_advance_step(
        &mut enrollment_actor,
        &enrollment_ownership,
        &mut enrollment_ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    enrollment_ports.enrollment.confirmed_idle = false;
    let enrollment_prefix = enrollment_ports.trace.borrow().len();
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(
            &mut enrollment_actor,
            &enrollment_ownership,
            &mut enrollment_ports,
        ),
        AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
            AutomaticLeaderboardCleanupAsyncObservation::ResultFailed {
                unit: AutomaticLeaderboardCleanupUnit::Enrollments,
            }
        )
    ));
    assert_eq!(
        &enrollment_ports.trace.borrow()[enrollment_prefix..],
        &[
            AutomaticCleanupPersistenceTrace::SampleTime(
                AutomaticLeaderboardCleanupUnit::Enrollments,
                AUTOMATIC_CLEANUP_PERSISTENCE_ENROLLMENT_NOW_MS,
            ),
            AutomaticCleanupPersistenceTrace::BorrowEnrollment,
        ]
    );

    let (config_ownership, mut config_actor) =
        selected_automatic_cleanup(1_311, CleanupInvocation::DailySchedule);
    let mut config_ports = automatic_cleanup_persistence_ports(&[]);
    automatic_cleanup_persistence_advance_step(
        &mut config_actor,
        &config_ownership,
        &mut config_ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    automatic_cleanup_persistence_advance_step(
        &mut config_actor,
        &config_ownership,
        &mut config_ports,
        AutomaticLeaderboardCleanupUnit::Enrollments,
        0,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    config_ports.receipt_config.confirmed_idle = false;
    let config_prefix = config_ports.trace.borrow().len();
    assert!(matches!(
        advance_automatic_leaderboard_cleanup_persistence(
            &mut config_actor,
            &config_ownership,
            &mut config_ports,
        ),
        AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
            AutomaticLeaderboardCleanupAsyncObservation::ResultFailed {
                unit: AutomaticLeaderboardCleanupUnit::Configurations,
            }
        )
    ));
    assert_eq!(
        &config_ports.trace.borrow()[config_prefix..],
        &[
            AutomaticCleanupPersistenceTrace::SampleTime(
                AutomaticLeaderboardCleanupUnit::Configurations,
                AUTOMATIC_CLEANUP_PERSISTENCE_CONFIG_NOW_MS,
            ),
            AutomaticCleanupPersistenceTrace::BorrowReceiptConfig,
        ]
    );
}

/// Clock failure is a certain unit failure before the database accessor is borrowed.
#[test]
fn automatic_cleanup_persistence_clock_failure_precedes_database_accessor() {
    let (ownership, mut actor) =
        selected_automatic_cleanup(1_312, CleanupInvocation::DailySchedule);
    let mut ports = automatic_cleanup_persistence_ports(&[("subject-a", "enrollment-1")]);
    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Receipts,
        4,
        AutomaticLeaderboardCleanupOutcome::Completed,
    );
    ports.clock_error = Some(AutomaticCleanupPersistenceError::Clock);
    let prefix = ports.trace.borrow().len();
    automatic_cleanup_persistence_advance_step(
        &mut actor,
        &ownership,
        &mut ports,
        AutomaticLeaderboardCleanupUnit::Enrollments,
        0,
        AutomaticLeaderboardCleanupOutcome::Failed,
    );
    assert_eq!(ports.trace.borrow().len(), prefix);
    assert_eq!(ports.clocks.len(), 2);
}
