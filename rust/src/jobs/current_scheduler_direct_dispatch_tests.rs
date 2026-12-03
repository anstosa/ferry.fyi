// the isolated direct-scheduler checker appends these tests to the real sealed sink fixture
use crate::{
    ad_exposure_cleanup_async::AdExposureCleanupAsyncPhase,
    current_scheduler_direct_dispatch::{
        CurrentSchedulerDirectDispatch, dispatch_current_scheduler_direct,
    },
    supporter_provider_action_window_cleanup_async::SupporterProviderActionWindowCleanupAsyncPhase,
};

/// Route all six actual direct source occurrences without opening any effect capability.
#[test]
fn common_direct_scheduler_dispatch_selects_all_actual_sources() {
    let ownership = active_scheduler(1_600);
    let seed = synchronous_seed(&ownership);
    let seed_metadata = seed.metadata();
    let CurrentSchedulerDirectDispatch::InitializeWsfSeed(seed) =
        dispatch_current_scheduler_direct(seed)
    else {
        panic!("synchronous seed lost its owner");
    };
    assert_eq!(seed.metadata(), seed_metadata);
    assert_eq!(seed.validate_original_owner(&ownership), Ok(()));

    let deferred = deferred_leaderboard(&ownership);
    let deferred_metadata = deferred.metadata();
    let CurrentSchedulerDirectDispatch::AutomaticLeaderboardCleanup { invocation, work } =
        dispatch_current_scheduler_direct(deferred)
    else {
        panic!("deferred startup cleanup lost its owner");
    };
    assert_eq!(
        invocation,
        AutomaticLeaderboardCleanupInvocation::DeferredStartup
    );
    assert_eq!(work.metadata(), deferred_metadata);
    assert_eq!(work.validate_original_owner(&ownership), Ok(()));

    let daily = recurring_direct(&ownership, "automatic leaderboard cleanup");
    let daily_metadata = daily.metadata();
    let CurrentSchedulerDirectDispatch::AutomaticLeaderboardCleanup { invocation, work } =
        dispatch_current_scheduler_direct(daily)
    else {
        panic!("daily cleanup lost its owner");
    };
    assert_eq!(
        invocation,
        AutomaticLeaderboardCleanupInvocation::DailySchedule
    );
    assert_eq!(work.metadata(), daily_metadata);
    assert_eq!(work.validate_original_owner(&ownership), Ok(()));

    let exposure = recurring_direct(&ownership, "expired ad exposure cleanup");
    let exposure_metadata = exposure.metadata();
    let CurrentSchedulerDirectDispatch::AdExposureCleanup(exposure) =
        dispatch_current_scheduler_direct(exposure)
    else {
        panic!("ad cleanup did not select the actual async body");
    };
    assert_eq!(exposure.metadata(), exposure_metadata);
    assert_eq!(exposure.phase(), AdExposureCleanupAsyncPhase::Ready);

    let supporter = recurring_direct(&ownership, "supporter reconciliation recovery");
    let supporter_metadata = supporter.metadata();
    let CurrentSchedulerDirectDispatch::SupporterReconciliationRecovery(supporter) =
        dispatch_current_scheduler_direct(supporter)
    else {
        panic!("supporter recovery did not select the actual retained body");
    };
    assert_eq!(supporter.metadata(), supporter_metadata);

    let action = recurring_direct(&ownership, "supporter action window cleanup");
    let action_metadata = action.metadata();
    let CurrentSchedulerDirectDispatch::SupporterActionWindowCleanup(action) =
        dispatch_current_scheduler_direct(action)
    else {
        panic!("action cleanup did not select the actual async body");
    };
    assert_eq!(action.metadata(), action_metadata);
    assert_eq!(
        action.phase(),
        SupporterProviderActionWindowCleanupAsyncPhase::Ready
    );
}

/// Selecting an async body never substitutes the old synchronous helper when the owner is stale.
#[test]
fn common_direct_scheduler_dispatch_defers_owner_validation_to_actual_body() {
    let mut ownership = active_scheduler(1_601);
    let work = recurring_direct(&ownership, "supporter reconciliation recovery");
    ownership.lose_owner(OwnerEpoch::new(1_601)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(1_601))
        .unwrap();
    ownership.activate(OwnerEpoch::new(1_602)).unwrap();
    let CurrentSchedulerDirectDispatch::SupporterReconciliationRecovery(body) =
        dispatch_current_scheduler_direct(work)
    else {
        panic!("stale work must retain its original typed source");
    };
    let owner = ScheduledRecoveryOwnerFixture::default();
    assert!(matches!(
        body.start(&ownership, &owner),
        Err(AdmissionError::EpochMismatch { .. })
    ));
    assert!(owner.fixture.0.lock().unwrap().trace.is_empty());
    assert!(owner.task.lock().unwrap().is_none());
}
