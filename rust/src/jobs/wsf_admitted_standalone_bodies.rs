//! execute scheduled standalone WSF bodies under their committed shared lease

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationFinish, AdminOperationFinishError, AdminOperationRenewal,
        AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerTask},
    ownership::SchedulerOwnership,
    wsf_admitted_long_child::{
        AdmittedWsfLongChild, WsfAdmittedLongBranchCompletion, WsfAdmittedLongChildCompletion,
        WsfAdmittedLongChildError, WsfAdmittedLongChildStart, start_admitted_wsf_long_child,
    },
    wsf_long_refresh::{WsfLongRefreshEffects, WsfLongRefreshState, WsfLongRefreshToken},
    wsf_normal_route_vessels::{
        NormalRouteVesselEffects, NormalRouteVesselError, NormalRouteVesselResult,
        refresh_normal_route_vessels as update_normal_route_vessels,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// preserve exact standalone selection or untouched rejected custody
#[must_use = "a rejected operation still owns its committed lease"]
pub enum WsfAdmittedStandaloneSelection {
    Long(WsfAdmittedStandaloneLongBody),
    Daily(WsfAdmittedStandaloneDailyBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// preserve selected manual custody without invented scheduler metadata
#[must_use = "a rejected manual operation still owns its committed run"]
pub enum WsfAdmittedManualStandaloneSelection {
    Long(WsfAdmittedStandaloneLongBody),
    Daily(WsfAdmittedStandaloneDailyBody),
    Rejected(AdminOperationRun),
}

/// retain explicit recurring or manual origin through terminalization
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedStandaloneProvenance {
    RecurringScheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// select only recurring standalone WSF registry operations
pub fn select_admitted_wsf_standalone_body(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
) -> WsfAdmittedStandaloneSelection {
    // long selection requires matching logical, physical and source identities
    if matches_scheduled_operation(&admitted, AdminOperationName::WsfLongRefresh) {
        let (run, metadata) = admitted.into_parts();
        return WsfAdmittedStandaloneSelection::Long(WsfAdmittedStandaloneLongBody::new(
            run,
            WsfAdmittedStandaloneProvenance::RecurringScheduler(metadata),
        ));
    }
    // daily selection requires matching logical, physical and source identities
    if matches_scheduled_operation(&admitted, AdminOperationName::WsfDailyRefresh) {
        let (run, metadata) = admitted.into_parts();
        return WsfAdmittedStandaloneSelection::Daily(WsfAdmittedStandaloneDailyBody::new(
            run,
            WsfAdmittedStandaloneProvenance::RecurringScheduler(metadata),
        ));
    }
    WsfAdmittedStandaloneSelection::Rejected(admitted)
}

/// select only canonical manual long or daily keys on the shared WSF row
pub fn select_admitted_wsf_manual_standalone_body(
    run: AdminOperationRun,
) -> WsfAdmittedManualStandaloneSelection {
    // wrong physical rows remain entirely with their caller
    if run.lease_operation() != AdminOperationName::WsfRefresh {
        return WsfAdmittedManualStandaloneSelection::Rejected(run);
    }
    // exact logical identity chooses one shared actor body
    match run.requested_operation() {
        AdminOperationName::WsfLongRefresh => WsfAdmittedManualStandaloneSelection::Long(
            WsfAdmittedStandaloneLongBody::new(run, WsfAdmittedStandaloneProvenance::ManualAdmin),
        ),
        AdminOperationName::WsfDailyRefresh => WsfAdmittedManualStandaloneSelection::Daily(
            WsfAdmittedStandaloneDailyBody::new(run, WsfAdmittedStandaloneProvenance::ManualAdmin),
        ),
        _ => WsfAdmittedManualStandaloneSelection::Rejected(run),
    }
}

/// prove one recurring registration owns the exact shared-row operation
fn matches_scheduled_operation(
    admitted: &CurrentSchedulerAdmittedOwnerOperation,
    operation: AdminOperationName,
) -> bool {
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    admitted.run().requested_operation() == operation
        && admitted.run().lease_operation() == AdminOperationName::WsfRefresh
        && registration.task == SchedulerTask::OwnerOperation(operation)
        && matches!(registration.timing, RegistrationTiming::Scheduled(_))
        && matches!(
            metadata.source(),
            CurrentSchedulerJobSource::Recurring { .. }
        )
}

/// name standalone long-body custody
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedStandaloneLongPhase {
    Ready,
    Pending,
    Terminal,
}

/// retain the actual long child without exposing mutable finish access
enum WsfAdmittedStandaloneLongState {
    Ready,
    Pending(AdmittedWsfLongChild),
    Terminal(LeaseOutcome),
}

/// drive one scheduled long operation through its actual asynchronous barrier
#[must_use = "the standalone long body must reach terminal custody"]
pub struct WsfAdmittedStandaloneLongBody {
    provenance: WsfAdmittedStandaloneProvenance,
    run: AdminOperationRun,
    state: WsfAdmittedStandaloneLongState,
}

impl WsfAdmittedStandaloneLongBody {
    /// construct one common long actor
    fn new(run: AdminOperationRun, provenance: WsfAdmittedStandaloneProvenance) -> Self {
        Self {
            provenance,
            run,
            state: WsfAdmittedStandaloneLongState::Ready,
        }
    }

    /// return explicit recurring or manual provenance
    pub const fn provenance(&self) -> WsfAdmittedStandaloneProvenance {
        self.provenance
    }

    /// return only real scheduler metadata
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual admin work deliberately has no scheduler metadata
        match self.provenance {
            WsfAdmittedStandaloneProvenance::RecurringScheduler(metadata) => Some(metadata),
            WsfAdmittedStandaloneProvenance::ManualAdmin => None,
        }
    }

    /// borrow the committed controller immutably
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// report current child custody
    pub const fn phase(&self) -> WsfAdmittedStandaloneLongPhase {
        // project internal custody without exposing the child handle
        match self.state {
            WsfAdmittedStandaloneLongState::Ready => WsfAdmittedStandaloneLongPhase::Ready,
            WsfAdmittedStandaloneLongState::Pending(_) => WsfAdmittedStandaloneLongPhase::Pending,
            WsfAdmittedStandaloneLongState::Terminal(_) => WsfAdmittedStandaloneLongPhase::Terminal,
        }
    }

    /// issue one join-tracked heartbeat
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// observe a heartbeat and retire exact warming custody on loss
    pub fn observe_renewal<I, D, E>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError>
    where
        E: WsfLongRefreshEffects,
    {
        let observed = self.run.observe_renewal(receipt);
        // confirmed loss stops the run and releases only its exact local generation
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            if let WsfAdmittedStandaloneLongState::Pending(child) = &mut self.state {
                child.retire_after_authority_loss(state, effects);
            }
            self.set_terminal(LeaseOutcome::Failed);
        }
        observed
    }

    /// start the actual long helper without another lease
    pub fn start<E: WsfLongRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
    ) -> WsfAdmittedStandaloneLongStart<E::Error> {
        // only untouched standalone custody may start provider work
        if !matches!(self.state, WsfAdmittedStandaloneLongState::Ready) {
            return WsfAdmittedStandaloneLongStart::NotReady {
                phase: self.phase(),
            };
        }
        let started = start_admitted_wsf_long_child(&mut self.run, scheduler, state, effects);
        // every terminal start result closes heartbeat admission exactly once
        match started {
            WsfAdmittedLongChildStart::Overlapping => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfAdmittedStandaloneLongStart::Overlapping
            }
            WsfAdmittedLongChildStart::Completed => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfAdmittedStandaloneLongStart::Completed
            }
            WsfAdmittedLongChildStart::Pending(child) => {
                let token = child.token();
                self.state = WsfAdmittedStandaloneLongState::Pending(child);
                WsfAdmittedStandaloneLongStart::Pending { token }
            }
            WsfAdmittedLongChildStart::Failed(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfAdmittedStandaloneLongStart::Failed(source)
            }
        }
    }

    /// observe one exact long-provider callback
    pub fn complete_branch<E: WsfLongRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
        completion: WsfAdmittedLongBranchCompletion<E::Error>,
    ) -> WsfAdmittedStandaloneLongCompletion<E::Error> {
        let phase = self.phase();
        let WsfAdmittedStandaloneLongState::Pending(child) = &mut self.state else {
            return WsfAdmittedStandaloneLongCompletion::NotPending { phase, completion };
        };
        let completed = child.complete_branch(&mut self.run, scheduler, state, effects, completion);
        // only the actual full barrier may complete this standalone operation
        match completed {
            WsfAdmittedLongChildCompletion::StillPending => {
                WsfAdmittedStandaloneLongCompletion::StillPending
            }
            WsfAdmittedLongChildCompletion::Ignored => WsfAdmittedStandaloneLongCompletion::Ignored,
            WsfAdmittedLongChildCompletion::Completed => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfAdmittedStandaloneLongCompletion::Completed
            }
            WsfAdmittedLongChildCompletion::Failed(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfAdmittedStandaloneLongCompletion::Failed(source)
            }
        }
    }

    /// transfer only terminal long custody
    pub fn into_terminal(self) -> WsfAdmittedStandaloneLongTerminalTransition {
        // pending bodies retain the controller and child together
        match self.state {
            WsfAdmittedStandaloneLongState::Terminal(outcome) => {
                WsfAdmittedStandaloneLongTerminalTransition::Ready(
                    CompletedWsfAdmittedStandaloneBody {
                        outcome,
                        provenance: self.provenance,
                        run: self.run,
                    },
                )
            }
            _ => WsfAdmittedStandaloneLongTerminalTransition::Pending(self),
        }
    }

    /// stop admission before publishing a terminal outcome
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.state = WsfAdmittedStandaloneLongState::Terminal(outcome);
    }
}

