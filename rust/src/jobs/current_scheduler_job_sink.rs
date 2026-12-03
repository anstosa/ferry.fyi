//! Route sealed scheduler occurrences into typed inert work without owning a runtime.

use super::{
    admin_operation_acquisition::{
        AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
        AdminOperationAcquisitionError, AdminOperationAcquisitionInputs, AdminOperationLeaseState,
        acquire_admin_operation_lease,
    },
    admin_operation_run::AdminOperationRun,
    current_scheduler_direct_jobs::{
        CurrentSchedulerDirectJob, CurrentSchedulerDirectJobPorts, CurrentSchedulerDirectJobResult,
        CurrentSchedulerDirectJobSelectionError, CurrentSchedulerDirectOrigin,
        execute_current_scheduler_direct_job,
    },
    current_scheduler_owner_dispatch::{
        CurrentSchedulerDispatchSink, CurrentSchedulerOwnerInvocation,
        CurrentSchedulerOwnerInvocationSource,
    },
    current_scheduler_registrations::{CurrentSchedulerRegistration, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
};
use crate::api::admin_operations_route::AdminOperationName;

/// Preserve whether source delivery was startup-owned or a scheduled callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerJobSource {
    Startup {
        execution: CurrentSchedulerStartupExecution,
    },
    Recurring {
        scheduled_fire_utc_ms: i64,
    },
}

/// Carry source registration and timing only as immutable work metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentSchedulerJobMetadata {
    registration: CurrentSchedulerRegistration,
    source: CurrentSchedulerJobSource,
}

impl CurrentSchedulerJobMetadata {
    /// Return the exact source registration that emitted this occurrence.
    pub const fn registration(&self) -> CurrentSchedulerRegistration {
        self.registration
    }

    /// Return startup policy or scheduled-fire telemetry without deriving a business clock.
    pub const fn source(&self) -> CurrentSchedulerJobSource {
        self.source
    }

    /// Return only recurring scheduled-fire telemetry, never an execution-time substitute.
    pub const fn scheduled_fire_utc_ms(&self) -> Option<i64> {
        // startup occurrences have no calendar fire-date telemetry
        match self.source {
            CurrentSchedulerJobSource::Startup { .. } => None,
            CurrentSchedulerJobSource::Recurring {
                scheduled_fire_utc_ms,
            } => Some(scheduled_fire_utc_ms),
        }
    }
}

/// Retain one direct route and its original owner permit until actual execution starts.
#[derive(Debug)]
pub struct CurrentSchedulerDirectWork {
    job: CurrentSchedulerDirectJob,
    metadata: CurrentSchedulerJobMetadata,
    ticket: AdmissionTicket,
}

impl CurrentSchedulerDirectWork {
    /// Return the exact typed direct route without exposing its owner permit.
    pub const fn job(&self) -> CurrentSchedulerDirectJob {
        self.job
    }

    /// Return immutable source telemetry and execution policy.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// revalidate the exact sealed owner without consuming or exposing its ticket
    pub fn validate_original_owner(
        &self,
        ownership: &SchedulerOwnership,
    ) -> Result<(), AdmissionError> {
        ownership.validate(self.ticket)
    }

    /// Revalidate the original owner permit before the direct executor borrows any port.
    pub fn start<P: CurrentSchedulerDirectJobPorts>(
        self,
        ownership: &SchedulerOwnership,
        ports: &mut P,
    ) -> CurrentSchedulerDirectJobResult<P> {
        execute_current_scheduler_direct_job(ownership, self.ticket, self.job, ports)
    }
}

/// Retain one logical admin-operation request until a tracked worker actually starts it.
#[derive(Debug)]
pub struct CurrentSchedulerOwnerOperationWork {
    metadata: CurrentSchedulerJobMetadata,
    operation: AdminOperationName,
    ticket: AdmissionTicket,
}

impl CurrentSchedulerOwnerOperationWork {
    /// Return the logical registry key requested by this source registration.
    pub const fn operation(&self) -> AdminOperationName {
        self.operation
    }

