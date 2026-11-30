//! Execute one admitted demand-event refresh without acquiring another lease.

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    demand_event_refresh::{
        DEMAND_EVENT_DEFERRED_STARTUP_DELAY_MS, DEMAND_EVENT_REFRESH_POLICY,
        DemandEventRefreshBranch, DemandEventRefreshEffects, DemandEventRefreshProgress,
        DemandEventRefreshState, DemandEventRefreshToken, MajorSportsRefreshResult,
        RunningDemandEventRefresh, SchoolBreakRefreshResult, start_demand_event_refresh,
    },
    ownership::SchedulerOwnership,
};
use crate::api::admin_operations_route::AdminOperationName;

/// Preserve exact scheduler metadata or explicit manual provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventProvenance {
    Scheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// Name the actor state without exposing callback tokens or mutable lease custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventPhase {
    Ready,
    Pending,
    Terminal,
}

/// Carry one exact branch callback without making either provider replayable.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventCallback<E> {
    MajorSports {
        token: DemandEventRefreshToken,
        outcome: Result<MajorSportsRefreshResult, E>,
    },
    SchoolBreaks {
        token: DemandEventRefreshToken,
        outcome: Result<SchoolBreakRefreshResult, E>,
    },
}

/// Retain either the live Promise-all barrier or detached observation-only custody.
enum AdmittedDemandEventState {
    Ready,
    Pending(RunningDemandEventRefresh),
    Terminal {
        detached: Option<RunningDemandEventRefresh>,
        outcome: LeaseOutcome,
    },
}

/// Own the original admitted run while the two source branches settle.
#[must_use = "an admitted demand-event body must retain callback or terminal custody"]
pub struct AdmittedDemandEventRefresh {
    major_sports_token: Option<DemandEventRefreshToken>,
    school_break_token: Option<DemandEventRefreshToken>,
    provenance: AdmittedDemandEventProvenance,
    run: AdminOperationRun,
    state: AdmittedDemandEventState,
}

impl AdmittedDemandEventRefresh {
    /// Match the originating sports actor across live and observation-only phases.
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    pub(super) fn owns_major_sports(&self, token: DemandEventRefreshToken) -> bool {
        self.major_sports_token == Some(token)
    }

    /// Check one sports token without consuming callback or effect custody.
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    pub(super) fn has_pending_major_sports(&self, token: DemandEventRefreshToken) -> bool {
        // only the live outer barrier can authorize a response-driven continuation
        matches!(
            &self.state,
            AdmittedDemandEventState::Pending(running)
                if running.has_pending_major_sports(token)
        )
    }

