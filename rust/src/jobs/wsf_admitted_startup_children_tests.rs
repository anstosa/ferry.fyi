//! Verify concrete startup WSF children through the sealed scheduler and shared lease.

use super::{
    AcquisitionInputs, LeaseDatabase, ShortEffects, WsfTrace, acquire_owner_operation,
    active_scheduler, lifecycle_inputs, recurring_owner_operation, startup_wsf_operation,
};
use crate::{
    admin_operation::{LeaseOutcome, OperationStatus},
    admin_operation_acquisition::{AdminOperationAcquisition, acquire_admin_operation_lease},
    admin_operation_run::{AdminOperationRenewalOutcome, AdminOperationRun},
    api::admin_operations_route::AdminOperationName,
    ownership::SchedulerOwnership,
    wsf_admitted_long_child::WsfAdmittedLongBranchCompletion,
    wsf_admitted_notifying_body::{AdmittedWsfNotifyingBody, AdmittedWsfNotifyingBodySelection},
    wsf_admitted_schedule_child::WsfAdmittedScheduleEffects,
    wsf_admitted_startup_children::{
        AdmittedWsfManualChildrenSelection, AdmittedWsfSchedulerChildrenSelection,
        AdmittedWsfStartupChildren, AdmittedWsfStartupChildrenSelection,
        AdmittedWsfStartupChildrenTerminalTransition, CompletedWsfScheduleSurvivorObservation,
        WsfAdmittedChildrenProvenance, WsfAdmittedChildrenSequence, WsfStartupChildrenPhase,
        WsfStartupLongCompletion, WsfStartupLongRetirement, WsfStartupLongStart,
        WsfStartupSchedulePairObservation, WsfStartupScheduleStart, WsfStartupShortRun,
    },
    wsf_long_refresh::{
        WsfLongBranchStart, WsfLongParallelBranch, WsfLongRefreshEffects, WsfLongRefreshState,
        WsfLongRefreshToken,
    },
    wsf_schedule_refresh::{
        WsfSchedulePair, WsfSchedulePairToken, WsfScheduleRefreshEffects, WsfScheduleRefreshState,
        WsfScheduleRefreshTarget, WsfScheduleValidRange,
    },
    wsf_short_refresh::WsfShortRefreshState,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LongCall {
    Warming(bool),
    Cameras,
    Vessels,
    Routes,
    Terminals,
    CoreReady(bool),
}

struct LongEffects {
    calls: Vec<LongCall>,
    token: Option<WsfLongRefreshToken>,
}

impl LongEffects {
    /// Construct one pending two-provider long-refresh fixture.
    fn pending() -> Self {
        Self {
            calls: Vec::new(),
            token: None,
        }
    }

    /// Return the token captured by both provider starts.
    fn token(&self) -> WsfLongRefreshToken {
        self.token.expect("long providers must publish one token")
    }
}

impl WsfLongRefreshEffects for LongEffects {
    type Error = &'static str;

    /// Record source warming publication and cleanup.
    fn set_warming(&mut self, warming: bool) {
        self.calls.push(LongCall::Warming(warming));
    }

    /// Hold the camera promise at the first side of the actual barrier.
    fn start_cameras(&mut self, token: WsfLongRefreshToken) -> WsfLongBranchStart<Self::Error> {
        self.calls.push(LongCall::Cameras);
        self.token = Some(token);
        WsfLongBranchStart::Pending
    }

    /// Hold the vessel promise at the second side of the actual barrier.
    fn start_vessels(&mut self, token: WsfLongRefreshToken) -> WsfLongBranchStart<Self::Error> {
        self.calls.push(LongCall::Vessels);
        assert_eq!(self.token, Some(token));
        WsfLongBranchStart::Pending
    }

    /// Record the first dependent call after both providers fulfill.
    fn update_routes(&mut self) -> Result<(), Self::Error> {
        self.calls.push(LongCall::Routes);
        Ok(())
    }

    /// Record the second dependent call after routes fulfill.
    fn update_terminals(&mut self) -> Result<(), Self::Error> {
        self.calls.push(LongCall::Terminals);
        Ok(())
    }

    /// Record readiness only after terminal refresh fulfillment.
    fn set_core_ready(&mut self, ready: bool) {
        self.calls.push(LongCall::CoreReady(ready));
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ScheduleStart {
    date: String,
    pair_index: usize,
    token: WsfSchedulePairToken,
    worker_index: usize,
}

struct ScheduleEffects {
    calls: Vec<&'static str>,
    pairs: Vec<WsfSchedulePair>,
    starts: Vec<ScheduleStart>,
}

impl ScheduleEffects {
    /// Construct stable directed pairs for the requested worker-pool scenario.
    fn with_pair_count(pair_count: usize) -> Self {
        Self {
            calls: Vec::new(),
            pairs: (0..pair_count)
                .map(|index| WsfSchedulePair {
                    mate_id: format!("mate-{index}"),
                    terminal_id: format!("terminal-{index}"),
                })
                .collect(),
            starts: Vec::new(),
        }
    }
}

impl WsfScheduleRefreshEffects for ScheduleEffects {
    type Error = &'static str;

    /// Return one changed provider flush marker.
    fn fetch_cache_flush_date(&mut self) -> Result<f64, Self::Error> {
        self.calls.push("flush");
        Ok(101.0)
    }

    /// Reject the unreachable explicit-target cache path.
    fn has_explicit_schedule(&mut self, _terminal_id: &str, _mate_id: &str, _date: &str) -> bool {
        panic!("startup schedule refresh must use the all-pairs target")
    }

    /// Force the source-default target through a full refresh.
    fn has_fetched_date(&mut self, _date: &str) -> bool {
        self.calls.push("has-date");
        false
    }

    /// Reject the unreachable unchanged-cache branch.
    fn refresh_cached_tidal_cancellations(
        &mut self,
        _target: &WsfScheduleRefreshTarget,
    ) -> Result<(), Self::Error> {
        panic!("changed flush marker cannot enter cached tidal refresh")
    }

    /// Preserve the provider's nullable valid-range response.
    fn fetch_valid_range(&mut self) -> Result<Option<WsfScheduleValidRange>, Self::Error> {
        self.calls.push("range");
        Ok(None)
    }

    /// Return every directed pair in stable provider order.
    fn all_schedule_pairs(&mut self) -> Vec<WsfSchedulePair> {
        self.calls.push("pairs");
        self.pairs.clone()
    }

    /// Retain each provider start and its generation-bound callback token.
    fn start_schedule_pair(
        &mut self,
        worker_index: usize,
        pair_index: usize,
        _pair: &WsfSchedulePair,
        date: &str,
        _valid_range: Option<WsfScheduleValidRange>,
        token: WsfSchedulePairToken,
    ) {
        self.starts.push(ScheduleStart {
            date: date.to_owned(),
            pair_index,
            token,
            worker_index,
        });
    }

    /// Record timing only after every actual pair worker fulfills.
    fn update_timing(&mut self) -> Result<(), Self::Error> {
        self.calls.push("timing");
        Ok(())
    }
}

impl WsfAdmittedScheduleEffects for ScheduleEffects {
    /// Supply the source WSF service date rather than scheduler-fire telemetry.
    fn current_wsf_service_date(&mut self) -> Result<String, Self::Error> {
        self.calls.push("service-date");
        Ok("2026-11-23".to_owned())
    }
}

/// Select the concrete child driver from one actual sealed startup acquisition.
fn startup_children(
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> AdmittedWsfStartupChildren {
    let work = startup_wsf_operation(ownership);
    let admitted = acquire_owner_operation(work, ownership, inputs, database);
    let AdmittedWsfNotifyingBodySelection::Accepted(body) =
        AdmittedWsfNotifyingBody::select(admitted)
    else {
        panic!("sealed startup work must select its notifying body");
    };
    let AdmittedWsfStartupChildrenSelection::Accepted(children) =
        AdmittedWsfStartupChildren::select(body)
    else {
        panic!("untouched notifying body must transfer concrete startup custody");
    };
    children
}

/// Acquire one manual logical operation through the real shared-row SQL boundary.
fn acquire_manual_run(
    operation: AdminOperationName,
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> AdminOperationRun {
    let acquisition = acquire_admin_operation_lease(ownership, operation, inputs, database)
        .expect("manual fixture acquisition must complete");
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual fixture must acquire its physical row");
    };
    committed
        .start(ownership, AdminOperationRun::from_permit)
        .expect("manual fixture owner must remain active")
}

/// Full startup uses one SQL lease across both long barriers, short work, and four schedule workers.
#[test]
fn full_startup_children_reuse_one_lease_and_finish_after_actual_async_barriers() {
    let ownership = active_scheduler(120);
    let mut inputs = lifecycle_inputs(120_000, 0x78);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    let mut long_effects = LongEffects::pending();
    assert!(matches!(
        children.start_long(&ownership, &mut long_state, &mut long_effects),
        WsfStartupLongStart::AwaitingBarrier
    ));
    let long_token = long_effects.token();
    assert_eq!(children.phase(), WsfStartupChildrenPhase::LongPending);
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token: long_token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::StillPending
    ));
    assert!(!long_effects.calls.contains(&LongCall::Routes));

    let renewal = children.begin_renewal().unwrap();
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        children.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Renewed { .. }
    ));
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token: long_token,
                branch: WsfLongParallelBranch::Vessels,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::AdvancedToShort
    ));
    assert_eq!(
        long_effects.calls,
        [
            LongCall::Warming(true),
            LongCall::Cameras,
            LongCall::Vessels,
            LongCall::Routes,
            LongCall::Terminals,
            LongCall::CoreReady(true),
            LongCall::Warming(false),
        ]
    );

    let mut short_state = WsfShortRefreshState::idle();
    let mut short_effects = ShortEffects::new(None);
    assert!(matches!(
        children.run_short(&ownership, &mut short_state, &mut short_effects),
        WsfStartupShortRun::AdvancedToSchedule
    ));
    assert!(short_effects.calls.contains(&WsfTrace::Cancellation));
    assert!(short_effects.calls.contains(&WsfTrace::Delay));
    assert!(short_effects.calls.contains(&WsfTrace::SailingLifecycle));

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(4);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::AwaitingPairBarrier
    ));
    assert_eq!(schedule_effects.starts.len(), 4);
    assert_eq!(
        schedule_effects
            .starts
            .iter()
            .map(|start| (start.worker_index, start.pair_index, start.date.as_str()))
            .collect::<Vec<_>>(),
        [
            (0, 0, "2026-11-23"),
            (1, 1, "2026-11-23"),
            (2, 2, "2026-11-23"),
            (3, 3, "2026-11-23"),
        ]
    );
    let tokens = schedule_effects
        .starts
        .iter()
        .map(|start| start.token)
        .collect::<Vec<_>>();
    let mut follow_up_starts = 0;
    assert_eq!(
        children.start_schedule_pair_follow_up(&ownership, &schedule_state, tokens[0], || {
            follow_up_starts += 1;
        },),
        Ok(())
    );
    assert_eq!(follow_up_starts, 1);
    assert_eq!(schedule_effects.starts.len(), 4);
    // the first three fulfilled workers cannot complete the four-worker Promise-all barrier
    for (index, token) in tokens.iter().copied().take(3).enumerate() {
        assert!(matches!(
            children.observe_schedule_pair(
                &ownership,
                &mut schedule_state,
                &mut schedule_effects,
                token,
                Ok(index + 1),
            ),
            WsfStartupSchedulePairObservation::Running
        ));
    }
    assert!(!schedule_effects.calls.contains(&"timing"));
    assert!(matches!(
        children.observe_schedule_pair(
            &ownership,
            &mut schedule_state,
            &mut schedule_effects,
            tokens[3],
            Ok(4),
        ),
        WsfStartupSchedulePairObservation::Completed { ref result, .. }
            if result.slot_counts == [1, 2, 3, 4]
    ));
    assert_eq!(schedule_effects.calls.last(), Some(&"timing"));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Succeeded));

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("fulfilled concrete children must expose terminal custody");
    };
    assert!(!completed.has_schedule_survivors());
    inputs.lease_times.push_back(120_005);
    inputs.model_times.push_back(120_006);
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.renew_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Confirmed lease loss retains then explicitly retires the long generation without successors.
#[test]
fn lease_loss_during_long_barrier_denies_callbacks_and_never_starts_later_children() {
    let ownership = active_scheduler(121);
    let mut inputs = lifecycle_inputs(121_000, 0x79);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    let mut long_effects = LongEffects::pending();
    assert!(matches!(
        children.start_long(&ownership, &mut long_state, &mut long_effects),
        WsfStartupLongStart::AwaitingBarrier
    ));
    let long_token = long_effects.token();
    let renewal = children.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("stolen-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        children.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(
        children.phase(),
        WsfStartupChildrenPhase::LongRetirementRequired
    );
    let calls_before_denial = long_effects.calls.clone();
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token: long_token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::NotPending {
            phase: WsfStartupChildrenPhase::LongRetirementRequired,
        }
    ));
    assert_eq!(long_effects.calls, calls_before_denial);
    assert!(matches!(
        children.retire_long_after_authority_loss(&mut long_state, &mut long_effects),
        WsfStartupLongRetirement::Retired(_)
    ));
    assert!(!long_state.is_in_flight());
    assert_eq!(long_effects.calls.last(), Some(&LongCall::Warming(false)));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Failed));

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("retired lost authority must expose failed terminal custody");
    };
    let mut schedule_state = WsfScheduleRefreshState::new();
    inputs.lease_times.push_back(121_005);
    inputs.model_times.push_back(121_006);
    let fenced = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .unwrap();
    assert!(!fenced.updated);
    assert_eq!(fenced.state.status, OperationStatus::Running);
    assert_eq!(database.finish_calls, 1);
    assert_eq!(database.read_calls, 1);
    assert_eq!(
        database.row.as_ref().unwrap().lease_token.as_deref(),
        Some("stolen-token")
    );
}

