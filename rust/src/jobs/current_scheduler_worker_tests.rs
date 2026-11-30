use super::*;
use crate::api::admin_operations_route::AdminOperationName;
use crate::jobs::{
    admitted_registry_dispatch::AdmittedSchedulerRegistryDispatch,
    current_scheduler_direct_jobs::{
        CurrentSchedulerDirectJobError, CurrentSchedulerDirectJobOutcome,
    },
    current_scheduler_job_sink::tests::{
        AcquisitionInputs, DirectPorts, LeaseDatabase, active_scheduler, deferred_leaderboard,
        lifecycle_inputs, recurring_direct, recurring_owner_operation, synchronous_seed,
    },
    ownership::{AdmissionError, OwnerEpoch},
};

/// execute the two non-background direct policies without changing their lifecycle ownership
#[test]
fn immediate_direct_worker_executes_only_exact_seed_and_deferred_sources() {
    let ownership = active_scheduler(2_001);
    let seed = synchronous_seed(&ownership);
    let seed_metadata = seed.metadata();
    let mut ports = DirectPorts::default();
    let CurrentSchedulerImmediateDirectDispatch::Completed { metadata, result } =
        run_current_scheduler_synchronous(seed, &ownership, &mut ports)
    else {
        panic!("exact synchronous seed must execute");
    };
    assert_eq!(metadata, seed_metadata);
    assert!(matches!(
        result,
        Ok(CurrentSchedulerDirectJobOutcome::WsfSeed(_))
    ));

    let deferred = deferred_leaderboard(&ownership);
    let deferred_metadata = deferred.metadata();
    let CurrentSchedulerImmediateDirectDispatch::Completed { metadata, result } =
        run_current_scheduler_untracked_deferred(deferred, &ownership, &mut ports)
    else {
        panic!("exact deferred cleanup must execute");
    };
    assert_eq!(metadata, deferred_metadata);
    assert!(matches!(
        result,
        Ok(
            CurrentSchedulerDirectJobOutcome::AutomaticLeaderboardCleanup {
                invocation: AutomaticLeaderboardCleanupInvocation::DeferredStartup,
                ..
            }
        )
    ));
    assert_eq!(ports.borrows(), ["seed", "leaderboard"]);
    assert_eq!(
        ports.leaderboard_calls(),
        ["receipts", "enrollments", "configs"]
    );
}

/// reject a valid direct source when it is handed to the wrong lifecycle lane
#[test]
fn immediate_direct_worker_preserves_misrouted_custody_without_effects() {
    let ownership = active_scheduler(2_002);
    let seed = synchronous_seed(&ownership);
    let metadata = seed.metadata();
    let mut ports = DirectPorts::default();
    let CurrentSchedulerImmediateDirectDispatch::Rejected(seed) =
        run_current_scheduler_untracked_deferred(seed, &ownership, &mut ports)
    else {
        panic!("synchronous seed must not enter the untracked callback lane");
    };
    assert_eq!(seed.metadata(), metadata);
    assert_eq!(seed.validate_original_owner(&ownership), Ok(()));
    assert!(ports.borrows().is_empty());
}

/// transfer the three asynchronous direct jobs to their actual retained actors
#[test]
fn tracked_worker_selects_actual_async_direct_actors_without_sync_effects() {
    let ownership = active_scheduler(2_003);
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let mut ports = DirectPorts::default();

    let ad = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &ownership,
        "expired ad exposure cleanup",
    ));
    let Ok(CurrentSchedulerTrackedWorkerDispatch::Direct(
        CurrentSchedulerTrackedDirectDispatch::AdExposureCleanup(actor),
    )) = dispatch_current_scheduler_tracked(ad, &ownership, &mut inputs, &mut database, &mut ports)
    else {
        panic!("ad cleanup must select its retained statement actor");
    };
    assert_eq!(
        actor.metadata().registration().name,
        "expired ad exposure cleanup"
    );

    let recovery = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &ownership,
        "supporter reconciliation recovery",
    ));
    let Ok(CurrentSchedulerTrackedWorkerDispatch::Direct(
        CurrentSchedulerTrackedDirectDispatch::SupporterReconciliationRecovery(actor),
    )) = dispatch_current_scheduler_tracked(
        recovery,
        &ownership,
        &mut inputs,
        &mut database,
        &mut ports,
    )
    else {
        panic!("supporter recovery must select its retained task owner");
    };
    assert_eq!(
        actor.metadata().registration().name,
        "supporter reconciliation recovery"
    );

    let cleanup = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &ownership,
        "supporter action window cleanup",
    ));
    let Ok(CurrentSchedulerTrackedWorkerDispatch::Direct(
        CurrentSchedulerTrackedDirectDispatch::SupporterActionWindowCleanup(actor),
    )) = dispatch_current_scheduler_tracked(
        cleanup,
        &ownership,
        &mut inputs,
        &mut database,
        &mut ports,
    )
    else {
        panic!("supporter cleanup must select its retained statement actor");
    };
    assert_eq!(
        actor.metadata().registration().name,
        "supporter action window cleanup"
    );
    assert_eq!(inputs.acquisition_calls(), 0);
    assert_eq!(database.begin_calls(), 0);
    assert!(ports.borrows().is_empty());
}