    /// Match the originating school actor across live and observation-only phases.
    #[allow(
        dead_code,
        reason = "held school bridge has a separate composed checker"
    )]
    pub(super) fn owns_school_breaks(&self, token: DemandEventRefreshToken) -> bool {
        self.school_break_token == Some(token)
    }

    /// Check one school token without consuming callback or effect custody.
    #[allow(
        dead_code,
        reason = "held school bridge has a separate composed checker"
    )]
    pub(super) fn has_pending_school_breaks(&self, token: DemandEventRefreshToken) -> bool {
        // only the live outer barrier can authorize a response-driven continuation
        matches!(
            &self.state,
            AdmittedDemandEventState::Pending(running)
                if running.has_pending_school_breaks(token)
        )
    }

    /// Select only the sealed deferred-startup or nightly recurring scheduler sources.
    pub fn select_scheduler(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedDemandEventSchedulerSelection {
        let run = admitted.run();
        // logical and physical identity must remain the operation's dedicated row
        if run.requested_operation() != AdminOperationName::DemandEventsRefresh
            || run.lease_operation() != AdminOperationName::DemandEventsRefresh
            || !is_allowed_scheduler_source(admitted.metadata())
        {
            return AdmittedDemandEventSchedulerSelection::Rejected(admitted);
        }
        let (run, metadata) = admitted.into_parts();
        AdmittedDemandEventSchedulerSelection::Accepted(Self::new(
            run,
            AdmittedDemandEventProvenance::Scheduler(metadata),
        ))
    }

    /// Select an explicitly manual committed run without scheduler metadata.
    pub fn select_manual(run: AdminOperationRun) -> AdmittedDemandEventManualSelection {
        // manual selection accepts only the same logical and physical demand-event row
        if run.requested_operation() != AdminOperationName::DemandEventsRefresh
            || run.lease_operation() != AdminOperationName::DemandEventsRefresh
        {
            return AdmittedDemandEventManualSelection::Rejected(run);
        }
        AdmittedDemandEventManualSelection::Accepted(Self::new(
            run,
            AdmittedDemandEventProvenance::ManualAdmin,
        ))
    }

    /// Return explicit source provenance without synthesizing scheduler telemetry.
    pub const fn provenance(&self) -> AdmittedDemandEventProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the selected source supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual runs deliberately have no registration or scheduled-fire metadata
        match self.provenance {
            AdmittedDemandEventProvenance::Scheduler(metadata) => Some(metadata),
            AdmittedDemandEventProvenance::ManualAdmin => None,
        }
    }

    /// Borrow the original committed controller without exposing terminal mutation.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Report ready, pending or terminal state without exposing callback custody.
    pub const fn phase(&self) -> AdmittedDemandEventPhase {
        // project the private running handle onto one copyable discriminator
        match self.state {
            AdmittedDemandEventState::Ready => AdmittedDemandEventPhase::Ready,
            AdmittedDemandEventState::Pending(_) => AdmittedDemandEventPhase::Pending,
            AdmittedDemandEventState::Terminal { .. } => AdmittedDemandEventPhase::Terminal,
        }
    }

    /// Start sports then school once inside the original owner and lease gate.
    pub fn start<E: DemandEventRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut DemandEventRefreshState,
        effects: &mut E,
    ) -> AdmittedDemandEventStart {
        // terminal or already-started actors never replay either provider
        if !matches!(self.state, AdmittedDemandEventState::Ready) {
            return AdmittedDemandEventStart::NotReady {
                phase: self.phase(),
            };
        }
        let started = self
            .run
            .start_new_effect(scheduler, || start_demand_event_refresh(state, effects));
        // owner or lease admission failure occurs before the sports provider starts
        match started {
            Ok(running) => {
                self.major_sports_token = Some(running.major_sports_token());
                self.school_break_token = Some(running.school_break_token());
                self.state = AdmittedDemandEventState::Pending(running);
                AdmittedDemandEventStart::Started
            }
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed, None);
                AdmittedDemandEventStart::EffectAdmissionFailed(source)
            }
        }
    }

    /// Observe one exact callback after revalidating the original owner and run gate.
    pub fn observe_callback<E>(
        &mut self,
        scheduler: &SchedulerOwnership,
        callback: AdmittedDemandEventCallback<E>,
    ) -> AdmittedDemandEventObservation<E> {
        let prior = core::mem::replace(
            &mut self.state,
            AdmittedDemandEventState::Terminal {
                detached: None,
                outcome: LeaseOutcome::Failed,
            },
        );
        let AdmittedDemandEventState::Pending(mut running) = prior else {
            self.state = prior;
            return AdmittedDemandEventObservation::NotPending {
                callback,
                phase: self.phase(),
            };
        };
        // validation starts no provider work but closes promptly on owner or lease loss
        if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
            self.set_terminal(LeaseOutcome::Failed, Some(running));
            return AdmittedDemandEventObservation::AuthorityLost { callback, source };
        }
        let progress = observe_running_callback(&mut running, callback);
        // the outer body resolves or rejects once while unfinished siblings remain observable
        match progress_disposition(&progress) {
            DemandEventProgressDisposition::Pending => {
                self.state = AdmittedDemandEventState::Pending(running);
            }
            DemandEventProgressDisposition::Succeeded => {
                self.set_terminal(LeaseOutcome::Succeeded, None);
            }
            DemandEventProgressDisposition::Failed { retain_detached } => {
                self.set_terminal(LeaseOutcome::Failed, retain_detached.then_some(running));
            }
        }
        AdmittedDemandEventObservation::Observed(progress)
    }

    /// Start one exact sports follow-up while the original branch and lease remain live.
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    pub(super) fn start_major_sports_follow_up<T>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: DemandEventRefreshToken,
        start: impl FnOnce() -> T,
    ) -> Result<T, AdmittedDemandEventMajorSportsEffectError> {
        self.start_branch_follow_up(
            scheduler,
            token,
            DemandEventRefreshBranch::MajorSports,
            start,
        )
        .map_err(AdmittedDemandEventMajorSportsEffectError::from)
    }

    /// Start one exact school follow-up while the original branch and lease remain live.
    #[allow(
        dead_code,
        reason = "held school bridge has a separate composed checker"
    )]
    pub(super) fn start_school_break_follow_up<T>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: DemandEventRefreshToken,
        start: impl FnOnce() -> T,
    ) -> Result<T, AdmittedDemandEventSchoolBreakEffectError> {
        self.start_branch_follow_up(
            scheduler,
            token,
            DemandEventRefreshBranch::SchoolBreaks,
            start,
        )
        .map_err(AdmittedDemandEventSchoolBreakEffectError::from)
    }

    /// Revalidate a pending owner without consuming a provider callback.
    pub fn observe_owner(
        &mut self,
        scheduler: &SchedulerOwnership,
    ) -> AdmittedDemandEventOwnerObservation {
        // only a pending provider barrier has callback custody to detach
        if !matches!(self.state, AdmittedDemandEventState::Pending(_)) {
            return AdmittedDemandEventOwnerObservation::NotPending {
                phase: self.phase(),
            };
        }
        match self.run.start_new_effect(scheduler, || ()) {
            Ok(()) => AdmittedDemandEventOwnerObservation::Current,
            Err(source) => {
                self.detach_pending_after_loss();
                AdmittedDemandEventOwnerObservation::Lost(source)
            }
        }
    }

    /// Issue one ordinary join-tracked renewal on the original operation run.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one exact renewal and detach pending callbacks on confirmed loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // every non-confirmed extension closes new work but preserves callback observation
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.detach_pending_after_loss();
        }
        observed
    }

    /// Return the outer body decision independently from detached sibling settlement.
    pub const fn terminal_outcome(&self) -> Option<LeaseOutcome> {
        // pending barriers cannot expose the token-fenced finish boundary
        match self.state {
            AdmittedDemandEventState::Terminal { outcome, .. } => Some(outcome),
            AdmittedDemandEventState::Ready | AdmittedDemandEventState::Pending(_) => None,
        }
    }

    /// Transfer terminal run and detached callback custody without allowing early finish.
    pub fn into_terminal(self) -> AdmittedDemandEventTerminalTransition {
        // only the terminal state can expose the stopped original controller
        match self.state {
            AdmittedDemandEventState::Terminal { detached, outcome } => {
                AdmittedDemandEventTerminalTransition::Ready(CompletedAdmittedDemandEventRefresh {
                    detached,
                    major_sports_token: self.major_sports_token,
                    school_break_token: self.school_break_token,
                    outcome,
                    provenance: self.provenance,
                    run: self.run,
                })
            }
            AdmittedDemandEventState::Ready | AdmittedDemandEventState::Pending(_) => {
                AdmittedDemandEventTerminalTransition::Pending(self)
            }
        }
    }

    /// Construct one ready actor around exact admitted run custody.
    const fn new(run: AdminOperationRun, provenance: AdmittedDemandEventProvenance) -> Self {
        Self {
            major_sports_token: None,
            school_break_token: None,
            provenance,
            run,
            state: AdmittedDemandEventState::Ready,
        }
    }

    /// Stop new effects while retaining every already-started callback for observation.
    fn detach_pending_after_loss(&mut self) {
        let prior = core::mem::replace(
            &mut self.state,
            AdmittedDemandEventState::Terminal {
                detached: None,
                outcome: LeaseOutcome::Failed,
            },
        );
        // only the live barrier carries provider callbacks that may still settle
        match prior {
            AdmittedDemandEventState::Pending(running) => {
                self.set_terminal(LeaseOutcome::Failed, Some(running));
            }
            AdmittedDemandEventState::Terminal { detached, .. } => {
                self.set_terminal(LeaseOutcome::Failed, detached);
            }
            AdmittedDemandEventState::Ready => {
                self.set_terminal(LeaseOutcome::Failed, None);
            }
        }
    }

    /// Share exact token, phase and authority admission across source branches.
    fn start_branch_follow_up<T>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: DemandEventRefreshToken,
        branch: DemandEventRefreshBranch,
        start: impl FnOnce() -> T,
    ) -> Result<T, AdmittedDemandEventBranchEffectError> {
        // a same-generation token from another actor or branch cannot admit an effect
        match &self.state {
            AdmittedDemandEventState::Pending(running)
                if match branch {
                    DemandEventRefreshBranch::MajorSports => {
                        running.has_pending_major_sports(token)
                    }
                    DemandEventRefreshBranch::SchoolBreaks => {
                        running.has_pending_school_breaks(token)
                    }
                } => {}
            AdmittedDemandEventState::Pending(_) => {
                return Err(AdmittedDemandEventBranchEffectError::TokenMismatch);
            }
            AdmittedDemandEventState::Ready | AdmittedDemandEventState::Terminal { .. } => {
                return Err(AdmittedDemandEventBranchEffectError::NotPending {
                    phase: self.phase(),
                });
            }
        }
        match self.run.start_new_effect(scheduler, start) {
            Ok(started) => Ok(started),
            Err(source) => {
                // confirmed authority loss closes all later effects but retains callbacks
                self.detach_pending_after_loss();
                Err(AdmittedDemandEventBranchEffectError::AuthorityLost(source))
            }
        }
    }

    /// Close heartbeat and provider admission before publishing the outer decision.
    fn set_terminal(&mut self, outcome: LeaseOutcome, detached: Option<RunningDemandEventRefresh>) {
        self.run.stop_heartbeat();
        self.state = AdmittedDemandEventState::Terminal { detached, outcome };
    }
}

