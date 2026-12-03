//! Execute the notifying WSF composite through one already-committed scheduler lease.

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationRenewal,
        AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
    },
    ownership::SchedulerOwnership,
    wsf_notifying_refresh::{
        WsfNotifyingRefreshEffects, WsfNotifyingRefreshError, WsfNotifyingRefreshPhase,
        next_wsf_notifying_refresh_phase, run_wsf_notifying_refresh_phase,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// Track either the next awaited child or the body terminal decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AdmittedWsfNotifyingState {
    Pending(WsfNotifyingRefreshPhase),
    Terminal(LeaseOutcome),
}

/// Retain the exact committed operation while its notifying children run serially.
#[derive(Debug)]
#[must_use = "an admitted notifying body must reach a terminal lease decision"]
pub struct AdmittedWsfNotifyingBody {
    metadata: CurrentSchedulerJobMetadata,
    run: AdminOperationRun,
    state: AdmittedWsfNotifyingState,
}

impl AdmittedWsfNotifyingBody {
    /// Accept only the logical notifying composite on its shared physical WSF row.
    pub fn select(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedWsfNotifyingBodySelection {
        let run = admitted.run();
        // wrong logical or physical identity must remain entirely with its original caller
        if run.requested_operation() != AdminOperationName::WsfNotifyingRefresh
            || run.lease_operation() != AdminOperationName::WsfRefresh
        {
            return AdmittedWsfNotifyingBodySelection::Rejected(admitted);
        }
        let (run, metadata) = admitted.into_parts();
        AdmittedWsfNotifyingBodySelection::Accepted(Self {
            metadata,
            run,
            state: AdmittedWsfNotifyingState::Pending(WsfNotifyingRefreshPhase::Long),
        })
    }

    /// Return immutable source telemetry without exposing another acquisition path.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// Borrow the same committed lease controller retained by this body.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Transfer only untouched long-phase custody to the concrete startup-child driver.
    pub(super) fn into_startup_children_parts(self) -> AdmittedWsfNotifyingStartupTransfer {
        // a stepped or terminal legacy body must retain its own exact controller
        if self.state != AdmittedWsfNotifyingState::Pending(WsfNotifyingRefreshPhase::Long) {
            return AdmittedWsfNotifyingStartupTransfer::Rejected(self);
        }
        AdmittedWsfNotifyingStartupTransfer::Ready {
            metadata: self.metadata,
            run: self.run,
        }
    }

    /// Issue one join-tracked heartbeat command without exposing early finish access.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe the exact heartbeat receipt without exposing early finish access.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // confirmed lease loss is itself a terminal body failure before any later child
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.set_terminal(LeaseOutcome::Failed);
        }
        observed
    }

    /// Return the next source-ordered child only while work remains admissible.
    pub const fn next_phase(&self) -> Option<WsfNotifyingRefreshPhase> {
        // terminal bodies never expose a replayable child
        match self.state {
            AdmittedWsfNotifyingState::Pending(phase) => Some(phase),
            AdmittedWsfNotifyingState::Terminal(_) => None,
        }
    }

    /// Return the body decision only after every later child has been suppressed.
    pub const fn terminal_outcome(&self) -> Option<LeaseOutcome> {
        // pending bodies cannot be finalized through this boundary
        match self.state {
            AdmittedWsfNotifyingState::Pending(_) => None,
            AdmittedWsfNotifyingState::Terminal(outcome) => Some(outcome),
        }
    }

    /// Run one awaited child after revalidating the exact committed lease owner.
    pub fn step<E: WsfNotifyingRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> AdmittedWsfNotifyingStep<E::Error> {
        // a published terminal decision rejects every attempted replay before effects
        let phase = match self.state {
            AdmittedWsfNotifyingState::Pending(phase) => phase,
            AdmittedWsfNotifyingState::Terminal(outcome) => {
                return AdmittedWsfNotifyingStep::AlreadyTerminal { outcome };
            }
        };
        let result = self.run.start_new_effect(scheduler, || {
            run_wsf_notifying_refresh_phase(phase, effects)
        });
        // any guard or child failure permanently suppresses the remaining source sequence
        match result {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedWsfNotifyingStep::EffectAdmissionFailed { phase, source }
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedWsfNotifyingStep::ChildFailed(source)
            }
            Ok(Ok(())) => {
                // only a successful awaited child may expose its exact successor
                if let Some(next) = next_wsf_notifying_refresh_phase(phase) {
                    self.state = AdmittedWsfNotifyingState::Pending(next);
                    AdmittedWsfNotifyingStep::Advanced {
                        completed: phase,
                        next,
                    }
                } else {
                    self.set_terminal(LeaseOutcome::Succeeded);
                    AdmittedWsfNotifyingStep::Completed
                }
            }
        }
    }

    /// Transfer terminal custody or return the still-pending controller unchanged.
    pub fn into_terminal(self) -> AdmittedWsfNotifyingTerminalTransition {
        // only the terminal state can expose the existing finish controller
        match self.state {
            AdmittedWsfNotifyingState::Pending(_) => {
                AdmittedWsfNotifyingTerminalTransition::Pending(self)
            }
            AdmittedWsfNotifyingState::Terminal(outcome) => {
                AdmittedWsfNotifyingTerminalTransition::Ready(CompletedAdmittedWsfNotifyingBody {
                    metadata: self.metadata,
                    outcome,
                    run: self.run,
                })
            }
        }
    }

    /// Close heartbeat and new-effect admission before publishing a body decision.
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.state = AdmittedWsfNotifyingState::Terminal(outcome);
    }
}

