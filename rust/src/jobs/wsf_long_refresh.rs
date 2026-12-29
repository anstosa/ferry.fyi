//! Five-minute WSF camera, vessel, route, and terminal refresh orchestration.

use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::schedule::TimeZone;

/// Preserve the exact twelve-times-per-hour server-local cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FiveMinuteCadence {
    pub minutes: [u8; 12],
    pub second: u8,
    pub time_zone: TimeZone,
}

/// Distinguish the registry callers without changing the shared operation behavior.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongRefreshInvocation {
    SchedulerActive,
    SchedulerFallback,
    Manual,
}

/// Preserve registry, cadence, lease, notification, retry, and shutdown policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfLongRefreshJob {
    pub cadence: FiveMinuteCadence,
    pub entrypoint_selector: &'static str,
    pub job_id: &'static str,
    pub lease_operation: &'static str,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const WSF_LONG_REFRESH: WsfLongRefreshJob = WsfLongRefreshJob {
    cadence: FiveMinuteCadence {
        minutes: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55],
        second: 0,
        time_zone: TimeZone::ServerLocal,
    },
    entrypoint_selector: "all-web-entrypoints",
    job_id: "job.wsf-long-refresh",
    lease_operation: "wsf-refresh",
    notifications: "none",
    registry_operation: "wsf-long-refresh",
    retry: "no automatic retry",
    shutdown: "tracked only when invoked through the server background registry",
};

/// Fence provider completions to the exact process-local long refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfLongRefreshToken(u64);

/// Identify the two provider calls started before the Promise-all barrier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongParallelBranch {
    Cameras,
    Vessels,
}

/// Report whether a parallel provider promise settled during initiation.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfLongBranchStart<E> {
    Completed,
    Pending,
    Failed(E),
}

/// Name the exact rejecting phase of the long refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongRefreshPhase {
    Cameras,
    Vessels,
    Routes,
    Terminals,
}

/// Attach the original effect error to its rejecting phase.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfLongRefreshError<E> {
    pub phase: WsfLongRefreshPhase,
    pub source: E,
}

/// Report foreground completion or an explicitly still-running provider barrier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongRefreshProgress {
    Completed,
    Pending(WsfLongRefreshToken),
}

/// Report accepted or stale asynchronous branch completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfLongCompletion {
    Completed,
    StillPending,
    Ignored,
}

/// Keep warming, readiness, and each ordered provider boundary injectable.
pub trait WsfLongRefreshEffects {
    type Error;

    /// Publish the warming flag before provider initiation and clear it in every terminal path.
    fn set_warming(&mut self, warming: bool);

    /// Initiate the camera promise before initiating the vessel promise.
    fn start_cameras(&mut self, token: WsfLongRefreshToken) -> WsfLongBranchStart<Self::Error>;

    /// Initiate the vessel promise before waiting for either parallel branch.
    fn start_vessels(&mut self, token: WsfLongRefreshToken) -> WsfLongBranchStart<Self::Error>;

    /// Refresh routes only after both camera and vessel promises fulfill.
    fn update_routes(&mut self) -> Result<(), Self::Error>;

    /// Refresh terminals only after routes fulfill.
    fn update_terminals(&mut self) -> Result<(), Self::Error>;

    /// Publish core readiness only after terminals fulfill.
    fn set_core_ready(&mut self, ready: bool);
}

