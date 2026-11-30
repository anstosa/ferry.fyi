//! Bind sealed current-scheduler sources to existing direct job effect boundaries.

use super::{
    ad_exposure_cleanup::{
        AdExposureCleanupResult, AdExposureCleanupStore, AdExposureCleanupStoreError,
        run_ad_exposure_cleanup,
    },
    automatic_leaderboard_cleanup::{
        AutomaticLeaderboardCleanupEffects, AutomaticLeaderboardCleanupInvocation,
        AutomaticLeaderboardCleanupResult, run_automatic_leaderboard_cleanup,
    },
    current_scheduler_registrations::DirectSchedulerTask,
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
    supporter_entitlement_reconcile::{
        SupporterEntitlementReconcileEffects, SupporterEntitlementReconcileError,
        SupporterEntitlementReconcileResult, process_pending_supporter_work,
    },
    supporter_provider_action_window_cleanup::{
        SupporterProviderActionWindowCleanupResult, SupporterProviderActionWindowCleanupStore,
        cleanup_provider_action_windows,
    },
    wsf_seed::{
        WsfSeedEffects, WsfSeedError, WsfSeedInitialization, WsfSeedState, initialize_wsf_seed,
    },
};

/// Name the lifecycle owner of one direct invocation without retaining its scheduled fire time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDirectOrigin {
    SynchronousStartup,
    UntrackedDeferredCallback,
    TrackedRecurringCallback,
}

/// Bind one validated source policy to the exact existing direct job helper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDirectJob {
    InitializeWsfSeed,
    AdExposureCleanup,
    AutomaticLeaderboardCleanup(AutomaticLeaderboardCleanupInvocation),
    SupporterReconciliationRecovery,
    SupporterActionWindowCleanup,
}

/// Reject source and task combinations absent from the sealed scheduler-owner roster.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentSchedulerDirectJobSelectionError {
    pub origin: CurrentSchedulerDirectOrigin,
    pub task: DirectSchedulerTask,
}

impl CurrentSchedulerDirectJob {
    /// Classify only direct task and lifecycle pairs emitted by current owner dispatch.
    pub const fn from_task(
        task: DirectSchedulerTask,
        origin: CurrentSchedulerDirectOrigin,
    ) -> Result<Self, CurrentSchedulerDirectJobSelectionError> {
        match (task, origin) {
            (
                DirectSchedulerTask::InitializeWsfSeed,
                CurrentSchedulerDirectOrigin::SynchronousStartup,
            ) => Ok(Self::InitializeWsfSeed),
            (
                DirectSchedulerTask::AdExposureCleanup,
                CurrentSchedulerDirectOrigin::TrackedRecurringCallback,
            ) => Ok(Self::AdExposureCleanup),
            (
                DirectSchedulerTask::AutomaticLeaderboardCleanup,
                CurrentSchedulerDirectOrigin::UntrackedDeferredCallback,
            ) => Ok(Self::AutomaticLeaderboardCleanup(
                AutomaticLeaderboardCleanupInvocation::DeferredStartup,
            )),
            (
                DirectSchedulerTask::AutomaticLeaderboardCleanup,
                CurrentSchedulerDirectOrigin::TrackedRecurringCallback,
            ) => Ok(Self::AutomaticLeaderboardCleanup(
                AutomaticLeaderboardCleanupInvocation::DailySchedule,
            )),
            (
                DirectSchedulerTask::SupporterReconciliationRecovery,
                CurrentSchedulerDirectOrigin::TrackedRecurringCallback,
            ) => Ok(Self::SupporterReconciliationRecovery),
            (
                DirectSchedulerTask::SupporterActionWindowCleanup,
                CurrentSchedulerDirectOrigin::TrackedRecurringCallback,
            ) => Ok(Self::SupporterActionWindowCleanup),
            (task, origin) => Err(CurrentSchedulerDirectJobSelectionError { origin, task }),
        }
    }

    /// Return the lifecycle policy retained by this typed direct route.
    pub const fn origin(self) -> CurrentSchedulerDirectOrigin {
        match self {
            Self::InitializeWsfSeed => CurrentSchedulerDirectOrigin::SynchronousStartup,
            Self::AutomaticLeaderboardCleanup(
                AutomaticLeaderboardCleanupInvocation::DeferredStartup,
            ) => CurrentSchedulerDirectOrigin::UntrackedDeferredCallback,
            Self::AdExposureCleanup
            | Self::AutomaticLeaderboardCleanup(
                AutomaticLeaderboardCleanupInvocation::DailySchedule,
            )
            | Self::SupporterReconciliationRecovery
            | Self::SupporterActionWindowCleanup => {
                CurrentSchedulerDirectOrigin::TrackedRecurringCallback
            }
        }
    }
}

/// Provide the five existing effect boundaries only after owner-ticket revalidation.
pub trait CurrentSchedulerDirectJobPorts {
    type AdExposureCleanupStore: AdExposureCleanupStore;
    type AutomaticLeaderboardCleanupEffects: AutomaticLeaderboardCleanupEffects;
    type SupporterEntitlementReconcileEffects: SupporterEntitlementReconcileEffects;
    type SupporterProviderActionWindowCleanupStore: SupporterProviderActionWindowCleanupStore;
    type WsfSeedEffects: WsfSeedEffects;

