// Verify admitted OpenAI camera custody against real registrations and inert effects.

use crate::{
    admitted_openai_camera_refresh::{
        AdmittedManualOpenaiCameraRefreshSelection, AdmittedOpenaiCameraRefreshBody,
        AdmittedOpenaiCameraRefreshProvenance, AdmittedOpenaiCameraRefreshRun,
        AdmittedOpenaiCameraRefreshSelection, AdmittedOpenaiCameraRefreshTerminalTransition,
        AdmittedOpenaiCameraRuntime, AdmittedOpenaiCameraRuntimeEffects,
    },
    openai_camera_batch::{
        OpenaiCameraBatchDefinition, OpenaiCameraBatchEffects, OpenaiCameraOrderedPreparation,
    },
    openai_camera_lane::OpenaiCameraLaneImageResult,
    openai_camera_refresh::{OpenaiCameraConfiguration, OpenaiCameraImageDetail},
    openai_camera_round::{
        OpenaiCameraClassification, OpenaiCameraLocalRoundState, OpenaiCameraRoundEffects,
        OpenaiCameraRoundState, OpenaiCameraScheduledRoundStart,
        start_openai_camera_scheduled_round,
    },
    openai_camera_scheduled_driver::OpenaiCameraScheduledDriverOutcome,
    openai_camera_scheduled_join::OpenaiCameraScheduledLifecycleJoin,
};

const OPENAI_BASE_MS: i64 = 1_798_192_800_000;

/// Acquire the real recurring OpenAI operation while retaining finish fixtures.
fn acquire_openai_camera_scheduled(
    ownership: &SchedulerOwnership,
    at_ms: i64,
    token_byte: u8,
) -> (
    CurrentSchedulerAdmittedOwnerOperation,
    AcquisitionInputs,
    LeaseDatabase,
) {
    let work = recurring_owner_operation(ownership, "OpenAI camera pipeline");
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, ownership, &mut inputs, &mut database);
    (admitted, inputs, database)
}

/// Acquire one explicit manual run through the actual operation transaction.
fn acquire_openai_camera_manual(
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
    let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
        ownership,
        operation,
        &mut inputs,
        &mut database,
    )
    .expect("manual OpenAI fixture acquisition must commit");
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual OpenAI fixture must acquire its row");
    };
    let run = committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual OpenAI fixture owner must remain active");
    (run, inputs, database)
}

/// Count every inert runtime boundary without holding any secret or provider client.
struct OpenaiCameraEffects {
    begin_calls: usize,
    claims:
        VecDeque<Result<Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>, &'static str>>,
    clocks: VecDeque<i64>,
    configuration: OpenaiCameraConfiguration,
    configuration_calls: usize,
    departure_calls: usize,
    fail_departures: bool,
    fail_initialization: bool,
    initialization_calls: usize,
    paid_calls: usize,
    save_calls: usize,
}

impl OpenaiCameraEffects {
    /// Construct one active, credential-free fixture around explicit clocks and claims.
    fn active(
        clocks: impl IntoIterator<Item = i64>,
        claims: impl IntoIterator<
            Item = Result<
                Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>,
                &'static str,
            >,
        >,
    ) -> Self {
        Self {
            begin_calls: 0,
            claims: claims.into_iter().collect(),
            clocks: clocks.into_iter().collect(),
            configuration: OpenaiCameraConfiguration {
                dedicated_api_key_configured: true,
                dedicated_model: Some("reviewed-camera-model".to_owned()),
                dedicated_preprocessor_configured: true,
                detail: Some(OpenaiCameraImageDetail::Auto),
                enabled: true,
            },
            configuration_calls: 0,
            departure_calls: 0,
            fail_departures: false,
            fail_initialization: false,
            initialization_calls: 0,
            paid_calls: 0,
            save_calls: 0,
        }
    }

    /// Construct one disabled fixture that must stop before runtime initialization.
    fn inactive() -> Self {
        let mut effects = Self::active([], []);
        effects.configuration.enabled = false;
        effects
    }
}

impl OpenaiCameraRoundEffects for OpenaiCameraEffects {
    type Error = &'static str;
    type Image = ();
    type Result = OpenaiCameraLaneImageResult;

