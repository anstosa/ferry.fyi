//! Direct and registry-invoked cleanup for expired Supporter provider-action windows.

use super::admin_operation::{
    AcquireDecision, AdminOperationLease, BusyLease, FinishError, LeaseGuard, LeaseOutcome,
    LeaseToken,
};
use super::ownership::{AdmissionError, AdmissionTicket, OwnerEpoch, SchedulerOwnership};
use super::schedule::{HourlyCadence, TimeZone};

pub const SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP_LIMIT: u32 = 5_000;
pub const SUPPORTER_PROVIDER_ACTION_WINDOW_EXPIRY_MINUTES: u8 = 10;

/// Preserve the two current invocation policies without giving the direct callback a lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterProviderActionWindowCleanupJob {
    pub admin_allowed: bool,
    pub cadence: HourlyCadence,
    pub description: &'static str,
    pub destructive: bool,
    pub direct_lease: &'static str,
    pub entrypoint_selector: &'static str,
    pub heartbeat_ms: i64,
    pub invocation_mode: &'static str,
    pub job_id: &'static str,
    pub notifications: &'static str,
    pub registry_lease_ms: i64,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP: SupporterProviderActionWindowCleanupJob =
    SupporterProviderActionWindowCleanupJob {
        admin_allowed: true,
        cadence: HourlyCadence {
            minute: 35,
            second: 30,
            time_zone: TimeZone::ServerLocal,
        },
        description: "Deletes expired privacy-minimal Supporter provider-action rate-limit windows.",
        destructive: false,
        direct_lease: "no universal registry lease",
        entrypoint_selector: "production-entrypoint",
        heartbeat_ms: 7 * 60 * 1_000 + 30 * 1_000,
        invocation_mode: "always",
        job_id: "job.supporter-provider-action-window-cleanup",
        notifications: "none",
        registry_lease_ms: 15 * 60 * 1_000,
        registry_operation: "supporter-provider-action-window-cleanup",
        retry: "no automatic retry",
        shutdown: "scheduled direct and registry invocations are tracked",
    };

/// Keep the exact one-statement local database effect behind a fakeable boundary.
pub trait SupporterProviderActionWindowCleanupStore {
    type Error;

    /// Delete at most the current limit using the statement's database `NOW()`.
    fn delete_expired_windows(&mut self) -> Result<u32, Self::Error>;
}

/// Report the row count returned by the current raw cleanup statement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterProviderActionWindowCleanupResult {
    pub deleted: u32,
}

/// Retain owner admission between direct callback dispatch and statement initiation.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "an admitted direct cleanup must execute or be intentionally discarded"]
pub struct PreparedDirectSupporterProviderActionWindowCleanup {
    ticket: AdmissionTicket,
}

impl PreparedDirectSupporterProviderActionWindowCleanup {
    /// Revalidate immediately before the direct callback initiates its one statement.
    pub fn execute<S: SupporterProviderActionWindowCleanupStore>(
        self,
        scheduler: &SchedulerOwnership,
        store: &mut S,
    ) -> Result<SupporterProviderActionWindowCleanupResult, DirectCleanupExecutionError<S::Error>>
    {
        // a stopped, lost, passive or newer owner must not initiate direct cleanup
        scheduler
            .validate(self.ticket)
            .map_err(DirectCleanupExecutionError::Admission)?;
        cleanup_provider_action_windows(store).map_err(DirectCleanupExecutionError::Store)
    }
}

/// Keep direct admission failures distinct from database statement failures.
#[derive(Debug, Eq, PartialEq)]
pub enum DirectCleanupExecutionError<E> {
    Admission(AdmissionError),
    Store(E),
}

/// Own a registry lease until admission is revalidated before the cleanup statement.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a registry cleanup lease must execute or remain available for reconciliation"]
pub struct PreparedRegistrySupporterProviderActionWindowCleanup {
    guard: LeaseGuard,
    ticket: AdmissionTicket,
}

