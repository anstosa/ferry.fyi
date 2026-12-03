//! Select actual direct scheduler bodies from the original sealed work source.

use super::{
    ad_exposure_cleanup_async::{
        AdExposureCleanupAsync, AdExposureCleanupAsyncSelection, select_ad_exposure_cleanup_async,
    },
    automatic_leaderboard_cleanup::AutomaticLeaderboardCleanupInvocation,
    current_scheduler_direct_jobs::CurrentSchedulerDirectJob,
    current_scheduler_job_sink::CurrentSchedulerDirectWork,
    supporter_provider_action_window_cleanup_async::{
        SupporterProviderActionWindowCleanupAsync,
        SupporterProviderActionWindowCleanupAsyncSelection,
        select_supporter_provider_action_window_cleanup_async,
    },
    supporter_recovery_scheduled_actual::{
        ScheduledSupporterRecovery, ScheduledSupporterRecoverySelection,
        select_scheduled_supporter_recovery,
    },
};

/// Preserve every direct source lifetime without starting work or acquiring a registry lease.
#[must_use = "the selected direct job retains its original owner permit"]
pub enum CurrentSchedulerDirectDispatch {
    InitializeWsfSeed(CurrentSchedulerDirectWork),
    AutomaticLeaderboardCleanup {
        invocation: AutomaticLeaderboardCleanupInvocation,
        work: CurrentSchedulerDirectWork,
    },
    AdExposureCleanup(AdExposureCleanupAsync),
    SupporterReconciliationRecovery(ScheduledSupporterRecovery),
    SupporterActionWindowCleanup(SupporterProviderActionWindowCleanupAsync),
    Rejected(CurrentSchedulerDirectWork),
}

/// Route the exact sealed source to its owning body, with no legacy alternate for async leaves.
pub fn dispatch_current_scheduler_direct(
    work: CurrentSchedulerDirectWork,
) -> CurrentSchedulerDirectDispatch {
    // the private work constructor already checks task and origin; each async leaf additionally
    // checks its complete source registration before accepting custody
    match work.job() {
        CurrentSchedulerDirectJob::InitializeWsfSeed => {
            CurrentSchedulerDirectDispatch::InitializeWsfSeed(work)
        }
        CurrentSchedulerDirectJob::AutomaticLeaderboardCleanup(invocation) => {
            CurrentSchedulerDirectDispatch::AutomaticLeaderboardCleanup { invocation, work }
        }
        CurrentSchedulerDirectJob::AdExposureCleanup => {
            match select_ad_exposure_cleanup_async(work) {
                AdExposureCleanupAsyncSelection::Accepted(actor) => {
                    CurrentSchedulerDirectDispatch::AdExposureCleanup(actor)
                }
                AdExposureCleanupAsyncSelection::Rejected(work) => {
                    CurrentSchedulerDirectDispatch::Rejected(work)
                }
            }
        }
        CurrentSchedulerDirectJob::SupporterReconciliationRecovery => {
            match select_scheduled_supporter_recovery(work) {
                ScheduledSupporterRecoverySelection::Accepted(actor) => {
                    CurrentSchedulerDirectDispatch::SupporterReconciliationRecovery(actor)
                }
                ScheduledSupporterRecoverySelection::Rejected(work) => {
                    CurrentSchedulerDirectDispatch::Rejected(work)
                }
            }
        }
        CurrentSchedulerDirectJob::SupporterActionWindowCleanup => {
            match select_supporter_provider_action_window_cleanup_async(work) {
                SupporterProviderActionWindowCleanupAsyncSelection::Accepted(actor) => {
                    CurrentSchedulerDirectDispatch::SupporterActionWindowCleanup(actor)
                }
                SupporterProviderActionWindowCleanupAsyncSelection::Rejected(work) => {
                    CurrentSchedulerDirectDispatch::Rejected(work)
                }
            }
        }
    }
}