/// Track the process-local promise guard and the parallel barrier it owns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfLongRefreshState {
    active: Option<ActiveWsfLongRefresh>,
    next_token: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ActiveWsfLongRefresh {
    cameras: ParallelBranchState,
    token: WsfLongRefreshToken,
    vessels: ParallelBranchState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ParallelBranchState {
    NotStarted,
    Pending,
    Completed,
}

impl WsfLongRefreshState {
    /// Construct the module-level null-promise state.
    pub const fn idle() -> Self {
        Self {
            active: None,
            next_token: 1,
        }
    }

    /// Expose the process-local overlap guard without exposing its token.
    pub const fn is_in_flight(&self) -> bool {
        self.active.is_some()
    }

    /// Accept one provider completion and run dependent work only after the full barrier.
    pub fn complete_branch<E: WsfLongRefreshEffects>(
        &mut self,
        effects: &mut E,
        token: WsfLongRefreshToken,
        branch: WsfLongParallelBranch,
        result: Result<(), E::Error>,
    ) -> Result<WsfLongCompletion, WsfLongRefreshError<E::Error>> {
        let Some(active) = self.active.as_mut() else {
            return Ok(WsfLongCompletion::Ignored);
        };
        // a prior cycle or already-settled branch cannot mutate the current barrier
        if active.token != token || active.branch(branch) != ParallelBranchState::Pending {
            return Ok(WsfLongCompletion::Ignored);
        }
        // Promise-all rejects immediately when either pending branch rejects
        if let Err(source) = result {
            let phase = branch.phase();
            self.finish(token);
            effects.set_warming(false);
            return Err(WsfLongRefreshError { phase, source });
        }
        active.set_branch(branch, ParallelBranchState::Completed);
        // dependent work remains blocked until both parallel promises fulfill
        if !active.barrier_complete() {
            return Ok(WsfLongCompletion::StillPending);
        }
        advance_after_barrier(self, effects, token)?;
        Ok(WsfLongCompletion::Completed)
    }

    /// Check one callback identity before an outer authority gate can mutate its run.
    pub(super) fn accepts_completion(
        &self,
        token: WsfLongRefreshToken,
        branch: WsfLongParallelBranch,
    ) -> bool {
        // only the exact active generation and still-pending branch may settle
        match self.active {
            Some(active) => {
                active.token == token && active.branch(branch) == ParallelBranchState::Pending
            }
            None => false,
        }
    }

    /// Abandon one exact generation after outer authority loss without provider work.
    pub(super) fn abandon<E: WsfLongRefreshEffects>(
        &mut self,
        effects: &mut E,
        token: WsfLongRefreshToken,
    ) -> bool {
        // a stale authority failure must never release or cool a newer generation
        if !self.finish(token) {
            return false;
        }
        effects.set_warming(false);
        true
    }

    /// Reserve the local overlap guard before any provider effect starts.
    fn reserve(&mut self) -> Option<WsfLongRefreshToken> {
        // an existing promise resolves the new invocation as a successful skip
        if self.active.is_some() {
            return None;
        }
        let token = WsfLongRefreshToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("WSF long-refresh token space exhausted");
        self.active = Some(ActiveWsfLongRefresh {
            cameras: ParallelBranchState::NotStarted,
            token,
            vessels: ParallelBranchState::NotStarted,
        });
        Some(token)
    }

    /// Clear only the exact local promise guard that reached a terminal path.
    pub(super) fn finish(&mut self, token: WsfLongRefreshToken) -> bool {
        // a stale completion must never release a newer refresh
        if self.active.map(|active| active.token) != Some(token) {
            return false;
        }
        self.active = None;
        true
    }
}

impl ActiveWsfLongRefresh {
    /// Read one branch state through the typed branch identity.
    const fn branch(self, branch: WsfLongParallelBranch) -> ParallelBranchState {
        // keep branch selection in one total match
        match branch {
            WsfLongParallelBranch::Cameras => self.cameras,
            WsfLongParallelBranch::Vessels => self.vessels,
        }
    }

    /// Update one branch state through the typed branch identity.
    fn set_branch(&mut self, branch: WsfLongParallelBranch, state: ParallelBranchState) {
        // keep branch mutation in one total match
        match branch {
            WsfLongParallelBranch::Cameras => self.cameras = state,
            WsfLongParallelBranch::Vessels => self.vessels = state,
        }
    }

    /// Require both parallel promises to fulfill before route work starts.
    fn barrier_complete(self) -> bool {
        self.cameras == ParallelBranchState::Completed
            && self.vessels == ParallelBranchState::Completed
    }
}

impl WsfLongParallelBranch {
    /// Map a rejecting provider branch to the public phase contract.
    const fn phase(self) -> WsfLongRefreshPhase {
        // preserve camera and vessel errors as separate observable phases
        match self {
            Self::Cameras => WsfLongRefreshPhase::Cameras,
            Self::Vessels => WsfLongRefreshPhase::Vessels,
        }
    }
}

/// Hold admission and the local guard until provider initiation or explicit cancellation.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started long refresh must run or explicitly release its local overlap guard"]
pub struct RunningWsfLongRefresh {
    ticket: AdmissionTicket,
    token: WsfLongRefreshToken,
}

impl RunningWsfLongRefresh {
    /// Release a never-run local guard without changing warming or readiness.
    pub fn cancel(self, state: &mut WsfLongRefreshState) {
        state.finish(self.token);
    }

    /// Revalidate the exact reservation before an actual async owner begins physical work.
    pub(super) fn begin_async(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
    ) -> Result<WsfLongRefreshToken, AdmissionError> {
        // ownership loss before warming proves no long-refresh effect started
        if let Err(error) = scheduler.validate(self.ticket) {
            state.finish(self.token);
            return Err(error);
        }
        Ok(self.token)
    }

    /// Revalidate admission, start both parallel branches, and advance fulfilled work.
    pub fn run<E: WsfLongRefreshEffects>(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
    ) -> Result<WsfLongRefreshProgress, WsfLongRefreshRunError<E::Error>> {
        let token = self
            .begin_async(scheduler, state)
            .map_err(WsfLongRefreshRunError::Admission)?;
        effects.set_warming(true);
        let cameras = effects.start_cameras(token);
        let vessels = effects.start_vessels(token);
        resolve_parallel_starts(state, effects, token, cameras, vessels)
            .map_err(WsfLongRefreshRunError::Effect)
    }
}

/// Keep stale scheduler admission separate from provider or persistence failure.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfLongRefreshRunError<E> {
    Admission(AdmissionError),
    Effect(WsfLongRefreshError<E>),
}

