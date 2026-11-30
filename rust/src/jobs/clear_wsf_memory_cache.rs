//! Canonical scheduler metadata and admission for the WSF memory-cache purge.

use super::admin_operation::{
    AcquireDecision, AdminOperationLease, FinishError, LeaseGuard, LeaseOutcome, LeaseToken,
};
use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::schedule::{DailyCadence, TimeZone};

/// Describe one migrated job without embedding its effect implementation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClearWsfMemoryCacheJob {
    pub cadence: DailyCadence,
    pub heartbeat_ms: i64,
    pub job_id: &'static str,
    pub lease_ms: i64,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
}

/// Preserve the canonical job identifier, cadence and lease policy.
pub const CLEAR_WSF_MEMORY_CACHE: ClearWsfMemoryCacheJob = ClearWsfMemoryCacheJob {
    cadence: DailyCadence {
        hour: 4,
        minute: 0,
        second: 0,
        time_zone: TimeZone::ServerLocal,
    },
    heartbeat_ms: 7 * 60 * 1_000 + 30 * 1_000,
    job_id: "job.clear-wsf-memory-cache",
    lease_ms: 15 * 60 * 1_000,
    notifications: "none",
    registry_operation: "clear-wsf-memory-cache",
    retry: "no automatic retry",
};

/// Isolate the one process-local effect behind a stub-friendly boundary.
pub trait WsfMemoryCache {
    type Error;

    /// Purge only rebuildable schedule-cache entries.
    fn purge(&mut self) -> Result<(), Self::Error>;
}

/// Retain both admission and lease proofs until immediately before the effect.
#[derive(Debug, Eq, PartialEq)]
pub struct PreparedClearWsfMemoryCache {
    guard: LeaseGuard,
    ticket: AdmissionTicket,
}

impl PreparedClearWsfMemoryCache {
    /// Expose the owner epoch without releasing terminal-write custody.
    pub const fn owner_epoch(&self) -> super::ownership::OwnerEpoch {
        self.guard.owner_epoch()
    }

    /// Expose the token for a persistence adapter without releasing guard custody.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew through the retained guard while the effect remains prepared.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Revalidate admission while retaining lease custody when the effect never starts.
    pub fn execute<C: WsfMemoryCache>(
        self,
        scheduler: &SchedulerOwnership,
        cache: &mut C,
    ) -> ClearWsfMemoryCacheExecution<C::Error> {
        // preserve the guard for explicit reconciliation when admission has closed
        if let Err(error) = scheduler.validate(self.ticket) {
            return ClearWsfMemoryCacheExecution::NeverStarted(NeverStartedClearWsfMemoryCache {
                error,
                guard: self.guard,
            });
        }
        let outcome = cache.purge();
        ClearWsfMemoryCacheExecution::Completed(CompletedClearWsfMemoryCache {
            guard: self.guard,
            outcome,
        })
    }
}

/// Distinguish completed effect custody from a proven never-started effect.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "lease custody must be finished, reconciled, or intentionally left to expire"]
pub enum ClearWsfMemoryCacheExecution<E> {
    Completed(CompletedClearWsfMemoryCache<E>),
    NeverStarted(NeverStartedClearWsfMemoryCache),
}

/// Retain the only proof that a denied effect is safe to reconcile as failed.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a never-started lease must be reconciled or intentionally left to expire"]
pub struct NeverStartedClearWsfMemoryCache {
    error: AdmissionError,
    guard: LeaseGuard,
}

impl NeverStartedClearWsfMemoryCache {
    /// Report why the cache effect did not start.
    pub const fn admission_error(&self) -> AdmissionError {
        self.error
    }

    /// Clear only the still-owned token after proving the effect never started.
    pub fn reconcile(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> Result<(), FinishError> {
        lease.finish(self.guard, LeaseOutcome::Failed, now_ms)
    }
}

/// Preserve the effect result separately from its token-conditional terminal write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the completed effect outcome must receive a token-fenced terminal write"]
pub struct CompletedClearWsfMemoryCache<E> {
    guard: LeaseGuard,
    outcome: Result<(), E>,
}

impl<E> CompletedClearWsfMemoryCache<E> {
    /// Finish through the original token while retaining the independent effect result.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (Result<(), E>, Result<(), FinishError>) {
        // terminal status describes the body even when a newer token rejects the write
        let terminal = match &self.outcome {
            Ok(()) => LeaseOutcome::Succeeded,
            Err(_) => LeaseOutcome::Failed,
        };
        let fenced = lease.finish(self.guard, terminal, now_ms);
        (self.outcome, fenced)
    }
}

/// Return either a fenced operation guard, a live incumbent, or closed admission.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started job must execute or intentionally leave its lease to expire"]
pub enum JobStart {
    Started(PreparedClearWsfMemoryCache),
    Busy(super::admin_operation::BusyLease),
}

/// Keep scheduler admission failures distinct from lease-store failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobStartError {
    Admission(AdmissionError),
    Lease(FinishError),
}

