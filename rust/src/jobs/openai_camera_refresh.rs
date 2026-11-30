//! Slot-aligned owner-operation wrapper for the opt-in OpenAI camera pipeline.

use super::admin_operation::{LeaseOutcome, LeaseToken};
use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::schedule::TimeZone;

pub const OPENAI_CAMERA_OPERATION: &str = "openai-camera-line-detection-refresh";
pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;
pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;
pub const OPENAI_CAMERA_PIPELINE_START_WINDOW_MS: i64 = 30_000;
pub const OPENAI_CAMERA_SCHEDULE_SECOND: u8 = 0;
pub const OPENAI_CAMERA_SCHEDULE_MINUTES: [u8; 12] = [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55];

/// Preserve the exact five-minute clock-boundary schedule in server-local time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenaiCameraCadence {
    pub minutes: [u8; 12],
    pub second: u8,
    pub time_zone: TimeZone,
}

/// Preserve the scheduled and owner-operation policy without a startup pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRefreshJob {
    pub cadence: OpenaiCameraCadence,
    pub entrypoint_selector: &'static str,
    pub job_id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const OPENAI_CAMERA_REFRESH: OpenaiCameraRefreshJob = OpenaiCameraRefreshJob {
    cadence: OpenaiCameraCadence {
        minutes: OPENAI_CAMERA_SCHEDULE_MINUTES,
        second: OPENAI_CAMERA_SCHEDULE_SECOND,
        time_zone: TimeZone::ServerLocal,
    },
    entrypoint_selector: "scheduler-active web process or authenticated owner operation",
    job_id: "job.openai-camera-line-detection-refresh",
    lease: "fixed five-minute slot ending ten seconds before the next boundary; no heartbeat; final update is token-conditional but provider effects are not generally fenced",
    notifications: "none",
    registry_operation: OPENAI_CAMERA_OPERATION,
    retry: "no registry or inline provider retry",
    shutdown: "tracked only when invoked through the server background registry; abortability is provider-specific",
};

/// Keep the configured provider image detail closed to reviewed values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraImageDetail {
    Auto,
    Low,
    High,
    Original,
}

/// Represent only dedicated camera configuration, never a shared fallback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraConfiguration {
    pub dedicated_api_key_configured: bool,
    pub dedicated_model: Option<String>,
    pub dedicated_preprocessor_configured: bool,
    pub detail: Option<OpenaiCameraImageDetail>,
    pub enabled: bool,
}

impl OpenaiCameraConfiguration {
    /// Require the enable switch and every dedicated reviewed setting.
    pub fn active(&self) -> bool {
        self.enabled
            && self.dedicated_api_key_configured
            && self.dedicated_model.is_some()
            && self.dedicated_preprocessor_configured
            && self.detail.is_some()
    }
}

/// Return the five-minute clock slot containing one nonnegative timestamp.
pub fn openai_camera_slot(now_ms: i64) -> Option<i64> {
    // JavaScript Date timestamps in this path are nonnegative finite integers
    if now_ms < 0 {
        return None;
    }
    Some(now_ms.div_euclid(OPENAI_CAMERA_SLOT_MS) * OPENAI_CAMERA_SLOT_MS)
}

/// End crash recovery ten seconds before the next slot boundary.
pub fn openai_camera_fixed_lease_expires_at(now_ms: i64) -> Option<i64> {
    openai_camera_slot(now_ms)?
        .checked_add(OPENAI_CAMERA_SLOT_MS - OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS)
}

/// Distinguish a live fixed-slot incumbent from a newly acquired token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraLeaseAcquire {
    Busy { expires_at_ms: i64 },
    Acquired,
}

/// Keep fixed lease, configuration, round claim, and compute effects injectable.
pub trait OpenaiCameraRefreshEffects {
    type Claim;
    type Classification;
    type Definition;
    type Error;
    type Prepared;

    /// Acquire the named row with the exact fixed expiry and caller token.
    fn acquire_operation_lease(
        &mut self,
        operation: &'static str,
        token: LeaseToken,
        started_at_ms: i64,
        expires_at_ms: i64,
    ) -> Result<OpenaiCameraLeaseAcquire, Self::Error>;