struct FailedScheduleFixture {
    completed: crate::wsf_admitted_startup_children::CompletedAdmittedWsfStartupChildren,
    database: LeaseDatabase,
    inputs: AcquisitionInputs,
    ownership: SchedulerOwnership,
    schedule_effects: ScheduleEffects,
    schedule_state: WsfScheduleRefreshState,
    survivor_token: WsfSchedulePairToken,
}

/// Reach one failed outer schedule barrier with three already-handed survivors retained.
fn failed_schedule_fixture(epoch: u64, token_byte: u8) -> FailedScheduleFixture {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs((epoch as i64) * 1_000, token_byte);
    let mut database = LeaseDatabase::default();
    let mut children = startup_children(&ownership, &mut inputs, &mut database);
    let mut long_state = WsfLongRefreshState::idle();
    let mut long_effects = LongEffects::pending();
    assert!(matches!(
        children.start_long(&ownership, &mut long_state, &mut long_effects),
        WsfStartupLongStart::AwaitingBarrier
    ));
    let long_token = long_effects.token();
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token: long_token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::StillPending
    ));
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token: long_token,
                branch: WsfLongParallelBranch::Vessels,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::AdvancedToShort
    ));
    let mut short_state = WsfShortRefreshState::idle();
    let mut short_effects = ShortEffects::new(None);
    assert!(matches!(
        children.run_short(&ownership, &mut short_state, &mut short_effects),
        WsfStartupShortRun::AdvancedToSchedule
    ));

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(6);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::AwaitingPairBarrier
    ));
    let failed_token = schedule_effects.starts[0].token;
    let survivor_token = schedule_effects.starts[1].token;
    assert!(matches!(
        children.observe_schedule_pair(
            &ownership,
            &mut schedule_state,
            &mut schedule_effects,
            failed_token,
            Err("pair failed"),
        ),
        WsfStartupSchedulePairObservation::Rejected {
            background_settled: false,
            source: "pair failed",
            ..
        }
    ));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Failed));
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(completed) = children.into_terminal()
    else {
        panic!("first pair rejection must publish failed outer completion");
    };
    assert!(completed.has_schedule_survivors());
    FailedScheduleFixture {
        completed,
        database,
        inputs,
        ownership,
        schedule_effects,
        schedule_state,
        survivor_token,
    }
}