/// Return either a new local invocation or the successful overlap skip.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfLongRefreshStart {
    Started(RunningWsfLongRefresh),
    Overlapping,
}

impl WsfLongRefreshJob {
    /// Admit a registry invocation after its caller acquires the shared WSF lease.
    pub fn start(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        _invocation: WsfLongRefreshInvocation,
    ) -> Result<WsfLongRefreshStart, AdmissionError> {
        let ticket = scheduler.admit()?;
        let Some(token) = state.reserve() else {
            return Ok(WsfLongRefreshStart::Overlapping);
        };
        Ok(WsfLongRefreshStart::Started(RunningWsfLongRefresh {
            ticket,
            token,
        }))
    }
}

/// Resolve the Promise-all starts while preserving camera rejection precedence.
fn resolve_parallel_starts<E: WsfLongRefreshEffects>(
    state: &mut WsfLongRefreshState,
    effects: &mut E,
    token: WsfLongRefreshToken,
    cameras: WsfLongBranchStart<E::Error>,
    vessels: WsfLongBranchStart<E::Error>,
) -> Result<WsfLongRefreshProgress, WsfLongRefreshError<E::Error>> {
    // both provider calls are initiated before either settlement is interpreted
    match (cameras, vessels) {
        (WsfLongBranchStart::Failed(source), _) => {
            fail_refresh(state, effects, token, WsfLongRefreshPhase::Cameras, source)
        }
        (_, WsfLongBranchStart::Failed(source)) => {
            fail_refresh(state, effects, token, WsfLongRefreshPhase::Vessels, source)
        }
        (cameras, vessels) => {
            let active = state
                .active
                .as_mut()
                .expect("running long refresh retains its local guard");
            active.cameras = branch_state(cameras);
            active.vessels = branch_state(vessels);
            // fulfilled parallel starts immediately enter the dependent chain
            if active.barrier_complete() {
                advance_after_barrier(state, effects, token)?;
                Ok(WsfLongRefreshProgress::Completed)
            } else {
                Ok(WsfLongRefreshProgress::Pending(token))
            }
        }
    }
}

/// Convert a nonfailed initiation result into its stored barrier state.
fn branch_state<E>(start: WsfLongBranchStart<E>) -> ParallelBranchState {
    // failed starts are consumed before this conversion
    match start {
        WsfLongBranchStart::Completed => ParallelBranchState::Completed,
        WsfLongBranchStart::Pending => ParallelBranchState::Pending,
        WsfLongBranchStart::Failed(_) => unreachable!("failed branch already resolved"),
    }
}

/// Run routes, terminals, and readiness after both parallel branches fulfill.
fn advance_after_barrier<E: WsfLongRefreshEffects>(
    state: &mut WsfLongRefreshState,
    effects: &mut E,
    token: WsfLongRefreshToken,
) -> Result<(), WsfLongRefreshError<E::Error>> {
    // route failure rejects before terminal or readiness work
    if let Err(source) = effects.update_routes() {
        return fail_refresh(state, effects, token, WsfLongRefreshPhase::Routes, source);
    }
    // terminal failure rejects before readiness publication
    if let Err(source) = effects.update_terminals() {
        return fail_refresh(
            state,
            effects,
            token,
            WsfLongRefreshPhase::Terminals,
            source,
        );
    }
    effects.set_core_ready(true);
    state.finish(token);
    effects.set_warming(false);
    Ok(())
}

