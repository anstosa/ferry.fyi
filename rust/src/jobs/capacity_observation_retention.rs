//! Bounded capacity-observation retention with explicit lease custody.

use super::admin_operation::{
    AcquireDecision, AdminOperationLease, BusyLease, FinishError, LeaseGuard, LeaseOutcome,
    LeaseToken,
};
use super::ownership::{AdmissionError, AdmissionTicket, OwnerEpoch, SchedulerOwnership};
use super::schedule::{DailyCadence, TimeZone};

pub const CAPACITY_OBSERVATION_RETENTION_DAYS: i64 = 400;
pub const CAPACITY_OBSERVATION_RETENTION_SECONDS: i64 =
    CAPACITY_OBSERVATION_RETENTION_DAYS * 24 * 60 * 60;
pub const CAPACITY_OBSERVATION_RETENTION_BATCH_SIZE: u32 = 2_000;
pub const CAPACITY_OBSERVATION_RETENTION_MAX_BATCHES: u16 = 500;

/// Preserve the canonical operation and scheduler metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapacityObservationRetentionJob {
    pub admin_allowed: bool,
    pub cadence: DailyCadence,
    pub description: &'static str,
    pub destructive: bool,
    pub heartbeat_ms: i64,
    pub job_id: &'static str,
    pub lease_ms: i64,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
}

pub const CAPACITY_OBSERVATION_RETENTION: CapacityObservationRetentionJob =
    CapacityObservationRetentionJob {
        admin_allowed: true,
        cadence: DailyCadence {
            hour: 4,
            minute: 35,
            second: 0,
            time_zone: TimeZone::AmericaLosAngeles,
        },
        description: "Purges immutable capacity observations older than 400 days in bounded batches.",
        destructive: true,
        heartbeat_ms: 7 * 60 * 1_000 + 30 * 1_000,
        job_id: "job.capacity-observation-retention",
        lease_ms: 15 * 60 * 1_000,
        notifications: "none",
        registry_operation: "capacity-observation-retention",
        retry: "no automatic retry",
    };

/// Bound one run without changing the current production defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetentionLimits {
    pub batch_size: u32,
    pub max_batches: u16,
}

impl RetentionLimits {
    /// Return the exact current production bounds.
    pub const fn current() -> Self {
        Self {
            batch_size: CAPACITY_OBSERVATION_RETENTION_BATCH_SIZE,
            max_batches: CAPACITY_OBSERVATION_RETENTION_MAX_BATCHES,
        }
    }
}

/// Describe one transactionally selected and deleted batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetentionBatch {
    pub batch_index: u16,
    pub cutoff_seconds: i64,
    pub limit: u32,
}

/// Keep transaction implementation behind a fakeable persistence boundary.
pub trait CapacityObservationRetentionStore {
    type Error;

    /// Lock oldest strict-expiry rows, delete their ids, and commit one transaction.
    fn delete_expired_batch(&mut self, batch: RetentionBatch) -> Result<u32, Self::Error>;
}

/// Match the current successful result without exposing selected row ids.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapacityObservationRetentionResult {
    pub cutoff_seconds: i64,
    pub deleted: u64,
    pub exhausted_batch_budget: bool,
}

/// Preserve committed prior batches while leaving a failed batch outcome unclaimed.
#[derive(Debug, Eq, PartialEq)]
pub enum CapacityObservationRetentionError<E> {
    CutoffUnderflow,
    Store {
        batch_index: u16,
        deleted_before_failure: u64,
        source: E,
    },
}

/// retain one sampled cutoff and definite committed progress between transactions
#[derive(Debug, Eq, PartialEq)]
pub(super) struct CapacityObservationRetentionCursor {
    cutoff_seconds: i64,
    deleted: u64,
    limits: RetentionLimits,
    next_batch_index: u16,
}

impl CapacityObservationRetentionCursor {
    /// derive one immutable cutoff from the source clock
    pub(super) fn from_as_of_seconds(as_of_seconds: i64, limits: RetentionLimits) -> Option<Self> {
        let cutoff_seconds = as_of_seconds.checked_sub(CAPACITY_OBSERVATION_RETENTION_SECONDS)?;
        Some(Self {
            cutoff_seconds,
            deleted: 0,
            limits,
            next_batch_index: 0,
        })
    }

    /// expose only definitely committed deletion count
    pub(super) const fn deleted(&self) -> u64 {
        self.deleted
    }