/// Return selected scheduler custody or the untouched admitted operation on mismatch.
#[must_use = "rejected scheduler work still owns its committed operation run"]
pub enum AdmittedDemandEventSchedulerSelection {
    Accepted(AdmittedDemandEventRefresh),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Return selected manual custody or the untouched admitted run on mismatch.
#[must_use = "rejected manual work still owns its committed operation run"]
pub enum AdmittedDemandEventManualSelection {
    Accepted(AdmittedDemandEventRefresh),
    Rejected(AdminOperationRun),
}

/// Report provider initiation or exact pre-start admission failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventStart {
    Started,
    EffectAdmissionFailed(AdminOperationEffectAdmissionError),
    NotReady { phase: AdmittedDemandEventPhase },
}

/// Preserve an unconsumed callback whenever authority or phase denies observation.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventObservation<E> {
    Observed(DemandEventRefreshProgress<E>),
    AuthorityLost {
        callback: AdmittedDemandEventCallback<E>,
        source: AdminOperationEffectAdmissionError,
    },
    NotPending {
        callback: AdmittedDemandEventCallback<E>,
        phase: AdmittedDemandEventPhase,
    },
}

/// Explain why one post-start sports effect was not admitted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventMajorSportsEffectError {
    TokenMismatch,
    AuthorityLost(AdminOperationEffectAdmissionError),
    NotPending { phase: AdmittedDemandEventPhase },
}