impl ClearWsfMemoryCacheJob {
    /// Admit and acquire the job without performing cache or provider I/O.
    pub fn start(
        self,
        scheduler: &SchedulerOwnership,
        ticket: AdmissionTicket,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<JobStart, JobStartError> {
        // revalidate immediately before the durable acquisition boundary
        scheduler
            .validate(ticket)
            .map_err(JobStartError::Admission)?;
        match lease
            .acquire(now_ms, token, ticket.epoch())
            .map_err(JobStartError::Lease)?
        {
            AcquireDecision::Started(guard) => Ok(JobStart::Started(PreparedClearWsfMemoryCache {
                guard,
                ticket,
            })),
            AcquireDecision::Busy(busy) => Ok(JobStart::Busy(busy)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::{OwnerEpoch, SchedulerState};

    const TOKEN: LeaseToken = LeaseToken([3; 16]);
    const REPLACEMENT_TOKEN: LeaseToken = LeaseToken([4; 16]);
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_OPERATIONS: &str = include_str!("../../../server/lib/admin/operations.ts");

    // prove metadata stays bound to the canonical TypeScript operation manifest
    #[test]
    fn job_metadata_matches_canonical_contract() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.clear-wsf-memory-cache\""));
        assert!(CANONICAL_OPERATIONS.contains("registryOperation: \"clear-wsf-memory-cache\""));
        assert!(
            CANONICAL_OPERATIONS
                .contains("its own 15-minute registry lease with 7.5-minute heartbeat")
        );
        assert!(CANONICAL_OPERATIONS.contains("notifications: \"none\""));
        assert!(CANONICAL_OPERATIONS.contains("retry: \"no automatic retry\""));
        assert!(CANONICAL_OPERATIONS.contains("cadence: \"{ hour: 4, minute: 0, second: 0 }\""));
        assert!(CANONICAL_OPERATIONS.contains("timezone: \"server local time\""));
        assert_eq!(CLEAR_WSF_MEMORY_CACHE.cadence.hour, 4);
        assert_eq!(CLEAR_WSF_MEMORY_CACHE.heartbeat_ms, 450_000);
        assert_eq!(CLEAR_WSF_MEMORY_CACHE.lease_ms, 900_000);
    }

    // prove the operation-facing metadata remains aligned with the Node registry
    #[test]
    fn job_metadata_matches_current_node_registry() {
        assert!(NODE_OPERATIONS.contains("export const ADMIN_OPERATION_LEASE_MS = 15 * 60 * 1000"));
        assert!(NODE_OPERATIONS.contains(
            "export const ADMIN_OPERATION_LEASE_RENEWAL_MS = ADMIN_OPERATION_LEASE_MS / 2"
        ));
        assert!(NODE_OPERATIONS.contains("trigger: \"Daily at 04:00 server time.\""));
        assert!(NODE_OPERATIONS.contains("{ leaseToken: token, operation, status: \"running\" }"));
    }

    // prove passive and lost schedulers cannot acquire an operation lease
    #[test]
    fn start_requires_a_current_active_ticket() {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(5)).unwrap();
        let ticket = scheduler.admit().unwrap();
        scheduler.lose_owner(OwnerEpoch::new(5)).unwrap();
        let mut lease = AdminOperationLease::idle();
        assert_eq!(
            CLEAR_WSF_MEMORY_CACHE.start(&scheduler, ticket, &mut lease, 0, TOKEN),
            Err(JobStartError::Admission(AdmissionError::Closed(
                SchedulerState::SchedulerLost
            )))
        );
        assert_eq!(lease, AdminOperationLease::idle());
    }

