//! Own the source scheduler FIFO and bind each physical turn to application lifecycle evidence.

extern crate alloc;

use alloc::collections::TryReserveError;

use super::{
    admin_operation_acquisition::{
        AdminOperationAcquisitionDatabase, AdminOperationAcquisitionInputs,
    },
    current_scheduler_application_drive::{
        ApplicationSchedulerDriveInput, CurrentSchedulerDriveClocks, CurrentSchedulerDriveError,
        CurrentSchedulerDriveEvent, CurrentSchedulerDriveStep, drive_application_scheduler_step,
    },
    current_scheduler_clock::SchedulerOffsetSpanPort,
    current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts,
    current_scheduler_execution_queue::{
        CurrentSchedulerExecution, CurrentSchedulerExecutionQueue, CurrentSchedulerNext,
    },
    current_scheduler_owner_dispatch::CurrentSchedulerRegistrationUtcClock,
    current_scheduler_startup::CurrentSchedulerStartupClock,
    scheduler_background::{
        SchedulerBackgroundPhysicalSubmit, SchedulerBackgroundSubmissionError,
        SchedulerBackgroundTrackedTask, SchedulerPhysicalSubmitFailure,
        SchedulerUntrackedDeferredCallback,
    },
    scheduler_owner_control::SchedulerOwnerLockPort,
};
use crate::http::application_lifecycle_control::{
    ApplicationLifecycleControl, ApplicationSchedulerSubmissionError, SchedulerGenerationEffects,
    SchedulerGenerationInvariantError,
};

/// Delegate direct-job effects without transferring ownership out of the application runtime.
pub struct CurrentSchedulerBorrowedDirectPorts<'a, P>(&'a mut P);

impl<P: CurrentSchedulerDirectJobPorts> CurrentSchedulerDirectJobPorts
    for CurrentSchedulerBorrowedDirectPorts<'_, P>
{
    type AdExposureCleanupStore = P::AdExposureCleanupStore;
    type AutomaticLeaderboardCleanupEffects = P::AutomaticLeaderboardCleanupEffects;
    type SupporterEntitlementReconcileEffects = P::SupporterEntitlementReconcileEffects;
    type SupporterProviderActionWindowCleanupStore = P::SupporterProviderActionWindowCleanupStore;
    type WsfSeedEffects = P::WsfSeedEffects;

    /// Borrow the caller's process-scoped seed state and effects in place.
    fn wsf_seed_parts(
        &mut self,
    ) -> (
        &mut super::wsf_seed::WsfSeedState,
        &mut Self::WsfSeedEffects,
    ) {
        self.0.wsf_seed_parts()
    }

    /// Borrow the caller's exposure cleanup store in place.
    fn ad_exposure_cleanup_store(&mut self) -> &mut Self::AdExposureCleanupStore {
        self.0.ad_exposure_cleanup_store()
    }

    /// Borrow the caller's leaderboard effects in place.
    fn automatic_leaderboard_cleanup_effects(
        &mut self,
    ) -> &mut Self::AutomaticLeaderboardCleanupEffects {
        self.0.automatic_leaderboard_cleanup_effects()
    }

    /// Borrow the caller's supporter reconciliation effects in place.
    fn supporter_entitlement_reconcile_effects(
        &mut self,
    ) -> &mut Self::SupporterEntitlementReconcileEffects {
        self.0.supporter_entitlement_reconcile_effects()
    }

    /// Borrow the caller's provider-action cleanup store in place.
    fn supporter_provider_action_window_cleanup_store(
        &mut self,
    ) -> &mut Self::SupporterProviderActionWindowCleanupStore {
        self.0.supporter_provider_action_window_cleanup_store()
    }
}

/// Submit into the runtime-owned FIFO without transferring the queue itself.
pub struct CurrentSchedulerBorrowedQueue<'a>(&'a mut CurrentSchedulerExecutionQueue);

