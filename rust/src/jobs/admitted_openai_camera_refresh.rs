//! Execute the isolated OpenAI camera pipeline through one already-committed operation run.

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRun, AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        CalendarRegistration, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    openai_camera_batch::OpenaiCameraBatchEffects,
    openai_camera_refresh::{
        OPENAI_CAMERA_SCHEDULE_MINUTES, OPENAI_CAMERA_SCHEDULE_SECOND, OpenaiCameraConfiguration,
    },
    openai_camera_round::{OpenaiCameraLocalRoundState, OpenaiCameraRoundDeparture},
    openai_camera_run::OpenaiCameraRunDefinition,
    openai_camera_scheduled_composition::{
        OpenaiCameraScheduledCompositionResult,
        run_openai_camera_scheduled_composition_with_departures,
    },
    openai_camera_scheduled_join::OpenaiCameraScheduledLifecycleJoin,
    ownership::SchedulerOwnership,
    schedule::TimeZone,
};
use crate::api::admin_operations_route::AdminOperationName;

/// Preserve real recurring metadata or explicit metadata-free manual provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedOpenaiCameraRefreshProvenance {
    RecurringScheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// Carry only reviewed, credential-free inputs built for one active runtime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmittedOpenaiCameraRuntime {
    pub definitions: Vec<OpenaiCameraRunDefinition>,
    pub inference_key: String,
}

/// Build the current runtime after the dedicated configuration gate passes.
pub trait AdmittedOpenaiCameraRuntimeEffects: OpenaiCameraBatchEffects {
    /// Return only readiness metadata and reviewed non-secret settings.
    fn configuration(&mut self) -> OpenaiCameraConfiguration;

    /// Initialize definitions, provider ports and inference identity without exposing credentials.
    fn initialize_active_runtime(
        &mut self,
        configuration: &OpenaiCameraConfiguration,
    ) -> Result<AdmittedOpenaiCameraRuntime, Self::Error>;

    /// Project current departures only after this invocation owns the durable slot.
    fn departures(&mut self) -> Result<Vec<OpenaiCameraRoundDeparture>, Self::Error>;
}

/// Preserve one selected scheduler actor or the original unsupported handoff.
#[must_use = "a rejected scheduled OpenAI operation retains its committed run"]
pub enum AdmittedOpenaiCameraRefreshSelection {
    Accepted(AdmittedOpenaiCameraRefreshBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Preserve one selected manual actor or the original unsupported committed run.
#[must_use = "a rejected manual OpenAI operation retains its committed run"]
pub enum AdmittedManualOpenaiCameraRefreshSelection {
    Accepted(AdmittedOpenaiCameraRefreshBody),
    Rejected(AdminOperationRun),
}

/// Name whether execution remains possible or has published a terminal decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedOpenaiCameraRefreshPhase {
    Ready,
    Terminal(LeaseOutcome),
}

/// Retain the fixed-slot run without reacquiring or renewing its physical lease.
#[must_use = "the admitted OpenAI refresh must execute or retain its committed run"]
pub struct AdmittedOpenaiCameraRefreshBody {
    phase: AdmittedOpenaiCameraRefreshPhase,
    provenance: AdmittedOpenaiCameraRefreshProvenance,
    run: AdminOperationRun,
}

impl AdmittedOpenaiCameraRefreshBody {
    /// Select only the exact configured five-minute recurring source.
    pub fn select_scheduled(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedOpenaiCameraRefreshSelection {
        // wrong row identity or invented source metadata keeps original custody
        if !matches_openai_camera_schedule(&admitted) {
            return AdmittedOpenaiCameraRefreshSelection::Rejected(admitted);
        }
        let (run, metadata) = admitted.into_parts();
        AdmittedOpenaiCameraRefreshSelection::Accepted(Self::new(
            run,
            AdmittedOpenaiCameraRefreshProvenance::RecurringScheduler(metadata),
        ))
    }

    /// Select one already-authorized manual run without granting authorization.
    pub fn select_authorized_manual(
        run: AdminOperationRun,
    ) -> AdmittedManualOpenaiCameraRefreshSelection {
        // logical and physical identities must both remain the dedicated operation
        if run.requested_operation() != AdminOperationName::OpenaiCameraLineDetectionRefresh
            || run.lease_operation() != AdminOperationName::OpenaiCameraLineDetectionRefresh
        {
            return AdmittedManualOpenaiCameraRefreshSelection::Rejected(run);
        }
        AdmittedManualOpenaiCameraRefreshSelection::Accepted(Self::new(
            run,
            AdmittedOpenaiCameraRefreshProvenance::ManualAdmin,
        ))
    }

    /// Construct one ready body from the sole already-committed fixed-slot run.
    fn new(run: AdminOperationRun, provenance: AdmittedOpenaiCameraRefreshProvenance) -> Self {
        Self {
            phase: AdmittedOpenaiCameraRefreshPhase::Ready,
            provenance,
            run,
        }
    }

    /// Return explicit scheduled or manual provenance.
    pub const fn provenance(&self) -> AdmittedOpenaiCameraRefreshProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the source actually supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual administration deliberately has no scheduled-fire telemetry
        match self.provenance {
            AdmittedOpenaiCameraRefreshProvenance::RecurringScheduler(metadata) => Some(metadata),
            AdmittedOpenaiCameraRefreshProvenance::ManualAdmin => None,
        }
    }

