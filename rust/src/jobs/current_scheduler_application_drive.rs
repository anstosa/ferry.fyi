//! drive one source scheduler event through the existing freshly observed ownership boundary

use super::{
    current_scheduler_clock::SchedulerOffsetSpanPort,
    current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts,
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobSink, CurrentSchedulerJobSinkError,
        CurrentSchedulerJobSubmission, CurrentSchedulerTrackedWork,
    },
    current_scheduler_owner_dispatch::{
        CurrentSchedulerOwnerAdvanceError, CurrentSchedulerOwnerDispatch,
        CurrentSchedulerOwnerDueError, CurrentSchedulerOwnerRegistrationStep,
        CurrentSchedulerRegistrationUtcClock,
    },
    current_scheduler_queue::CurrentSchedulerQueueError,
    current_scheduler_registrations::CurrentSchedulerRegistration,
    current_scheduler_startup::CurrentSchedulerStartupClock,
    ownership::{AdmissionError, SchedulerOwnership},
    scheduler_background::{SchedulerBackgroundPhysicalSubmit, SchedulerBackgroundSubmissionError},
    scheduler_owner_control::SchedulerOwnerLockPort,
};
use crate::http::application_lifecycle_control::{
    ApplicationLifecycleControl, ApplicationSchedulerSubmissionResult, SchedulerGenerationEffects,
};
use std::convert::Infallible;

/// retain a single explicit source event without starting a physical timer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDriveEvent {
    RegisterNext,
    DueDeferred { now_monotonic_ms: u64 },
    DueRecurring { now_utc_ms: i64 },
    NextRecurringDeadline,
    ExtendRecurringHorizon { end_utc_ms: i64 },
}

/// return only inert registration/deadline evidence, never a replayable invocation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDriveStep {
    Registration(CurrentSchedulerOwnerRegistrationStep),
    Deferred(Option<CurrentSchedulerRegistration>),
    Recurring(Option<CurrentSchedulerRegistration>),
    RecurringDeadline(Option<i64>),
    HorizonExtended,
}

/// retain the source failure stage and consumed submission custody
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDriveError<S, U, O, J> {
    Registration(CurrentSchedulerOwnerAdvanceError<S, U, O, CurrentSchedulerJobSinkError<J>>),
    Deferred(CurrentSchedulerOwnerDueError<Infallible, CurrentSchedulerJobSinkError<J>>),
    Recurring(CurrentSchedulerOwnerDueError<O, CurrentSchedulerJobSinkError<J>>),
    Deadline(AdmissionError),
    Horizon(CurrentSchedulerQueueError<O>),
}

/// keep the three independent clock/offset authorities separate
pub struct CurrentSchedulerDriveClocks<'a, S, U, O> {
    pub startup: &'a mut S,
    pub utc: &'a mut U,
    pub offsets: &'a mut O,
}

/// borrow the already-bound submission without reissuing a scheduler ticket
struct BorrowedSubmission<'a, J>(&'a mut J);
impl<J: CurrentSchedulerJobSubmission> CurrentSchedulerJobSubmission for BorrowedSubmission<'_, J> {
    type Error = J::Error;
    /// delegate the exact synchronous seed at the source boundary
    fn run_synchronous(&mut self, work: CurrentSchedulerDirectWork) -> Result<(), Self::Error> {
        self.0.run_synchronous(work)
    }
    /// delegate the consumed tracked task to the original generation gate
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error> {
        self.0.submit_tracked(work)
    }
    /// delegate the separately classified deferred callback
    fn submit_untracked_deferred(
        &mut self,
        work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error> {
        self.0.submit_untracked_deferred(work)
    }
}

/// preserve the actual source scheduler's one-event result shape
pub type CurrentSchedulerDriveResult<S, U, O, J> =
    Result<CurrentSchedulerDriveStep, CurrentSchedulerDriveError<S, U, O, J>>;