/// execute the tracked daily direct helper and retain its terminal result
#[test]
fn tracked_worker_executes_daily_leaderboard_cleanup_once() {
    let ownership = active_scheduler(2_004);
    let work = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &ownership,
        "automatic leaderboard cleanup",
    ));
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let mut ports = DirectPorts::default();
    let Ok(CurrentSchedulerTrackedWorkerDispatch::Direct(
        CurrentSchedulerTrackedDirectDispatch::AutomaticLeaderboardCleanup { result, .. },
    )) = dispatch_current_scheduler_tracked(
        work,
        &ownership,
        &mut inputs,
        &mut database,
        &mut ports,
    )
    else {
        panic!("daily leaderboard cleanup must execute in the tracked worker");
    };
    assert!(matches!(
        result,
        Ok(
            CurrentSchedulerDirectJobOutcome::AutomaticLeaderboardCleanup {
                invocation: AutomaticLeaderboardCleanupInvocation::DailySchedule,
                ..
            }
        )
    ));
    assert_eq!(ports.borrows(), ["leaderboard"]);
    assert_eq!(
        ports.leaderboard_calls(),
        ["receipts", "enrollments", "configs"]
    );
    assert_eq!(inputs.acquisition_calls(), 0);
    assert_eq!(database.begin_calls(), 0);
}

/// fail stale direct work before borrowing the daily cleanup effects
#[test]
fn tracked_worker_revalidates_original_direct_owner_before_effects() {
    let mut ownership = active_scheduler(2_005);
    let work = CurrentSchedulerTrackedWork::Direct(recurring_direct(
        &ownership,
        "automatic leaderboard cleanup",
    ));
    ownership.lose_owner(OwnerEpoch::new(2_005)).unwrap();
    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(2_005))
        .unwrap();
    ownership.activate(OwnerEpoch::new(2_006)).unwrap();
    let mut inputs = AcquisitionInputs::default();
    let mut database = LeaseDatabase::default();
    let mut ports = DirectPorts::default();
    let Ok(CurrentSchedulerTrackedWorkerDispatch::Direct(
        CurrentSchedulerTrackedDirectDispatch::AutomaticLeaderboardCleanup { result, .. },
    )) = dispatch_current_scheduler_tracked(
        work,
        &ownership,
        &mut inputs,
        &mut database,
        &mut ports,
    )
    else {
        panic!("stale daily cleanup must retain a terminal direct result");
    };
    assert!(matches!(
        result,
        Err(CurrentSchedulerDirectJobError::Ownership(
            AdmissionError::EpochMismatch { .. }
        ))
    ));
    assert!(ports.borrows().is_empty());
}

/// acquire once, route through the actual registry, and preserve later busy custody
#[test]
fn tracked_worker_routes_acquired_owner_operation_and_reports_busy_contender() {
    let ownership = active_scheduler(2_007);
    let first = CurrentSchedulerTrackedWork::OwnerOperation(recurring_owner_operation(
        &ownership,
        "capacity observation retention",
    ));
    let mut first_inputs = lifecycle_inputs(2_007_000, 0x27);
    let mut database = LeaseDatabase::default();
    let mut ports = DirectPorts::default();
    let Ok(CurrentSchedulerTrackedWorkerDispatch::OwnerOperationAdmitted { metadata, dispatch }) =
        dispatch_current_scheduler_tracked(
            first,
            &ownership,
            &mut first_inputs,
            &mut database,
            &mut ports,
        )
    else {
        panic!("first retention occurrence must acquire and select its actor");
    };
    assert_eq!(
        metadata.registration().name,
        "capacity observation retention"
    );
    assert!(matches!(
        *dispatch,
        AdmittedSchedulerRegistryDispatch::CapacityObservationRetention(_)
    ));
    assert_eq!(first_inputs.acquisition_calls(), 1);
    assert_eq!(database.begin_calls(), 1);
    assert_eq!(database.mark_calls(), 1);

    let contender = CurrentSchedulerTrackedWork::OwnerOperation(recurring_owner_operation(
        &ownership,
        "capacity observation retention",
    ));
    let mut contender_inputs = lifecycle_inputs(2_007_001, 0x28);
    let Ok(CurrentSchedulerTrackedWorkerDispatch::OwnerOperationBusy { metadata, state }) =
        dispatch_current_scheduler_tracked(
            contender,
            &ownership,
            &mut contender_inputs,
            &mut database,
            &mut ports,
        )
    else {
        panic!("unexpired incumbent must remain busy without registry dispatch");
    };
    assert_eq!(
        metadata.registration().name,
        "capacity observation retention"
    );
    assert_eq!(
        state.operation,
        AdminOperationName::CapacityObservationRetention
    );
    assert_eq!(contender_inputs.acquisition_calls(), 1);
    assert_eq!(database.begin_calls(), 2);
    assert_eq!(database.mark_calls(), 1);
    assert!(ports.borrows().is_empty());
}

/// reject stale owner-operation work before beginning lease acquisition
#[test]
fn tracked_worker_revalidates_owner_operation_before_acquisition() {
    let mut ownership = active_scheduler(2_008);
    let work = CurrentSchedulerTrackedWork::OwnerOperation(recurring_owner_operation(
        &ownership,
        "capacity observation retention",
    ));
    ownership.lose_owner(OwnerEpoch::new(2_008)).unwrap();
    let mut inputs = lifecycle_inputs(2_008_000, 0x29);
    let mut database = LeaseDatabase::default();
    let mut ports = DirectPorts::default();
    let Err(CurrentSchedulerTrackedWorkerError::OwnerOperation(
        CurrentSchedulerOwnerOperationStartError::Ownership(AdmissionError::Closed(_)),
    )) = dispatch_current_scheduler_tracked(
        work,
        &ownership,
        &mut inputs,
        &mut database,
        &mut ports,
    )
    else {
        panic!("lost scheduler ownership must stop before acquisition");
    };
    assert_eq!(inputs.acquisition_calls(), 0);
    assert_eq!(database.begin_calls(), 0);
    assert!(ports.borrows().is_empty());
}