    /// Read only the dedicated camera configuration projection.
    fn configuration(&mut self) -> OpenaiCameraConfiguration;

    /// Load the reviewed camera definitions after active configuration passes.
    fn definitions(&mut self) -> Result<Vec<Self::Definition>, Self::Error>;

    /// Derive identity from the explicit dedicated model, detail, and definitions.
    fn inference_key(
        &mut self,
        model: &str,
        detail: OpenaiCameraImageDetail,
        definitions: &[Self::Definition],
    ) -> Result<String, Self::Error>;

    /// Read the pipeline clock independently from lease acquisition time.
    fn now_epoch_milliseconds(&mut self) -> i64;

    /// Atomically claim this slot before any image or provider effect.
    fn begin_round(&mut self, slot_ms: i64) -> Result<Option<Self::Claim>, Self::Error>;

    /// Prepare the minimal eligible camera batch through the existing planner.
    fn prepare(
        &mut self,
        definitions: &[Self::Definition],
        inference_key: &str,
        slot_ms: i64,
        claim: &Self::Claim,
    ) -> Result<Self::Prepared, Self::Error>;

    /// Submit one prepared batch without an inline retry.
    fn classify(&mut self, prepared: &Self::Prepared) -> Result<Self::Classification, Self::Error>;

    /// Store only through the exact durable round claim.
    fn store(
        &mut self,
        claim: &Self::Claim,
        prepared: &Self::Prepared,
        classification: Self::Classification,
    ) -> Result<(), Self::Error>;

    /// Write terminal operation state only when the same token still owns it.
    fn finish_operation_lease(
        &mut self,
        operation: &'static str,
        token: LeaseToken,
        outcome: LeaseOutcome,
        ended_at_ms: i64,
    ) -> Result<bool, Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OpenaiCameraInvocation {
    Scheduled(AdmissionTicket),
    ManualOwner,
}

/// Hold either scheduler admission or the already-authorized owner invocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedOpenaiCameraRefresh {
    invocation: OpenaiCameraInvocation,
}

impl OpenaiCameraRefreshJob {
    /// Admit the existing scheduler callback without creating a startup invocation.
    pub fn prepare_scheduled(
        self,
        scheduler: &SchedulerOwnership,
    ) -> Result<PreparedOpenaiCameraRefresh, AdmissionError> {
        Ok(PreparedOpenaiCameraRefresh {
            invocation: OpenaiCameraInvocation::Scheduled(scheduler.admit()?),
        })
    }

    /// Represent an authenticated owner request whose authorization stays outside this job.
    pub const fn prepare_manual_owner(self) -> PreparedOpenaiCameraRefresh {
        PreparedOpenaiCameraRefresh {
            invocation: OpenaiCameraInvocation::ManualOwner,
        }
    }
}

/// Return a live incumbent or the only handle allowed to execute this token.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraRefreshStart {
    Busy { expires_at_ms: i64 },
    Running(RunningOpenaiCameraRefresh),
}

/// Separate lifecycle denial, timestamp arithmetic, and lease-store failure.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraRefreshStartError<E> {
    Admission(AdmissionError),
    InvalidLeaseTimestamp,
    Lease(E),
}

impl PreparedOpenaiCameraRefresh {
    /// Revalidate scheduler work, then acquire the fixed non-renewing operation lease.
    pub fn start<E: OpenaiCameraRefreshEffects>(
        self,
        scheduler: &SchedulerOwnership,
        now_ms: i64,
        token: LeaseToken,
        effects: &mut E,
    ) -> Result<OpenaiCameraRefreshStart, OpenaiCameraRefreshStartError<E::Error>> {
        // manual owner requests already passed their separate authorization boundary
        if let OpenaiCameraInvocation::Scheduled(ticket) = self.invocation {
            scheduler
                .validate(ticket)
                .map_err(OpenaiCameraRefreshStartError::Admission)?;
        }
        let expires_at_ms = openai_camera_fixed_lease_expires_at(now_ms)
            .ok_or(OpenaiCameraRefreshStartError::InvalidLeaseTimestamp)?;
        let acquired = effects
            .acquire_operation_lease(OPENAI_CAMERA_OPERATION, token, now_ms, expires_at_ms)
            .map_err(OpenaiCameraRefreshStartError::Lease)?;
        match acquired {
            OpenaiCameraLeaseAcquire::Busy { expires_at_ms } => {
                Ok(OpenaiCameraRefreshStart::Busy { expires_at_ms })
            }
            OpenaiCameraLeaseAcquire::Acquired => Ok(OpenaiCameraRefreshStart::Running(
                RunningOpenaiCameraRefresh {
                    fixed_expires_at_ms: expires_at_ms,
                    token,
                },
            )),
        }
    }
}