/// report long start without collapsing overlap or pending work
#[must_use = "a pending token still requires both provider observations"]
pub enum WsfAdmittedStandaloneLongStart<E> {
    Overlapping,
    Completed,
    Pending {
        token: WsfLongRefreshToken,
    },
    Failed(WsfAdmittedLongChildError<E>),
    NotReady {
        phase: WsfAdmittedStandaloneLongPhase,
    },
}

/// report exact asynchronous long-barrier progress
#[must_use = "a still-pending completion retains the committed body"]
pub enum WsfAdmittedStandaloneLongCompletion<E> {
    StillPending,
    Completed,
    Ignored,
    Failed(WsfAdmittedLongChildError<E>),
    NotPending {
        phase: WsfAdmittedStandaloneLongPhase,
        completion: WsfAdmittedLongBranchCompletion<E>,
    },
}

/// preserve long custody until it becomes terminal
#[must_use = "pending long custody cannot reach fenced finish"]
pub enum WsfAdmittedStandaloneLongTerminalTransition {
    Ready(CompletedWsfAdmittedStandaloneBody),
    Pending(WsfAdmittedStandaloneLongBody),
}

/// name standalone daily-body custody
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedStandaloneDailyPhase {
    Ready,
    Terminal,
}

/// retain daily readiness or its final lease decision
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WsfAdmittedStandaloneDailyState {
    Ready,
    Terminal(LeaseOutcome),
}

