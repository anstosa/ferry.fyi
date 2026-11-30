//! Connect sealed scheduler work to its existing direct and admitted actor owners.

use super::{
    ad_exposure_cleanup_async::AdExposureCleanupAsync,
    admin_operation_acquisition::{
        AdminOperationAcquisitionDatabase, AdminOperationAcquisitionInputs,
        AdminOperationLeaseState,
    },
    admitted_registry_dispatch::{
        AdmittedSchedulerRegistryDispatch, dispatch_admitted_scheduler_operation,
    },
    automatic_leaderboard_cleanup::AutomaticLeaderboardCleanupInvocation,
    current_scheduler_direct_dispatch::{
        CurrentSchedulerDirectDispatch, dispatch_current_scheduler_direct,
    },
    current_scheduler_direct_jobs::{
        CurrentSchedulerDirectJob, CurrentSchedulerDirectJobPorts, CurrentSchedulerDirectJobResult,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobMetadata, CurrentSchedulerJobSource,
        CurrentSchedulerOwnerOperationStart, CurrentSchedulerOwnerOperationStartError,
        CurrentSchedulerTrackedWork,
    },
    current_scheduler_registrations::{
        DirectSchedulerTask, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    ownership::SchedulerOwnership,
    schedule::TimeZone,
    supporter_provider_action_window_cleanup_async::SupporterProviderActionWindowCleanupAsync,
    supporter_recovery_scheduled_actual::ScheduledSupporterRecovery,
};

/// preserve either a completed exact-lifecycle direct body or rejected sealed custody.
#[must_use = "immediate direct work must complete or retain its sealed custody"]
pub enum CurrentSchedulerImmediateDirectDispatch<P: CurrentSchedulerDirectJobPorts> {
    Completed {
        metadata: CurrentSchedulerJobMetadata,
        result: CurrentSchedulerDirectJobResult<P>,
    },
    Rejected(CurrentSchedulerDirectWork),
}

/// preserve actual async actor custody, one completed daily body, or rejected direct work.
#[must_use = "tracked direct dispatch retains actor, result, or rejected work custody"]
pub enum CurrentSchedulerTrackedDirectDispatch<P: CurrentSchedulerDirectJobPorts> {
    AutomaticLeaderboardCleanup {
        metadata: CurrentSchedulerJobMetadata,
        result: CurrentSchedulerDirectJobResult<P>,
    },
    AdExposureCleanup(AdExposureCleanupAsync),
    SupporterReconciliationRecovery(ScheduledSupporterRecovery),
    SupporterActionWindowCleanup(SupporterProviderActionWindowCleanupAsync),
    Rejected(CurrentSchedulerDirectWork),
}

/// preserve every background-lifecycle disposition after exactly one worker start.
#[must_use = "tracked scheduler work must retain terminal, busy, actor, or rejected custody"]
pub enum CurrentSchedulerTrackedWorkerDispatch<P: CurrentSchedulerDirectJobPorts> {
    Direct(CurrentSchedulerTrackedDirectDispatch<P>),
    OwnerOperationBusy {
        metadata: CurrentSchedulerJobMetadata,
        state: AdminOperationLeaseState,
    },
    OwnerOperationAdmitted {
        metadata: CurrentSchedulerJobMetadata,
        dispatch: Box<AdmittedSchedulerRegistryDispatch>,
    },
}

/// keep owner-ticket and acquisition failures distinct from all admitted actor outcomes.
pub enum CurrentSchedulerTrackedWorkerError<InputError, DatabaseError> {
    OwnerOperation(CurrentSchedulerOwnerOperationStartError<InputError, DatabaseError>),
}

/// execute only the synchronous WSF seed source through the existing direct-job boundary.
pub fn run_current_scheduler_synchronous<P: CurrentSchedulerDirectJobPorts>(
    work: CurrentSchedulerDirectWork,
    ownership: &SchedulerOwnership,
    ports: &mut P,
) -> CurrentSchedulerImmediateDirectDispatch<P> {
    // reject lifecycle substitution before any direct effect port is borrowed
    if !matches_synchronous_seed_source(&work) {
        return CurrentSchedulerImmediateDirectDispatch::Rejected(work);
    }
    let metadata = work.metadata();
    CurrentSchedulerImmediateDirectDispatch::Completed {
        metadata,
        result: work.start(ownership, ports),
    }
}

/// execute only the fired untracked deferred leaderboard callback through its existing helper.
pub fn run_current_scheduler_untracked_deferred<P: CurrentSchedulerDirectJobPorts>(
    work: CurrentSchedulerDirectWork,
    ownership: &SchedulerOwnership,
    ports: &mut P,
) -> CurrentSchedulerImmediateDirectDispatch<P> {
    // reject lifecycle substitution before any direct effect port is borrowed
    if !matches_deferred_leaderboard_source(&work) {
        return CurrentSchedulerImmediateDirectDispatch::Rejected(work);
    }
    let metadata = work.metadata();
    CurrentSchedulerImmediateDirectDispatch::Completed {
        metadata,
        result: work.start(ownership, ports),
    }
}

/// start one drain-owned occurrence without starting a timer, runtime, or provider.
pub fn dispatch_current_scheduler_tracked<I, D, P>(
    work: CurrentSchedulerTrackedWork,
    ownership: &SchedulerOwnership,
    acquisition_inputs: &mut I,
    acquisition_database: &mut D,
    direct_ports: &mut P,
) -> Result<
    CurrentSchedulerTrackedWorkerDispatch<P>,
    CurrentSchedulerTrackedWorkerError<I::Error, D::Error>,
>
where
    I: AdminOperationAcquisitionInputs,
    D: AdminOperationAcquisitionDatabase,
    P: CurrentSchedulerDirectJobPorts,
{
    // source kind selects either direct actor custody or one lease acquisition
    match work {
        CurrentSchedulerTrackedWork::Direct(work) => {
            Ok(CurrentSchedulerTrackedWorkerDispatch::Direct(
                dispatch_tracked_direct(work, ownership, direct_ports),
            ))
        }
        CurrentSchedulerTrackedWork::OwnerOperation(work) => {
            let metadata = work.metadata();
            let started = work
                .start(ownership, acquisition_inputs, acquisition_database)
                .map_err(CurrentSchedulerTrackedWorkerError::OwnerOperation)?;
            // busy custody never enters the actor registry or reacquires the lease
            match started {
                CurrentSchedulerOwnerOperationStart::Busy { metadata, state } => {
                    Ok(CurrentSchedulerTrackedWorkerDispatch::OwnerOperationBusy {
                        metadata,
                        state,
                    })
                }
                CurrentSchedulerOwnerOperationStart::Admitted(admitted) => {
                    let dispatch = Box::new(dispatch_admitted_scheduler_operation(admitted));
                    Ok(
                        CurrentSchedulerTrackedWorkerDispatch::OwnerOperationAdmitted {
                            metadata,
                            dispatch,
                        },
                    )
                }
            }
        }
    }
}

/// select actual tracked direct actors and execute only the synchronous daily cleanup leaf.
fn dispatch_tracked_direct<P: CurrentSchedulerDirectJobPorts>(
    work: CurrentSchedulerDirectWork,
    ownership: &SchedulerOwnership,
    ports: &mut P,
) -> CurrentSchedulerTrackedDirectDispatch<P> {
    // the shared selector transfers async leaves directly to their retained state machines
    match dispatch_current_scheduler_direct(work) {
        CurrentSchedulerDirectDispatch::AutomaticLeaderboardCleanup { invocation, work }
            if invocation == AutomaticLeaderboardCleanupInvocation::DailySchedule
                && matches_daily_leaderboard_source(&work) =>
        {
            let metadata = work.metadata();
            CurrentSchedulerTrackedDirectDispatch::AutomaticLeaderboardCleanup {
                metadata,
                result: work.start(ownership, ports),
            }
        }
        CurrentSchedulerDirectDispatch::AdExposureCleanup(actor) => {
            CurrentSchedulerTrackedDirectDispatch::AdExposureCleanup(actor)
        }
        CurrentSchedulerDirectDispatch::SupporterReconciliationRecovery(actor) => {
            CurrentSchedulerTrackedDirectDispatch::SupporterReconciliationRecovery(actor)
        }
        CurrentSchedulerDirectDispatch::SupporterActionWindowCleanup(actor) => {
            CurrentSchedulerTrackedDirectDispatch::SupporterActionWindowCleanup(actor)
        }
        CurrentSchedulerDirectDispatch::InitializeWsfSeed(work)
        | CurrentSchedulerDirectDispatch::AutomaticLeaderboardCleanup { work, .. }
        | CurrentSchedulerDirectDispatch::Rejected(work) => {
            CurrentSchedulerTrackedDirectDispatch::Rejected(work)
        }
    }
}

/// match the one immediate seed registration and synchronous source policy exactly.
fn matches_synchronous_seed_source(work: &CurrentSchedulerDirectWork) -> bool {
    let registration = work.metadata().registration();
    work.job() == CurrentSchedulerDirectJob::InitializeWsfSeed
        && registration.name == "initialize WSF seed"
        && registration.task == SchedulerTask::Direct(DirectSchedulerTask::InitializeWsfSeed)
        && registration.timing == RegistrationTiming::Immediate
        && work.metadata().source()
            == CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::Synchronous,
            }
}