    /// Return only explicitly scripted execution clocks.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.clocks
            .pop_front()
            .expect("fixture configures every runtime clock")
    }

    /// Return the next inert durable claim without database access.
    fn begin_round(
        &mut self,
        _slot_ms: i64,
    ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
        self.begin_calls += 1;
        self.claims
            .pop_front()
            .expect("fixture configures every durable claim")
    }

    /// Keep the typed local runtime active unless admission itself skips.
    fn is_aborted(&self) -> bool {
        false
    }

    /// Record inert state persistence only for explicit completion fixtures.
    fn save_state(
        &mut self,
        _state: &OpenaiCameraRoundState<Self::Result>,
    ) -> Result<(), Self::Error> {
        self.save_calls += 1;
        Ok(())
    }

    /// Reject every paid-provider attempt in this validation lane.
    fn classify(
        &mut self,
        _images: &[Self::Image],
    ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
        self.paid_calls += 1;
        panic!("admitted OpenAI camera fixtures never classify");
    }
}

impl OpenaiCameraBatchEffects for OpenaiCameraEffects {
    /// Reject every preprocessor attempt in this validation lane.
    fn prepare_concurrently(
        &mut self,
        _definitions: &[OpenaiCameraBatchDefinition],
    ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
        self.paid_calls += 1;
        panic!("admitted OpenAI camera fixtures never preprocess");
    }
}

impl AdmittedOpenaiCameraRuntimeEffects for OpenaiCameraEffects {
    /// Return one non-secret configuration projection and count its read.
    fn configuration(&mut self) -> OpenaiCameraConfiguration {
        self.configuration_calls += 1;
        self.configuration.clone()
    }

    /// Build only inert reviewed runtime inputs after the active gate.
    fn initialize_active_runtime(
        &mut self,
        _configuration: &OpenaiCameraConfiguration,
    ) -> Result<AdmittedOpenaiCameraRuntime, Self::Error> {
        self.initialization_calls += 1;
        // one explicit fixture failure cannot reach clock, claim or provider work
        if self.fail_initialization {
            return Err("runtime initialization failed");
        }
        Ok(AdmittedOpenaiCameraRuntime {
            definitions: Vec::new(),
            inference_key: "reviewed-inference-key".to_owned(),
        })
    }

    /// Project no departures only after exact durable round admission.
    fn departures(
        &mut self,
    ) -> Result<Vec<crate::openai_camera_round::OpenaiCameraRoundDeparture>, Self::Error> {
        self.departure_calls += 1;
        // one explicit projection failure exercises local release after durable claim
        if self.fail_departures {
            return Err("departure projection failed");
        }
        Ok(Vec::new())
    }
}

/// The exact recurring source uses its existing fixed lease and claimed-slot skip.
#[test]
fn admitted_openai_camera_selects_real_schedule_without_reacquiring() {
    let ownership = active_scheduler(170);
    let (admitted, mut inputs, mut database) =
        acquire_openai_camera_scheduled(&ownership, OPENAI_BASE_MS, 0xaa);
    assert_eq!(database.mark_calls, 1);
    let AdmittedOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_scheduled(admitted)
    else {
        panic!("real OpenAI camera registration must select");
    };
    assert!(matches!(
        body.provenance(),
        AdmittedOpenaiCameraRefreshProvenance::RecurringScheduler(metadata)
            if metadata.registration().name == "OpenAI camera pipeline"
    ));
    assert_eq!(body.run().heartbeat_interval_ms(), None);
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::active([OPENAI_BASE_MS, OPENAI_BASE_MS], [Ok(None)]);
    let AdmittedOpenaiCameraRefreshRun::Settled { outcome, result } =
        body.execute(&ownership, &join, &mut local, &mut effects)
    else {
        panic!("claimed durable slot must settle");
    };
    assert_eq!(outcome, LeaseOutcome::Succeeded);
    assert_eq!(
        result.unwrap().as_ref(),
        &Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
    );
    assert_eq!(effects.configuration_calls, 1);
    assert_eq!(effects.initialization_calls, 1);
    assert_eq!(effects.begin_calls, 1);
    assert_eq!(effects.departure_calls, 0);
    assert_eq!(effects.paid_calls, 0);
    assert_eq!(database.mark_calls, 1);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("settled claimed-slot skip must expose finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
}

/// Disabled manual execution constructs no runtime and finishes successfully.
#[test]
fn admitted_openai_camera_manual_inactive_configuration_is_effect_free() {
    let ownership = active_scheduler(171);
    let (run, mut inputs, mut database) = acquire_openai_camera_manual(
        &ownership,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        OPENAI_BASE_MS + 100,
        0xab,
    );
    let AdmittedManualOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_authorized_manual(run)
    else {
        panic!("authorized manual OpenAI camera run must select");
    };
    assert_eq!(
        body.provenance(),
        AdmittedOpenaiCameraRefreshProvenance::ManualAdmin
    );
    assert!(body.scheduler_metadata().is_none());
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::inactive();
    assert!(matches!(
        body.execute(&ownership, &join, &mut local, &mut effects),
        AdmittedOpenaiCameraRefreshRun::SkippedInactive
    ));
    assert_eq!(effects.configuration_calls, 1);
    assert_eq!(effects.initialization_calls, 0);
    assert_eq!(effects.begin_calls, 0);
    assert_eq!(effects.departure_calls, 0);
    assert_eq!(effects.paid_calls, 0);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("inactive skip must expose finish custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Succeeded
    );
}

/// Off-tick admission succeeds without a durable claim or paid effect.
#[test]
fn admitted_openai_camera_preserves_off_tick_skip() {
    let ownership = active_scheduler(172);
    let (admitted, mut inputs, mut database) =
        acquire_openai_camera_scheduled(&ownership, OPENAI_BASE_MS + 200, 0xac);
    let AdmittedOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_scheduled(admitted)
    else {
        panic!("real OpenAI camera registration must select");
    };
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::active([OPENAI_BASE_MS, OPENAI_BASE_MS + 30_001], []);
    let AdmittedOpenaiCameraRefreshRun::Settled { outcome, result } =
        body.execute(&ownership, &join, &mut local, &mut effects)
    else {
        panic!("off-tick invocation must settle");
    };
    assert_eq!(outcome, LeaseOutcome::Succeeded);
    assert_eq!(
        result.unwrap().as_ref(),
        &Ok(OpenaiCameraScheduledDriverOutcome::SkippedOffTick)
    );
    assert_eq!(effects.begin_calls, 0);
    assert_eq!(effects.departure_calls, 0);
    assert_eq!(effects.paid_calls, 0);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("off-tick skip must expose finish custody");
    };
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Succeeded
    );
}