/// A normal failed finish retains survivors and permits their next pair under the same owner.
#[test]
fn acknowledged_failed_finish_keeps_source_survivors_running_under_original_owner() {
    let mut fixture = failed_schedule_fixture(122, 0x7a);
    let finished = fixture
        .completed
        .finish(
            &mut fixture.inputs,
            &mut fixture.database,
            &mut fixture.schedule_state,
        )
        .unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
    assert!(fixture.completed.has_schedule_survivors());
    let starts_before_survivor = fixture.schedule_effects.starts.len();
    let mut follow_up_starts = 0;
    assert_eq!(
        fixture.completed.start_schedule_pair_follow_up(
            &fixture.ownership,
            &fixture.schedule_state,
            fixture.survivor_token,
            || {
                follow_up_starts += 1;
            },
        ),
        Ok(())
    );
    assert_eq!(follow_up_starts, 1);
    assert_eq!(
        fixture.schedule_effects.starts.len(),
        starts_before_survivor
    );
    assert!(matches!(
        fixture.completed.observe_schedule_survivor(
            &fixture.ownership,
            &mut fixture.schedule_state,
            &mut fixture.schedule_effects,
            fixture.survivor_token,
            Ok(2),
        ),
        CompletedWsfScheduleSurvivorObservation::Observed(
            crate::wsf_admitted_schedule_child::WsfAdmittedScheduleSurvivorObservation::Running
        )
    ));
    assert_eq!(
        fixture.schedule_effects.starts.len(),
        starts_before_survivor + 1
    );
    fixture
        .completed
        .abandon_schedule_survivors(&mut fixture.schedule_state);
    assert!(!fixture.completed.has_schedule_survivors());
    assert!(!fixture.schedule_effects.calls.contains(&"timing"));
}