    // prove valid admission carries its epoch into the token-fenced lease guard
    #[test]
    fn start_binds_the_operation_guard_to_the_admitting_epoch() {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(9)).unwrap();
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let started = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 1_000, TOKEN)
            .unwrap();
        let JobStart::Started(prepared) = started else {
            panic!("idle row must start");
        };
        assert_eq!(prepared.owner_epoch(), OwnerEpoch::new(9));
        assert_eq!(prepared.token(), TOKEN);
        assert_eq!(prepared.renew(&mut lease, 451_000), Ok(1_351_000));
    }

    // prove an unexpired incumbent yields no executable cache effect
    #[test]
    fn busy_lease_has_no_effect_handle() {
        let scheduler = active_scheduler(10);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let incumbent = lease
            .acquire(0, REPLACEMENT_TOKEN, OwnerEpoch::new(9))
            .unwrap();
        assert!(matches!(incumbent, AcquireDecision::Started(_)));
        let acquired = lease;
        let started = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 1, TOKEN)
            .unwrap();
        assert!(matches!(started, JobStart::Busy(_)));
        assert_eq!(lease, acquired);
        let cache = StubCache::succeed();
        assert_eq!(cache.purge_calls, 0);
    }

    // prove scheduler loss between acquisition and the first effect skips the purge
    #[test]
    fn execution_revalidates_admission_before_cache_io() {
        let mut scheduler = active_scheduler(11);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let JobStart::Started(prepared) = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle row must start");
        };
        scheduler.lose_owner(OwnerEpoch::new(11)).unwrap();
        let mut cache = StubCache::succeed();
        let acquired = lease;
        let ClearWsfMemoryCacheExecution::NeverStarted(never_started) =
            prepared.execute(&scheduler, &mut cache)
        else {
            panic!("lost admission must retain never-started custody");
        };
        assert_eq!(
            never_started.admission_error(),
            AdmissionError::Closed(SchedulerState::SchedulerLost)
        );
        assert_eq!(cache.purge_calls, 0);
        assert_eq!(lease, acquired);
        assert_eq!(never_started.reconcile(&mut lease, 1), Ok(()));
        assert_eq!(
            lease.status,
            super::super::admin_operation::OperationStatus::Failed
        );
    }

    // prove never-started reconciliation cannot mutate a replacement owner
    #[test]
    fn denied_effect_reconciliation_is_token_fenced() {
        let mut scheduler = active_scheduler(12);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let JobStart::Started(prepared) = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle row must start");
        };
        scheduler.lose_owner(OwnerEpoch::new(12)).unwrap();
        let mut cache = StubCache::succeed();
        let ClearWsfMemoryCacheExecution::NeverStarted(never_started) =
            prepared.execute(&scheduler, &mut cache)
        else {
            panic!("lost admission must retain never-started custody");
        };
        let replacement = lease
            .acquire(900_000, REPLACEMENT_TOKEN, OwnerEpoch::new(13))
            .unwrap();
        assert!(matches!(replacement, AcquireDecision::Started(_)));
        let replaced = lease;
        assert_eq!(
            never_started.reconcile(&mut lease, 900_001),
            Err(FinishError::FenceLost)
        );
        assert_eq!(lease, replaced);
        assert_eq!(cache.purge_calls, 0);
    }

    // prove a successful stub effect finishes once through the original token
    #[test]
    fn successful_cache_io_finishes_the_lease() {
        let scheduler = active_scheduler(13);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let JobStart::Started(prepared) = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle row must start");
        };
        let mut cache = StubCache::succeed();
        let ClearWsfMemoryCacheExecution::Completed(completed) =
            prepared.execute(&scheduler, &mut cache)
        else {
            panic!("active admission must execute the cache effect");
        };
        assert_eq!(completed.finish(&mut lease, 10), (Ok(()), Ok(())));
        assert_eq!(cache.purge_calls, 1);
        assert_eq!(
            lease.status,
            super::super::admin_operation::OperationStatus::Succeeded
        );
    }

    // prove a completed former owner cannot overwrite a replacement lease
    #[test]
    fn terminal_write_is_fenced_after_effect_completion() {
        let scheduler = active_scheduler(17);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let JobStart::Started(prepared) = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle row must start");
        };
        let mut cache = StubCache::succeed();
        let ClearWsfMemoryCacheExecution::Completed(completed) =
            prepared.execute(&scheduler, &mut cache)
        else {
            panic!("active admission must execute the cache effect");
        };
        let replacement = lease
            .acquire(900_000, REPLACEMENT_TOKEN, OwnerEpoch::new(18))
            .unwrap();
        assert!(matches!(replacement, AcquireDecision::Started(_)));
        assert_eq!(
            completed.finish(&mut lease, 900_001),
            (Ok(()), Err(FinishError::FenceLost))
        );
        assert_eq!(lease.token(), Some(REPLACEMENT_TOKEN));
    }

    // prove a failed effect is terminal and is not retried by this job contract
    #[test]
    fn failed_cache_io_is_recorded_once() {
        let scheduler = active_scheduler(19);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let JobStart::Started(prepared) = CLEAR_WSF_MEMORY_CACHE
            .start(&scheduler, ticket, &mut lease, 0, TOKEN)
            .unwrap()
        else {
            panic!("idle row must start");
        };
        let mut cache = StubCache::fail();
        let ClearWsfMemoryCacheExecution::Completed(completed) =
            prepared.execute(&scheduler, &mut cache)
        else {
            panic!("active admission must execute the cache effect");
        };
        assert_eq!(
            completed.finish(&mut lease, 10),
            (Err("stub failure"), Ok(()))
        );
        assert_eq!(cache.purge_calls, 1);
        assert_eq!(
            lease.status,
            super::super::admin_operation::OperationStatus::Failed
        );
    }

    #[derive(Debug, Eq, PartialEq)]
    struct StubCache {
        fail: bool,
        purge_calls: u8,
    }

    impl StubCache {
        /// Construct a deterministic successful cache stub.
        const fn succeed() -> Self {
            Self {
                fail: false,
                purge_calls: 0,
            }
        }

        /// Construct a deterministic failing cache stub.
        const fn fail() -> Self {
            Self {
                fail: true,
                purge_calls: 0,
            }
        }
    }

    impl WsfMemoryCache for StubCache {
        type Error = &'static str;

        /// Record the synthetic effect without touching the real schedule cache.
        fn purge(&mut self) -> Result<(), Self::Error> {
            self.purge_calls += 1;
            // expose failure deterministically without retrying the effect
            if self.fail {
                return Err("stub failure");
            }
            Ok(())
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
