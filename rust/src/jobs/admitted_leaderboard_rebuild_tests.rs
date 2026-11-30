// verify one admitted manual leaderboard read retains exact callback and lease custody

use crate::{
    admin_operation_acquisition::{
        AdminOperationAcquisition, acquire_admin_operation_lease, encode_lease_token,
    },
    admitted_leaderboard_rebuild::{
        AdmittedLeaderboardRebuildEffects, AdmittedLeaderboardRebuildObservation,
        AdmittedLeaderboardRebuildOwnerObservation, AdmittedLeaderboardRebuildPhase,
        AdmittedLeaderboardRebuildSelection, AdmittedLeaderboardRebuildStart,
        AdmittedLeaderboardRebuildTerminalTransition, select_admitted_leaderboard_rebuild,
    },
    leaderboard_rebuild::LeaderboardRebuildPredicate,
};

#[derive(Default)]
struct LeaderboardCountEffects {
    calls: Vec<(
        crate::admitted_leaderboard_rebuild::AdmittedLeaderboardRebuildCountToken,
        LeaderboardRebuildPredicate,
    )>,
    fail_start: bool,
}

impl AdmittedLeaderboardRebuildEffects for LeaderboardCountEffects {
    type Error = &'static str;

    /// record one held count without contacting a database
    fn start_count(
        &mut self,
        token: crate::admitted_leaderboard_rebuild::AdmittedLeaderboardRebuildCountToken,
        predicate: LeaderboardRebuildPredicate,
    ) -> Result<(), Self::Error> {
        self.calls.push((token, predicate));
        // only the explicit fixture failure rejects handoff
        if self.fail_start {
            return Err("fake count start failure");
        }
        Ok(())
    }
}

/// acquire one manual operation through the real common transaction once
fn acquire_leaderboard_manual(
    ownership: &SchedulerOwnership,
    operation: AdminOperationName,
    at_ms: i64,
    token_byte: u8,
) -> (
    crate::admin_operation_run::AdminOperationRun,
    AcquisitionInputs,
    LeaseDatabase,
) {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let acquired = acquire_admin_operation_lease(ownership, operation, &mut inputs, &mut database)
        .expect("leaderboard fixture acquisition must commit");
    let AdminOperationAcquisition::Acquired(committed) = acquired else {
        panic!("leaderboard fixture must acquire its row");
    };
    let run = committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("leaderboard fixture owner must remain active");
    (run, inputs, database)
}