/// A lost finish fence retires retained failed-pool survivors before any descendant refill.
#[test]
fn finish_fence_loss_retires_failed_schedule_survivors_without_new_provider_calls() {
    let mut fixture = failed_schedule_fixture(123, 0x7b);
    fixture.database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let finished = fixture
        .completed
        .finish(
            &mut fixture.inputs,
            &mut fixture.database,
            &mut fixture.schedule_state,
        )
        .unwrap();
    assert!(!finished.updated);
    assert!(!fixture.completed.has_schedule_survivors());
    let starts_before_denial = fixture.schedule_effects.starts.len();
    assert!(matches!(
        fixture.completed.observe_schedule_survivor(
            &fixture.ownership,
            &mut fixture.schedule_state,
            &mut fixture.schedule_effects,
            fixture.survivor_token,
            Ok(2),
        ),
        CompletedWsfScheduleSurvivorObservation::NoSurvivors { outcome: Ok(2) }
    ));
    assert_eq!(fixture.schedule_effects.starts.len(), starts_before_denial);
    assert!(!fixture.schedule_effects.calls.contains(&"timing"));
}

#[derive(Default)]
struct UnknownFinishDatabase {
    finish_calls: usize,
}

impl crate::admin_operation_run::AdminOperationRunDatabase for UnknownFinishDatabase {
    type Error = &'static str;