/// Explain why one post-start school-break effect was not admitted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventSchoolBreakEffectError {
    TokenMismatch,
    AuthorityLost(AdminOperationEffectAdmissionError),
    NotPending { phase: AdmittedDemandEventPhase },
}

/// Share branch-independent follow-up denial before restoring public source types.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AdmittedDemandEventBranchEffectError {
    TokenMismatch,
    AuthorityLost(AdminOperationEffectAdmissionError),
    NotPending { phase: AdmittedDemandEventPhase },
}

impl From<AdmittedDemandEventBranchEffectError> for AdmittedDemandEventMajorSportsEffectError {
    /// Preserve the existing sports error surface around the shared admission gate.
    fn from(source: AdmittedDemandEventBranchEffectError) -> Self {
        // map only the source-neutral discriminator and retained admission evidence
        match source {
            AdmittedDemandEventBranchEffectError::TokenMismatch => Self::TokenMismatch,
            AdmittedDemandEventBranchEffectError::AuthorityLost(source) => {
                Self::AuthorityLost(source)
            }
            AdmittedDemandEventBranchEffectError::NotPending { phase } => {
                Self::NotPending { phase }
            }
        }
    }
}

impl From<AdmittedDemandEventBranchEffectError> for AdmittedDemandEventSchoolBreakEffectError {
    /// Preserve the school error surface around the shared admission gate.
    fn from(source: AdmittedDemandEventBranchEffectError) -> Self {
        // map only the source-neutral discriminator and retained admission evidence
        match source {
            AdmittedDemandEventBranchEffectError::TokenMismatch => Self::TokenMismatch,
            AdmittedDemandEventBranchEffectError::AuthorityLost(source) => {
                Self::AuthorityLost(source)
            }
            AdmittedDemandEventBranchEffectError::NotPending { phase } => {
                Self::NotPending { phase }
            }
        }
    }
}