    /// prepare the next bounded transaction or the zero-batch result
    pub(super) fn next(self) -> CapacityObservationRetentionCursorNext {
        // zero configured batches complete without claiming exhaustion
        if self.next_batch_index >= self.limits.max_batches {
            return CapacityObservationRetentionCursorNext::Completed(
                CapacityObservationRetentionResult {
                    cutoff_seconds: self.cutoff_seconds,
                    deleted: self.deleted,
                    exhausted_batch_budget: self.limits.max_batches > 0,
                },
            );
        }
        CapacityObservationRetentionCursorNext::Batch(PreparedCapacityObservationRetentionBatch {
            batch: RetentionBatch {
                batch_index: self.next_batch_index,
                cutoff_seconds: self.cutoff_seconds,
                limit: self.limits.batch_size,
            },
            cursor: self,
        })
    }
}

/// hand one exact cursor state either to a transaction or terminal result
#[must_use = "a prepared batch retains definite cursor progress"]
pub(super) enum CapacityObservationRetentionCursorNext {
    Batch(PreparedCapacityObservationRetentionBatch),
    Completed(CapacityObservationRetentionResult),
}

/// retain pre-transaction progress until its outcome becomes definite
#[must_use = "the prepared batch must be committed or failed exactly once"]
pub(super) struct PreparedCapacityObservationRetentionBatch {
    batch: RetentionBatch,
    cursor: CapacityObservationRetentionCursor,
}

impl PreparedCapacityObservationRetentionBatch {
    /// expose the exact store request without releasing cursor custody
    pub(super) const fn batch(&self) -> RetentionBatch {
        self.batch
    }

    /// preserve prior committed progress on an unknown or known store failure
    pub(super) fn fail<E>(self, source: E) -> CapacityObservationRetentionError<E> {
        CapacityObservationRetentionError::Store {
            batch_index: self.batch.batch_index,
            deleted_before_failure: self.cursor.deleted,
            source,
        }
    }

    /// advance only after one transaction has definitely committed
    pub(super) fn commit(self, deleted_in_batch: u32) -> CapacityObservationRetentionCursorAdvance {
        let deleted = self.cursor.deleted + u64::from(deleted_in_batch);
        // a short batch proves the retained boundary in this transaction
        if deleted_in_batch < self.cursor.limits.batch_size {
            return CapacityObservationRetentionCursorAdvance::Completed(
                CapacityObservationRetentionResult {
                    cutoff_seconds: self.cursor.cutoff_seconds,
                    deleted,
                    exhausted_batch_budget: false,
                },
            );
        }
        let next_batch_index = self.batch.batch_index + 1;
        // the final full batch exhausts the declared transaction budget
        if next_batch_index >= self.cursor.limits.max_batches {
            return CapacityObservationRetentionCursorAdvance::Completed(
                CapacityObservationRetentionResult {
                    cutoff_seconds: self.cursor.cutoff_seconds,
                    deleted,
                    exhausted_batch_budget: true,
                },
            );
        }
        CapacityObservationRetentionCursorAdvance::Pending(Self::cursor_after_commit(
            self.cursor,
            deleted,
            next_batch_index,
        ))
    }

    /// retain the cursor after one definite full batch
    fn cursor_after_commit(
        mut cursor: CapacityObservationRetentionCursor,
        deleted: u64,
        next_batch_index: u16,
    ) -> CapacityObservationRetentionCursor {
        cursor.deleted = deleted;
        cursor.next_batch_index = next_batch_index;
        cursor
    }
}

/// return a terminal result or cursor requiring another independently gated transaction
#[must_use = "pending cursor custody controls the next transaction"]
pub(super) enum CapacityObservationRetentionCursorAdvance {
    Pending(CapacityObservationRetentionCursor),
    Completed(CapacityObservationRetentionResult),
}

/// Own an acquired lease until admission is revalidated before the first transaction.
#[derive(Debug, Eq, PartialEq)]
pub struct PreparedCapacityObservationRetention {
    guard: LeaseGuard,
    ticket: AdmissionTicket,
}

impl PreparedCapacityObservationRetention {
    /// Expose the owner epoch without releasing terminal-write custody.
    pub const fn owner_epoch(&self) -> OwnerEpoch {
        self.guard.owner_epoch()
    }

