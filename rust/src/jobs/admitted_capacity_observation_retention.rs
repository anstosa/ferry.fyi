//! execute admitted capacity-observation retention without acquiring another lease

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    capacity_observation_retention::{
        CAPACITY_OBSERVATION_RETENTION, CapacityObservationRetentionCursor,
        CapacityObservationRetentionCursorAdvance, CapacityObservationRetentionCursorNext,
        CapacityObservationRetentionError, CapacityObservationRetentionResult,
        CapacityObservationRetentionStore, RetentionLimits,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute, SchedulerTask},
    ownership::SchedulerOwnership,
};
use crate::api::admin_operations_route::AdminOperationName;
use core::mem;

/// sample source time and execute batches through one injected store
pub trait AdmittedCapacityObservationRetentionEffects: CapacityObservationRetentionStore {
    /// sample current whole epoch seconds once per admitted run
    fn current_epoch_seconds(&mut self) -> Result<i64, Self::Error>;
}

/// preserve exact scheduler or manual origin
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedCapacityObservationRetentionProvenance {
    RecurringScheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// preserve recurring selection or untouched committed custody
#[must_use = "a rejected operation still owns its committed lease"]
pub enum AdmittedCapacityObservationRetentionSelection {
    Accepted(AdmittedCapacityObservationRetentionBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// preserve manual selection or untouched committed custody
#[must_use = "a rejected manual operation still owns its committed run"]
pub enum AdmittedManualCapacityObservationRetentionSelection {
    Accepted(AdmittedCapacityObservationRetentionBody),
    Rejected(AdminOperationRun),
}

/// select only the sealed recurring 04:35 Pacific operation
pub fn select_admitted_capacity_observation_retention(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
) -> AdmittedCapacityObservationRetentionSelection {
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    let cadence = CAPACITY_OBSERVATION_RETENTION.cadence;
    let timing_matches = matches!(
        registration.timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour == Some(cadence.hour)
                && calendar.minute == SchedulerMinute::Exact(cadence.minute)
                && calendar.second == cadence.second
                && calendar.time_zone == cadence.time_zone
    );
    let matches = admitted.run().requested_operation()
        == AdminOperationName::CapacityObservationRetention
        && admitted.run().lease_operation() == AdminOperationName::CapacityObservationRetention
        && registration.name == "capacity observation retention"
        && registration.task
            == SchedulerTask::OwnerOperation(AdminOperationName::CapacityObservationRetention)
        && timing_matches
        && matches!(
            metadata.source(),
            CurrentSchedulerJobSource::Recurring { .. }
        );
    // mismatched scheduler custody remains untouched
    if !matches {
        return AdmittedCapacityObservationRetentionSelection::Rejected(admitted);
    }
    let (run, metadata) = admitted.into_parts();
    AdmittedCapacityObservationRetentionSelection::Accepted(
        AdmittedCapacityObservationRetentionBody::new(
            run,
            AdmittedCapacityObservationRetentionProvenance::RecurringScheduler(metadata),
        ),
    )
}

/// select only the explicitly authorized canonical manual key
pub fn select_admitted_manual_capacity_observation_retention(
    run: AdminOperationRun,
) -> AdmittedManualCapacityObservationRetentionSelection {
    // logical and physical identities must both be canonical
    if run.requested_operation() != AdminOperationName::CapacityObservationRetention
        || run.lease_operation() != AdminOperationName::CapacityObservationRetention
    {
        return AdmittedManualCapacityObservationRetentionSelection::Rejected(run);
    }
    AdmittedManualCapacityObservationRetentionSelection::Accepted(
        AdmittedCapacityObservationRetentionBody::new(
            run,
            AdmittedCapacityObservationRetentionProvenance::ManualAdmin,
        ),
    )
}

/// name ready or terminal retention custody
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedCapacityObservationRetentionPhase {
    Ready,
    Running,
    Terminal,
}

#[derive(Debug, Eq, PartialEq)]
enum AdmittedCapacityObservationRetentionState {
    Ready,
    Running {
        cursor: CapacityObservationRetentionCursor,
        progress: AdmittedCapacityObservationRetentionProgress,
    },
    Attempting {
        progress: Option<AdmittedCapacityObservationRetentionProgress>,
    },
    Terminal {
        outcome: LeaseOutcome,
        progress: Option<AdmittedCapacityObservationRetentionProgress>,
    },
}

/// describe one definitely committed full batch before the next gate
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmittedCapacityObservationRetentionProgress {
    pub batch_index: u16,
    pub cutoff_seconds: i64,
    pub deleted: u64,
}

enum AdmittedCapacityObservationRetentionBatchStep {
    Advanced {
        cursor: CapacityObservationRetentionCursor,
        progress: AdmittedCapacityObservationRetentionProgress,
    },
    Completed {
        progress: Option<AdmittedCapacityObservationRetentionProgress>,
        result: CapacityObservationRetentionResult,
    },
}

/// retain the original controller around one bounded destructive run
#[must_use = "the admitted retention body must reach terminal custody"]
pub struct AdmittedCapacityObservationRetentionBody {
    provenance: AdmittedCapacityObservationRetentionProvenance,
    run: AdminOperationRun,
    state: AdmittedCapacityObservationRetentionState,
}

impl AdmittedCapacityObservationRetentionBody {
    /// construct one common recurring or manual actor
    fn new(
        run: AdminOperationRun,
        provenance: AdmittedCapacityObservationRetentionProvenance,
    ) -> Self {
        Self {
            provenance,
            run,
            state: AdmittedCapacityObservationRetentionState::Ready,
        }
    }

    /// return explicit source provenance
    pub const fn provenance(&self) -> AdmittedCapacityObservationRetentionProvenance {
        self.provenance
    }

    /// return only real scheduler metadata
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual work never fabricates scheduler metadata
        match self.provenance {
            AdmittedCapacityObservationRetentionProvenance::RecurringScheduler(metadata) => {
                Some(metadata)
            }
            AdmittedCapacityObservationRetentionProvenance::ManualAdmin => None,
        }
    }

    /// borrow the committed controller immutably
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// report current body custody
    pub const fn phase(&self) -> AdmittedCapacityObservationRetentionPhase {
        // each state names whether another transaction can be admitted
        match &self.state {
            AdmittedCapacityObservationRetentionState::Ready => {
                AdmittedCapacityObservationRetentionPhase::Ready
            }
            AdmittedCapacityObservationRetentionState::Running { .. } => {
                AdmittedCapacityObservationRetentionPhase::Running
            }
            AdmittedCapacityObservationRetentionState::Attempting { .. } => {
                AdmittedCapacityObservationRetentionPhase::Running
            }
            AdmittedCapacityObservationRetentionState::Terminal { .. } => {
                AdmittedCapacityObservationRetentionPhase::Terminal
            }
        }
    }

    /// expose only definite progress already committed by a prior batch
    pub const fn definite_progress(&self) -> Option<AdmittedCapacityObservationRetentionProgress> {
        match &self.state {
            AdmittedCapacityObservationRetentionState::Ready => None,
            AdmittedCapacityObservationRetentionState::Running { progress, .. }
            | AdmittedCapacityObservationRetentionState::Attempting {
                progress: Some(progress),
            }
            | AdmittedCapacityObservationRetentionState::Terminal {
                progress: Some(progress),
                ..
            } => Some(*progress),
            AdmittedCapacityObservationRetentionState::Attempting { progress: None }
            | AdmittedCapacityObservationRetentionState::Terminal { progress: None, .. } => None,
        }
    }

    /// issue one join-tracked heartbeat
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// observe renewal loss before destructive work can start
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // confirmed loss permanently suppresses retention work
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.set_terminal(LeaseOutcome::Failed, None);
        }
        observed
    }

    /// admit exactly one complete held transaction under the original gate
    pub fn step<E: AdmittedCapacityObservationRetentionEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> AdmittedCapacityObservationRetentionStep<E::Error> {
        let state = mem::replace(
            &mut self.state,
            AdmittedCapacityObservationRetentionState::Attempting { progress: None },
        );
        let cursor = match state {
            AdmittedCapacityObservationRetentionState::Ready => None,
            AdmittedCapacityObservationRetentionState::Running { cursor, progress } => {
                self.state = AdmittedCapacityObservationRetentionState::Attempting {
                    progress: Some(progress),
                };
                Some(cursor)
            }
            terminal @ AdmittedCapacityObservationRetentionState::Terminal { .. } => {
                self.state = terminal;
                return AdmittedCapacityObservationRetentionStep::NotReady {
                    phase: AdmittedCapacityObservationRetentionPhase::Terminal,
                };
            }
            attempting @ AdmittedCapacityObservationRetentionState::Attempting { .. } => {
                self.state = attempting;
                return AdmittedCapacityObservationRetentionStep::NotReady {
                    phase: AdmittedCapacityObservationRetentionPhase::Running,
                };
            }
        };
        let limits = RetentionLimits::current();
        let executed = self.run.start_new_effect(scheduler, || match cursor {
            None => {
                let as_of_seconds = effects
                    .current_epoch_seconds()
                    .map_err(AdmittedCapacityObservationRetentionError::Clock)?;
                let cursor =
                    CapacityObservationRetentionCursor::from_as_of_seconds(as_of_seconds, limits)
                        .ok_or(AdmittedCapacityObservationRetentionError::Retention(
                        CapacityObservationRetentionError::CutoffUnderflow,
                    ))?;
                execute_retention_batch(effects, cursor)
            }
            Some(cursor) => execute_retention_batch(effects, cursor),
        });
        // admission or transaction failure stops all later batches without replay
        let step = match executed {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed, None);
                return AdmittedCapacityObservationRetentionStep::Failed(
                    AdmittedCapacityObservationRetentionError::EffectAdmission(source),
                );
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed, None);
                return AdmittedCapacityObservationRetentionStep::Failed(source);
            }
            Ok(Ok(step)) => step,
        };
        match step {
            AdmittedCapacityObservationRetentionBatchStep::Advanced { cursor, progress } => {
                self.state =
                    AdmittedCapacityObservationRetentionState::Running { cursor, progress };
                AdmittedCapacityObservationRetentionStep::Advanced(progress)
            }
            AdmittedCapacityObservationRetentionBatchStep::Completed { progress, result } => {
                self.set_terminal(LeaseOutcome::Succeeded, progress);
                AdmittedCapacityObservationRetentionStep::Completed(result)
            }
        }
    }

    /// transfer only stopped terminal custody
    pub fn into_terminal(self) -> AdmittedCapacityObservationRetentionTerminalTransition {
        // ready custody cannot reach fenced finish
        match self.state {
            AdmittedCapacityObservationRetentionState::Ready
            | AdmittedCapacityObservationRetentionState::Running { .. }
            | AdmittedCapacityObservationRetentionState::Attempting { .. } => {
                AdmittedCapacityObservationRetentionTerminalTransition::Pending(self)
            }
            AdmittedCapacityObservationRetentionState::Terminal { outcome, progress } => {
                AdmittedCapacityObservationRetentionTerminalTransition::Ready(
                    CompletedAdmittedCapacityObservationRetention {
                        outcome,
                        progress,
                        provenance: self.provenance,
                        run: self.run,
                    },
                )
            }
        }
    }

    /// stop admission before publishing terminal outcome
    fn set_terminal(
        &mut self,
        outcome: LeaseOutcome,
        committed_progress: Option<AdmittedCapacityObservationRetentionProgress>,
    ) {
        let progress = committed_progress.or(self.definite_progress());
        self.run.stop_heartbeat();
        self.state = AdmittedCapacityObservationRetentionState::Terminal { outcome, progress };
    }
}