/// Existing local custody coalesces before any new clock, claim or paid effect.
#[test]
fn admitted_openai_camera_preserves_local_coalescing() {
    let ownership = active_scheduler(173);
    let (admitted, mut inputs, mut database) =
        acquire_openai_camera_scheduled(&ownership, OPENAI_BASE_MS + 300, 0xad);
    let AdmittedOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_scheduled(admitted)
    else {
        panic!("real OpenAI camera registration must select");
    };
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut owner_effects = OpenaiCameraEffects::active(
        [OPENAI_BASE_MS, OPENAI_BASE_MS, OPENAI_BASE_MS],
        [Ok(Some(OpenaiCameraRoundState::default()))],
    );
    let OpenaiCameraScheduledRoundStart::Running(owner) =
        start_openai_camera_scheduled_round(&mut local, &mut owner_effects).unwrap()
    else {
        panic!("fixture must retain one local owner");
    };
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut follower_effects = OpenaiCameraEffects::active([], []);
    let AdmittedOpenaiCameraRefreshRun::Settled { outcome, result } =
        body.execute(&ownership, &join, &mut local, &mut follower_effects)
    else {
        panic!("local follower must settle");
    };
    assert_eq!(outcome, LeaseOutcome::Succeeded);
    assert_eq!(
        result.unwrap().as_ref(),
        &Ok(OpenaiCameraScheduledDriverOutcome::Coalesced)
    );
    assert_eq!(follower_effects.begin_calls, 0);
    assert_eq!(follower_effects.departure_calls, 0);
    assert_eq!(follower_effects.paid_calls, 0);
    owner.release(&mut local);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("coalesced invocation must expose finish custody");
    };
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Succeeded
    );
}

/// A running durable owner projects departures once before inert round persistence.
#[test]
fn admitted_openai_camera_reads_departures_only_after_running_start() {
    let ownership = active_scheduler(177);
    let (run, mut inputs, mut database) = acquire_openai_camera_manual(
        &ownership,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        OPENAI_BASE_MS + 350,
        0xb2,
    );
    let AdmittedManualOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_authorized_manual(run)
    else {
        panic!("authorized manual OpenAI camera run must select");
    };
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::active(
        [OPENAI_BASE_MS; 8],
        [Ok(Some(OpenaiCameraRoundState::default()))],
    );
    let AdmittedOpenaiCameraRefreshRun::Settled { outcome, result } =
        body.execute(&ownership, &join, &mut local, &mut effects)
    else {
        panic!("running durable owner must settle");
    };
    assert_eq!(outcome, LeaseOutcome::Succeeded);
    assert!(matches!(
        result.unwrap().as_ref(),
        Ok(OpenaiCameraScheduledDriverOutcome::Completed(_))
    ));
    assert_eq!(effects.begin_calls, 1);
    assert_eq!(effects.departure_calls, 1);
    assert_eq!(effects.paid_calls, 0);
    assert_eq!(effects.save_calls, 2);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("completed inert round must expose finish custody");
    };
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Succeeded
    );
}