/// match the fired deferred startup callback without promoting it into background tracking.
fn matches_deferred_leaderboard_source(work: &CurrentSchedulerDirectWork) -> bool {
    let registration = work.metadata().registration();
    work.job()
        == CurrentSchedulerDirectJob::AutomaticLeaderboardCleanup(
            AutomaticLeaderboardCleanupInvocation::DeferredStartup,
        )
        && registration.name == "automatic leaderboard cleanup"
        && registration.task
            == SchedulerTask::Direct(DirectSchedulerTask::AutomaticLeaderboardCleanup)
        && registration.timing
            == RegistrationTiming::Deferred {
                delay_ms: 60_000,
                tracked: true,
                unref: true,
            }
        && work.metadata().source()
            == CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
            }
}

/// match the tracked daily leaderboard callback before borrowing synchronous cleanup effects.
fn matches_daily_leaderboard_source(work: &CurrentSchedulerDirectWork) -> bool {
    let registration = work.metadata().registration();
    let source_is_recurring = matches!(
        work.metadata().source(),
        CurrentSchedulerJobSource::Recurring { .. }
    );
    registration.name == "automatic leaderboard cleanup"
        && registration.task
            == SchedulerTask::Direct(DirectSchedulerTask::AutomaticLeaderboardCleanup)
        && registration.timing
            == RegistrationTiming::Scheduled(
                super::current_scheduler_registrations::CalendarRegistration {
                    hour: Some(3),
                    minute: SchedulerMinute::Exact(30),
                    second: 0,
                    time_zone: TimeZone::ServerLocal,
                },
            )
        && source_is_recurring
}

#[cfg(test)]
#[path = "current_scheduler_worker_tests.rs"]
mod tests;