/// Name the runtime boundary that failed without exposing provider details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraRefreshPhase {
    Definitions,
    InferenceKey,
    InvalidRuntimeClock,
    BeginRound,
    Prepare,
    Classify,
    Store,
}

/// Report useful no-op and computation outcomes without secrets or evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraWorkOutcome {
    SkippedInactive,
    SkippedOffTick,
    SkippedClaimedSlot,
    Completed,
    Failed(OpenaiCameraRefreshPhase),
}

/// Report whether the token-conditional terminal write still owned the row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraTerminalFence {
    Recorded,
    Lost,
}

/// Preserve work outcome separately from the generic owner-operation terminal state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenaiCameraRefreshResult {
    pub lease_outcome: LeaseOutcome,
    pub terminal_fence: OpenaiCameraTerminalFence,
    pub work: OpenaiCameraWorkOutcome,
}

/// Report only a terminal status-store failure after attempted runtime completion.
#[derive(Debug, Eq, PartialEq)]
pub struct OpenaiCameraRefreshFinishError<E> {
    pub lease_outcome: LeaseOutcome,
    pub source: E,
    pub work: OpenaiCameraWorkOutcome,
}

/// Own one fixed lease without any heartbeat or mid-provider lease inference.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "an acquired camera operation must run to attempt its token-fenced terminal write"]
pub struct RunningOpenaiCameraRefresh {
    fixed_expires_at_ms: i64,
    token: LeaseToken,
}

impl RunningOpenaiCameraRefresh {
    /// Expose the fixed deadline for diagnostics without permitting renewal.
    pub const fn fixed_expires_at_ms(&self) -> i64 {
        self.fixed_expires_at_ms
    }

    /// Execute the active runtime once, then token-conditionally finish succeeded or failed.
    pub fn run<E: OpenaiCameraRefreshEffects>(
        self,
        ended_at_ms: i64,
        effects: &mut E,
    ) -> Result<OpenaiCameraRefreshResult, OpenaiCameraRefreshFinishError<E::Error>> {
        let work = execute_openai_camera_runtime(effects);
        let lease_outcome = if matches!(work, OpenaiCameraWorkOutcome::Failed(_)) {
            LeaseOutcome::Failed
        } else {
            LeaseOutcome::Succeeded
        };
        let finished = effects
            .finish_operation_lease(
                OPENAI_CAMERA_OPERATION,
                self.token,
                lease_outcome,
                ended_at_ms,
            )
            .map_err(|source| OpenaiCameraRefreshFinishError {
                lease_outcome,
                source,
                work,
            })?;
        Ok(OpenaiCameraRefreshResult {
            lease_outcome,
            terminal_fence: if finished {
                OpenaiCameraTerminalFence::Recorded
            } else {
                OpenaiCameraTerminalFence::Lost
            },
            work,
        })
    }
}