    /// Expose the token for a persistence adapter without releasing guard custody.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew through the retained guard before or during bounded execution orchestration.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Revalidate once before the first transaction, then run the bounded cleanup.
    pub fn execute<S: CapacityObservationRetentionStore>(
        self,
        scheduler: &SchedulerOwnership,
        store: &mut S,
        as_of_seconds: i64,
        limits: RetentionLimits,
    ) -> CapacityObservationRetentionExecution<S::Error> {
        // retain the guard when scheduler loss prevents the first transaction
        if let Err(error) = scheduler.validate(self.ticket) {
            return CapacityObservationRetentionExecution::NeverStarted(
                NeverStartedCapacityObservationRetention {
                    error,
                    guard: self.guard,
                },
            );
        }
        let outcome = purge_capacity_observations(store, as_of_seconds, limits);
        CapacityObservationRetentionExecution::Completed(CompletedCapacityObservationRetention {
            guard: self.guard,
            outcome,
        })
    }
}

/// Distinguish completed bounded work from a proven never-started effect.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "retention lease custody must be finished, reconciled, or left to expire"]
pub enum CapacityObservationRetentionExecution<E> {
    Completed(CompletedCapacityObservationRetention<E>),
    NeverStarted(NeverStartedCapacityObservationRetention),
}

/// Retain the only proof that no retention transaction was initiated.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a never-started retention lease must be reconciled or left to expire"]
pub struct NeverStartedCapacityObservationRetention {
    error: AdmissionError,
    guard: LeaseGuard,
}

impl NeverStartedCapacityObservationRetention {
    /// Report why no retention transaction started.
    pub const fn admission_error(&self) -> AdmissionError {
        self.error
    }

    /// Clear only the still-owned token after proving no transaction started.
    pub fn reconcile(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> Result<(), FinishError> {
        lease.finish(self.guard, LeaseOutcome::Failed, now_ms)
    }
}

/// Preserve the cleanup result independently from its terminal lease write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the retention outcome must receive a token-fenced terminal write"]
pub struct CompletedCapacityObservationRetention<E> {
    guard: LeaseGuard,
    outcome: Result<CapacityObservationRetentionResult, CapacityObservationRetentionError<E>>,
}

impl<E> CompletedCapacityObservationRetention<E> {
    /// Finish through the acquired token while retaining the exact cleanup outcome.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (
        Result<CapacityObservationRetentionResult, CapacityObservationRetentionError<E>>,
        Result<(), FinishError>,
    ) {
        // store or cutoff failures map to the registry's current failed terminal state
        let terminal = match &self.outcome {
            Ok(_) => LeaseOutcome::Succeeded,
            Err(_) => LeaseOutcome::Failed,
        };
        let fenced = lease.finish(self.guard, terminal, now_ms);
        (self.outcome, fenced)
    }
}

/// Return either executable lease custody or the live incumbent.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started retention job must execute or intentionally leave its lease to expire"]
pub enum CapacityObservationRetentionStart {
    Started(PreparedCapacityObservationRetention),
    Busy(BusyLease),
}

/// Keep admission failures distinct from lease-store failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationRetentionStartError {
    Admission(AdmissionError),
    Lease(FinishError),
}