/// run the exact daily route-vessel inference under one committed controller
#[must_use = "the standalone daily body must reach terminal custody"]
pub struct WsfAdmittedStandaloneDailyBody {
    provenance: WsfAdmittedStandaloneProvenance,
    run: AdminOperationRun,
    state: WsfAdmittedStandaloneDailyState,
}

impl WsfAdmittedStandaloneDailyBody {
    /// construct one common daily actor
    fn new(run: AdminOperationRun, provenance: WsfAdmittedStandaloneProvenance) -> Self {
        Self {
            provenance,
            run,
            state: WsfAdmittedStandaloneDailyState::Ready,
        }
    }

    /// return explicit recurring or manual provenance
    pub const fn provenance(&self) -> WsfAdmittedStandaloneProvenance {
        self.provenance
    }

    /// return only real scheduler metadata
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual admin work deliberately has no scheduler metadata
        match self.provenance {
            WsfAdmittedStandaloneProvenance::RecurringScheduler(metadata) => Some(metadata),
            WsfAdmittedStandaloneProvenance::ManualAdmin => None,
        }
    }

    /// borrow the committed controller immutably
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// report current daily custody
    pub const fn phase(&self) -> WsfAdmittedStandaloneDailyPhase {
        // daily work has no asynchronous provider handle
        match self.state {
            WsfAdmittedStandaloneDailyState::Ready => WsfAdmittedStandaloneDailyPhase::Ready,
            WsfAdmittedStandaloneDailyState::Terminal(_) => {
                WsfAdmittedStandaloneDailyPhase::Terminal
            }
        }
    }

    /// issue one join-tracked heartbeat
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// observe heartbeat loss before inference can start
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // confirmed loss permanently suppresses the daily provider path
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.set_terminal(LeaseOutcome::Failed);
        }
        observed
    }

    /// run exactly one source daily inference under the original gate
    pub fn execute<E: NormalRouteVesselEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfAdmittedStandaloneDailyRun<E::Error> {
        // terminal bodies never retry inference
        if !matches!(self.state, WsfAdmittedStandaloneDailyState::Ready) {
            return WsfAdmittedStandaloneDailyRun::NotReady {
                phase: self.phase(),
            };
        }
        let executed = self
            .run
            .start_new_effect(scheduler, || update_normal_route_vessels(effects));
        // daily source completion always stops this standalone body
        match executed {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfAdmittedStandaloneDailyRun::Failed(
                    WsfAdmittedStandaloneDailyError::EffectAdmission(source),
                )
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfAdmittedStandaloneDailyRun::Failed(WsfAdmittedStandaloneDailyError::Inference(
                    source,
                ))
            }
            Ok(Ok(result)) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfAdmittedStandaloneDailyRun::Completed(result)
            }
        }
    }

    /// transfer only terminal daily custody
    pub fn into_terminal(self) -> WsfAdmittedStandaloneDailyTerminalTransition {
        // ready daily custody cannot reach fenced finish
        match self.state {
            WsfAdmittedStandaloneDailyState::Terminal(outcome) => {
                WsfAdmittedStandaloneDailyTerminalTransition::Ready(
                    CompletedWsfAdmittedStandaloneBody {
                        outcome,
                        provenance: self.provenance,
                        run: self.run,
                    },
                )
            }
            WsfAdmittedStandaloneDailyState::Ready => {
                WsfAdmittedStandaloneDailyTerminalTransition::Pending(self)
            }
        }
    }

    /// stop admission before publishing a terminal outcome
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.state = WsfAdmittedStandaloneDailyState::Terminal(outcome);
    }
}