/// Report explicit owner validation without implying provider cancellation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedDemandEventOwnerObservation {
    Current,
    Lost(AdminOperationEffectAdmissionError),
    NotPending { phase: AdmittedDemandEventPhase },
}

/// Preserve actor custody when terminal conversion is attempted before settlement.
#[must_use = "pending demand-event work still owns its admitted operation run"]
pub enum AdmittedDemandEventTerminalTransition {
    Ready(CompletedAdmittedDemandEventRefresh),
    Pending(AdmittedDemandEventRefresh),
}

/// Retain the stopped original run and any observation-only sibling callbacks.
#[must_use = "completed demand-event work still requires token-fenced finish"]
pub struct CompletedAdmittedDemandEventRefresh {
    detached: Option<RunningDemandEventRefresh>,
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    major_sports_token: Option<DemandEventRefreshToken>,
    #[allow(
        dead_code,
        reason = "held school bridge has a separate composed checker"
    )]
    school_break_token: Option<DemandEventRefreshToken>,
    outcome: LeaseOutcome,
    provenance: AdmittedDemandEventProvenance,
    run: AdminOperationRun,
}

impl CompletedAdmittedDemandEventRefresh {
    /// Match an exact sports token for observation-only receipt retirement.
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    pub(super) fn owns_major_sports(&self, token: DemandEventRefreshToken) -> bool {
        self.major_sports_token == Some(token)
    }

    /// Match an exact school token for observation-only receipt retirement.
    #[allow(
        dead_code,
        reason = "held school bridge has a separate composed checker"
    )]
    pub(super) fn owns_school_breaks(&self, token: DemandEventRefreshToken) -> bool {
        self.school_break_token == Some(token)
    }

    /// Return the outer result without conflating detached sibling settlement.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Return explicit original source provenance.
    pub const fn provenance(&self) -> AdmittedDemandEventProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the original source supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual runs deliberately retain no synthetic scheduler source
        match self.provenance {
            AdmittedDemandEventProvenance::Scheduler(metadata) => Some(metadata),
            AdmittedDemandEventProvenance::ManualAdmin => None,
        }
    }

    /// Borrow stopped run state without exposing mutable effect admission.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Report whether one or two already-started callbacks remain observable.
    pub const fn has_detached_callbacks(&self) -> bool {
        self.detached.is_some()
    }

    /// Observe an already-started callback without provider, retry or lease effects.
    pub fn observe_detached_callback<E>(
        &mut self,
        callback: AdmittedDemandEventCallback<E>,
    ) -> CompletedDemandEventObservation<E> {
        let Some(running) = self.detached.as_mut() else {
            return CompletedDemandEventObservation::NoDetached { callback };
        };
        let progress = observe_running_callback(running, callback);
        // completed or fully settled failure custody can be discarded after observation
        if progress_has_no_remaining_callbacks(&progress) {
            self.detached.take();
        }
        CompletedDemandEventObservation::Observed(progress)
    }

    /// Observe an outstanding renewal before the existing join-gated finish call.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // lost renewal evidence makes the outer result conservatively failed
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// Perform the ordinary token-fenced finish while retaining detached observations.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        self.run.finish(inputs, database, self.outcome)
    }

    /// Split terminal parts only after every detached callback is actually observed.
    pub fn into_parts(self) -> CompletedDemandEventPartsTransition {
        // callback custody cannot be dropped or treated as cancelled with the operation run
        if self.detached.is_some() {
            return CompletedDemandEventPartsTransition::DetachedCustody(self);
        }
        CompletedDemandEventPartsTransition::Ready {
            outcome: self.outcome,
            provenance: self.provenance,
            run: self.run,
        }
    }
}

/// Report observation-only callback settlement after the outer result is terminal.
#[derive(Debug, Eq, PartialEq)]
pub enum CompletedDemandEventObservation<E> {
    Observed(DemandEventRefreshProgress<E>),
    NoDetached {
        callback: AdmittedDemandEventCallback<E>,
    },
}