/// Run the dedicated configuration gate and one claimed minimal pipeline batch.
fn execute_openai_camera_runtime<E: OpenaiCameraRefreshEffects>(
    effects: &mut E,
) -> OpenaiCameraWorkOutcome {
    let configuration = effects.configuration();
    // inactive dedicated configuration constructs no definitions, preparation, or provider effect
    if !configuration.active() {
        return OpenaiCameraWorkOutcome::SkippedInactive;
    }
    let definitions = match effects.definitions() {
        Ok(definitions) => definitions,
        Err(_) => return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::Definitions),
    };
    let model = configuration
        .dedicated_model
        .as_deref()
        .expect("active configuration owns a dedicated model");
    let detail = configuration
        .detail
        .expect("active configuration owns a reviewed detail");
    let inference_key = match effects.inference_key(model, detail, &definitions) {
        Ok(inference_key) => inference_key,
        Err(_) => return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::InferenceKey),
    };
    let now_ms = effects.now_epoch_milliseconds();
    let Some(slot_ms) = openai_camera_slot(now_ms) else {
        return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::InvalidRuntimeClock);
    };
    // scheduled pipeline work begins only within thirty seconds after its clock slot
    if now_ms - slot_ms > OPENAI_CAMERA_PIPELINE_START_WINDOW_MS {
        return OpenaiCameraWorkOutcome::SkippedOffTick;
    }
    let claim = match effects.begin_round(slot_ms) {
        Ok(Some(claim)) => claim,
        Ok(None) => return OpenaiCameraWorkOutcome::SkippedClaimedSlot,
        Err(_) => return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::BeginRound),
    };
    let prepared = match effects.prepare(&definitions, &inference_key, slot_ms, &claim) {
        Ok(prepared) => prepared,
        Err(_) => return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::Prepare),
    };
    let classification = match effects.classify(&prepared) {
        Ok(classification) => classification,
        Err(_) => return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::Classify),
    };
    // a classification is stored once through the durable round claim and never retried inline
    if effects.store(&claim, &prepared, classification).is_err() {
        return OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::Store);
    }
    OpenaiCameraWorkOutcome::Completed
}

#[cfg(test)]
mod tests {
    use super::super::ownership::{OwnerEpoch, SchedulerState};
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const RUNTIME_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRuntime.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");