/// preserve daily provider failure phase and source
pub enum WsfAdmittedStandaloneDailyError<E> {
    EffectAdmission(super::admin_operation_run::AdminOperationEffectAdmissionError),
    Inference(NormalRouteVesselError<E>),
}

/// report exact daily inference completion without retry
#[must_use = "the daily result decides terminal lease outcome"]
pub enum WsfAdmittedStandaloneDailyRun<E> {
    Completed(NormalRouteVesselResult),
    Failed(WsfAdmittedStandaloneDailyError<E>),
    NotReady {
        phase: WsfAdmittedStandaloneDailyPhase,
    },
}

/// preserve daily custody until it becomes terminal
#[must_use = "ready daily custody cannot reach fenced finish"]
pub enum WsfAdmittedStandaloneDailyTerminalTransition {
    Ready(CompletedWsfAdmittedStandaloneBody),
    Pending(WsfAdmittedStandaloneDailyBody),
}

/// carry one stopped controller to renewal join and fenced finish
#[must_use = "the completed standalone body still requires fenced finish"]
pub struct CompletedWsfAdmittedStandaloneBody {
    outcome: LeaseOutcome,
    provenance: WsfAdmittedStandaloneProvenance,
    run: AdminOperationRun,
}

impl CompletedWsfAdmittedStandaloneBody {
    /// return explicit recurring or manual provenance
    pub const fn provenance(&self) -> WsfAdmittedStandaloneProvenance {
        self.provenance
    }

    /// return only real scheduler metadata
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual admin work deliberately has no scheduler metadata
        match self.provenance {
            WsfAdmittedStandaloneProvenance::RecurringScheduler(metadata) => Some(metadata),
            WsfAdmittedStandaloneProvenance::ManualAdmin => None,
        }
    }

    /// return the terminal lease decision
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// borrow the stopped committed controller
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// observe an outstanding heartbeat before finish
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // matched late loss overrides any earlier optimistic body decision
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// perform the original token-fenced terminal write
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

    /// transfer the stopped controller without minting authority
    pub fn into_parts(
        self,
    ) -> (
        AdminOperationRun,
        WsfAdmittedStandaloneProvenance,
        LeaseOutcome,
    ) {
        (self.run, self.provenance, self.outcome)
    }
}

#[cfg(test)]
#[path = "wsf_admitted_standalone_bodies_tests.rs"]
mod tests;
