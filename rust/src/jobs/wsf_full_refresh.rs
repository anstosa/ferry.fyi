//! Non-notifying startup-fallback and manual WSF refresh composition.

use super::admin_operation::{
    ADMIN_OPERATION_LEASE_MS, ADMIN_OPERATION_LEASE_RENEWAL_MS, AcquireDecision,
    AdminOperationLease, BusyLease, FinishError, LeaseGuard, LeaseOutcome, LeaseToken,
};
use super::ownership::OwnerEpoch;

pub const WSF_FULL_REFRESH_LEASE_OPERATION: &str = "wsf-refresh";

/// Preserve the composite registry operation without inventing a recurring cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfFullRefreshJob {
    pub admin_allowed: bool,
    pub description: &'static str,
    pub destructive: bool,
    pub entrypoint_selector: &'static str,
    pub job_id: &'static str,
    pub lease_ms: i64,
    pub lease_operation: &'static str,
    pub lease_renewal_ms: i64,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
    pub trigger: &'static str,
}

pub const WSF_FULL_REFRESH: WsfFullRefreshJob = WsfFullRefreshJob {
    admin_allowed: true,
    description: "Runs a full WSF refresh: long data, user-facing status, and schedules without sending notifications.",
    destructive: false,
    entrypoint_selector: "scheduler-fallback startup or authenticated owner operation",
    job_id: "job.wsf-refresh",
    lease_ms: ADMIN_OPERATION_LEASE_MS,
    lease_operation: WSF_FULL_REFRESH_LEASE_OPERATION,
    lease_renewal_ms: ADMIN_OPERATION_LEASE_RENEWAL_MS,
    notifications: "explicit no-notification WSF path",
    registry_operation: "wsf-refresh",
    retry: "no automatic retry",
    shutdown: "outer registry invocation tracked; nested best-effort promises untracked",
    trigger: "At non-notifying fallback startup and when run manually; shares one lease with all WSF refreshes.",
};

/// Identify only the two callsites that currently invoke the full refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFullRefreshInvocation {
    StartupFallback,
    ManualOwner,
}

/// Retain explicit process identity until the common WSF lease is acquired.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedWsfFullRefresh {
    invocation: WsfFullRefreshInvocation,
    owner_epoch: OwnerEpoch,
}

impl WsfFullRefreshJob {
    /// Prepare only the non-scheduler startup branch selected by `server.ts`.
    pub const fn prepare_startup_fallback(self, owner_epoch: OwnerEpoch) -> PreparedWsfFullRefresh {
        PreparedWsfFullRefresh {
            invocation: WsfFullRefreshInvocation::StartupFallback,
            owner_epoch,
        }
    }

    /// Represent an authenticated owner request without adding a scheduler admission rule.
    pub const fn prepare_manual_owner(self, owner_epoch: OwnerEpoch) -> PreparedWsfFullRefresh {
        PreparedWsfFullRefresh {
            invocation: WsfFullRefreshInvocation::ManualOwner,
            owner_epoch,
        }
    }
}

/// Return exact effect custody or the incumbent common WSF lease.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started full refresh must execute or intentionally leave its shared lease"]
pub enum WsfFullRefreshStart {
    Started(RunningWsfFullRefresh),
    Busy(BusyLease),
}

impl PreparedWsfFullRefresh {
    /// Acquire the existing `wsf-refresh` row for either explicit invocation.
    pub fn start(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<WsfFullRefreshStart, FinishError> {
        // preserve shared-row acquisition outcomes
        match lease.acquire(now_ms, token, self.owner_epoch)? {
            AcquireDecision::Started(guard) => {
                Ok(WsfFullRefreshStart::Started(RunningWsfFullRefresh {
                    guard,
                    invocation: self.invocation,
                }))
            }
            AcquireDecision::Busy(busy) => Ok(WsfFullRefreshStart::Busy(busy)),
        }
    }
}

/// Name the exact awaited child whose error stopped the composite.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfFullRefreshPhase {
    Long,
    UserFacingStatus,
    ScheduleCache,
}