impl PreparedRegistrySupporterProviderActionWindowCleanup {
    /// Expose the owner epoch without releasing terminal-write custody.
    pub const fn owner_epoch(&self) -> OwnerEpoch {
        self.guard.owner_epoch()
    }

    /// Expose the token for a persistence adapter without releasing guard custody.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew through the retained guard while registry execution is pending.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Revalidate before the single statement while retaining custody on denial.
    pub fn execute<S: SupporterProviderActionWindowCleanupStore>(
        self,
        scheduler: &SchedulerOwnership,
        store: &mut S,
    ) -> RegistrySupporterProviderActionWindowCleanupExecution<S::Error> {
        // preserve the guard when scheduler loss proves the statement never started
        if let Err(error) = scheduler.validate(self.ticket) {
            return RegistrySupporterProviderActionWindowCleanupExecution::NeverStarted(
                NeverStartedRegistrySupporterProviderActionWindowCleanup {
                    error,
                    guard: self.guard,
                },
            );
        }
        let outcome = cleanup_provider_action_windows(store);
        RegistrySupporterProviderActionWindowCleanupExecution::Completed(
            CompletedRegistrySupporterProviderActionWindowCleanup {
                guard: self.guard,
                outcome,
            },
        )
    }
}

/// Distinguish completed statement custody from a proven never-started effect.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "registry cleanup custody must receive a fenced terminal decision"]
pub enum RegistrySupporterProviderActionWindowCleanupExecution<E> {
    Completed(CompletedRegistrySupporterProviderActionWindowCleanup<E>),
    NeverStarted(NeverStartedRegistrySupporterProviderActionWindowCleanup),
}

/// Retain the only proof that no registry cleanup statement was initiated.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a never-started registry cleanup lease must be reconciled or left to expire"]
pub struct NeverStartedRegistrySupporterProviderActionWindowCleanup {
    error: AdmissionError,
    guard: LeaseGuard,
}

impl NeverStartedRegistrySupporterProviderActionWindowCleanup {
    /// Report why the cleanup statement never started.
    pub const fn admission_error(&self) -> AdmissionError {
        self.error
    }

    /// Clear only the still-owned token after proving no statement started.
    pub fn reconcile(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> Result<(), FinishError> {
        lease.finish(self.guard, LeaseOutcome::Failed, now_ms)
    }
}

/// Preserve the statement outcome independently from its terminal lease write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the registry cleanup outcome must receive a token-fenced terminal write"]
pub struct CompletedRegistrySupporterProviderActionWindowCleanup<E> {
    guard: LeaseGuard,
    outcome: Result<SupporterProviderActionWindowCleanupResult, E>,
}

impl<E> CompletedRegistrySupporterProviderActionWindowCleanup<E> {
    /// Finish through the acquired token while retaining the exact statement outcome.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (
        Result<SupporterProviderActionWindowCleanupResult, E>,
        Result<(), FinishError>,
    ) {
        // a database error maps to the registry runner's current failed terminal state
        let terminal = match &self.outcome {
            Ok(_) => LeaseOutcome::Succeeded,
            Err(_) => LeaseOutcome::Failed,
        };
        let fenced = lease.finish(self.guard, terminal, now_ms);
        (self.outcome, fenced)
    }
}

/// Return either registry execution custody or the live incumbent.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started registry cleanup must execute or intentionally leave its lease to expire"]
pub enum RegistrySupporterProviderActionWindowCleanupStart {
    Started(PreparedRegistrySupporterProviderActionWindowCleanup),
    Busy(BusyLease),
}

/// Keep owner-admission failures distinct from registry lease failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrySupporterProviderActionWindowCleanupStartError {
    Admission(AdmissionError),
    Lease(FinishError),
}

