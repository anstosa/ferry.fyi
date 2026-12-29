//! Scheduler-startup WSF composition with the existing notifying short path.

use super::admin_operation::{
    ADMIN_OPERATION_LEASE_MS, ADMIN_OPERATION_LEASE_RENEWAL_MS, AcquireDecision,
    AdminOperationLease, BusyLease, FinishError, LeaseGuard, LeaseOutcome, LeaseToken,
};
use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::wsf_short_refresh::WsfShortRefreshInvocation;

pub const WSF_NOTIFYING_REFRESH_LEASE_OPERATION: &str = "wsf-refresh";

/// Preserve the one scheduler-startup composite without inventing a recurrence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfNotifyingRefreshJob {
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
    pub short_invocation: WsfShortRefreshInvocation,
    pub shutdown: &'static str,
    pub trigger: &'static str,
}

pub const WSF_NOTIFYING_REFRESH: WsfNotifyingRefreshJob = WsfNotifyingRefreshJob {
    admin_allowed: false,
    description: "Runs full WSF cache warming with notification-capable short refreshes.",
    destructive: false,
    entrypoint_selector: "scheduler-active web process startup only",
    job_id: "job.wsf-notifying-refresh",
    lease_ms: ADMIN_OPERATION_LEASE_MS,
    lease_operation: WSF_NOTIFYING_REFRESH_LEASE_OPERATION,
    lease_renewal_ms: ADMIN_OPERATION_LEASE_RENEWAL_MS,
    notifications: "notification-capable short refresh; final policy checked before every FCM submission",
    registry_operation: "wsf-notifying-refresh",
    retry: "no job retry; provider acceptance is not delivery",
    short_invocation: WsfShortRefreshInvocation::SchedulerActiveNotifying,
    shutdown: "outer registry invocation tracked; nested estimate/tide/weather work untracked",
    trigger: "At web server startup.",
};

/// Retain scheduler admission until the common WSF lease is acquired.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedWsfNotifyingRefresh {
    ticket: AdmissionTicket,
}

impl WsfNotifyingRefreshJob {
    /// Admit only the scheduler-active startup branch.
    pub fn prepare_startup(
        self,
        scheduler: &SchedulerOwnership,
    ) -> Result<PreparedWsfNotifyingRefresh, AdmissionError> {
        Ok(PreparedWsfNotifyingRefresh {
            ticket: scheduler.admit()?,
        })
    }
}

/// Return exact effect custody or the incumbent common WSF lease.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started notifying refresh must execute or intentionally leave its shared lease"]
pub enum WsfNotifyingRefreshStart {
    Started(RunningWsfNotifyingRefresh),
    Busy(BusyLease),
}

/// Keep lifecycle denial separate from shared-lease arithmetic failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfNotifyingRefreshStartError {
    Admission(AdmissionError),
    Lease(FinishError),
}

impl PreparedWsfNotifyingRefresh {
    /// Revalidate the startup owner before acquiring the existing `wsf-refresh` row.
    pub fn start(
        self,
        scheduler: &SchedulerOwnership,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<WsfNotifyingRefreshStart, WsfNotifyingRefreshStartError> {
        scheduler
            .validate(self.ticket)
            .map_err(WsfNotifyingRefreshStartError::Admission)?;
        // preserve shared-row acquisition outcomes
        match lease
            .acquire(now_ms, token, self.ticket.epoch())
            .map_err(WsfNotifyingRefreshStartError::Lease)?
        {
            AcquireDecision::Started(guard) => Ok(WsfNotifyingRefreshStart::Started(
                RunningWsfNotifyingRefresh { guard },
            )),
            AcquireDecision::Busy(busy) => Ok(WsfNotifyingRefreshStart::Busy(busy)),
        }
    }
}

/// Name the exact awaited child whose error stopped the startup composite.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfNotifyingRefreshPhase {
    Long,
    NotificationCapableShort,
    ScheduleCache,
}