/// Preserve the original child error together with its ordered phase.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFullRefreshError<E> {
    pub phase: WsfFullRefreshPhase,
    pub source: E,
}

/// Adapt the existing long, non-notifying short, and schedule implementations.
pub trait WsfFullRefreshEffects {
    type Error;

    /// Invoke the existing long-refresh task and await its completion.
    fn run_long_refresh(&mut self) -> Result<(), Self::Error>;

    /// Invoke the existing user-facing-status task, which has notifications disabled.
    fn run_user_facing_status(&mut self) -> Result<(), Self::Error>;

    /// Invoke the existing schedule-cache refresh task and await its completion.
    fn run_schedule_cache_refresh(&mut self) -> Result<(), Self::Error>;
}

/// Own the common WSF lease while the three child tasks run serially.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a running full refresh must execute or leave the shared lease to expire"]
pub struct RunningWsfFullRefresh {
    guard: LeaseGuard,
    invocation: WsfFullRefreshInvocation,
}

impl RunningWsfFullRefresh {
    /// Expose which explicit entrypoint acquired the shared row.
    pub const fn invocation(&self) -> WsfFullRefreshInvocation {
        self.invocation
    }

    /// Expose the common row token without creating a composite-only lock.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew only the still-owned common WSF row through the ordinary heartbeat.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Await long, user-facing status, and schedules in exact source order.
    pub fn execute<E: WsfFullRefreshEffects>(
        self,
        effects: &mut E,
    ) -> CompletedWsfFullRefresh<E::Error> {
        let outcome = run_wsf_full_refresh(effects);
        CompletedWsfFullRefresh {
            guard: self.guard,
            outcome,
        }
    }
}

/// Run each existing task once and stop immediately on its first error.
fn run_wsf_full_refresh<E: WsfFullRefreshEffects>(
    effects: &mut E,
) -> Result<(), WsfFullRefreshError<E::Error>> {
    effects
        .run_long_refresh()
        .map_err(|source| WsfFullRefreshError {
            phase: WsfFullRefreshPhase::Long,
            source,
        })?;
    effects
        .run_user_facing_status()
        .map_err(|source| WsfFullRefreshError {
            phase: WsfFullRefreshPhase::UserFacingStatus,
            source,
        })?;
    effects
        .run_schedule_cache_refresh()
        .map_err(|source| WsfFullRefreshError {
            phase: WsfFullRefreshPhase::ScheduleCache,
            source,
        })?;
    Ok(())
}

/// Retain the child outcome until the token-fenced terminal write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a completed full refresh must receive a shared-lease terminal decision"]
pub struct CompletedWsfFullRefresh<E> {
    guard: LeaseGuard,
    outcome: Result<(), WsfFullRefreshError<E>>,
}

impl<E> CompletedWsfFullRefresh<E> {
    /// Finish succeeded or failed without retrying any completed child task.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (Result<(), WsfFullRefreshError<E>>, Result<(), FinishError>) {
        // project the child result onto the shared terminal row
        let lease_outcome = if self.outcome.is_ok() {
            LeaseOutcome::Succeeded
        } else {
            LeaseOutcome::Failed
        };
        let fenced = lease.finish(self.guard, lease_outcome, now_ms);
        (self.outcome, fenced)
    }
}