/// Return raw terminal parts only after detached callback custody is empty.
pub enum CompletedDemandEventPartsTransition {
    Ready {
        outcome: LeaseOutcome,
        provenance: AdmittedDemandEventProvenance,
        run: AdminOperationRun,
    },
    DetachedCustody(CompletedAdmittedDemandEventRefresh),
}

/// Classify one source progress event into outer actor lifecycle state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DemandEventProgressDisposition {
    Pending,
    Succeeded,
    Failed { retain_detached: bool },
}

/// Check the two canonical scheduler sources without accepting adjacent registrations.
fn is_allowed_scheduler_source(metadata: CurrentSchedulerJobMetadata) -> bool {
    let registration = metadata.registration();
    // the sealed registration must itself name the acquired demand-event operation
    if registration.task != SchedulerTask::OwnerOperation(AdminOperationName::DemandEventsRefresh) {
        return false;
    }
    // registration identity and source class jointly prevent an invented trigger
    match (registration.timing, metadata.source()) {
        (
            RegistrationTiming::Deferred {
                delay_ms,
                tracked,
                unref,
            },
            CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::TrackedBackground,
            },
        ) => {
            registration.name == "demand events"
                && delay_ms == DEMAND_EVENT_DEFERRED_STARTUP_DELAY_MS as u64
                && tracked == DEMAND_EVENT_REFRESH_POLICY.deferred_timer_tracked
                && unref == DEMAND_EVENT_REFRESH_POLICY.deferred_timer_unref
        }
        (RegistrationTiming::Scheduled(calendar), CurrentSchedulerJobSource::Recurring { .. }) => {
            registration.name == "daily demand event refresh"
                && calendar.hour == Some(DEMAND_EVENT_REFRESH_POLICY.daily.hour)
                && calendar.minute
                    == SchedulerMinute::Exact(DEMAND_EVENT_REFRESH_POLICY.daily.minute)
                && calendar.second == DEMAND_EVENT_REFRESH_POLICY.daily.second
                && calendar.time_zone == DEMAND_EVENT_REFRESH_POLICY.daily.time_zone
        }
        (RegistrationTiming::Immediate | RegistrationTiming::Deferred { .. }, _)
        | (RegistrationTiming::Scheduled(_), CurrentSchedulerJobSource::Startup { .. }) => false,
    }
}

/// Route one typed callback into the exact branch-specific barrier method.
fn observe_running_callback<E>(
    running: &mut RunningDemandEventRefresh,
    callback: AdmittedDemandEventCallback<E>,
) -> DemandEventRefreshProgress<E> {
    // callback type fixes branch identity while the token still fences generation and replay
    match callback {
        AdmittedDemandEventCallback::MajorSports { token, outcome } => {
            running.complete_major_sports(token, outcome)
        }
        AdmittedDemandEventCallback::SchoolBreaks { token, outcome } => {
            running.complete_school_breaks(token, outcome)
        }
    }
}

/// Map source progress onto outer completion while retaining uncancelled siblings.
fn progress_disposition<E>(
    progress: &DemandEventRefreshProgress<E>,
) -> DemandEventProgressDisposition {
    // rejected outer work retains only callbacks the source reports still pending
    match progress {
        DemandEventRefreshProgress::Ignored | DemandEventRefreshProgress::Pending => {
            DemandEventProgressDisposition::Pending
        }
        DemandEventRefreshProgress::Completed(_) => DemandEventProgressDisposition::Succeeded,
        DemandEventRefreshProgress::Rejected(failure) => DemandEventProgressDisposition::Failed {
            retain_detached: failure.remaining_branches > 0,
        },
        DemandEventRefreshProgress::DetachedSettled {
            remaining_branches, ..
        } => DemandEventProgressDisposition::Failed {
            retain_detached: *remaining_branches > 0,
        },
    }
}

/// Report whether one detached observation exhausted all callback custody.
fn progress_has_no_remaining_callbacks<E>(progress: &DemandEventRefreshProgress<E>) -> bool {
    // ignored or pending progress retains custody; terminal progress may release it
    match progress {
        DemandEventRefreshProgress::Ignored | DemandEventRefreshProgress::Pending => false,
        DemandEventRefreshProgress::Completed(_) => true,
        DemandEventRefreshProgress::Rejected(failure) => failure.remaining_branches == 0,
        DemandEventRefreshProgress::DetachedSettled {
            remaining_branches, ..
        } => *remaining_branches == 0,
    }
}