    /// Return immutable source telemetry and execution policy.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// Acquire the exact logical operation once after validating the queued owner generation.
    pub fn start<I, D>(
        self,
        ownership: &SchedulerOwnership,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<
        CurrentSchedulerOwnerOperationStart,
        CurrentSchedulerOwnerOperationStartError<I::Error, D::Error>,
    >
    where
        I: AdminOperationAcquisitionInputs,
        D: AdminOperationAcquisitionDatabase,
    {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerOwnerOperationStartError::Ownership)?;
        let acquisition =
            acquire_admin_operation_lease(ownership, self.operation, inputs, database)
                .map_err(CurrentSchedulerOwnerOperationStartError::Acquisition)?;
        // a busy row never exposes a runnable body or performs a second acquisition
        match acquisition {
            AdminOperationAcquisition::Busy(state) => {
                Ok(CurrentSchedulerOwnerOperationStart::Busy {
                    metadata: self.metadata,
                    state,
                })
            }
            AdminOperationAcquisition::Acquired(committed) => {
                let run = committed
                    .start(ownership, AdminOperationRun::from_permit)
                    .map_err(CurrentSchedulerOwnerOperationStartError::Ownership)?;
                Ok(CurrentSchedulerOwnerOperationStart::Admitted(
                    CurrentSchedulerAdmittedOwnerOperation {
                        metadata: self.metadata,
                        run,
                    },
                ))
            }
        }
    }
}

/// Return one inert lease controller only after known commit and owner revalidation.
#[derive(Debug)]
pub struct CurrentSchedulerAdmittedOwnerOperation {
    metadata: CurrentSchedulerJobMetadata,
    run: AdminOperationRun,
}

impl CurrentSchedulerAdmittedOwnerOperation {
    /// Return immutable source telemetry for the scoped operation runner.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// Borrow the inert lease controller without starting the operation body.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Transfer the controller and metadata to one scoped body runner exactly once.
    pub fn into_parts(self) -> (AdminOperationRun, CurrentSchedulerJobMetadata) {
        (self.run, self.metadata)
    }
}

/// Distinguish an incumbent lease from a committed lease ready for scoped execution.
#[derive(Debug)]
pub enum CurrentSchedulerOwnerOperationStart {
    Busy {
        metadata: CurrentSchedulerJobMetadata,
        state: AdminOperationLeaseState,
    },
    Admitted(CurrentSchedulerAdmittedOwnerOperation),
}

/// Fail closed before body execution on either queued-owner or acquisition failure.
#[derive(Debug)]
pub enum CurrentSchedulerOwnerOperationStartError<InputError, DatabaseError> {
    Ownership(AdmissionError),
    Acquisition(AdminOperationAcquisitionError<InputError, DatabaseError>),
}

/// Carry only work whose lifetime is owned by the process background registry.
#[derive(Debug)]
pub enum CurrentSchedulerTrackedWork {
    Direct(CurrentSchedulerDirectWork),
    OwnerOperation(CurrentSchedulerOwnerOperationWork),
}

impl CurrentSchedulerTrackedWork {
    /// Return common metadata without consuming the tracked work permit.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        // both tracked routes retain identical source metadata
        match self {
            Self::Direct(work) => work.metadata(),
            Self::OwnerOperation(work) => work.metadata(),
        }
    }
}

/// Accept work using the three distinct source lifetime policies.
pub trait CurrentSchedulerJobSubmission {
    type Error;

    /// Execute the WSF seed within this call before startup registration may advance.
    fn run_synchronous(&mut self, work: CurrentSchedulerDirectWork) -> Result<(), Self::Error>;

    /// Submit one drain-owned background task without waiting for its body to finish.
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error>;

    /// Submit the deferred leaderboard callback outside background task tracking.
    fn submit_untracked_deferred(
        &mut self,
        work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error>;
}

/// Route sealed owner invocations without owning clocks, timers, leases, or effect ports.
pub struct CurrentSchedulerJobSink<Submission> {
    submission: Submission,
}

impl<Submission> CurrentSchedulerJobSink<Submission> {
    /// Bind one source dispatcher to its runtime-owned submission boundary.
    pub const fn new(submission: Submission) -> Self {
        Self { submission }
    }

    /// Borrow the submission adapter for runtime inspection without exposing queued tickets.
    pub fn submission(&self) -> &Submission {
        &self.submission
    }

    /// Recover the runtime adapter after scheduler dispatch is complete.
    pub fn into_submission(self) -> Submission {
        self.submission
    }
}

/// Preserve typed selection or one unknown submission outcome without retrying either.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerJobSinkError<SubmissionError> {
    DirectSelection(CurrentSchedulerDirectJobSelectionError),
    InvalidExecution {
        execution: CurrentSchedulerStartupExecution,
        registration: CurrentSchedulerRegistration,
    },
    Submission(SubmissionError),
}