/// Preserve the original child error together with its ordered phase.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfNotifyingRefreshError<E> {
    pub phase: WsfNotifyingRefreshPhase,
    pub source: E,
}

/// Adapt existing tasks without exposing a second notification-send boundary.
pub trait WsfNotifyingRefreshEffects {
    type Error;

    /// Invoke the existing long-refresh task and await its completion.
    fn run_long_refresh(&mut self) -> Result<(), Self::Error>;

    /// Invoke the existing short task with its scheduler-active notifying codec.
    fn run_short_refresh(
        &mut self,
        invocation: WsfShortRefreshInvocation,
    ) -> Result<(), Self::Error>;

    /// Invoke the existing schedule-cache refresh task and await its completion.
    fn run_schedule_cache_refresh(&mut self) -> Result<(), Self::Error>;
}

/// Own the common WSF lease while the three existing tasks run serially.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a running notifying refresh must execute or leave the shared lease to expire"]
pub struct RunningWsfNotifyingRefresh {
    guard: LeaseGuard,
}

impl RunningWsfNotifyingRefresh {
    /// Expose the common row token without creating a startup-only lock.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew only the still-owned common WSF row through the ordinary heartbeat.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Await long, notification-capable short, and schedules in source order.
    pub fn execute<E: WsfNotifyingRefreshEffects>(
        self,
        effects: &mut E,
    ) -> CompletedWsfNotifyingRefresh<E::Error> {
        let outcome = run_wsf_notifying_refresh(effects);
        CompletedWsfNotifyingRefresh {
            guard: self.guard,
            outcome,
        }
    }
}

/// Run each existing task once and stop immediately on its first error.
fn run_wsf_notifying_refresh<E: WsfNotifyingRefreshEffects>(
    effects: &mut E,
) -> Result<(), WsfNotifyingRefreshError<E::Error>> {
    let mut next = Some(WsfNotifyingRefreshPhase::Long);
    // advance only after the currently awaited child succeeds
    while let Some(phase) = next {
        run_wsf_notifying_refresh_phase(phase, effects)?;
        next = next_wsf_notifying_refresh_phase(phase);
    }
    Ok(())
}

/// Invoke one exact child through the existing notifying composition contract.
pub(super) fn run_wsf_notifying_refresh_phase<E: WsfNotifyingRefreshEffects>(
    phase: WsfNotifyingRefreshPhase,
    effects: &mut E,
) -> Result<(), WsfNotifyingRefreshError<E::Error>> {
    // keep the source child mapping centralized for both lease entry paths
    match phase {
        WsfNotifyingRefreshPhase::Long => effects.run_long_refresh(),
        WsfNotifyingRefreshPhase::NotificationCapableShort => {
            effects.run_short_refresh(WSF_NOTIFYING_REFRESH.short_invocation)
        }
        WsfNotifyingRefreshPhase::ScheduleCache => effects.run_schedule_cache_refresh(),
    }
    .map_err(|source| WsfNotifyingRefreshError { phase, source })
}

/// Return only the source-ordered successor for one completed child.
pub(super) const fn next_wsf_notifying_refresh_phase(
    phase: WsfNotifyingRefreshPhase,
) -> Option<WsfNotifyingRefreshPhase> {
    // the final schedules child has no successor or implicit retry
    match phase {
        WsfNotifyingRefreshPhase::Long => Some(WsfNotifyingRefreshPhase::NotificationCapableShort),
        WsfNotifyingRefreshPhase::NotificationCapableShort => {
            Some(WsfNotifyingRefreshPhase::ScheduleCache)
        }
        WsfNotifyingRefreshPhase::ScheduleCache => None,
    }
}

/// Retain the child outcome until the token-fenced terminal write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a completed notifying refresh must receive a shared-lease terminal decision"]
pub struct CompletedWsfNotifyingRefresh<E> {
    guard: LeaseGuard,
    outcome: Result<(), WsfNotifyingRefreshError<E>>,
}