/// Keep rejected legacy custody out of a large `Result` error channel.
pub(super) enum AdmittedWsfNotifyingStartupTransfer {
    Ready {
        metadata: CurrentSchedulerJobMetadata,
        run: AdminOperationRun,
    },
    Rejected(AdmittedWsfNotifyingBody),
}

/// Return exact admitted custody or the untouched operation rejected by this body.
#[derive(Debug)]
#[must_use = "a rejected operation still owns its committed lease"]
pub enum AdmittedWsfNotifyingBodySelection {
    Accepted(AdmittedWsfNotifyingBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Report exactly one child transition without allowing an implicit retry.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the child transition carries terminal failure phase and source evidence"]
pub enum AdmittedWsfNotifyingStep<E> {
    Advanced {
        completed: WsfNotifyingRefreshPhase,
        next: WsfNotifyingRefreshPhase,
    },
    Completed,
    ChildFailed(WsfNotifyingRefreshError<E>),
    EffectAdmissionFailed {
        phase: WsfNotifyingRefreshPhase,
        source: AdminOperationEffectAdmissionError,
    },
    AlreadyTerminal {
        outcome: LeaseOutcome,
    },
}

/// Preserve custody when terminal conversion is attempted before all work stops.
#[derive(Debug)]
#[must_use = "a pending transition still owns the committed operation lease"]
pub enum AdmittedWsfNotifyingTerminalTransition {
    Ready(CompletedAdmittedWsfNotifyingBody),
    Pending(AdmittedWsfNotifyingBody),
}

/// Carry the original committed controller and body decision to existing finish logic.
#[derive(Debug)]
#[must_use = "the completed body still requires the token-fenced lease finish"]
pub struct CompletedAdmittedWsfNotifyingBody {
    metadata: CurrentSchedulerJobMetadata,
    outcome: LeaseOutcome,
    run: AdminOperationRun,
}

impl CompletedAdmittedWsfNotifyingBody {
    /// Return the original scheduler source telemetry.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// Return the decision for the existing token-fenced finish call.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Borrow the same stopped committed lease controller.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Observe an in-flight renewal receipt before the join-gated finish call.
    pub fn run_mut(&mut self) -> &mut AdminOperationRun {
        &mut self.run
    }

    /// Transfer the original controller, metadata and decision without minting authority.
    pub fn into_parts(self) -> (AdminOperationRun, CurrentSchedulerJobMetadata, LeaseOutcome) {
        (self.run, self.metadata, self.outcome)
    }
}