/// execute one requested batch and retain only definite committed progress
fn execute_retention_batch<E: AdmittedCapacityObservationRetentionEffects>(
    effects: &mut E,
    cursor: CapacityObservationRetentionCursor,
) -> Result<
    AdmittedCapacityObservationRetentionBatchStep,
    AdmittedCapacityObservationRetentionError<E::Error>,
> {
    let deleted_before_batch = cursor.deleted();
    let prepared = match cursor.next() {
        CapacityObservationRetentionCursorNext::Batch(prepared) => prepared,
        CapacityObservationRetentionCursorNext::Completed(result) => {
            return Ok(AdmittedCapacityObservationRetentionBatchStep::Completed {
                progress: None,
                result,
            });
        }
    };
    let batch = prepared.batch();
    let deleted_in_batch = match effects.delete_expired_batch(batch) {
        Ok(deleted) => deleted,
        Err(source) => {
            return Err(AdmittedCapacityObservationRetentionError::Retention(
                prepared.fail(source),
            ));
        }
    };
    let progress = AdmittedCapacityObservationRetentionProgress {
        batch_index: batch.batch_index,
        cutoff_seconds: batch.cutoff_seconds,
        deleted: deleted_before_batch + u64::from(deleted_in_batch),
    };
    match prepared.commit(deleted_in_batch) {
        CapacityObservationRetentionCursorAdvance::Pending(cursor) => {
            Ok(AdmittedCapacityObservationRetentionBatchStep::Advanced { cursor, progress })
        }
        CapacityObservationRetentionCursorAdvance::Completed(result) => {
            Ok(AdmittedCapacityObservationRetentionBatchStep::Completed {
                progress: Some(progress),
                result,
            })
        }
    }
}