impl CapacityObservationRetentionJob {
    /// Admit and acquire the operation without initiating a retention transaction.
    pub fn start(
        self,
        scheduler: &SchedulerOwnership,
        ticket: AdmissionTicket,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<CapacityObservationRetentionStart, CapacityObservationRetentionStartError> {
        // reject stale tickets before acquiring a database operation lease
        scheduler
            .validate(ticket)
            .map_err(CapacityObservationRetentionStartError::Admission)?;
        // convert the durable lease decision into executable or busy custody
        match lease
            .acquire(now_ms, token, ticket.epoch())
            .map_err(CapacityObservationRetentionStartError::Lease)?
        {
            AcquireDecision::Started(guard) => Ok(CapacityObservationRetentionStart::Started(
                PreparedCapacityObservationRetention { guard, ticket },
            )),
            AcquireDecision::Busy(busy) => Ok(CapacityObservationRetentionStart::Busy(busy)),
        }
    }
}

/// Delete strict-expiry rows in bounded, independently committed transactions.
pub fn purge_capacity_observations<S: CapacityObservationRetentionStore>(
    store: &mut S,
    as_of_seconds: i64,
    limits: RetentionLimits,
) -> Result<CapacityObservationRetentionResult, CapacityObservationRetentionError<S::Error>> {
    let mut cursor = CapacityObservationRetentionCursor::from_as_of_seconds(as_of_seconds, limits)
        .ok_or(CapacityObservationRetentionError::CutoffUnderflow)?;
    // drive the same cursor without a control boundary for legacy callers
    loop {
        let prepared = match cursor.next() {
            CapacityObservationRetentionCursorNext::Batch(prepared) => prepared,
            CapacityObservationRetentionCursorNext::Completed(result) => return Ok(result),
        };
        let deleted_in_batch = match store.delete_expired_batch(prepared.batch()) {
            Ok(deleted) => deleted,
            Err(source) => return Err(prepared.fail(source)),
        };
        match prepared.commit(deleted_in_batch) {
            CapacityObservationRetentionCursorAdvance::Pending(next) => cursor = next,
            CapacityObservationRetentionCursorAdvance::Completed(result) => return Ok(result),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin_operation::OperationStatus;
    use crate::ownership::SchedulerState;

    const AS_OF_SECONDS: i64 = 2_000_000_000;
    const TOKEN: LeaseToken = LeaseToken([7; 16]);
    const REPLACEMENT_TOKEN: LeaseToken = LeaseToken([8; 16]);
    const CAPACITY_SOURCE: &str = include_str!("../../../server/lib/capacityObservations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_OPERATIONS: &str = include_str!("../../../server/lib/admin/operations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");

    trait AmbiguousIfClone<Marker> {
        /// compile only when the concrete cursor has no clone implementation
        fn marker() {}
    }

    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    impl<T: Clone> AmbiguousIfClone<u8> for T {}

    trait AmbiguousIfCopy<Marker> {
        /// compile only when the concrete cursor has no copy implementation
        fn marker() {}
    }

    impl<T: ?Sized> AmbiguousIfCopy<()> for T {}
    impl<T: Copy> AmbiguousIfCopy<u8> for T {}

    // prove job identity, lease, retry and cadence stay bound to canonical sources
    #[test]
    fn metadata_matches_canonical_and_node_sources() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.capacity-observation-retention\""));
        assert!(
            CANONICAL_OPERATIONS.contains("registryOperation: \"capacity-observation-retention\"")
        );
        assert!(CANONICAL_OPERATIONS.contains("notifications: \"none\""));
        assert!(CANONICAL_OPERATIONS.contains("retry: \"no automatic retry\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "cadence: '{ hour: 4, minute: 35, second: 0, tz: \"America/Los_Angeles\" }'"
        ));
        assert!(NODE_OPERATIONS.contains(
            "Daily at 04:35 America/Los_Angeles, through the shared owner-operation lease."
        ));
        assert!(NODE_OPERATIONS.contains(
            "Purges immutable capacity observations older than 400 days in bounded batches."
        ));
        assert!(
            SERVER_SOURCE
                .contains("{ hour: 4, minute: 35, second: 0, tz: \"America/Los_Angeles\" }")
        );
        assert_eq!(
            CAPACITY_OBSERVATION_RETENTION.cadence.time_zone,
            TimeZone::AmericaLosAngeles
        );
        assert_eq!(CAPACITY_OBSERVATION_RETENTION.heartbeat_ms, 450_000);
        assert_eq!(CAPACITY_OBSERVATION_RETENTION.lease_ms, 900_000);
        let registry = NODE_OPERATIONS
            .split_once("\"capacity-observation-retention\": {")
            .unwrap()
            .1
            .split_once("  },\n")
            .unwrap()
            .0;
        assert_eq!(
            CAPACITY_OBSERVATION_RETENTION.admin_allowed,
            registry.contains("adminAllowed: true,")
        );
        assert_eq!(
            CAPACITY_OBSERVATION_RETENTION.destructive,
            registry.contains("destructive: true,")
        );
    }

    // prove production constants and strict cutoff semantics match the owning source
    #[test]
    fn retention_constants_match_the_current_source() {
        <CapacityObservationRetentionCursor as AmbiguousIfClone<_>>::marker();
        <CapacityObservationRetentionCursor as AmbiguousIfCopy<_>>::marker();
        assert!(CAPACITY_SOURCE.contains("CAPACITY_OBSERVATION_RETENTION_DAYS = 400"));
        assert!(CAPACITY_SOURCE.contains("CAPACITY_OBSERVATION_RETENTION_BATCH_SIZE = 2_000"));
        assert!(CAPACITY_SOURCE.contains("CAPACITY_OBSERVATION_RETENTION_MAX_BATCHES = 500"));
        assert!(CAPACITY_SOURCE.contains("where: { receivedAt: { [Op.lt]: cutoff } }"));
        assert_eq!(CAPACITY_OBSERVATION_RETENTION_SECONDS, 34_560_000);
        assert_eq!(RetentionLimits::current().batch_size, 2_000);
        assert_eq!(RetentionLimits::current().max_batches, 500);
    }

    // prove one stable cutoff is reused across full and short committed batches
    #[test]
    fn bounded_batches_share_one_strict_cutoff() {
        let mut store = FakeStore::new(&[Ok(2_000), Ok(2)]);
        let result = purge_capacity_observations(
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits {
                batch_size: 2_000,
                max_batches: 3,
            },
        )
        .unwrap();
        assert_eq!(
            result,
            CapacityObservationRetentionResult {
                cutoff_seconds: 1_965_440_000,
                deleted: 2_002,
                exhausted_batch_budget: false,
            }
        );
        assert_eq!(
            store.requests,
            vec![
                RetentionBatch {
                    batch_index: 0,
                    cutoff_seconds: 1_965_440_000,
                    limit: 2_000,
                },
                RetentionBatch {
                    batch_index: 1,
                    cutoff_seconds: 1_965_440_000,
                    limit: 2_000,
                },
            ]
        );
    }

    // prove a full final batch reports bounded budget exhaustion without another call
    #[test]
    fn full_final_batch_exhausts_the_budget() {
        let mut store = FakeStore::new(&[Ok(2), Ok(2)]);
        let result = purge_capacity_observations(
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits {
                batch_size: 2,
                max_batches: 2,
            },
        )
        .unwrap();
        assert_eq!(result.deleted, 4);
        assert!(result.exhausted_batch_budget);
        assert_eq!(store.requests.len(), 2);
    }

    // prove a zero batch budget initiates no transaction and is not exhausted
    #[test]
    fn zero_batch_budget_performs_no_store_work() {
        let mut store = FakeStore::new(&[Ok(0)]);
        let result = purge_capacity_observations(
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits {
                batch_size: 2_000,
                max_batches: 0,
            },
        )
        .unwrap();
        assert_eq!(result.deleted, 0);
        assert!(!result.exhausted_batch_budget);
        assert!(store.requests.is_empty());
    }

    // prove a store failure stops without retrying and reports prior committed work
    #[test]
    fn store_failure_preserves_prior_committed_count() {
        let mut store = FakeStore::new(&[Ok(2), Err("transaction outcome unknown")]);
        let result = purge_capacity_observations(
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits {
                batch_size: 2,
                max_batches: 3,
            },
        );
        assert_eq!(
            result,
            Err(CapacityObservationRetentionError::Store {
                batch_index: 1,
                deleted_before_failure: 2,
                source: "transaction outcome unknown",
            })
        );
        assert_eq!(store.requests.len(), 2);
    }

    // prove scheduler loss before initiation performs no store work and reconciles safely
    #[test]
    fn lost_admission_retains_never_started_custody() {
        let mut scheduler = active_scheduler(20);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let CapacityObservationRetentionStart::Started(prepared) = CAPACITY_OBSERVATION_RETENTION
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle operation lease must start");
        };
        scheduler.lose_owner(OwnerEpoch::new(20)).unwrap();
        let mut store = FakeStore::new(&[Ok(0)]);
        let acquired = lease;
        let CapacityObservationRetentionExecution::NeverStarted(never_started) = prepared.execute(
            &scheduler,
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits::current(),
        ) else {
            panic!("lost admission must retain never-started custody");
        };
        assert_eq!(
            never_started.admission_error(),
            AdmissionError::Closed(SchedulerState::SchedulerLost)
        );
        assert!(store.requests.is_empty());
        assert_eq!(lease, acquired);
        assert_eq!(never_started.reconcile(&mut lease, 1), Ok(()));
        assert_eq!(lease.status, OperationStatus::Failed);
    }