/// Clear the local guard and warming flag on every rejecting path.
fn fail_refresh<E: WsfLongRefreshEffects, R>(
    state: &mut WsfLongRefreshState,
    effects: &mut E,
    token: WsfLongRefreshToken,
    phase: WsfLongRefreshPhase,
    source: E::Error,
) -> Result<R, WsfLongRefreshError<E::Error>> {
    state.finish(token);
    effects.set_warming(false);
    Err(WsfLongRefreshError { phase, source })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::{OwnerEpoch, SchedulerState};

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_OPERATIONS: &str = include_str!("../../../server/lib/admin/operations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");
    const WSF_TEST: &str = include_str!("../../../tests/server/wsf-refresh.test.ts");

    // prove the two scheduler modes and manual path share one registry lease
    #[test]
    fn metadata_matches_registry_and_scheduler_sources() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.wsf-long-refresh\""));
        assert!(
            CANONICAL_OPERATIONS
                .contains("lease: \"shared WSF registry lease plus process-local overlap guard\"")
        );
        assert!(CANONICAL_OPERATIONS.contains("notifications: \"none\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"scheduler-active\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"scheduler-fallback\""));
        assert!(NODE_OPERATIONS.contains("\"wsf-long-refresh\""));
        assert!(NODE_OPERATIONS.contains("? \"wsf-refresh\" : operation"));
        assert!(SERVER_SOURCE.contains("runOperationInBackground(\"wsf-long-refresh\")"));
        assert_eq!(WSF_LONG_REFRESH.lease_operation, "wsf-refresh");
        assert_eq!(
            WSF_LONG_REFRESH.lease_operation,
            crate::wsf_short_refresh::WSF_SHORT_REFRESH.lease_operation
        );
        assert_eq!(
            WSF_LONG_REFRESH.cadence.minutes,
            [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55]
        );
        assert_eq!(WSF_LONG_REFRESH.cadence.second, 0);
    }

    // prove the fulfilled path preserves the parallel barrier and dependent order
    #[test]
    fn fulfilled_parallel_branches_run_routes_terminals_and_readiness_in_order() {
        let scheduler = active_scheduler(100);
        let mut state = WsfLongRefreshState::idle();
        let running = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success();
        let progress = running.run(&scheduler, &mut state, &mut effects).unwrap();
        assert_eq!(progress, WsfLongRefreshProgress::Completed);
        assert_eq!(
            effects.calls,
            vec![
                Call::Warming(true),
                Call::Cameras,
                Call::Vessels,
                Call::Routes,
                Call::Terminals,
                Call::Ready(true),
                Call::Warming(false),
            ]
        );
        assert!(!state.is_in_flight());
        assert!(WSF_SOURCE.contains("await Promise.all([updateCameras(), updateVessels()]);"));
        assert!(WSF_SOURCE.contains("await updateRoutes();"));
        // preserve terminal work with optional owner capture after routes
        assert!(WSF_SOURCE.contains(
            "await updateTerminals(notifications ? { notifications } : undefined);"
        ));
        assert!(WSF_SOURCE.contains("setWsfCoreReady(true);"));
    }

    // prove overlap is a resolved skip rather than a join with the active promise
    #[test]
    fn overlapping_invocation_returns_immediately_while_first_cycle_remains_owned() {
        let scheduler = active_scheduler(101);
        let mut state = WsfLongRefreshState::idle();
        let running = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerFallback,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success();
        effects.camera_start = BranchFixture::Pending;
        effects.vessel_start = BranchFixture::Pending;
        let progress = running.run(&scheduler, &mut state, &mut effects).unwrap();
        let WsfLongRefreshProgress::Pending(token) = progress else {
            panic!("both pending branches must retain the local guard");
        };
        let overlap = WSF_LONG_REFRESH
            .start(&scheduler, &mut state, WsfLongRefreshInvocation::Manual)
            .unwrap();
        assert_eq!(overlap, WsfLongRefreshStart::Overlapping);
        assert!(state.is_in_flight());
        assert!(WSF_SOURCE.contains("Skipped long WSF refresh; previous refresh is still running"));
        assert_eq!(
            state
                .complete_branch(&mut effects, token, WsfLongParallelBranch::Cameras, Ok(()))
                .unwrap(),
            WsfLongCompletion::StillPending
        );
        assert_eq!(
            state
                .complete_branch(&mut effects, token, WsfLongParallelBranch::Vessels, Ok(()))
                .unwrap(),
            WsfLongCompletion::Completed
        );
        assert!(!state.is_in_flight());
    }

    // prove rejected camera work still initiates vessels and clears warming
    #[test]
    fn camera_rejection_starts_vessels_but_blocks_dependent_work() {
        let scheduler = active_scheduler(102);
        let mut state = WsfLongRefreshState::idle();
        let running = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success();
        effects.camera_start = BranchFixture::Failed("camera");
        effects.vessel_start = BranchFixture::Pending;
        let error = running
            .run(&scheduler, &mut state, &mut effects)
            .unwrap_err();
        assert_eq!(
            error,
            WsfLongRefreshRunError::Effect(WsfLongRefreshError {
                phase: WsfLongRefreshPhase::Cameras,
                source: "camera",
            })
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Warming(true),
                Call::Cameras,
                Call::Vessels,
                Call::Warming(false),
            ]
        );
        assert!(!state.is_in_flight());
        assert!(WSF_TEST.contains("clears warming state when long refresh fails"));
    }

    // prove an asynchronous rejection clears ownership and ignores its late sibling
    #[test]
    fn pending_rejection_clears_guard_and_late_sibling_completion_is_ignored() {
        let scheduler = active_scheduler(103);
        let mut state = WsfLongRefreshState::idle();
        let running = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success();
        effects.camera_start = BranchFixture::Pending;
        effects.vessel_start = BranchFixture::Pending;
        let WsfLongRefreshProgress::Pending(token) =
            running.run(&scheduler, &mut state, &mut effects).unwrap()
        else {
            panic!("pending branches must expose their completion token");
        };
        let error = state
            .complete_branch(
                &mut effects,
                token,
                WsfLongParallelBranch::Vessels,
                Err("vessel"),
            )
            .unwrap_err();
        assert_eq!(error.phase, WsfLongRefreshPhase::Vessels);
        let calls_after_rejection = effects.calls.len();
        assert_eq!(
            state
                .complete_branch(&mut effects, token, WsfLongParallelBranch::Cameras, Ok(()))
                .unwrap(),
            WsfLongCompletion::Ignored
        );
        assert_eq!(effects.calls.len(), calls_after_rejection);
    }

    // prove outer authority loss cools only the exact pending local generation
    #[test]
    fn exact_abandon_clears_warming_without_releasing_a_newer_generation() {
        let scheduler = active_scheduler(107);
        let mut state = WsfLongRefreshState::idle();
        let running = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success();
        effects.camera_start = BranchFixture::Pending;
        effects.vessel_start = BranchFixture::Pending;
        let WsfLongRefreshProgress::Pending(old_token) =
            running.run(&scheduler, &mut state, &mut effects).unwrap()
        else {
            panic!("pending branches must expose their completion token");
        };
        assert!(state.abandon(&mut effects, old_token));
        assert_eq!(effects.calls.last(), Some(&Call::Warming(false)));
        assert!(!state.is_in_flight());

        let newer = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        effects.camera_start = BranchFixture::Pending;
        effects.vessel_start = BranchFixture::Pending;
        assert!(matches!(
            newer.run(&scheduler, &mut state, &mut effects).unwrap(),
            WsfLongRefreshProgress::Pending(_)
        ));
        let calls_before_stale_abandon = effects.calls.len();
        assert!(!state.abandon(&mut effects, old_token));
        assert_eq!(effects.calls.len(), calls_before_stale_abandon);
        assert!(state.is_in_flight());
    }

    // prove route and terminal failures never publish readiness and always clear warming
    #[test]
    fn dependent_failures_block_later_effects_and_clear_warming() {
        // exercise both sequential failure boundaries independently
        for (failure, phase, blocked) in [
            (Call::Routes, WsfLongRefreshPhase::Routes, Call::Terminals),
            (
                Call::Terminals,
                WsfLongRefreshPhase::Terminals,
                Call::Ready(true),
            ),
        ] {
            let scheduler = active_scheduler(104);
            let mut state = WsfLongRefreshState::idle();
            let running = started(
                WSF_LONG_REFRESH
                    .start(
                        &scheduler,
                        &mut state,
                        WsfLongRefreshInvocation::SchedulerActive,
                    )
                    .unwrap(),
            );
            let mut effects = FakeEffects::success();
            effects.fail = Some(failure);
            let error = running
                .run(&scheduler, &mut state, &mut effects)
                .unwrap_err();
            assert!(matches!(
                error,
                WsfLongRefreshRunError::Effect(WsfLongRefreshError {
                    phase: observed,
                    source: "effect",
                }) if observed == phase
            ));
            assert!(!effects.calls.contains(&blocked));
            assert_eq!(effects.calls.last(), Some(&Call::Warming(false)));
            assert!(!state.is_in_flight());
        }
    }

    // prove stale admission and explicit cancellation initiate no health or provider effects
    #[test]
    fn stale_or_cancelled_start_releases_guard_without_effects() {
        let mut scheduler = active_scheduler(105);
        let mut state = WsfLongRefreshState::idle();
        let running = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        scheduler.lose_owner(OwnerEpoch::new(105)).unwrap();
        let mut effects = FakeEffects::success();
        let error = running
            .run(&scheduler, &mut state, &mut effects)
            .unwrap_err();
        assert!(matches!(
            error,
            WsfLongRefreshRunError::Admission(AdmissionError::Closed(
                SchedulerState::SchedulerLost
            ))
        ));
        assert!(effects.calls.is_empty());
        assert!(!state.is_in_flight());

        scheduler
            .finish_takeover_quarantine(OwnerEpoch::new(105))
            .unwrap();
        scheduler.activate(OwnerEpoch::new(106)).unwrap();
        let cancelled = started(
            WSF_LONG_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfLongRefreshInvocation::SchedulerActive,
                )
                .unwrap(),
        );
        cancelled.cancel(&mut state);
        assert!(!state.is_in_flight());
        assert!(effects.calls.is_empty());
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Cameras,
        Ready(bool),
        Routes,
        Terminals,
        Vessels,
        Warming(bool),
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum BranchFixture {
        Completed,
        Pending,
        Failed(&'static str),
    }

    struct FakeEffects {
        calls: Vec<Call>,
        camera_start: BranchFixture,
        fail: Option<Call>,
        vessel_start: BranchFixture,
    }

    impl FakeEffects {
        /// Construct fully successful immediately fulfilled effects.
        fn success() -> Self {
            Self {
                calls: Vec::new(),
                camera_start: BranchFixture::Completed,
                fail: None,
                vessel_start: BranchFixture::Completed,
            }
        }

        /// Convert one deterministic fixture to the public initiation result.
        fn branch_start(fixture: BranchFixture) -> WsfLongBranchStart<&'static str> {
            // keep all fixture settlements explicit
            match fixture {
                BranchFixture::Completed => WsfLongBranchStart::Completed,
                BranchFixture::Pending => WsfLongBranchStart::Pending,
                BranchFixture::Failed(error) => WsfLongBranchStart::Failed(error),
            }
        }

        /// Fail only the selected sequential effect after recording it.
        fn sequential(&mut self, call: Call) -> Result<(), &'static str> {
            self.calls.push(call);
            // deterministic injection keeps failure assertions local
            if self.fail == Some(call) {
                return Err("effect");
            }
            Ok(())
        }
    }

    impl WsfLongRefreshEffects for FakeEffects {
        type Error = &'static str;

        /// Record warming transitions.
        fn set_warming(&mut self, warming: bool) {
            self.calls.push(Call::Warming(warming));
        }

        /// Record and settle camera initiation.
        fn start_cameras(
            &mut self,
            _token: WsfLongRefreshToken,
        ) -> WsfLongBranchStart<Self::Error> {
            self.calls.push(Call::Cameras);
            Self::branch_start(self.camera_start)
        }

        /// Record and settle vessel initiation.
        fn start_vessels(
            &mut self,
            _token: WsfLongRefreshToken,
        ) -> WsfLongBranchStart<Self::Error> {
            self.calls.push(Call::Vessels);
            Self::branch_start(self.vessel_start)
        }

        /// Record route work.
        fn update_routes(&mut self) -> Result<(), Self::Error> {
            self.sequential(Call::Routes)
        }

        /// Record terminal work.
        fn update_terminals(&mut self) -> Result<(), Self::Error> {
            self.sequential(Call::Terminals)
        }

        /// Record readiness publication.
        fn set_core_ready(&mut self, ready: bool) {
            self.calls.push(Call::Ready(ready));
        }
    }

    /// Build one active owner generation for isolated job tests.
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }

    /// Extract a new run while keeping overlap assertions concise.
    fn started(start: WsfLongRefreshStart) -> RunningWsfLongRefresh {
        // tests name overlap explicitly instead of silently accepting it
        match start {
            WsfLongRefreshStart::Started(running) => running,
            WsfLongRefreshStart::Overlapping => panic!("expected a new long refresh"),
        }
    }
}