impl SchedulerBackgroundPhysicalSubmit for CurrentSchedulerBorrowedQueue<'_> {
    type Error = TryReserveError;

    /// Retain one admitted tracked task in source submission order.
    fn submit_tracked(
        &mut self,
        task: SchedulerBackgroundTrackedTask,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerBackgroundTrackedTask>>
    {
        self.0.submit_tracked(task)
    }

    /// Retain one fired deferred callback without changing its lifetime class.
    fn submit_untracked_deferred(
        &mut self,
        callback: SchedulerUntrackedDeferredCallback,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerUntrackedDeferredCallback>>
    {
        self.0.submit_untracked_deferred(callback)
    }
}

/// Keep the source-step failure separate from application owner observation failures.
pub type CurrentSchedulerApplicationEventError<'a, P, S, U, O> = CurrentSchedulerDriveError<
    S,
    U,
    O,
    SchedulerBackgroundSubmissionError<TryReserveError, CurrentSchedulerBorrowedDirectPorts<'a, P>>,
>;

/// Preserve source evidence without releasing caller-owned ports or runtime queue custody.
pub type CurrentSchedulerApplicationEventResult<'a, P, S, U, O, L> = Result<
    Result<CurrentSchedulerDriveStep, Box<CurrentSchedulerApplicationEventError<'a, P, S, U, O>>>,
    ApplicationSchedulerSubmissionError<L>,
>;

/// Name one observed worker signal without hiding exact tracked or deferred custody.
pub type CurrentSchedulerApplicationWorkerResult<P, I, D, L> =
    Result<CurrentSchedulerNext<P, I, D, L>, SchedulerGenerationInvariantError>;

/// Retain all accepted scheduler work until a separately signalled worker turn observes ownership.
#[derive(Default)]
pub struct CurrentSchedulerApplicationRuntime {
    queue: CurrentSchedulerExecutionQueue,
}

impl CurrentSchedulerApplicationRuntime {
    /// Report retained physical custody without exposing or starting queued work.
    pub fn pending_len(&self) -> usize {
        self.queue.len()
    }

    /// Report whether the runtime currently owns no accepted scheduler work.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Drive one already-fired source event into this runtime's FIFO under fresh owner evidence.
    pub fn drive_source_event<'a, Session, L, E, P, S, U, O>(
        &'a mut self,
        application: &mut ApplicationLifecycleControl<Session>,
        lock: &mut L,
        effects: &mut E,
        direct_ports: &'a mut P,
        clocks: CurrentSchedulerDriveClocks<'_, S, U, O>,
        event: CurrentSchedulerDriveEvent,
    ) -> CurrentSchedulerApplicationEventResult<'a, P, S::Error, U::Error, O::Error, L::Error>
    where
        L: SchedulerOwnerLockPort<Session>,
        E: SchedulerGenerationEffects,
        P: CurrentSchedulerDirectJobPorts,
        S: CurrentSchedulerStartupClock,
        U: CurrentSchedulerRegistrationUtcClock,
        O: SchedulerOffsetSpanPort,
    {
        let result = drive_application_scheduler_step(
            application,
            lock,
            effects,
            ApplicationSchedulerDriveInput {
                direct_ports: CurrentSchedulerBorrowedDirectPorts(direct_ports),
                physical_submit: CurrentSchedulerBorrowedQueue(&mut self.queue),
                clocks,
                event,
            },
        );
        // the adapters only borrow caller-owned state and are discarded after this source event
        result.map(|(step, _direct_ports, _queue)| step)
    }

    /// Start at most one FIFO entry after constructing a fresh application owner observation.
    pub fn start_worker_turn<Session, L, E, I, D, P>(
        &mut self,
        application: &mut ApplicationLifecycleControl<Session>,
        lock: &mut L,
        effects: &mut E,
        acquisition_inputs: &mut I,
        acquisition_database: &mut D,
        direct_ports: &mut P,
    ) -> CurrentSchedulerApplicationWorkerResult<P, I::Error, D::Error, L::Error>
    where
        L: SchedulerOwnerLockPort<Session>,
        E: SchedulerGenerationEffects,
        I: AdminOperationAcquisitionInputs,
        D: AdminOperationAcquisitionDatabase,
        P: CurrentSchedulerDirectJobPorts,
    {
        // observation construction refuses passive, lost, or retired generations before dequeue
        let mut observation = application.scheduler_background_owner_observation(lock, effects)?;
        Ok(self.queue.start_next(
            &mut observation,
            acquisition_inputs,
            acquisition_database,
            direct_ports,
        ))
    }

    /// Transfer pending exact custody only when the enclosing runtime itself is retired.
    pub fn into_pending(self) -> alloc::collections::VecDeque<CurrentSchedulerExecution> {
        self.queue.into_pending()
    }
}

#[cfg(test)]
#[path = "current_scheduler_application_runtime_tests.rs"]
mod tests;