/// Runtime initialization and departure projection failures close the lease as failed.
#[test]
fn admitted_openai_camera_runtime_failures_are_terminal() {
    let ownership = active_scheduler(174);
    let (run, mut inputs, mut database) = acquire_openai_camera_manual(
        &ownership,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        OPENAI_BASE_MS + 400,
        0xae,
    );
    let AdmittedManualOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_authorized_manual(run)
    else {
        panic!("authorized manual OpenAI camera run must select");
    };
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::active([], []);
    effects.fail_initialization = true;
    assert!(matches!(
        body.execute(&ownership, &join, &mut local, &mut effects),
        AdmittedOpenaiCameraRefreshRun::RuntimeInitializationFailed(
            "runtime initialization failed"
        )
    ));
    assert_eq!(effects.begin_calls, 0);
    assert_eq!(effects.departure_calls, 0);
    assert_eq!(effects.paid_calls, 0);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("initialization failure must expose finish custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Failed
    );

    let (run, mut inputs, mut database) = acquire_openai_camera_manual(
        &ownership,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        OPENAI_BASE_MS + 500,
        0xaf,
    );
    let AdmittedManualOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_authorized_manual(run)
    else {
        panic!("second authorized manual OpenAI camera run must select");
    };
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::active(
        [OPENAI_BASE_MS; 3],
        [Ok(Some(OpenaiCameraRoundState::default()))],
    );
    effects.fail_departures = true;
    let AdmittedOpenaiCameraRefreshRun::Settled { outcome, result } =
        body.execute(&ownership, &join, &mut local, &mut effects)
    else {
        panic!("departure projection failure must settle");
    };
    assert_eq!(outcome, LeaseOutcome::Failed);
    assert!(result.unwrap().as_ref().is_err());
    assert_eq!(effects.departure_calls, 1);
    assert_eq!(effects.paid_calls, 0);
    let mut recovery = OpenaiCameraEffects::active([OPENAI_BASE_MS, OPENAI_BASE_MS], [Ok(None)]);
    assert!(matches!(
        start_openai_camera_scheduled_round(&mut local, &mut recovery).unwrap(),
        OpenaiCameraScheduledRoundStart::ClaimedSlot
    ));
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("departure projection failure must expose finish custody");
    };
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Failed
    );
}

/// Lost owner authority fails before configuration while wrong manual identity is rejected intact.
#[test]
fn admitted_openai_camera_rejects_lost_or_wrong_authority() {
    let mut ownership = active_scheduler(175);
    let (run, mut inputs, mut database) = acquire_openai_camera_manual(
        &ownership,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        OPENAI_BASE_MS + 600,
        0xb0,
    );
    let AdmittedManualOpenaiCameraRefreshSelection::Accepted(mut body) =
        AdmittedOpenaiCameraRefreshBody::select_authorized_manual(run)
    else {
        panic!("authorized manual OpenAI camera run must select");
    };
    ownership
        .begin_draining(Some(OwnerEpoch::new(175)))
        .unwrap();
    let join = OpenaiCameraScheduledLifecycleJoin::new();
    let mut local = OpenaiCameraLocalRoundState::idle();
    let mut effects = OpenaiCameraEffects::inactive();
    assert!(matches!(
        body.execute(&ownership, &join, &mut local, &mut effects),
        AdmittedOpenaiCameraRefreshRun::AuthorityLost(_)
    ));
    assert_eq!(effects.configuration_calls, 0);
    assert_eq!(effects.paid_calls, 0);
    let AdmittedOpenaiCameraRefreshTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("lost authority must expose failed finish custody");
    };
    assert_eq!(
        completed
            .finish(&mut inputs, &mut database)
            .unwrap()
            .state
            .status,
        OperationStatus::Failed
    );

    let ownership = active_scheduler(176);
    let (wrong, _, _) = acquire_openai_camera_manual(
        &ownership,
        AdminOperationName::ClearWsfMemoryCache,
        OPENAI_BASE_MS + 700,
        0xb1,
    );
    assert!(matches!(
        AdmittedOpenaiCameraRefreshBody::select_authorized_manual(wrong),
        AdmittedManualOpenaiCameraRefreshSelection::Rejected(_)
    ));
}