impl<Submission: CurrentSchedulerJobSubmission> CurrentSchedulerDispatchSink
    for CurrentSchedulerJobSink<Submission>
{
    type Error = CurrentSchedulerJobSinkError<Submission::Error>;

    /// Consume and route one occurrence exactly once according to its sealed source policy.
    fn dispatch(&mut self, invocation: CurrentSchedulerOwnerInvocation) -> Result<(), Self::Error> {
        let CurrentSchedulerOwnerInvocation { source, ticket } = invocation;
        // source policy chooses one explicit runtime ownership lane
        match source {
            CurrentSchedulerOwnerInvocationSource::Startup(dispatch) => {
                self.dispatch_startup(ticket, dispatch.registration(), dispatch.execution())
            }
            CurrentSchedulerOwnerInvocationSource::Recurring {
                registration,
                fire_utc_ms,
            } => self.dispatch_recurring(ticket, registration, fire_utc_ms),
        }
    }
}

impl<Submission: CurrentSchedulerJobSubmission> CurrentSchedulerJobSink<Submission> {
    /// Route one startup occurrence using only its classified source execution policy.
    fn dispatch_startup(
        &mut self,
        ticket: AdmissionTicket,
        registration: CurrentSchedulerRegistration,
        execution: CurrentSchedulerStartupExecution,
    ) -> Result<(), CurrentSchedulerJobSinkError<Submission::Error>> {
        let metadata = CurrentSchedulerJobMetadata {
            registration,
            source: CurrentSchedulerJobSource::Startup { execution },
        };
        // startup direct and owner-operation tasks have disjoint valid policies
        match (registration.task, execution) {
            (SchedulerTask::Direct(task), CurrentSchedulerStartupExecution::Synchronous) => {
                let job = CurrentSchedulerDirectJob::from_task(
                    task,
                    CurrentSchedulerDirectOrigin::SynchronousStartup,
                )
                .map_err(CurrentSchedulerJobSinkError::DirectSelection)?;
                let work = CurrentSchedulerDirectWork {
                    job,
                    metadata,
                    ticket,
                };
                self.submission
                    .run_synchronous(work)
                    .map_err(CurrentSchedulerJobSinkError::Submission)
            }
            (
                SchedulerTask::Direct(task),
                CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
            ) => {
                let job = CurrentSchedulerDirectJob::from_task(
                    task,
                    CurrentSchedulerDirectOrigin::UntrackedDeferredCallback,
                )
                .map_err(CurrentSchedulerJobSinkError::DirectSelection)?;
                let work = CurrentSchedulerDirectWork {
                    job,
                    metadata,
                    ticket,
                };
                self.submission
                    .submit_untracked_deferred(work)
                    .map_err(CurrentSchedulerJobSinkError::Submission)
            }
            (
                SchedulerTask::OwnerOperation(operation),
                CurrentSchedulerStartupExecution::TrackedBackground,
            ) => self
                .submission
                .submit_tracked(CurrentSchedulerTrackedWork::OwnerOperation(
                    CurrentSchedulerOwnerOperationWork {
                        metadata,
                        operation,
                        ticket,
                    },
                ))
                .map_err(CurrentSchedulerJobSinkError::Submission),
            (_, execution) => Err(CurrentSchedulerJobSinkError::InvalidExecution {
                execution,
                registration,
            }),
        }
    }

    /// Route every recurring callback through the drain-owned background lane.
    fn dispatch_recurring(
        &mut self,
        ticket: AdmissionTicket,
        registration: CurrentSchedulerRegistration,
        scheduled_fire_utc_ms: i64,
    ) -> Result<(), CurrentSchedulerJobSinkError<Submission::Error>> {
        let metadata = CurrentSchedulerJobMetadata {
            registration,
            source: CurrentSchedulerJobSource::Recurring {
                scheduled_fire_utc_ms,
            },
        };
        // recurring source metadata is telemetry and never enters an execution-time helper
        let work = match registration.task {
            SchedulerTask::Direct(task) => {
                let job = CurrentSchedulerDirectJob::from_task(
                    task,
                    CurrentSchedulerDirectOrigin::TrackedRecurringCallback,
                )
                .map_err(CurrentSchedulerJobSinkError::DirectSelection)?;
                CurrentSchedulerTrackedWork::Direct(CurrentSchedulerDirectWork {
                    job,
                    metadata,
                    ticket,
                })
            }
            SchedulerTask::OwnerOperation(operation) => {
                CurrentSchedulerTrackedWork::OwnerOperation(CurrentSchedulerOwnerOperationWork {
                    metadata,
                    operation,
                    ticket,
                })
            }
        };
        self.submission
            .submit_tracked(work)
            .map_err(CurrentSchedulerJobSinkError::Submission)
    }
}

#[cfg(test)]
#[path = "current_scheduler_job_sink_tests.rs"]
pub(crate) mod tests;