impl SupporterProviderActionWindowCleanupJob {
    /// Admit the hourly direct callback without acquiring a registry lease.
    pub fn admit_direct(
        self,
        scheduler: &SchedulerOwnership,
    ) -> Result<PreparedDirectSupporterProviderActionWindowCleanup, AdmissionError> {
        scheduler
            .admit()
            .map(|ticket| PreparedDirectSupporterProviderActionWindowCleanup { ticket })
    }

    /// Admit and acquire the manual registry operation without initiating its statement.
    pub fn start_registry(
        self,
        scheduler: &SchedulerOwnership,
        ticket: AdmissionTicket,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<
        RegistrySupporterProviderActionWindowCleanupStart,
        RegistrySupporterProviderActionWindowCleanupStartError,
    > {
        // reject stale tickets before acquiring the durable operation row
        scheduler
            .validate(ticket)
            .map_err(RegistrySupporterProviderActionWindowCleanupStartError::Admission)?;
        // expose the exact acquired-or-busy registry decision without touching the effect
        match lease
            .acquire(now_ms, token, ticket.epoch())
            .map_err(RegistrySupporterProviderActionWindowCleanupStartError::Lease)?
        {
            AcquireDecision::Started(guard) => {
                Ok(RegistrySupporterProviderActionWindowCleanupStart::Started(
                    PreparedRegistrySupporterProviderActionWindowCleanup { guard, ticket },
                ))
            }
            AcquireDecision::Busy(busy) => Ok(
                RegistrySupporterProviderActionWindowCleanupStart::Busy(busy),
            ),
        }
    }
}

/// Execute exactly one current cleanup statement and preserve its command count.
pub fn cleanup_provider_action_windows<S: SupporterProviderActionWindowCleanupStore>(
    store: &mut S,
) -> Result<SupporterProviderActionWindowCleanupResult, S::Error> {
    store
        .delete_expired_windows()
        .map(|deleted| SupporterProviderActionWindowCleanupResult { deleted })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin_operation::OperationStatus;
    use crate::ownership::SchedulerState;

    const TOKEN: LeaseToken = LeaseToken([9; 16]);
    const REPLACEMENT_TOKEN: LeaseToken = LeaseToken([10; 16]);
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_OPERATIONS: &str = include_str!("../../../server/lib/admin/operations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const SUPPORTER_SOURCE: &str = include_str!("../../../server/lib/supporter.ts");

    // prove the direct cadence and registry lease remain separate current policies
    #[test]
    fn metadata_matches_canonical_and_current_sources() {
        assert!(
            CANONICAL_OPERATIONS.contains("id: \"job.supporter-provider-action-window-cleanup\"")
        );
        assert!(CANONICAL_OPERATIONS.contains(
            "15-minute registry lease for registry invocation; direct hourly callback has no universal registry lease"
        ));
        assert!(CANONICAL_OPERATIONS.contains("notifications: \"none\""));
        assert!(CANONICAL_OPERATIONS.contains("retry: \"no automatic retry\""));
        assert!(CANONICAL_OPERATIONS.contains("cadence: \"{ minute: 35, second: 30 }\""));
        assert!(CANONICAL_OPERATIONS.contains("timezone: \"server local time\""));
        assert!(CANONICAL_OPERATIONS.contains("entrypointSelector: \"production-entrypoint\""));
        assert!(SERVER_SOURCE.contains("{ minute: 35, second: 30 }"));
        assert!(SERVER_SOURCE.contains("await cleanupProviderActionWindows();"));
        assert!(NODE_OPERATIONS.contains("Hourly at :35:30 on the web process."));
        assert_eq!(
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP.registry_lease_ms,
            900_000
        );
        assert_eq!(
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP.heartbeat_ms,
            450_000
        );
        assert_eq!(SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP.cadence.minute, 35);
        assert_eq!(SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP.cadence.second, 30);
    }

    // prove the local projection remains one database-time statement capped at five thousand
    #[test]
    fn cleanup_scope_matches_the_owning_source() {
        assert!(
            SUPPORTER_SOURCE
                .contains("WHERE \"fixedWindowStart\" <= NOW() - INTERVAL '10 minutes'")
        );
        assert!(SUPPORTER_SOURCE.contains("LIMIT 5000"));
        assert_eq!(SUPPORTER_PROVIDER_ACTION_WINDOW_EXPIRY_MINUTES, 10);
        assert_eq!(SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP_LIMIT, 5_000);
        let mut store: FakeStore<&'static str> = FakeStore::new(Ok(83));
        assert_eq!(
            cleanup_provider_action_windows(&mut store),
            Ok(SupporterProviderActionWindowCleanupResult { deleted: 83 })
        );
        assert_eq!(store.calls, 1);
    }

    // prove the direct hourly path has no lease and runs exactly one statement
    #[test]
    fn direct_callback_runs_one_statement_without_registry_lease() {
        let scheduler = active_scheduler(50);
        let prepared = SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
            .admit_direct(&scheduler)
            .unwrap();
        let mut store: FakeStore<&'static str> = FakeStore::new(Ok(5_000));
        assert_eq!(
            prepared.execute(&scheduler, &mut store),
            Ok(SupporterProviderActionWindowCleanupResult { deleted: 5_000 })
        );
        assert_eq!(store.calls, 1);
    }

    // prove loss after direct admission prevents the first and only statement
    #[test]
    fn lost_owner_closes_direct_statement_initiation() {
        let mut scheduler = active_scheduler(51);
        let prepared = SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
            .admit_direct(&scheduler)
            .unwrap();
        scheduler.lose_owner(OwnerEpoch::new(51)).unwrap();
        let mut store: FakeStore<&'static str> = FakeStore::new(Ok(0));
        assert_eq!(
            prepared.execute(&scheduler, &mut store),
            Err(DirectCleanupExecutionError::Admission(
                AdmissionError::Closed(SchedulerState::SchedulerLost)
            ))
        );
        assert_eq!(store.calls, 0);
    }

    // prove registry loss retains the guard and safely reconciles a never-started statement
    #[test]
    fn registry_loss_retains_never_started_custody() {
        let mut scheduler = active_scheduler(52);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let RegistrySupporterProviderActionWindowCleanupStart::Started(prepared) =
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
                .start_registry(&scheduler, ticket, &mut lease, 0, TOKEN)
                .unwrap()
        else {
            panic!("idle registry lease must start");
        };
        scheduler.lose_owner(OwnerEpoch::new(52)).unwrap();
        let acquired = lease;
        let mut store: FakeStore<&'static str> = FakeStore::new(Ok(0));
        let RegistrySupporterProviderActionWindowCleanupExecution::NeverStarted(never_started) =
            prepared.execute(&scheduler, &mut store)
        else {
            panic!("lost admission must retain never-started custody");
        };
        assert_eq!(store.calls, 0);
        assert_eq!(lease, acquired);
        assert_eq!(never_started.reconcile(&mut lease, 1), Ok(()));
        assert_eq!(lease.status, OperationStatus::Failed);
    }

    // prove a live registry incumbent exposes no cleanup effect custody
    #[test]
    fn busy_registry_lease_does_not_initiate_cleanup() {
        let scheduler = active_scheduler(53);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        assert!(matches!(
            lease
                .acquire(0, REPLACEMENT_TOKEN, OwnerEpoch::new(49))
                .unwrap(),
            AcquireDecision::Started(_)
        ));
        let acquired = lease;
        assert!(matches!(
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
                .start_registry(&scheduler, ticket, &mut lease, 1, TOKEN)
                .unwrap(),
            RegistrySupporterProviderActionWindowCleanupStart::Busy(_)
        ));
        assert_eq!(lease, acquired);
    }

    // prove a successful registry statement writes succeeded through its original token
    #[test]
    fn registry_success_finishes_with_exact_count() {
        let scheduler = active_scheduler(54);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let RegistrySupporterProviderActionWindowCleanupStart::Started(prepared) =
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
                .start_registry(&scheduler, ticket, &mut lease, 0, TOKEN)
                .unwrap()
        else {
            panic!("idle registry lease must start");
        };
        let mut store: FakeStore<&'static str> = FakeStore::new(Ok(12));
        let RegistrySupporterProviderActionWindowCleanupExecution::Completed(completed) =
            prepared.execute(&scheduler, &mut store)
        else {
            panic!("active registry admission must execute");
        };
        let (outcome, terminal) = completed.finish(&mut lease, 10);
        assert_eq!(
            outcome,
            Ok(SupporterProviderActionWindowCleanupResult { deleted: 12 })
        );
        assert_eq!(terminal, Ok(()));
        assert_eq!(lease.status, OperationStatus::Succeeded);
    }

    // prove a statement error is not retried and maps to failed registry state
    #[test]
    fn registry_error_is_not_retried() {
        let scheduler = active_scheduler(55);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let RegistrySupporterProviderActionWindowCleanupStart::Started(prepared) =
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
                .start_registry(&scheduler, ticket, &mut lease, 0, TOKEN)
                .unwrap()
        else {
            panic!("idle registry lease must start");
        };
        let mut store = FakeStore::new(Err("commit outcome unknown"));
        let RegistrySupporterProviderActionWindowCleanupExecution::Completed(completed) =
            prepared.execute(&scheduler, &mut store)
        else {
            panic!("active registry admission must execute");
        };
        let (outcome, terminal) = completed.finish(&mut lease, 10);
        assert_eq!(outcome, Err("commit outcome unknown"));
        assert_eq!(terminal, Ok(()));
        assert_eq!(store.calls, 1);
        assert_eq!(lease.status, OperationStatus::Failed);
    }

    // prove completed work cannot overwrite a replacement registry owner
    #[test]
    fn registry_terminal_write_is_token_fenced() {
        let scheduler = active_scheduler(56);
        let ticket = scheduler.admit().unwrap();
        let mut lease = AdminOperationLease::idle();
        let RegistrySupporterProviderActionWindowCleanupStart::Started(prepared) =
            SUPPORTER_PROVIDER_ACTION_WINDOW_CLEANUP
                .start_registry(&scheduler, ticket, &mut lease, 0, TOKEN)
                .unwrap()
        else {
            panic!("idle registry lease must start");
        };
        let mut store: FakeStore<&'static str> = FakeStore::new(Ok(0));
        let RegistrySupporterProviderActionWindowCleanupExecution::Completed(completed) =
            prepared.execute(&scheduler, &mut store)
        else {
            panic!("active registry admission must execute");
        };
        assert!(matches!(
            lease
                .acquire(900_000, REPLACEMENT_TOKEN, OwnerEpoch::new(57))
                .unwrap(),
            AcquireDecision::Started(_)
        ));
        let replaced = lease;
        let (outcome, terminal) = completed.finish(&mut lease, 900_001);
        assert_eq!(outcome.unwrap().deleted, 0);
        assert_eq!(terminal, Err(FinishError::FenceLost));
        assert_eq!(lease, replaced);
    }

    #[derive(Debug)]
    struct FakeStore<E> {
        calls: u8,
        result: Option<Result<u32, E>>,
    }

    impl<E> FakeStore<E> {
        /// Construct one scripted statement result without a database connection.
        const fn new(result: Result<u32, E>) -> Self {
            Self {
                calls: 0,
                result: Some(result),
            }
        }
    }

    impl<E> SupporterProviderActionWindowCleanupStore for FakeStore<E> {
        type Error = E;

        /// Record and consume the one expected synthetic statement outcome.
        fn delete_expired_windows(&mut self) -> Result<u32, Self::Error> {
            self.calls += 1;
            self.result
                .take()
                .expect("cleanup must execute at most once")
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
