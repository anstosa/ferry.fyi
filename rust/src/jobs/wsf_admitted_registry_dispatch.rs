//! Select finalized WSF actors after scheduler or manual lease admission has completed.

use super::{
    admin_operation_run::AdminOperationRun,
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    wsf_admitted_standalone_bodies::{
        WsfAdmittedManualStandaloneSelection, WsfAdmittedStandaloneDailyBody,
        WsfAdmittedStandaloneLongBody, WsfAdmittedStandaloneSelection,
        select_admitted_wsf_manual_standalone_body, select_admitted_wsf_standalone_body,
    },
    wsf_admitted_startup_children::{
        AdmittedWsfManualChildrenSelection, AdmittedWsfSchedulerChildrenSelection,
        AdmittedWsfStartupChildren,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// Name every scheduler-owned WSF route authorized at this post-acquisition boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedSchedulerRegistryRoute {
    StartupNotifyingFull,
    RecurringNotifyingShort,
    RecurringSchedule,
    RecurringLong,
    RecurringDaily,
}

/// Name every already-authorized manual WSF route accepted from a raw committed run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedManualRegistryRoute {
    Full,
    Schedule,
    Short,
    Long,
    Daily,
}

/// Retain the exact sealed scheduler handoff until the existing short helper executes it.
#[must_use = "scheduled short custody must execute or remain with its caller"]
pub struct WsfAdmittedScheduledShortReady {
    admitted: CurrentSchedulerAdmittedOwnerOperation,
}

impl WsfAdmittedScheduledShortReady {
    /// Return the real recurring metadata without exposing a replacement constructor.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.admitted.metadata()
    }

    /// Borrow the already-committed run for lifecycle inspection only.
    pub const fn run(&self) -> &AdminOperationRun {
        self.admitted.run()
    }

    /// Transfer the unchanged handoff to `run_admitted_wsf_short_body` exactly once.
    pub fn into_admitted(self) -> CurrentSchedulerAdmittedOwnerOperation {
        self.admitted
    }
}

/// Retain the exact manual run until the existing non-notifying short helper executes it.
#[must_use = "manual short custody must execute or remain with its caller"]
pub struct WsfAdmittedManualShortReady {
    run: AdminOperationRun,
}

impl WsfAdmittedManualShortReady {
    /// Borrow the committed run without fabricating scheduler metadata.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Transfer the unchanged run to `run_admitted_wsf_manual_short_body` exactly once.
    pub fn into_run(self) -> AdminOperationRun {
        self.run
    }
}