    const FIRST_TOKEN: LeaseToken = LeaseToken([1; 16]);
    const SECOND_TOKEN: LeaseToken = LeaseToken([2; 16]);

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Acquire(LeaseToken, i64, i64),
        BeginRound(i64),
        Classify,
        Clock(i64),
        Configuration,
        Definitions,
        Finish(LeaseToken, LeaseOutcome),
        Inference(String, OpenaiCameraImageDetail),
        Prepare(i64),
        Store,
    }

    struct FakeEffects {
        active_lease: Option<(LeaseToken, i64)>,
        begin_round: Result<Option<u8>, &'static str>,
        calls: Vec<Call>,
        classify: Result<u8, &'static str>,
        configuration: OpenaiCameraConfiguration,
        now_ms: i64,
        prepare: Result<u8, &'static str>,
        store: Result<(), &'static str>,
    }

    impl FakeEffects {
        /// Construct one fully dedicated active configuration.
        fn active(now_ms: i64) -> Self {
            Self {
                active_lease: None,
                begin_round: Ok(Some(7)),
                calls: vec![],
                classify: Ok(9),
                configuration: OpenaiCameraConfiguration {
                    dedicated_api_key_configured: true,
                    dedicated_model: Some("camera-reviewed-model".to_owned()),
                    dedicated_preprocessor_configured: true,
                    detail: Some(OpenaiCameraImageDetail::Auto),
                    enabled: true,
                },
                now_ms,
                prepare: Ok(8),
                store: Ok(()),
            }
        }

        /// Construct a disabled runtime without any shared credential fallback.
        fn inactive(now_ms: i64) -> Self {
            let mut effects = Self::active(now_ms);
            effects.configuration.enabled = false;
            effects
        }
    }

    impl OpenaiCameraRefreshEffects for FakeEffects {
        type Claim = u8;
        type Classification = u8;
        type Definition = &'static str;
        type Error = &'static str;
        type Prepared = u8;

        /// Acquire or replace the fixed-slot lease using the exact busy predicate.
        fn acquire_operation_lease(
            &mut self,
            operation: &'static str,
            token: LeaseToken,
            started_at_ms: i64,
            expires_at_ms: i64,
        ) -> Result<OpenaiCameraLeaseAcquire, Self::Error> {
            assert_eq!(operation, OPENAI_CAMERA_OPERATION);
            self.calls
                .push(Call::Acquire(token, started_at_ms, expires_at_ms));
            // a strictly future incumbent retains the row untouched
            if let Some((_, active_expiry)) = self.active_lease
                && active_expiry > started_at_ms
            {
                return Ok(OpenaiCameraLeaseAcquire::Busy {
                    expires_at_ms: active_expiry,
                });
            }
            self.active_lease = Some((token, expires_at_ms));
            Ok(OpenaiCameraLeaseAcquire::Acquired)
        }

        /// Return the current dedicated configuration projection.
        fn configuration(&mut self) -> OpenaiCameraConfiguration {
            self.calls.push(Call::Configuration);
            self.configuration.clone()
        }

        /// Return reviewed fake definitions only after active configuration.
        fn definitions(&mut self) -> Result<Vec<Self::Definition>, Self::Error> {
            self.calls.push(Call::Definitions);
            Ok(vec!["camera-1"])
        }

        /// Record the explicit model and detail used for inference identity.
        fn inference_key(
            &mut self,
            model: &str,
            detail: OpenaiCameraImageDetail,
            definitions: &[Self::Definition],
        ) -> Result<String, Self::Error> {
            assert_eq!(definitions, ["camera-1"]);
            self.calls.push(Call::Inference(model.to_owned(), detail));
            Ok("inference-key".to_owned())
        }

        /// Return the configured pipeline clock.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.calls.push(Call::Clock(self.now_ms));
            self.now_ms
        }

        /// Return the configured durable slot claim.
        fn begin_round(&mut self, slot_ms: i64) -> Result<Option<Self::Claim>, Self::Error> {
            self.calls.push(Call::BeginRound(slot_ms));
            self.begin_round
        }

        /// Prepare one inert reviewed batch.
        fn prepare(
            &mut self,
            definitions: &[Self::Definition],
            inference_key: &str,
            slot_ms: i64,
            claim: &Self::Claim,
        ) -> Result<Self::Prepared, Self::Error> {
            assert_eq!(definitions, ["camera-1"]);
            assert_eq!(inference_key, "inference-key");
            assert_eq!(*claim, 7);
            self.calls.push(Call::Prepare(slot_ms));
            self.prepare
        }

        /// Classify one prepared batch without retries.
        fn classify(
            &mut self,
            prepared: &Self::Prepared,
        ) -> Result<Self::Classification, Self::Error> {
            assert_eq!(*prepared, 8);
            self.calls.push(Call::Classify);
            self.classify
        }

        /// Store the classification through the original round claim.
        fn store(
            &mut self,
            claim: &Self::Claim,
            prepared: &Self::Prepared,
            classification: Self::Classification,
        ) -> Result<(), Self::Error> {
            assert_eq!((*claim, *prepared, classification), (7, 8, 9));
            self.calls.push(Call::Store);
            self.store
        }

        /// Finish only while the same lease token remains current.
        fn finish_operation_lease(
            &mut self,
            operation: &'static str,
            token: LeaseToken,
            outcome: LeaseOutcome,
            _ended_at_ms: i64,
        ) -> Result<bool, Self::Error> {
            assert_eq!(operation, OPENAI_CAMERA_OPERATION);
            self.calls.push(Call::Finish(token, outcome));
            // stale predecessors cannot replace a newer owner's state
            if self.active_lease.is_none_or(|(active, _)| active != token) {
                return Ok(false);
            }
            self.active_lease = None;
            Ok(true)
        }
    }

    /// Construct an active scheduler owner.
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }

    /// Extract one acquired execution handle.
    fn running(start: OpenaiCameraRefreshStart) -> RunningOpenaiCameraRefresh {
        let OpenaiCameraRefreshStart::Running(running) = start else {
            panic!("camera operation must acquire the fixture lease");
        };
        running
    }

    /// Bind schedule, lease, retry, and no-startup behavior to current sources.
    #[test]
    fn metadata_matches_scheduler_and_owner_operation() {
        assert_eq!(
            OPENAI_CAMERA_SCHEDULE_MINUTES,
            [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55]
        );
        assert!(SERVER_SOURCE.contains("{ minute: OPENAI_CAMERA_SCHEDULE_MINUTES, second: 0 }"));
        assert!(!SERVER_SOURCE.contains("deferStartupMaintenance(\"OpenAI camera"));
        assert!(ADMIN_SOURCE.contains("OPENAI_CAMERA_SLOT_MS -\n          10_000"));
        assert!(ADMIN_SOURCE.contains("fixedLeaseExpiresAt\n    ? undefined"));
        assert!(CANONICAL_OPERATIONS.contains(
            "fixed five-minute slot ending ten seconds before the next boundary; no heartbeat"
        ));
        assert!(CANONICAL_OPERATIONS.contains("provider effects are not generally fenced"));
        assert_eq!(OPENAI_CAMERA_SCHEDULE_SECOND, 0);
        assert_eq!(
            OPENAI_CAMERA_REFRESH.cadence.time_zone,
            TimeZone::ServerLocal
        );
    }

    /// Reject passive or stale scheduled admission before touching the lease store.
    #[test]
    fn scheduled_admission_is_revalidated_before_lease_acquisition() {
        let mut passive = SchedulerOwnership::booting();
        passive.mark_web_ready().unwrap();
        assert_eq!(
            OPENAI_CAMERA_REFRESH.prepare_scheduled(&passive),
            Err(AdmissionError::Closed(
                SchedulerState::WebReadySchedulerPassive
            ))
        );

        let mut scheduler = active_scheduler(4);
        let prepared = OPENAI_CAMERA_REFRESH.prepare_scheduled(&scheduler).unwrap();
        scheduler.lose_owner(OwnerEpoch::new(4)).unwrap();
        let mut effects = FakeEffects::active(0);
        assert_eq!(
            prepared.start(&scheduler, 0, FIRST_TOKEN, &mut effects),
            Err(OpenaiCameraRefreshStartError::Admission(
                AdmissionError::Closed(SchedulerState::SchedulerLost)
            ))
        );
        assert!(effects.calls.is_empty());
    }

    /// Keep inactive dedicated configuration ahead of all prepared or provider work.
    #[test]
    fn inactive_configuration_is_a_successful_effect_free_runtime_skip() {
        let scheduler = active_scheduler(5);
        let mut effects = FakeEffects::inactive(0);
        effects.configuration.dedicated_model = None;
        let refresh = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 0, FIRST_TOKEN, &mut effects)
                .unwrap(),
        );
        assert_eq!(
            refresh.run(1, &mut effects).unwrap(),
            OpenaiCameraRefreshResult {
                lease_outcome: LeaseOutcome::Succeeded,
                terminal_fence: OpenaiCameraTerminalFence::Recorded,
                work: OpenaiCameraWorkOutcome::SkippedInactive,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Acquire(FIRST_TOKEN, 0, 290_000),
                Call::Configuration,
                Call::Finish(FIRST_TOKEN, LeaseOutcome::Succeeded),
            ]
        );
        assert!(RUNTIME_SOURCE.contains("if (!configuration.active)"));
        assert!(RUNTIME_SOURCE.contains("OPENAI_CAMERA_API_KEY!.trim()"));
        assert!(!RUNTIME_SOURCE.contains("process.env.OPENAI_API_KEY"));
    }

    /// Run one claimed minimal batch in prepare, classify, store order exactly once.
    #[test]
    fn active_runtime_claims_before_prepare_and_never_retries_classification() {
        let scheduler = active_scheduler(6);
        let mut effects = FakeEffects::active(15_000);
        let refresh = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 0, FIRST_TOKEN, &mut effects)
                .unwrap(),
        );
        assert_eq!(refresh.fixed_expires_at_ms(), 290_000);
        assert_eq!(
            refresh.run(20_000, &mut effects).unwrap().work,
            OpenaiCameraWorkOutcome::Completed
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Acquire(FIRST_TOKEN, 0, 290_000),
                Call::Configuration,
                Call::Definitions,
                Call::Inference(
                    "camera-reviewed-model".to_owned(),
                    OpenaiCameraImageDetail::Auto,
                ),
                Call::Clock(15_000),
                Call::BeginRound(0),
                Call::Prepare(0),
                Call::Classify,
                Call::Store,
                Call::Finish(FIRST_TOKEN, LeaseOutcome::Succeeded),
            ]
        );
        assert!(
            RUNTIME_SOURCE.contains("// submit one shared prompt at a time without inline retries")
        );
    }

    /// Skip off-tick and already-claimed slots before preparation or provider work.
    #[test]
    fn pipeline_start_and_durable_claim_fences_precede_external_compute() {
        let scheduler = active_scheduler(7);
        let mut off_tick = FakeEffects::active(30_001);
        let refresh = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 0, FIRST_TOKEN, &mut off_tick)
                .unwrap(),
        );
        assert_eq!(
            refresh.run(31_000, &mut off_tick).unwrap().work,
            OpenaiCameraWorkOutcome::SkippedOffTick
        );
        assert!(!off_tick.calls.contains(&Call::BeginRound(0)));
        assert!(!off_tick.calls.contains(&Call::Prepare(0)));

        let mut claimed = FakeEffects::active(30_000);
        claimed.begin_round = Ok(None);
        let refresh = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 0, FIRST_TOKEN, &mut claimed)
                .unwrap(),
        );
        assert_eq!(
            refresh.run(31_000, &mut claimed).unwrap().work,
            OpenaiCameraWorkOutcome::SkippedClaimedSlot
        );
        assert!(claimed.calls.contains(&Call::BeginRound(0)));
        assert!(!claimed.calls.contains(&Call::Prepare(0)));
    }

    /// Expired-slot takeover leaves the stale predecessor's terminal update fenced.
    #[test]
    fn fixed_lease_takeover_rejects_stale_terminal_write_without_heartbeat() {
        let scheduler = active_scheduler(8);
        let mut effects = FakeEffects::inactive(0);
        let predecessor = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 0, FIRST_TOKEN, &mut effects)
                .unwrap(),
        );
        assert_eq!(
            OPENAI_CAMERA_REFRESH.prepare_manual_owner().start(
                &scheduler,
                289_999,
                SECOND_TOKEN,
                &mut effects,
            ),
            Ok(OpenaiCameraRefreshStart::Busy {
                expires_at_ms: 290_000,
            })
        );
        let replacement = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 300_000, SECOND_TOKEN, &mut effects)
                .unwrap(),
        );
        assert_eq!(
            predecessor
                .run(300_001, &mut effects)
                .unwrap()
                .terminal_fence,
            OpenaiCameraTerminalFence::Lost
        );
        assert_eq!(
            replacement
                .run(300_002, &mut effects)
                .unwrap()
                .terminal_fence,
            OpenaiCameraTerminalFence::Recorded
        );
        assert_eq!(openai_camera_fixed_lease_expires_at(280_000), Some(290_000));
        assert_eq!(openai_camera_fixed_lease_expires_at(300_000), Some(590_000));
    }

    /// Convert a classification failure to one failed terminal state without retry or store.
    #[test]
    fn classification_failure_has_no_inline_retry_or_store() {
        let scheduler = active_scheduler(9);
        let mut effects = FakeEffects::active(0);
        effects.classify = Err("provider failure");
        let refresh = running(
            OPENAI_CAMERA_REFRESH
                .prepare_manual_owner()
                .start(&scheduler, 0, FIRST_TOKEN, &mut effects)
                .unwrap(),
        );
        let result = refresh.run(1, &mut effects).unwrap();
        assert_eq!(
            result,
            OpenaiCameraRefreshResult {
                lease_outcome: LeaseOutcome::Failed,
                terminal_fence: OpenaiCameraTerminalFence::Recorded,
                work: OpenaiCameraWorkOutcome::Failed(OpenaiCameraRefreshPhase::Classify),
            }
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Classify))
                .count(),
            1
        );
        assert!(!effects.calls.contains(&Call::Store));
        assert!(effects.calls.ends_with(&[
            Call::Classify,
            Call::Finish(FIRST_TOKEN, LeaseOutcome::Failed)
        ]));
    }
}