#[cfg(test)]
mod tests {
    use super::super::admin_operation::OperationStatus;
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");
    const FIRST_TOKEN: LeaseToken = LeaseToken([71; 16]);
    const OTHER_WSF_TOKEN: LeaseToken = LeaseToken([72; 16]);

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Long,
        UserFacingStatus,
        ScheduleCache,
    }

    struct FakeEffects {
        calls: Vec<Call>,
        fail: Option<WsfFullRefreshPhase>,
    }

    impl FakeEffects {
        /// Construct one deterministic child-task adapter.
        fn with_failure(fail: Option<WsfFullRefreshPhase>) -> Self {
            Self {
                calls: vec![],
                fail,
            }
        }

        /// Record one child invocation and return its configured result.
        fn record(&mut self, call: Call, phase: WsfFullRefreshPhase) -> Result<(), &'static str> {
            self.calls.push(call);
            // return only the configured child failure
            if self.fail == Some(phase) {
                return Err("child failed");
            }
            Ok(())
        }
    }

    impl WsfFullRefreshEffects for FakeEffects {
        type Error = &'static str;

        /// Stand in for the existing long task.
        fn run_long_refresh(&mut self) -> Result<(), Self::Error> {
            self.record(Call::Long, WsfFullRefreshPhase::Long)
        }

        /// Stand in for the existing non-notifying short task.
        fn run_user_facing_status(&mut self) -> Result<(), Self::Error> {
            self.record(
                Call::UserFacingStatus,
                WsfFullRefreshPhase::UserFacingStatus,
            )
        }

        /// Stand in for the existing schedule task.
        fn run_schedule_cache_refresh(&mut self) -> Result<(), Self::Error> {
            self.record(Call::ScheduleCache, WsfFullRefreshPhase::ScheduleCache)
        }
    }

    /// Extract one acquired common-lease handle.
    fn running(start: WsfFullRefreshStart) -> RunningWsfFullRefresh {
        let WsfFullRefreshStart::Started(running) = start else {
            panic!("full refresh fixture must acquire the common WSF row");
        };
        running
    }

    /// Locate source fragments so their relative order can be asserted.
    fn source_index(source: &str, needle: &str) -> usize {
        source
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"))
    }

    /// Bind the two explicit entrypoints, common lease, and child adapters to sources.
    #[test]
    fn metadata_matches_registry_fallback_and_wsf_wrappers() {
        assert_eq!(WSF_FULL_REFRESH.lease_operation, "wsf-refresh");
        assert_eq!(
            WSF_FULL_REFRESH.notifications,
            "explicit no-notification WSF path"
        );
        assert_eq!(WSF_FULL_REFRESH.retry, "no automatic retry");
        assert!(ADMIN_SOURCE.contains("WSF_LEASE_OPERATIONS.has(operation) ? \"wsf-refresh\""));
        assert!(ADMIN_SOURCE.contains("\"wsf-refresh\","));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.wsf-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"scheduler-fallback\""));
        assert!(SERVER_SOURCE.contains("if (shouldRunScheduler())"));
        assert!(SERVER_SOURCE.contains("beginOperationInBackground(\"wsf-notifying-refresh\")"));
        assert!(SERVER_SOURCE.contains("beginOperationInBackground(\"wsf-refresh\")"));
        // the fallback owner calls the user-facing wrapper without a capture
        let (_, wrapper) = WSF_SOURCE
            .split_once("export const updateUserFacingStatus = async")
            .unwrap();
        let (wrapper, _) = wrapper.split_once("\n};").unwrap();
        assert!(wrapper.contains("await runShortRefreshWithOverlapGuard();"));
        assert!(WSF_SOURCE.contains("await updateSchedules();"));
    }

    /// Prove the source and Rust adapter both await long, status, then schedules.
    #[test]
    fn success_runs_children_once_in_source_order() {
        let long = source_index(ADMIN_SOURCE, "await updateLong();");
        let status = source_index(ADMIN_SOURCE, "await updateUserFacingStatus();");
        let schedule = source_index(ADMIN_SOURCE, "await updateScheduleCache();");
        assert!(long < status && status < schedule);

        let mut lease = AdminOperationLease::idle();
        let running = running(
            WSF_FULL_REFRESH
                .prepare_startup_fallback(OwnerEpoch::new(4))
                .start(&mut lease, 0, FIRST_TOKEN)
                .unwrap(),
        );
        assert_eq!(
            running.invocation(),
            WsfFullRefreshInvocation::StartupFallback
        );
        assert_eq!(
            running
                .renew(&mut lease, ADMIN_OPERATION_LEASE_RENEWAL_MS)
                .unwrap(),
            ADMIN_OPERATION_LEASE_RENEWAL_MS + ADMIN_OPERATION_LEASE_MS
        );
        let mut effects = FakeEffects::with_failure(None);
        let (outcome, terminal) = running.execute(&mut effects).finish(&mut lease, 10);
        assert_eq!(outcome, Ok(()));
        assert_eq!(terminal, Ok(()));
        assert_eq!(
            effects.calls,
            vec![Call::Long, Call::UserFacingStatus, Call::ScheduleCache]
        );
        assert_eq!(lease.status, OperationStatus::Succeeded);
    }

    /// Stop at each failing await without retrying or launching later work.
    #[test]
    fn each_child_failure_short_circuits_and_finishes_failed() {
        let fixtures = [
            (WsfFullRefreshPhase::Long, vec![Call::Long]),
            (
                WsfFullRefreshPhase::UserFacingStatus,
                vec![Call::Long, Call::UserFacingStatus],
            ),
            (
                WsfFullRefreshPhase::ScheduleCache,
                vec![Call::Long, Call::UserFacingStatus, Call::ScheduleCache],
            ),
        ];
        // prove each await is the only possible stopping boundary
        for (index, (failed_phase, expected_calls)) in fixtures.into_iter().enumerate() {
            let mut lease = AdminOperationLease::idle();
            let running = running(
                WSF_FULL_REFRESH
                    .prepare_manual_owner(OwnerEpoch::new(index as u64 + 10))
                    .start(&mut lease, 0, LeaseToken([index as u8 + 1; 16]))
                    .unwrap(),
            );
            assert_eq!(running.invocation(), WsfFullRefreshInvocation::ManualOwner);
            let mut effects = FakeEffects::with_failure(Some(failed_phase));
            let (outcome, terminal) = running.execute(&mut effects).finish(&mut lease, 10);
            assert_eq!(
                outcome,
                Err(WsfFullRefreshError {
                    phase: failed_phase,
                    source: "child failed",
                })
            );
            assert_eq!(terminal, Ok(()));
            assert_eq!(effects.calls, expected_calls);
            assert_eq!(lease.status, OperationStatus::Failed);
        }
    }

    /// Contend with every other WSF operation through the same registry row.
    #[test]
    fn live_common_wsf_incumbent_exposes_no_effect_handle() {
        let mut lease = AdminOperationLease::idle();
        lease
            .acquire(0, OTHER_WSF_TOKEN, OwnerEpoch::new(99))
            .unwrap();
        assert_eq!(
            WSF_FULL_REFRESH
                .prepare_startup_fallback(OwnerEpoch::new(5))
                .start(&mut lease, 1, FIRST_TOKEN),
            Ok(WsfFullRefreshStart::Busy(BusyLease {
                expires_at_ms: ADMIN_OPERATION_LEASE_MS,
                started_at_ms: Some(0),
            }))
        );
        assert_eq!(lease.token(), Some(OTHER_WSF_TOKEN));
    }

    /// Refuse a stale terminal write after the common row has a replacement owner.
    #[test]
    fn stale_full_refresh_cannot_finish_over_replacement_owner() {
        let mut lease = AdminOperationLease::idle();
        let running = running(
            WSF_FULL_REFRESH
                .prepare_manual_owner(OwnerEpoch::new(6))
                .start(&mut lease, 0, FIRST_TOKEN)
                .unwrap(),
        );
        let mut effects = FakeEffects::with_failure(None);
        let completed = running.execute(&mut effects);
        // replace the expired row before the stale completion arrives
        let replacement = match lease
            .acquire(
                ADMIN_OPERATION_LEASE_MS,
                OTHER_WSF_TOKEN,
                OwnerEpoch::new(7),
            )
            .unwrap()
        {
            AcquireDecision::Started(guard) => guard,
            AcquireDecision::Busy(_) => panic!("expired common row must be replaceable"),
        };
        let (outcome, terminal) = completed.finish(&mut lease, ADMIN_OPERATION_LEASE_MS + 1);
        assert_eq!(outcome, Ok(()));
        assert_eq!(terminal, Err(FinishError::FenceLost));
        assert_eq!(lease.token(), Some(replacement.token()));
        assert_eq!(lease.status, OperationStatus::Running);
    }
}