    /// Reject the unreachable renewal path in this terminal-only adapter.
    fn renew_lease(
        &mut self,
        _statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
        _mutation: crate::admin_operation_run::RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        panic!("terminal uncertainty fixture cannot renew")
    }

    /// Return an unknown result after the irreversible finish call starts.
    fn finish_operation(
        &mut self,
        _statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
        _mutation: crate::admin_operation_run::FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.finish_calls += 1;
        Err("finish outcome unknown")
    }

    /// Reject readback because the finish acknowledgement was unknown.
    fn read_state(
        &mut self,
        _statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
        _operation: &'static str,
    ) -> Result<Vec<crate::admin_operation_acquisition::AdminOperationLeaseRow>, Self::Error> {
        panic!("unknown finish acknowledgement cannot continue to readback")
    }
}

/// Unknown irreversible finish acknowledgement retires survivors and forbids refill.
#[test]
fn unknown_finish_acknowledgement_retires_failed_schedule_survivors() {
    let mut fixture = failed_schedule_fixture(124, 0x7c);
    let mut database = UnknownFinishDatabase::default();
    let result = fixture.completed.finish(
        &mut fixture.inputs,
        &mut database,
        &mut fixture.schedule_state,
    );
    assert!(matches!(
        result,
        Err(
            crate::admin_operation_run::AdminOperationFinishError::Failure(
                crate::admin_operation_run::AdminOperationRunFailure::Database {
                    phase: crate::admin_operation_run::AdminOperationRunPhase::Finish,
                    ..
                }
            )
        )
    ));
    assert_eq!(database.finish_calls, 1);
    assert!(!fixture.completed.has_schedule_survivors());
    let starts_before_denial = fixture.schedule_effects.starts.len();
    assert!(matches!(
        fixture.completed.observe_schedule_survivor(
            &fixture.ownership,
            &mut fixture.schedule_state,
            &mut fixture.schedule_effects,
            fixture.survivor_token,
            Ok(2),
        ),
        CompletedWsfScheduleSurvivorObservation::NoSurvivors { outcome: Ok(2) }
    ));
    assert_eq!(fixture.schedule_effects.starts.len(), starts_before_denial);
}