    /// Borrow the process-scoped WSF seed guard and its effects together.
    fn wsf_seed_parts(&mut self) -> (&mut WsfSeedState, &mut Self::WsfSeedEffects);

    /// Borrow the direct expired-exposure cleanup store.
    fn ad_exposure_cleanup_store(&mut self) -> &mut Self::AdExposureCleanupStore;

    /// Borrow the failure-isolated automatic leaderboard cleanup effects.
    fn automatic_leaderboard_cleanup_effects(
        &mut self,
    ) -> &mut Self::AutomaticLeaderboardCleanupEffects;

    /// Borrow supporter recovery effects whose clock is sampled by the existing helper.
    fn supporter_entitlement_reconcile_effects(
        &mut self,
    ) -> &mut Self::SupporterEntitlementReconcileEffects;

    /// Borrow the direct provider-action window cleanup store without an admin lease.
    fn supporter_provider_action_window_cleanup_store(
        &mut self,
    ) -> &mut Self::SupporterProviderActionWindowCleanupStore;
}

/// Preserve each existing helper result and the automatic cleanup invocation metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDirectJobOutcome {
    WsfSeed(WsfSeedInitialization),
    AdExposureCleanup(AdExposureCleanupResult),
    AutomaticLeaderboardCleanup {
        invocation: AutomaticLeaderboardCleanupInvocation,
        result: AutomaticLeaderboardCleanupResult,
    },
    SupporterReconciliationRecovery(SupporterEntitlementReconcileResult),
    SupporterActionWindowCleanup(SupporterProviderActionWindowCleanupResult),
}

/// Keep owner denial and each helper's typed failure reason distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerDirectJobError<
    WsfSeedSource,
    AdExposureSource,
    SupporterReconciliationSource,
    SupporterActionWindowSource,
> {
    Ownership(AdmissionError),
    WsfSeed(WsfSeedError<WsfSeedSource>),
    AdExposureCleanup(AdExposureCleanupStoreError<AdExposureSource>),
    SupporterReconciliationRecovery(
        SupporterEntitlementReconcileError<SupporterReconciliationSource>,
    ),
    SupporterActionWindowCleanup(SupporterActionWindowSource),
}

/// Project one aggregate port implementation into the direct executor's typed result.
pub type CurrentSchedulerDirectJobResult<P> = Result<
    CurrentSchedulerDirectJobOutcome,
    CurrentSchedulerDirectJobError<
        <<P as CurrentSchedulerDirectJobPorts>::WsfSeedEffects as WsfSeedEffects>::Error,
        <<P as CurrentSchedulerDirectJobPorts>::AdExposureCleanupStore as AdExposureCleanupStore>::Error,
        <<P as CurrentSchedulerDirectJobPorts>::SupporterEntitlementReconcileEffects as SupporterEntitlementReconcileEffects>::Error,
        <<P as CurrentSchedulerDirectJobPorts>::SupporterProviderActionWindowCleanupStore as SupporterProviderActionWindowCleanupStore>::Error,
    >,
>;

/// Execute one sealed direct route after revalidating its original owner ticket.
pub(super) fn execute_current_scheduler_direct_job<P: CurrentSchedulerDirectJobPorts>(
    ownership: &SchedulerOwnership,
    ticket: AdmissionTicket,
    job: CurrentSchedulerDirectJob,
    ports: &mut P,
) -> CurrentSchedulerDirectJobResult<P> {
    ownership
        .validate(ticket)
        .map_err(CurrentSchedulerDirectJobError::Ownership)?;
    match job {
        CurrentSchedulerDirectJob::InitializeWsfSeed => {
            let (state, effects) = ports.wsf_seed_parts();
            initialize_wsf_seed(state, effects)
                .map(CurrentSchedulerDirectJobOutcome::WsfSeed)
                .map_err(CurrentSchedulerDirectJobError::WsfSeed)
        }
        CurrentSchedulerDirectJob::AdExposureCleanup => {
            run_ad_exposure_cleanup(ports.ad_exposure_cleanup_store())
                .map(CurrentSchedulerDirectJobOutcome::AdExposureCleanup)
                .map_err(CurrentSchedulerDirectJobError::AdExposureCleanup)
        }
        CurrentSchedulerDirectJob::AutomaticLeaderboardCleanup(invocation) => {
            let result =
                run_automatic_leaderboard_cleanup(ports.automatic_leaderboard_cleanup_effects());
            Ok(
                CurrentSchedulerDirectJobOutcome::AutomaticLeaderboardCleanup {
                    invocation,
                    result,
                },
            )
        }
        CurrentSchedulerDirectJob::SupporterReconciliationRecovery => {
            process_pending_supporter_work(ports.supporter_entitlement_reconcile_effects())
                .map(CurrentSchedulerDirectJobOutcome::SupporterReconciliationRecovery)
                .map_err(CurrentSchedulerDirectJobError::SupporterReconciliationRecovery)
        }
        CurrentSchedulerDirectJob::SupporterActionWindowCleanup => {
            cleanup_provider_action_windows(ports.supporter_provider_action_window_cleanup_store())
                .map(CurrentSchedulerDirectJobOutcome::SupporterActionWindowCleanup)
                .map_err(CurrentSchedulerDirectJobError::SupporterActionWindowCleanup)
        }
    }
}