    // prove a busy lease cannot initiate a retention transaction
    #[test]
    fn busy_lease_exposes_no_retention_effect() {
        let scheduler = active_scheduler(21);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let incumbent = lease
            .acquire(0, REPLACEMENT_TOKEN, OwnerEpoch::new(19))
            .unwrap();
        assert!(matches!(incumbent, AcquireDecision::Started(_)));
        let acquired = lease;
        let started = CAPACITY_OBSERVATION_RETENTION
            .start(&scheduler, ticket, &mut lease, 1, TOKEN)
            .unwrap();
        assert!(matches!(
            started,
            CapacityObservationRetentionStart::Busy(_)
        ));
        assert_eq!(lease, acquired);
    }

    // prove a failed transaction maps to failed terminal state without retry
    #[test]
    fn completed_failure_finishes_through_the_original_token() {
        let scheduler = active_scheduler(22);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let CapacityObservationRetentionStart::Started(prepared) = CAPACITY_OBSERVATION_RETENTION
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle operation lease must start");
        };
        let mut store = FakeStore::new(&[Err("database unavailable")]);
        let CapacityObservationRetentionExecution::Completed(completed) = prepared.execute(
            &scheduler,
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits::current(),
        ) else {
            panic!("active admission must initiate bounded retention");
        };
        let (outcome, terminal) = completed.finish(&mut lease, 10);
        assert_eq!(terminal, Ok(()));
        assert_eq!(
            outcome,
            Err(CapacityObservationRetentionError::Store {
                batch_index: 0,
                deleted_before_failure: 0,
                source: "database unavailable",
            })
        );
        assert_eq!(store.requests.len(), 1);
        assert_eq!(lease.status, OperationStatus::Failed);
    }

    // prove a successful bounded run writes the succeeded terminal state
    #[test]
    fn completed_success_finishes_through_the_original_token() {
        let scheduler = active_scheduler(23);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let CapacityObservationRetentionStart::Started(prepared) = CAPACITY_OBSERVATION_RETENTION
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle operation lease must start");
        };
        let mut store = FakeStore::new(&[Ok(0)]);
        let CapacityObservationRetentionExecution::Completed(completed) = prepared.execute(
            &scheduler,
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits::current(),
        ) else {
            panic!("active admission must initiate bounded retention");
        };
        let (outcome, terminal) = completed.finish(&mut lease, 10);
        assert_eq!(terminal, Ok(()));
        assert_eq!(outcome.unwrap().deleted, 0);
        assert_eq!(store.requests.len(), 1);
        assert_eq!(lease.status, OperationStatus::Succeeded);
    }

    // prove completed cleanup cannot overwrite a replacement operation lease
    #[test]
    fn completed_terminal_write_is_token_fenced() {
        let scheduler = active_scheduler(24);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let CapacityObservationRetentionStart::Started(prepared) = CAPACITY_OBSERVATION_RETENTION
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle operation lease must start");
        };
        let mut store = FakeStore::new(&[Ok(0)]);
        let CapacityObservationRetentionExecution::Completed(completed) = prepared.execute(
            &scheduler,
            &mut store,
            AS_OF_SECONDS,
            RetentionLimits::current(),
        ) else {
            panic!("active admission must initiate bounded retention");
        };
        let replacement = lease
            .acquire(900_000, REPLACEMENT_TOKEN, OwnerEpoch::new(25))
            .unwrap();
        assert!(matches!(replacement, AcquireDecision::Started(_)));
        let replaced = lease;
        let (outcome, terminal) = completed.finish(&mut lease, 900_001);
        assert_eq!(outcome.unwrap().deleted, 0);
        assert_eq!(terminal, Err(FinishError::FenceLost));
        assert_eq!(lease, replaced);
    }

    // prove cutoff arithmetic fails before any transaction initiation
    #[test]
    fn cutoff_underflow_performs_no_store_work() {
        let mut store = FakeStore::new(&[Ok(0)]);
        assert_eq!(
            purge_capacity_observations(&mut store, i64::MIN, RetentionLimits::current()),
            Err(CapacityObservationRetentionError::CutoffUnderflow)
        );
        assert!(store.requests.is_empty());
    }

    #[derive(Debug)]
    struct FakeStore<'a> {
        cursor: usize,
        requests: Vec<RetentionBatch>,
        results: &'a [Result<u32, &'static str>],
    }

    impl<'a> FakeStore<'a> {
        /// Construct a bounded scripted store with no database connection.
        const fn new(results: &'a [Result<u32, &'static str>]) -> Self {
            Self {
                cursor: 0,
                requests: Vec::new(),
                results,
            }
        }
    }

    impl CapacityObservationRetentionStore for FakeStore<'_> {
        type Error = &'static str;

        /// Record one synthetic transaction and return its scripted command count.
        fn delete_expired_batch(&mut self, batch: RetentionBatch) -> Result<u32, Self::Error> {
            self.requests.push(batch);
            let result = self.results[self.cursor];
            self.cursor += 1;
            result
        }
    }

    // construct an active scheduler with every lifecycle transition visible
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }
}