/// Manual full refresh reuses one row and runs the actual short path without notification modules.
#[test]
fn manual_full_refresh_uses_non_notifying_short_and_awaits_each_actual_child() {
    let ownership = active_scheduler(130);
    let mut inputs = lifecycle_inputs(130_000, 0x82);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::WsfRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedWsfManualChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_manual_operation(run)
    else {
        panic!("manual wsf-refresh must select the shared actor");
    };
    assert_eq!(
        children.provenance(),
        WsfAdmittedChildrenProvenance::ManualAdmin
    );
    assert_eq!(children.scheduler_metadata(), None);
    assert_eq!(
        children.sequence(),
        WsfAdmittedChildrenSequence::Full {
            short_invocation:
                crate::wsf_short_refresh::WsfShortRefreshInvocation::ManualNonNotifying,
        }
    );
    assert_eq!(children.phase(), WsfStartupChildrenPhase::LongReady);
    assert_eq!(
        children.run().requested_operation(),
        AdminOperationName::WsfRefresh
    );
    assert_eq!(
        children.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    let mut early_schedule_state = WsfScheduleRefreshState::new();
    let mut early_schedule_effects = ScheduleEffects::with_pair_count(0);
    assert!(matches!(
        children.start_schedule(
            &ownership,
            &mut early_schedule_state,
            &mut early_schedule_effects,
        ),
        WsfStartupScheduleStart::NotReady {
            phase: WsfStartupChildrenPhase::LongReady,
        }
    ));
    assert!(early_schedule_effects.calls.is_empty());

    let mut long_state = WsfLongRefreshState::idle();
    let mut long_effects = LongEffects::pending();
    assert!(matches!(
        children.start_long(&ownership, &mut long_state, &mut long_effects),
        WsfStartupLongStart::AwaitingBarrier
    ));
    let token = long_effects.token();
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Cameras,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::StillPending
    ));
    assert!(!long_effects.calls.contains(&LongCall::Routes));
    assert!(matches!(
        children.complete_long_branch(
            &ownership,
            &mut long_state,
            &mut long_effects,
            WsfAdmittedLongBranchCompletion {
                token,
                branch: WsfLongParallelBranch::Vessels,
                result: Ok(()),
            },
        ),
        WsfStartupLongCompletion::AdvancedToShort
    ));

    let mut short_state = WsfShortRefreshState::idle();
    let mut short_effects = ShortEffects::new(None);
    assert!(matches!(
        children.run_short(&ownership, &mut short_state, &mut short_effects),
        WsfStartupShortRun::AdvancedToSchedule
    ));
    assert!(short_effects.calls.contains(&WsfTrace::VesselStatus));
    assert!(short_effects.calls.contains(&WsfTrace::Capacity));
    assert!(short_effects.calls.contains(&WsfTrace::Tide));
    assert!(short_effects.calls.contains(&WsfTrace::Weather));
    assert!(!short_effects.calls.contains(&WsfTrace::LoadNotifications));
    assert!(!short_effects.calls.contains(&WsfTrace::Cancellation));
    assert!(!short_effects.calls.contains(&WsfTrace::Delay));
    assert!(!short_effects.calls.contains(&WsfTrace::SailingLifecycle));

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(0);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::Completed(_)
    ));
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("manual full refresh must await schedules before terminalization");
    };
    assert_eq!(
        completed.provenance(),
        WsfAdmittedChildrenProvenance::ManualAdmin
    );
    assert_eq!(completed.scheduler_metadata(), None);
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Scheduled schedule-refresh enters the same actor at ScheduleReady with source metadata intact.
#[test]
fn scheduled_schedule_refresh_skips_long_and_short_but_waits_for_its_pair_barrier() {
    let ownership = active_scheduler(131);
    let work = recurring_owner_operation(&ownership, "daily WSF schedule refresh");
    let expected_metadata = work.metadata();
    let mut inputs = lifecycle_inputs(131_000, 0x83);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfSchedulerChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_scheduler_operation(admitted)
    else {
        panic!("scheduled schedule-refresh must select the shared actor");
    };
    assert_eq!(
        children.provenance(),
        WsfAdmittedChildrenProvenance::Scheduler(expected_metadata)
    );
    assert_eq!(children.scheduler_metadata(), Some(expected_metadata));
    assert_eq!(
        children.sequence(),
        WsfAdmittedChildrenSequence::ScheduleOnly
    );
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ScheduleReady);
    assert_eq!(
        children.run().requested_operation(),
        AdminOperationName::ScheduleRefresh
    );
    assert_eq!(
        children.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    let mut long_state = WsfLongRefreshState::idle();
    let mut long_effects = LongEffects::pending();
    assert!(matches!(
        children.start_long(&ownership, &mut long_state, &mut long_effects),
        WsfStartupLongStart::NotReady {
            phase: WsfStartupChildrenPhase::ScheduleReady,
        }
    ));
    assert!(long_effects.calls.is_empty());
    assert!(!long_state.is_in_flight());

    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(2);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::AwaitingPairBarrier
    ));
    let tokens = schedule_effects
        .starts
        .iter()
        .map(|start| start.token)
        .collect::<Vec<_>>();
    assert!(matches!(
        children.observe_schedule_pair(
            &ownership,
            &mut schedule_state,
            &mut schedule_effects,
            tokens[0],
            Ok(3),
        ),
        WsfStartupSchedulePairObservation::Running
    ));
    assert!(!schedule_effects.calls.contains(&"timing"));
    assert!(matches!(
        children.observe_schedule_pair(
            &ownership,
            &mut schedule_state,
            &mut schedule_effects,
            tokens[1],
            Ok(4),
        ),
        WsfStartupSchedulePairObservation::Completed { .. }
    ));
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("standalone schedules must wait for the actual pair barrier");
    };
    assert_eq!(completed.scheduler_metadata(), Some(expected_metadata));
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Manual schedule-refresh uses ScheduleReady without inventing scheduler provenance.
#[test]
fn manual_schedule_refresh_enters_schedule_only_sequence_without_fake_metadata() {
    let ownership = active_scheduler(132);
    let mut inputs = lifecycle_inputs(132_000, 0x84);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::ScheduleRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedWsfManualChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_manual_operation(run)
    else {
        panic!("manual schedule-refresh must select the shared actor");
    };
    assert_eq!(
        children.provenance(),
        WsfAdmittedChildrenProvenance::ManualAdmin
    );
    assert_eq!(children.scheduler_metadata(), None);
    assert_eq!(
        children.sequence(),
        WsfAdmittedChildrenSequence::ScheduleOnly
    );
    assert_eq!(children.phase(), WsfStartupChildrenPhase::ScheduleReady);
    assert_eq!(
        children.run().requested_operation(),
        AdminOperationName::ScheduleRefresh
    );
    assert_eq!(
        children.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    let mut schedule_state = WsfScheduleRefreshState::new();
    let mut schedule_effects = ScheduleEffects::with_pair_count(0);
    assert!(matches!(
        children.start_schedule(&ownership, &mut schedule_state, &mut schedule_effects),
        WsfStartupScheduleStart::Completed(_)
    ));
    assert_eq!(children.terminal_outcome(), Some(LeaseOutcome::Succeeded));
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("manual schedule-only completion must expose terminal custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut schedule_state)
        .unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Unsupported logical keys return their exact admitted custody without child effects.
#[test]
fn generalized_actor_rejects_wrong_operations_intact_without_child_side_effects() {
    let ownership = active_scheduler(133);
    let mut manual_inputs = lifecycle_inputs(133_000, 0x85);
    let mut manual_database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::WsfLongRefresh,
        &ownership,
        &mut manual_inputs,
        &mut manual_database,
    );
    let AdmittedWsfManualChildrenSelection::Rejected(run) =
        AdmittedWsfStartupChildren::select_manual_operation(run)
    else {
        panic!("manual long-only work must remain with its standalone actor");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);

    let work = recurring_owner_operation(&ownership, "long WSF refresh");
    let mut scheduled_inputs = lifecycle_inputs(133_100, 0x86);
    let mut scheduled_database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(
        work,
        &ownership,
        &mut scheduled_inputs,
        &mut scheduled_database,
    );
    let AdmittedWsfSchedulerChildrenSelection::Rejected(admitted) =
        AdmittedWsfStartupChildren::select_scheduler_operation(admitted)
    else {
        panic!("scheduled long-only work must remain with its standalone actor");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(
        admitted.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );
    assert_eq!(manual_database.mark_calls, 1);
    assert_eq!(scheduled_database.mark_calls, 1);
    assert_eq!(manual_database.finish_calls, 0);
    assert_eq!(scheduled_database.finish_calls, 0);
}