/// advance only one event under the same checked ownership already held by the application
pub fn drive_current_scheduler_step<S, U, O, J>(
    ownership: &SchedulerOwnership,
    dispatch: &mut CurrentSchedulerOwnerDispatch,
    clocks: CurrentSchedulerDriveClocks<'_, S, U, O>,
    submission: &mut J,
    event: CurrentSchedulerDriveEvent,
) -> CurrentSchedulerDriveResult<S::Error, U::Error, O::Error, J::Error>
where
    S: CurrentSchedulerStartupClock,
    U: CurrentSchedulerRegistrationUtcClock,
    O: SchedulerOffsetSpanPort,
    J: CurrentSchedulerJobSubmission,
{
    let mut sink = CurrentSchedulerJobSink::new(BorrowedSubmission(submission));
    match event {
        CurrentSchedulerDriveEvent::RegisterNext => dispatch
            .advance_registration(
                ownership,
                clocks.startup,
                clocks.utc,
                clocks.offsets,
                &mut sink,
            )
            .map(CurrentSchedulerDriveStep::Registration)
            .map_err(CurrentSchedulerDriveError::Registration),
        CurrentSchedulerDriveEvent::DueDeferred { now_monotonic_ms } => dispatch
            .dispatch_due_deferred(ownership, now_monotonic_ms, &mut sink)
            .map(CurrentSchedulerDriveStep::Deferred)
            .map_err(CurrentSchedulerDriveError::Deferred),
        CurrentSchedulerDriveEvent::DueRecurring { now_utc_ms } => dispatch
            .dispatch_due_recurring(ownership, now_utc_ms, clocks.offsets, &mut sink)
            .map(CurrentSchedulerDriveStep::Recurring)
            .map_err(CurrentSchedulerDriveError::Recurring),
        CurrentSchedulerDriveEvent::NextRecurringDeadline => dispatch
            .next_recurring_deadline(ownership)
            .map(CurrentSchedulerDriveStep::RecurringDeadline)
            .map_err(CurrentSchedulerDriveError::Deadline),
        CurrentSchedulerDriveEvent::ExtendRecurringHorizon { end_utc_ms } => dispatch
            .extend_recurring_horizon(ownership, end_utc_ms, clocks.offsets)
            .map(|()| CurrentSchedulerDriveStep::HorizonExtended)
            .map_err(CurrentSchedulerDriveError::Horizon),
    }
}

/// retain the caller-owned physical submission and clock ports until the next observed event
pub struct ApplicationSchedulerDriveInput<'a, D, P, S, U, O> {
    pub direct_ports: D,
    pub physical_submit: P,
    pub clocks: CurrentSchedulerDriveClocks<'a, S, U, O>,
    pub event: CurrentSchedulerDriveEvent,
}

/// preserve both the application observation error and the exact source step failure
pub type ApplicationSchedulerDriveResult<D, P, S, U, O, L> = ApplicationSchedulerSubmissionResult<
    Result<
        CurrentSchedulerDriveStep,
        Box<
            CurrentSchedulerDriveError<
                S,
                U,
                O,
                SchedulerBackgroundSubmissionError<
                    <P as SchedulerBackgroundPhysicalSubmit>::Error,
                    D,
                >,
            >,
        >,
    >,
    D,
    P,
    L,
>;

/// connect one application event to the real generation-observation and source dispatcher
pub fn drive_application_scheduler_step<Session, L, E, D, P, S, U, O>(
    application: &mut ApplicationLifecycleControl<Session>,
    lock: &mut L,
    effects: &mut E,
    input: ApplicationSchedulerDriveInput<'_, D, P, S, U, O>,
) -> ApplicationSchedulerDriveResult<D, P, S::Error, U::Error, O::Error, L::Error>
where
    L: SchedulerOwnerLockPort<Session>,
    E: SchedulerGenerationEffects,
    D: CurrentSchedulerDirectJobPorts,
    P: SchedulerBackgroundPhysicalSubmit,
    S: CurrentSchedulerStartupClock,
    U: CurrentSchedulerRegistrationUtcClock,
    O: SchedulerOffsetSpanPort,
{
    application.with_observed_scheduler_submission(
        lock,
        effects,
        input.direct_ports,
        input.physical_submit,
        |ownership, dispatch, submission| {
            drive_current_scheduler_step(ownership, dispatch, input.clocks, submission, input.event)
                .map_err(Box::new)
        },
    )
}

#[cfg(test)]
#[path = "current_scheduler_application_drive_tests.rs"]
mod tests;