/// Return one finalized scheduler actor or the original unsupported admitted operation.
#[must_use = "rejected scheduler custody remains an admitted operation"]
pub enum WsfAdmittedSchedulerRegistryDispatch {
    StartupNotifyingFull(AdmittedWsfStartupChildren),
    RecurringNotifyingShort(WsfAdmittedScheduledShortReady),
    RecurringSchedule(AdmittedWsfStartupChildren),
    RecurringLong(WsfAdmittedStandaloneLongBody),
    RecurringDaily(WsfAdmittedStandaloneDailyBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Return one finalized manual actor or the original unsupported committed run.
#[must_use = "rejected manual custody remains a committed run"]
pub enum WsfAdmittedManualRegistryDispatch {
    Full(AdmittedWsfStartupChildren),
    Schedule(AdmittedWsfStartupChildren),
    Short(WsfAdmittedManualShortReady),
    Long(WsfAdmittedStandaloneLongBody),
    Daily(WsfAdmittedStandaloneDailyBody),
    Rejected(AdminOperationRun),
}

/// Select one scheduler-owned WSF actor without executing or reacquiring its body.
pub fn dispatch_admitted_scheduler_wsf_operation(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
) -> WsfAdmittedSchedulerRegistryDispatch {
    let Some(route) = scheduler_registry_route(&admitted) else {
        return WsfAdmittedSchedulerRegistryDispatch::Rejected(admitted);
    };
    // each route delegates custody to the finalized actor that owns its child mechanics
    match route {
        WsfAdmittedSchedulerRegistryRoute::StartupNotifyingFull => {
            match AdmittedWsfStartupChildren::select_scheduler_operation(admitted) {
                AdmittedWsfSchedulerChildrenSelection::Accepted(body) => {
                    WsfAdmittedSchedulerRegistryDispatch::StartupNotifyingFull(body)
                }
                AdmittedWsfSchedulerChildrenSelection::Rejected(admitted) => {
                    WsfAdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        WsfAdmittedSchedulerRegistryRoute::RecurringNotifyingShort => {
            WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(
                WsfAdmittedScheduledShortReady { admitted },
            )
        }
        WsfAdmittedSchedulerRegistryRoute::RecurringSchedule => {
            match AdmittedWsfStartupChildren::select_scheduler_operation(admitted) {
                AdmittedWsfSchedulerChildrenSelection::Accepted(body) => {
                    WsfAdmittedSchedulerRegistryDispatch::RecurringSchedule(body)
                }
                AdmittedWsfSchedulerChildrenSelection::Rejected(admitted) => {
                    WsfAdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        WsfAdmittedSchedulerRegistryRoute::RecurringLong
        | WsfAdmittedSchedulerRegistryRoute::RecurringDaily => {
            match select_admitted_wsf_standalone_body(admitted) {
                WsfAdmittedStandaloneSelection::Long(body) => {
                    WsfAdmittedSchedulerRegistryDispatch::RecurringLong(body)
                }
                WsfAdmittedStandaloneSelection::Daily(body) => {
                    WsfAdmittedSchedulerRegistryDispatch::RecurringDaily(body)
                }
                WsfAdmittedStandaloneSelection::Rejected(admitted) => {
                    WsfAdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
    }
}

/// Select an already-authorized manual WSF actor without executing or reacquiring it.
///
/// Authentication, owner authorization and confirmation belong to the caller that produced the
/// committed run; this local selector grants none of them.
pub fn dispatch_authorized_manual_wsf_run(
    run: AdminOperationRun,
) -> WsfAdmittedManualRegistryDispatch {
    let Some(route) = manual_registry_route(&run) else {
        return WsfAdmittedManualRegistryDispatch::Rejected(run);
    };
    // manual custody remains metadata-free while delegating to the same actor implementations
    match route {
        WsfAdmittedManualRegistryRoute::Full => {
            match AdmittedWsfStartupChildren::select_manual_operation(run) {
                AdmittedWsfManualChildrenSelection::Accepted(body) => {
                    WsfAdmittedManualRegistryDispatch::Full(body)
                }
                AdmittedWsfManualChildrenSelection::Rejected(run) => {
                    WsfAdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        WsfAdmittedManualRegistryRoute::Schedule => {
            match AdmittedWsfStartupChildren::select_manual_operation(run) {
                AdmittedWsfManualChildrenSelection::Accepted(body) => {
                    WsfAdmittedManualRegistryDispatch::Schedule(body)
                }
                AdmittedWsfManualChildrenSelection::Rejected(run) => {
                    WsfAdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        WsfAdmittedManualRegistryRoute::Short => {
            WsfAdmittedManualRegistryDispatch::Short(WsfAdmittedManualShortReady { run })
        }
        WsfAdmittedManualRegistryRoute::Long | WsfAdmittedManualRegistryRoute::Daily => {
            match select_admitted_wsf_manual_standalone_body(run) {
                WsfAdmittedManualStandaloneSelection::Long(body) => {
                    WsfAdmittedManualRegistryDispatch::Long(body)
                }
                WsfAdmittedManualStandaloneSelection::Daily(body) => {
                    WsfAdmittedManualRegistryDispatch::Daily(body)
                }
                WsfAdmittedManualStandaloneSelection::Rejected(run) => {
                    WsfAdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
    }
}

/// Resolve one exact scheduler route from its logical, physical, registration and source identity.
fn scheduler_registry_route(
    admitted: &CurrentSchedulerAdmittedOwnerOperation,
) -> Option<WsfAdmittedSchedulerRegistryRoute> {
    let run = admitted.run();
    // non-WSF physical rows and mismatched registration tasks remain untouched
    if run.lease_operation() != AdminOperationName::WsfRefresh
        || admitted.metadata().registration().task
            != SchedulerTask::OwnerOperation(run.requested_operation())
    {
        return None;
    }
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    scheduler_route_contract(
        run.requested_operation(),
        registration.name,
        registration.timing,
        metadata.source(),
    )
}

/// Match the frozen scheduler route schema after sealed metadata has been extracted.
pub(super) fn scheduler_route_contract(
    operation: AdminOperationName,
    registration_name: &'static str,
    timing: RegistrationTiming,
    source: CurrentSchedulerJobSource,
) -> Option<WsfAdmittedSchedulerRegistryRoute> {
    // source, timing, name and logical key jointly identify the five approved scheduler routes
    match (operation, registration_name, timing, source) {
        (
            AdminOperationName::WsfNotifyingRefresh,
            "warm scheduler caches",
            RegistrationTiming::Immediate,
            CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::TrackedBackground,
            },
        ) => Some(WsfAdmittedSchedulerRegistryRoute::StartupNotifyingFull),
        (
            AdminOperationName::WsfShortNotifyingRefresh,
            "short WSF refresh",
            RegistrationTiming::Scheduled(_),
            CurrentSchedulerJobSource::Recurring { .. },
        ) => Some(WsfAdmittedSchedulerRegistryRoute::RecurringNotifyingShort),
        (
            AdminOperationName::ScheduleRefresh,
            "daily WSF schedule refresh",
            RegistrationTiming::Scheduled(_),
            CurrentSchedulerJobSource::Recurring { .. },
        ) => Some(WsfAdmittedSchedulerRegistryRoute::RecurringSchedule),
        (
            AdminOperationName::WsfLongRefresh,
            "long WSF refresh",
            RegistrationTiming::Scheduled(_),
            CurrentSchedulerJobSource::Recurring { .. },
        ) => Some(WsfAdmittedSchedulerRegistryRoute::RecurringLong),
        (
            AdminOperationName::WsfDailyRefresh,
            "daily WSF route-vessel inference",
            RegistrationTiming::Scheduled(_),
            CurrentSchedulerJobSource::Recurring { .. },
        ) => Some(WsfAdmittedSchedulerRegistryRoute::RecurringDaily),
        _ => None,
    }
}

/// Resolve one exact already-authorized manual route without accepting internal-only keys.
fn manual_registry_route(run: &AdminOperationRun) -> Option<WsfAdmittedManualRegistryRoute> {
    // every supported manual operation must already own the common physical WSF row
    if run.lease_operation() != AdminOperationName::WsfRefresh {
        return None;
    }
    // notifying internals and dormant fallback keys are deliberately absent
    match run.requested_operation() {
        AdminOperationName::WsfRefresh => Some(WsfAdmittedManualRegistryRoute::Full),
        AdminOperationName::ScheduleRefresh => Some(WsfAdmittedManualRegistryRoute::Schedule),
        AdminOperationName::WsfShortRefresh => Some(WsfAdmittedManualRegistryRoute::Short),
        AdminOperationName::WsfLongRefresh => Some(WsfAdmittedManualRegistryRoute::Long),
        AdminOperationName::WsfDailyRefresh => Some(WsfAdmittedManualRegistryRoute::Daily),
        _ => None,
    }
}