impl<E> CompletedWsfNotifyingRefresh<E> {
    /// Finish succeeded or failed without retrying any completed child task.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (
        Result<(), WsfNotifyingRefreshError<E>>,
        Result<(), FinishError>,
    ) {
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
    use super::super::ownership::{OwnerEpoch, SchedulerState};
    use super::super::push_queue_submit::PUSH_QUEUE_SUBMIT;
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const PUSH_SOURCE: &str = include_str!("../../../server/lib/push.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");
    const FIRST_TOKEN: LeaseToken = LeaseToken([73; 16]);
    const OTHER_WSF_TOKEN: LeaseToken = LeaseToken([74; 16]);

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Long,
        Short(WsfShortRefreshInvocation),
        ScheduleCache,
    }

    struct FakeEffects {
        calls: Vec<Call>,
        fail: Option<WsfNotifyingRefreshPhase>,
    }

    impl FakeEffects {
        /// Construct one deterministic child-task adapter.
        fn with_failure(fail: Option<WsfNotifyingRefreshPhase>) -> Self {
            Self {
                calls: vec![],
                fail,
            }
        }

        /// Record one child invocation and return its configured result.
        fn record(
            &mut self,
            call: Call,
            phase: WsfNotifyingRefreshPhase,
        ) -> Result<(), &'static str> {
            self.calls.push(call);
            // return only the configured child failure
            if self.fail == Some(phase) {
                return Err("child failed");
            }
            Ok(())
        }
    }

    impl WsfNotifyingRefreshEffects for FakeEffects {
        type Error = &'static str;

        /// Stand in for the existing long task.
        fn run_long_refresh(&mut self) -> Result<(), Self::Error> {
            self.record(Call::Long, WsfNotifyingRefreshPhase::Long)
        }

        /// Capture the exact existing short invocation codec.
        fn run_short_refresh(
            &mut self,
            invocation: WsfShortRefreshInvocation,
        ) -> Result<(), Self::Error> {
            self.record(
                Call::Short(invocation),
                WsfNotifyingRefreshPhase::NotificationCapableShort,
            )
        }

        /// Stand in for the existing schedule task.
        fn run_schedule_cache_refresh(&mut self) -> Result<(), Self::Error> {
            self.record(Call::ScheduleCache, WsfNotifyingRefreshPhase::ScheduleCache)
        }
    }

    /// Construct one active scheduler owner.
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }

    /// Extract one acquired common-lease handle.
    fn running(start: WsfNotifyingRefreshStart) -> RunningWsfNotifyingRefresh {
        let WsfNotifyingRefreshStart::Started(running) = start else {
            panic!("notifying fixture must acquire the common WSF row");
        };
        running
    }

    /// Locate source fragments so their relative order can be asserted.
    fn source_index(source: &str, needle: &str) -> usize {
        source
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"))
    }

    /// bind startup admission, source settlement and final provider custody
    #[test]
    fn metadata_matches_registry_startup_and_final_push_boundary() {
        assert_eq!(WSF_NOTIFYING_REFRESH.lease_operation, "wsf-refresh");
        assert_eq!(
            WSF_NOTIFYING_REFRESH.short_invocation,
            WsfShortRefreshInvocation::SchedulerActiveNotifying
        );
        assert_eq!(
            WSF_NOTIFYING_REFRESH.retry,
            "no job retry; provider acceptance is not delivery"
        );
        assert!(ADMIN_SOURCE.contains("\"wsf-notifying-refresh\": {"));
        assert!(ADMIN_SOURCE.contains("adminAllowed: false"));
        assert!(ADMIN_SOURCE.contains("WSF_LEASE_OPERATIONS.has(operation) ? \"wsf-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.wsf-notifying-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"scheduler-active\""));
        assert!(SERVER_SOURCE.contains("beginOperationInBackground(\"wsf-notifying-refresh\")"));
        // the notifying owner alone hands its capture into the short refresh
        assert!(WSF_SOURCE.contains("await runShortRefreshWithOverlapGuard({ notifications });"));
        let run_start = source_index(ADMIN_SOURCE, "export const runAdminOperation = async");
        let run = &ADMIN_SOURCE[run_start..];
        let capture = source_index(run, "runner?.reserveNotificationRefresh()");
        let refresh = source_index(run, "await operationRegistry[operation].run(capture)");
        let ownership = source_index(run, "outcome.status === \"succeeded\" && !leaseOwnershipLost");
        let settle = source_index(run, "await settleNotificationOperation(");
        let commit = source_index(run, "runner.commitNotificationRefresh(capture)");
        assert!(capture < refresh && refresh < ownership && ownership < settle && settle < commit);

        // source observations and release of the exact token share one transaction
        let settle_start = source_index(ADMIN_SOURCE, "const settleNotificationOperation = async");
        let settle = &ADMIN_SOURCE[settle_start..];
        let transaction = source_index(settle, "return db.transaction(async (transaction) =>");
        let token = source_index(settle, "where: { operation, leaseToken: token, status: \"running\" }");
        let stage = source_index(settle, "await stageNotificationPhases(");
        let release = source_index(settle, "await row.update(");
        assert!(transaction < token && token < stage && stage < release);
        assert_eq!(
            PUSH_QUEUE_SUBMIT.notifications,
            "final shared policy is checked before every Firebase submission; accepted means provider acceptance only"
        );
        // one final phase read supplies pause and current origin expiry
        let physical_start = source_index(PUSH_SOURCE, "export const submitPhysicalPush = async");
        let physical = &PUSH_SOURCE[physical_start..];
        let (physical, _) = physical.split_once("\n};").unwrap();
        let pause = source_index(physical, "await getNotificationPolicy()).paused");
        let authority = source_index(physical, "const phase = await readPhaseAuthority();");
        let phase_pause = source_index(physical, "if (phase.paused)");
        let phase_scope = source_index(physical, "if (!phase.expiresAt)");
        let expiry_cap = source_index(physical, "Math.min(expiresAt.getTime(), phase.expiresAt.getTime())");
        let remaining = source_index(physical, "const remainingMs = expiresAt.getTime() - Date.now();");
        let ownership = source_index(physical, "const owned = stillOwned();");
        let custody = source_index(physical, "if (remainingMs < 1000 || !owned)");
        let submit = source_index(physical, "const response = await fetch(");
        let endpoint = source_index(physical, "https://fcm.googleapis.com/v1/projects/${providerProject}/messages:send");
        assert!(pause < authority && authority < phase_pause && phase_pause < phase_scope);
        assert!(phase_scope < expiry_cap && expiry_cap < remaining && remaining < ownership);
        assert!(ownership < custody && custody < submit && submit < endpoint);
        assert!(!physical[remaining..submit].contains("await "));
    }

    /// Prove source and Rust both await long, notifying short, then schedules.
    #[test]
    fn success_runs_children_once_in_source_order() {
        let notifying = &ADMIN_SOURCE[source_index(ADMIN_SOURCE, "\"wsf-notifying-refresh\": {")..];
        let (notifying, _) = notifying.split_once("\n};").unwrap();
        let long = source_index(notifying, "await updateLong(notifications);");
        let short = source_index(notifying, "await updateShort(notifications);");
        let schedule = source_index(notifying, "await updateScheduleCache();");
        assert!(long < short && short < schedule);

        let scheduler = active_scheduler(4);
        let mut lease = AdminOperationLease::idle();
        let running = running(
            WSF_NOTIFYING_REFRESH
                .prepare_startup(&scheduler)
                .unwrap()
                .start(&scheduler, &mut lease, 0, FIRST_TOKEN)
                .unwrap(),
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
            vec![
                Call::Long,
                Call::Short(WsfShortRefreshInvocation::SchedulerActiveNotifying),
                Call::ScheduleCache,
            ]
        );
        assert_eq!(lease.status, OperationStatus::Succeeded);
    }

    /// Reject stale startup ownership before the shared row can change.
    #[test]
    fn startup_admission_is_revalidated_before_common_lease() {
        let mut scheduler = active_scheduler(5);
        let prepared = WSF_NOTIFYING_REFRESH.prepare_startup(&scheduler).unwrap();
        scheduler.lose_owner(OwnerEpoch::new(5)).unwrap();
        let mut lease = AdminOperationLease::idle();
        assert_eq!(
            prepared.start(&scheduler, &mut lease, 0, FIRST_TOKEN),
            Err(WsfNotifyingRefreshStartError::Admission(
                AdmissionError::Closed(SchedulerState::SchedulerLost)
            ))
        );
        assert_eq!(lease, AdminOperationLease::idle());
    }

    /// Stop at each failing await without retrying or launching later work.
    #[test]
    fn each_child_failure_short_circuits_and_finishes_failed() {
        let fixtures = [
            (WsfNotifyingRefreshPhase::Long, vec![Call::Long]),
            (
                WsfNotifyingRefreshPhase::NotificationCapableShort,
                vec![
                    Call::Long,
                    Call::Short(WsfShortRefreshInvocation::SchedulerActiveNotifying),
                ],
            ),
            (
                WsfNotifyingRefreshPhase::ScheduleCache,
                vec![
                    Call::Long,
                    Call::Short(WsfShortRefreshInvocation::SchedulerActiveNotifying),
                    Call::ScheduleCache,
                ],
            ),
        ];
        // prove each await is the only possible stopping boundary
        for (index, (failed_phase, expected_calls)) in fixtures.into_iter().enumerate() {
            let scheduler = active_scheduler(index as u64 + 10);
            let mut lease = AdminOperationLease::idle();
            let running = running(
                WSF_NOTIFYING_REFRESH
                    .prepare_startup(&scheduler)
                    .unwrap()
                    .start(&scheduler, &mut lease, 0, LeaseToken([index as u8 + 1; 16]))
                    .unwrap(),
            );
            let mut effects = FakeEffects::with_failure(Some(failed_phase));
            let (outcome, terminal) = running.execute(&mut effects).finish(&mut lease, 10);
            assert_eq!(
                outcome,
                Err(WsfNotifyingRefreshError {
                    phase: failed_phase,
                    source: "child failed",
                })
            );
            assert_eq!(terminal, Ok(()));
            assert_eq!(effects.calls, expected_calls);
            assert_eq!(lease.status, OperationStatus::Failed);
        }
    }

    /// Contend with all other WSF operations through the same registry row.
    #[test]
    fn live_common_wsf_incumbent_exposes_no_effect_handle() {
        let scheduler = active_scheduler(20);
        let mut lease = AdminOperationLease::idle();
        lease
            .acquire(0, OTHER_WSF_TOKEN, OwnerEpoch::new(99))
            .unwrap();
        assert_eq!(
            WSF_NOTIFYING_REFRESH
                .prepare_startup(&scheduler)
                .unwrap()
                .start(&scheduler, &mut lease, 1, FIRST_TOKEN),
            Ok(WsfNotifyingRefreshStart::Busy(BusyLease {
                expires_at_ms: ADMIN_OPERATION_LEASE_MS,
                started_at_ms: Some(0),
            }))
        );
        assert_eq!(lease.token(), Some(OTHER_WSF_TOKEN));
    }

    /// Refuse a stale terminal write after the common row has a replacement owner.
    #[test]
    fn stale_notifying_refresh_cannot_finish_over_replacement_owner() {
        let scheduler = active_scheduler(21);
        let mut lease = AdminOperationLease::idle();
        let running = running(
            WSF_NOTIFYING_REFRESH
                .prepare_startup(&scheduler)
                .unwrap()
                .start(&scheduler, &mut lease, 0, FIRST_TOKEN)
                .unwrap(),
        );
        let mut effects = FakeEffects::with_failure(None);
        let completed = running.execute(&mut effects);
        // replace the expired row before the stale completion arrives
        let replacement = match lease
            .acquire(
                ADMIN_OPERATION_LEASE_MS,
                OTHER_WSF_TOKEN,
                OwnerEpoch::new(22),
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