    /// Borrow the exact fixed-slot controller without exposing terminal mutation.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Return whether execution remains ready or has closed effect admission.
    pub const fn phase(&self) -> AdmittedOpenaiCameraRefreshPhase {
        self.phase
    }

    /// Apply the source activation gate, initialize once, and run the shared composition.
    pub fn execute<E: AdmittedOpenaiCameraRuntimeEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        join: &OpenaiCameraScheduledLifecycleJoin<E::Error>,
        local: &mut OpenaiCameraLocalRoundState,
        effects: &mut E,
    ) -> AdmittedOpenaiCameraRefreshRun<E::Error> {
        // terminal actors cannot repeat configuration, construction or provider effects
        if let AdmittedOpenaiCameraRefreshPhase::Terminal(outcome) = self.phase {
            return AdmittedOpenaiCameraRefreshRun::AlreadyTerminal { outcome };
        }
        let execution = self.run.start_new_effect(scheduler, || {
            let configuration = effects.configuration();
            // disabled or incomplete dedicated settings construct no runtime or paid port
            if !configuration.active() {
                return Ok(None);
            }
            let runtime = effects.initialize_active_runtime(&configuration)?;
            Ok(Some(
                run_openai_camera_scheduled_composition_with_departures(
                    join,
                    local,
                    &runtime.definitions,
                    &runtime.inference_key,
                    effects,
                    E::departures,
                ),
            ))
        });
        // every attempted invocation closes the non-renewing fixed-slot controller
        match execution {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedOpenaiCameraRefreshRun::AuthorityLost(source)
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedOpenaiCameraRefreshRun::RuntimeInitializationFailed(source)
            }
            Ok(Ok(None)) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                AdmittedOpenaiCameraRefreshRun::SkippedInactive
            }
            Ok(Ok(Some(result))) => {
                let outcome = composition_lease_outcome(&result);
                self.set_terminal(outcome);
                AdmittedOpenaiCameraRefreshRun::Settled { outcome, result }
            }
        }
    }

    /// Transfer only terminal custody to the token-fenced finish wrapper.
    pub fn into_terminal(self) -> AdmittedOpenaiCameraRefreshTerminalTransition {
        // ready custody cannot reach the irreversible terminal database write
        match self.phase {
            AdmittedOpenaiCameraRefreshPhase::Ready => {
                AdmittedOpenaiCameraRefreshTerminalTransition::Pending(self)
            }
            AdmittedOpenaiCameraRefreshPhase::Terminal(outcome) => {
                AdmittedOpenaiCameraRefreshTerminalTransition::Ready(
                    CompletedAdmittedOpenaiCameraRefresh {
                        outcome,
                        provenance: self.provenance,
                        run: self.run,
                    },
                )
            }
        }
    }

    /// Stop all later effects before publishing the conservative terminal decision.
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.phase = AdmittedOpenaiCameraRefreshPhase::Terminal(outcome);
    }
}

