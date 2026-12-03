//! Retain accepted current-scheduler execution custody in source submission order.

extern crate alloc;

use alloc::collections::{TryReserveError, VecDeque};

use super::{
    admin_operation_acquisition::{
        AdminOperationAcquisitionDatabase, AdminOperationAcquisitionInputs,
    },
    current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts,
    current_scheduler_job_sink::CurrentSchedulerJobMetadata,
    ownership::SchedulerOwnership,
    scheduler_background::{
        SchedulerBackgroundDeferredObservationResult, SchedulerBackgroundOwnerObservation,
        SchedulerBackgroundPhysicalSubmit, SchedulerBackgroundTrackedObservationResult,
        SchedulerBackgroundTrackedTask, SchedulerPhysicalSubmitFailure,
        SchedulerUntrackedDeferredCallback,
    },
    scheduler_owner_control::SchedulerOwnerLockPort,
};

/// Preserve the existing tracked-task and fired-callback lifetime distinction in one FIFO.
#[must_use = "accepted scheduler execution retains its original custody until consumed"]
pub enum CurrentSchedulerExecution {
    Tracked(SchedulerBackgroundTrackedTask),
    DeferredCallback(SchedulerUntrackedDeferredCallback),
}

impl CurrentSchedulerExecution {
    /// Return immutable source metadata without exposing either retained custody type.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        // both retained variants expose the same immutable scheduler metadata
        match self {
            Self::Tracked(task) => task.metadata(),
            Self::DeferredCallback(callback) => callback.metadata(),
        }
    }
}

/// Preserve the result and exact custody of the one execution selected for a worker.
#[must_use = "observe actual worker custody before retiring or replacing it"]
pub enum CurrentSchedulerExecutionStart<P, InputError, DatabaseError, LockError>
where
    P: CurrentSchedulerDirectJobPorts,
{
    Tracked {
        metadata: CurrentSchedulerJobMetadata,
        outcome:
            SchedulerBackgroundTrackedObservationResult<P, InputError, DatabaseError, LockError>,
    },
    DeferredCallback {
        metadata: CurrentSchedulerJobMetadata,
        outcome: SchedulerBackgroundDeferredObservationResult<P, LockError>,
    },
}

/// One queue observation either starts its oldest execution or finds no pending work.
pub type CurrentSchedulerNext<P, InputError, DatabaseError, LockError> =
    Option<CurrentSchedulerExecutionStart<P, InputError, DatabaseError, LockError>>;

/// Own every accepted scheduler execution until one physical worker consumes it.
#[derive(Default)]
pub struct CurrentSchedulerExecutionQueue {
    pending: VecDeque<CurrentSchedulerExecution>,
}

impl CurrentSchedulerExecutionQueue {
    /// Return the number of retained executions without releasing custody.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// Report whether this dispatcher currently retains no execution custody.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Transfer the oldest accepted execution to exactly one physical worker.
    pub fn pop_front(&mut self) -> Option<CurrentSchedulerExecution> {
        self.pending.pop_front()
    }

    /// Start one oldest accepted execution through its existing live owner observation.
    pub fn start_next<Session, LockPort, CloseGeneration, I, D, P>(
        &mut self,
        observation: &mut SchedulerBackgroundOwnerObservation<
            '_,
            Session,
            LockPort,
            CloseGeneration,
        >,
        acquisition_inputs: &mut I,
        acquisition_database: &mut D,
        direct_ports: &mut P,
    ) -> CurrentSchedulerNext<P, I::Error, D::Error, LockPort::Error>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseGeneration: FnMut(&SchedulerOwnership),
        I: AdminOperationAcquisitionInputs,
        D: AdminOperationAcquisitionDatabase,
        P: CurrentSchedulerDirectJobPorts,
    {
        let execution = self.pop_front()?;
        let metadata = execution.metadata();
        // the original tracked and deferred owners retain their distinct effect lifetimes
        Some(match execution {
            CurrentSchedulerExecution::Tracked(task) => CurrentSchedulerExecutionStart::Tracked {
                metadata,
                outcome: task.start(
                    observation,
                    acquisition_inputs,
                    acquisition_database,
                    direct_ports,
                ),
            },
            CurrentSchedulerExecution::DeferredCallback(callback) => {
                CurrentSchedulerExecutionStart::DeferredCallback {
                    metadata,
                    outcome: callback.fire(observation, direct_ports),
                }
            }
        })
    }

    /// Transfer every still-pending execution to a replacement physical owner.
    pub fn into_pending(self) -> VecDeque<CurrentSchedulerExecution> {
        self.pending
    }
}

impl SchedulerBackgroundPhysicalSubmit for CurrentSchedulerExecutionQueue {
    type Error = TryReserveError;

    /// Accept one drain-owned task only after reserving its FIFO slot.
    fn submit_tracked(
        &mut self,
        task: SchedulerBackgroundTrackedTask,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerBackgroundTrackedTask>>
    {
        // allocation failure proves custody never transferred into this dispatcher
        if let Err(source) = self.pending.try_reserve(1) {
            return Err(SchedulerPhysicalSubmitFailure::not_accepted(source, task));
        }
        self.pending
            .push_back(CurrentSchedulerExecution::Tracked(task));
        Ok(())
    }

    /// Accept one already-fired deferred callback only after reserving its FIFO slot.
    fn submit_untracked_deferred(
        &mut self,
        callback: SchedulerUntrackedDeferredCallback,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerUntrackedDeferredCallback>>
    {
        // allocation failure proves custody never transferred into this dispatcher
        if let Err(source) = self.pending.try_reserve(1) {
            return Err(SchedulerPhysicalSubmitFailure::not_accepted(
                source, callback,
            ));
        }
        self.pending
            .push_back(CurrentSchedulerExecution::DeferredCallback(callback));
        Ok(())
    }
}

#[cfg(test)]
#[path = "current_scheduler_execution_queue_tests.rs"]
mod tests;