/// preserve effect admission, clock and bounded retention failures
pub enum AdmittedCapacityObservationRetentionError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    Clock(E),
    Retention(CapacityObservationRetentionError<E>),
}

/// report one independently admitted transaction or terminal outcome
#[must_use = "each full batch requires another explicitly controlled step"]
pub enum AdmittedCapacityObservationRetentionStep<E> {
    Advanced(AdmittedCapacityObservationRetentionProgress),
    Completed(CapacityObservationRetentionResult),
    Failed(AdmittedCapacityObservationRetentionError<E>),
    NotReady {
        phase: AdmittedCapacityObservationRetentionPhase,
    },
}

/// preserve body custody until it becomes terminal
#[must_use = "ready retention custody cannot reach fenced finish"]
pub enum AdmittedCapacityObservationRetentionTerminalTransition {
    Ready(CompletedAdmittedCapacityObservationRetention),
    Pending(AdmittedCapacityObservationRetentionBody),
}

/// carry the stopped original controller through join and fenced finish
#[must_use = "completed retention still requires fenced finish"]
pub struct CompletedAdmittedCapacityObservationRetention {
    outcome: LeaseOutcome,
    progress: Option<AdmittedCapacityObservationRetentionProgress>,
    provenance: AdmittedCapacityObservationRetentionProvenance,
    run: AdminOperationRun,
}

impl CompletedAdmittedCapacityObservationRetention {
    /// return explicit source provenance
    pub const fn provenance(&self) -> AdmittedCapacityObservationRetentionProvenance {
        self.provenance
    }

    /// return terminal lease outcome
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// expose only definite progress committed before terminal custody
    pub const fn definite_progress(&self) -> Option<AdmittedCapacityObservationRetentionProgress> {
        self.progress
    }

    /// borrow the stopped original controller
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// observe late renewal loss before finish
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // matched late loss overrides optimistic cleanup success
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
}

#[cfg(test)]
#[path = "admitted_capacity_observation_retention_tests.rs"]
mod tests;