/// Preserve exact composition skips, coalescing, completion and errors.
pub enum AdmittedOpenaiCameraRefreshRun<E> {
    SkippedInactive,
    Settled {
        outcome: LeaseOutcome,
        result: OpenaiCameraScheduledCompositionResult<E>,
    },
    RuntimeInitializationFailed(E),
    AuthorityLost(AdminOperationEffectAdmissionError),
    AlreadyTerminal {
        outcome: LeaseOutcome,
    },
}

/// Preserve the still-ready body or its stopped finish controller.
#[must_use = "pending OpenAI camera custody cannot be finished"]
pub enum AdmittedOpenaiCameraRefreshTerminalTransition {
    Ready(CompletedAdmittedOpenaiCameraRefresh),
    Pending(AdmittedOpenaiCameraRefreshBody),
}

/// Retain the original fixed-slot token until its one terminal write attempt.
#[must_use = "completed OpenAI camera custody still requires token-fenced finish"]
pub struct CompletedAdmittedOpenaiCameraRefresh {
    outcome: LeaseOutcome,
    provenance: AdmittedOpenaiCameraRefreshProvenance,
    run: AdminOperationRun,
}

impl CompletedAdmittedOpenaiCameraRefresh {
    /// Return the conservative terminal decision used by fenced finish.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Return explicit recurring or manual provenance after execution.
    pub const fn provenance(&self) -> AdmittedOpenaiCameraRefreshProvenance {
        self.provenance
    }

    /// Borrow the stopped fixed-slot controller for lifecycle inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Finish the exact original row through its existing token fence.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        self.run.finish(inputs, database, self.outcome)
    }
}

/// Map exact shared driver success and every join or driver failure to lease state.
fn composition_lease_outcome<E>(
    result: &OpenaiCameraScheduledCompositionResult<E>,
) -> LeaseOutcome {
    // only a joined successful driver result can publish operation success
    match result {
        Ok(shared) if shared.as_ref().is_ok() => LeaseOutcome::Succeeded,
        Ok(_) | Err(_) => LeaseOutcome::Failed,
    }
}

/// Prove one sealed handoff came from the sole configured recurring source.
fn matches_openai_camera_schedule(admitted: &CurrentSchedulerAdmittedOwnerOperation) -> bool {
    let run = admitted.run();
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    // logical, physical, task and recurring identities must agree before cadence checks
    if run.requested_operation() != AdminOperationName::OpenaiCameraLineDetectionRefresh
        || run.lease_operation() != AdminOperationName::OpenaiCameraLineDetectionRefresh
        || registration.task
            != SchedulerTask::OwnerOperation(AdminOperationName::OpenaiCameraLineDetectionRefresh)
        || !matches!(
            metadata.source(),
            CurrentSchedulerJobSource::Recurring { .. }
        )
    {
        return false;
    }
    // the exact local five-minute boundary is the only accepted scheduler registration
    match (registration.name, registration.timing) {
        (
            "OpenAI camera pipeline",
            RegistrationTiming::Scheduled(CalendarRegistration {
                hour: None,
                minute: SchedulerMinute::Listed(minutes),
                second: OPENAI_CAMERA_SCHEDULE_SECOND,
                time_zone: TimeZone::ServerLocal,
            }),
        ) => minutes == OPENAI_CAMERA_SCHEDULE_MINUTES,
        _ => false,
    }
}
