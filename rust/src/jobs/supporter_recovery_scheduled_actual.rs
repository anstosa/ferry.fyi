//! Connect the exact direct scheduler callback to the actual retained recovery body.

use super::{
    current_scheduler_direct_jobs::{CurrentSchedulerDirectJob, CurrentSchedulerDirectOrigin},
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobMetadata, CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        DirectSchedulerTask, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    ownership::{AdmissionError, SchedulerOwnership},
    schedule::TimeZone,
};
use crate::persistence::supporter_pending_recovery::{
    PendingRecoveryTaskOwner, start_pending_supporter_recovery,
};

/// Preserve rejected work with its original sealed source and owner ticket.
#[must_use = "a rejected selection retains the original direct work"]
pub enum ScheduledSupporterRecoverySelection {
    Accepted(ScheduledSupporterRecovery),
    Rejected(CurrentSchedulerDirectWork),
}

/// Select only the tracked recurring every-minute recovery callback.
pub fn select_scheduled_supporter_recovery(
    work: CurrentSchedulerDirectWork,
) -> ScheduledSupporterRecoverySelection {
    let metadata = work.metadata();
    let registration = metadata.registration();
    let cadence_matches = matches!(
        (registration.timing, metadata.source()),
        (RegistrationTiming::Scheduled(calendar), CurrentSchedulerJobSource::Recurring { .. })
            if calendar.hour.is_none()
                && calendar.minute == SchedulerMinute::Any
                && calendar.second == 20
                && calendar.time_zone == TimeZone::ServerLocal
    );
    // preserve unmatched scheduler custody rather than execute another direct task
    if work.job() != CurrentSchedulerDirectJob::SupporterReconciliationRecovery
        || work.job().origin() != CurrentSchedulerDirectOrigin::TrackedRecurringCallback
        || registration.name != "supporter reconciliation recovery"
        || registration.task
            != SchedulerTask::Direct(DirectSchedulerTask::SupporterReconciliationRecovery)
        || !cadence_matches
    {
        return ScheduledSupporterRecoverySelection::Rejected(work);
    }
    ScheduledSupporterRecoverySelection::Accepted(ScheduledSupporterRecovery { work })
}

/// Retain the exact originating direct job until one actual recovery task is admitted.
#[must_use = "the selected direct callback owns its original scheduler ticket"]
pub struct ScheduledSupporterRecovery {
    work: CurrentSchedulerDirectWork,
}

impl ScheduledSupporterRecovery {
    /// Expose only immutable source metadata, never use scheduled fire time as the business clock.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.work.metadata()
    }

    /// Revalidate the original owner before obtaining the retained task and consume this occurrence.
    ///
    /// The held task owner's store must enforce physical effect admission during the admitted
    /// asynchronous operation. This source boundary admits the tracked direct callback, not an
    /// admin registry lease or an exemption from later transport ownership checks.
    pub fn start<O: PendingRecoveryTaskOwner>(
        self,
        ownership: &SchedulerOwnership,
        owner: &O,
    ) -> Result<O::Receipt, AdmissionError> {
        self.work.validate_original_owner(ownership)?;
        Ok(start_pending_supporter_recovery(owner))
    }
}