/// exact manual identity starts one source predicate and finishes once
#[test]
fn admitted_leaderboard_rebuild_runs_exact_count_once_and_finishes_original_row() {
    let ownership = active_scheduler(700);
    let (run, mut inputs, mut database) = acquire_leaderboard_manual(
        &ownership,
        AdminOperationName::LeaderboardRebuild,
        700_000,
        0x70,
    );
    let AdmittedLeaderboardRebuildSelection::Accepted(mut body) =
        select_admitted_leaderboard_rebuild(run)
    else {
        panic!("dedicated manual leaderboard run must select");
    };
    assert!(!body.has_scheduler_metadata());
    assert_eq!(body.phase(), AdmittedLeaderboardRebuildPhase::Ready);
    let mut effects = LeaderboardCountEffects::default();
    let AdmittedLeaderboardRebuildStart::Started(token) = body.start(&ownership, &mut effects)
    else {
        panic!("current manual run must start one held count");
    };
    assert_eq!(
        effects.calls,
        vec![(
            token,
            LeaderboardRebuildPredicate::SubjectNotEqualEmptyString,
        )]
    );
    assert!(matches!(
        body.start(&ownership, &mut effects),
        AdmittedLeaderboardRebuildStart::NotReady(AdmittedLeaderboardRebuildPhase::Pending)
    ));
    assert_eq!(effects.calls.len(), 1);
    assert_eq!(
        body.observe_count(&ownership, token, Ok::<u64, &'static str>(41)),
        AdmittedLeaderboardRebuildObservation::Observed {
            outcome: Ok(41),
            token,
        }
    );
    assert_eq!(body.phase(), AdmittedLeaderboardRebuildPhase::Terminal);
    let AdmittedLeaderboardRebuildTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("observed query must expose terminal custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// wrong identity is returned unchanged before any query initiation
#[test]
fn admitted_leaderboard_rebuild_rejects_unrelated_manual_identity() {
    let ownership = active_scheduler(701);
    let (run, _, database) = acquire_leaderboard_manual(
        &ownership,
        AdminOperationName::FareCatalogRefresh,
        701_000,
        0x71,
    );
    let AdmittedLeaderboardRebuildSelection::Rejected(run) =
        select_admitted_leaderboard_rebuild(run)
    else {
        panic!("unrelated operation must retain its original run");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::FareCatalogRefresh
    );
    assert_eq!(
        run.lease_operation(),
        AdminOperationName::FareCatalogRefresh
    );
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 0);
}

/// owner loss before start prevents the count and closes the run without retry
#[test]
fn admitted_leaderboard_rebuild_owner_loss_before_start_suppresses_count() {
    let mut ownership = active_scheduler(702);
    let (run, mut inputs, mut database) = acquire_leaderboard_manual(
        &ownership,
        AdminOperationName::LeaderboardRebuild,
        702_000,
        0x72,
    );
    let AdmittedLeaderboardRebuildSelection::Accepted(mut body) =
        select_admitted_leaderboard_rebuild(run)
    else {
        panic!("dedicated manual leaderboard run must select");
    };
    ownership.lose_owner(OwnerEpoch::new(702)).unwrap();
    let mut effects = LeaderboardCountEffects::default();
    assert!(matches!(
        body.start(&ownership, &mut effects),
        AdmittedLeaderboardRebuildStart::EffectAdmissionFailed(_)
    ));
    assert!(effects.calls.is_empty());
    assert!(matches!(
        body.start(&ownership, &mut effects),
        AdmittedLeaderboardRebuildStart::NotReady(AdmittedLeaderboardRebuildPhase::Terminal)
    ));
    let AdmittedLeaderboardRebuildTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("pre-start loss has no detached callback");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
    assert_eq!(database.finish_calls, 1);
}

/// a handed-off count remains observable after loss but cannot release a replacement row
#[test]
fn admitted_leaderboard_rebuild_detaches_read_and_preserves_replacement_lease() {
    let mut ownership = active_scheduler(703);
    let (run, mut inputs, mut database) = acquire_leaderboard_manual(
        &ownership,
        AdminOperationName::LeaderboardRebuild,
        703_000,
        0x73,
    );
    let AdmittedLeaderboardRebuildSelection::Accepted(mut body) =
        select_admitted_leaderboard_rebuild(run)
    else {
        panic!("dedicated manual leaderboard run must select");
    };
    let mut effects = LeaderboardCountEffects::default();
    let AdmittedLeaderboardRebuildStart::Started(token) = body.start(&ownership, &mut effects)
    else {
        panic!("current owner must hand off one count");
    };
    ownership.lose_owner(OwnerEpoch::new(703)).unwrap();
    assert!(matches!(
        body.observe_owner(&ownership),
        AdmittedLeaderboardRebuildOwnerObservation::Lost(_)
    ));
    assert_eq!(
        body.observe_count(&ownership, token, Ok::<u64, &'static str>(99)),
        AdmittedLeaderboardRebuildObservation::DetachedObserved {
            outcome: Ok(99),
            token,
        }
    );
    let AdmittedLeaderboardRebuildTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("detached callback observation must close query custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    let replacement_token = encode_lease_token(LeaseToken([0x74; 16]));
    let replacement = database.row.as_mut().unwrap();
    replacement.lease_token = Some(replacement_token.clone());
    replacement.started_at_ms = Some(704_000);
    replacement.lease_expires_at_ms = Some(704_000 + 15 * 60 * 1_000);
    replacement.updated_at_ms = 704_000;
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
    assert_eq!(
        finished.state.operation,
        AdminOperationName::LeaderboardRebuild
    );
    assert_eq!(
        database.row.as_ref().unwrap().lease_token.as_deref(),
        Some(replacement_token.as_str())
    );
}

/// renewal loss retains the old read callback but permanently downgrades its outcome
#[test]
fn admitted_leaderboard_rebuild_renewal_loss_joins_read_without_stale_finish() {
    let ownership = active_scheduler(704);
    let (run, mut inputs, mut database) = acquire_leaderboard_manual(
        &ownership,
        AdminOperationName::LeaderboardRebuild,
        704_000,
        0x74,
    );
    let AdmittedLeaderboardRebuildSelection::Accepted(mut body) =
        select_admitted_leaderboard_rebuild(run)
    else {
        panic!("dedicated manual leaderboard run must select");
    };
    let mut effects = LeaderboardCountEffects::default();
    let AdmittedLeaderboardRebuildStart::Started(token) = body.start(&ownership, &mut effects)
    else {
        panic!("current owner must hand off one count");
    };
    let renewal = body.begin_renewal().unwrap();
    let replacement_token = encode_lease_token(LeaseToken([0x75; 16]));
    database.row.as_mut().unwrap().lease_token = Some(replacement_token.clone());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(database.renew_calls, 1);
    assert_eq!(
        body.observe_count(&ownership, token, Ok::<u64, &'static str>(57)),
        AdmittedLeaderboardRebuildObservation::DetachedObserved {
            outcome: Ok(57),
            token,
        }
    );
    let AdmittedLeaderboardRebuildTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("lost renewal still requires exact query observation");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    inputs.lease_times.push_back(704_005);
    inputs.model_times.push_back(704_006);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
    assert_eq!(
        database.row.as_ref().unwrap().lease_token.as_deref(),
        Some(replacement_token.as_str())
    );
}

/// query failure is observed exactly once and never retried
#[test]
fn admitted_leaderboard_rebuild_query_failure_is_terminal_without_retry() {
    let ownership = active_scheduler(706);
    let (run, mut inputs, mut database) = acquire_leaderboard_manual(
        &ownership,
        AdminOperationName::LeaderboardRebuild,
        706_000,
        0x76,
    );
    let AdmittedLeaderboardRebuildSelection::Accepted(mut body) =
        select_admitted_leaderboard_rebuild(run)
    else {
        panic!("dedicated manual leaderboard run must select");
    };
    let mut effects = LeaderboardCountEffects::default();
    let AdmittedLeaderboardRebuildStart::Started(token) = body.start(&ownership, &mut effects)
    else {
        panic!("current owner must hand off one count");
    };
    assert_eq!(
        body.observe_count(&ownership, token, Err::<u64, _>("fake count failure")),
        AdmittedLeaderboardRebuildObservation::Observed {
            outcome: Err("fake count failure"),
            token,
        }
    );
    assert_eq!(
        body.observe_count(&ownership, token, Ok::<u64, &'static str>(5)),
        AdmittedLeaderboardRebuildObservation::Rejected {
            outcome: Ok(5),
            token,
        }
    );
    assert_eq!(effects.calls.len(), 1);
    let AdmittedLeaderboardRebuildTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("failed query must expose terminal custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
}
