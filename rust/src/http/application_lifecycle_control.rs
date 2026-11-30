//! Compose web readiness, scheduler generations, background custody and bounded shutdown.

use super::{
    background::{BackgroundAdmission, BackgroundGate, BackgroundWait},
    coordinated_readiness::ReadinessCoordinator,
    lifecycle::{ApplicationDrain, DrainEffects, DrainResult, DrainTelemetry, ShutdownSignal},
};
use crate::jobs::{
    current_scheduler_owner_dispatch::CurrentSchedulerOwnerDispatch,
    current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
    ownership::{OwnerEpoch, SchedulerOwnership, SchedulerState, TransitionError},
    scheduler_background::{
        SchedulerBackgroundGeneration, SchedulerBackgroundGenerationCloseError,
        SchedulerBackgroundOwnerObservation, SchedulerBackgroundSubmission,
        SchedulerBackgroundSubmissionBindError,
    },
    scheduler_owner_control::{
        SchedulerEffectQuarantinePort, SchedulerOwnerAcquisitionError,
        SchedulerOwnerAcquisitionOutcome, SchedulerOwnerActivationError,
        SchedulerOwnerActivationOutcome, SchedulerOwnerBoundaryError, SchedulerOwnerControl,
        SchedulerOwnerLockPort, SchedulerOwnerReleaseError, SchedulerOwnerStopError,
    },
};
use std::{future::Future, time::Duration};

/// Keep web lifecycle state separate from scheduler ownership and health.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationWebState {
    Booting,
    WebReady,
    Draining,
}

/// Identify one drain registry without sharing authority to close it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationBackgroundScope {
    Scheduler(OwnerEpoch),
    Application,
}

/// Reject a web initialization transition that could partially open admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationInitializationError {
    UnexpectedState(ApplicationWebState),
    Scheduler(TransitionError),
}

/// Reject scheduler activation while the previous generation retains task custody.
#[derive(Debug, Eq, PartialEq)]
pub enum ApplicationSchedulerActivationError<LockError, QuarantineError> {
    PreviousGenerationNotDrained(OwnerEpoch),
    Scheduler(SchedulerOwnerActivationError<LockError, QuarantineError>),
}

/// Reject acquisition while a closed prior generation still owns tracked work.
#[derive(Debug, Eq, PartialEq)]
pub enum ApplicationSchedulerAcquisitionError<LockError> {
    PreviousGenerationNotDrained(OwnerEpoch),
    Scheduler(SchedulerOwnerAcquisitionError<LockError>),
}

/// Reject lock release until the closed scheduler generation has fully retired.
#[derive(Debug, Eq, PartialEq)]
pub enum ApplicationSchedulerReleaseError<LockError> {
    PreviousGenerationNotDrained(OwnerEpoch),
    Scheduler(SchedulerOwnerReleaseError<LockError>),
}

/// Detect composition drift before scheduler state can close without its generation gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerGenerationInvariantError {
    Missing {
        active: Option<OwnerEpoch>,
    },
    EpochMismatch {
        active: OwnerEpoch,
        generation: OwnerEpoch,
    },
    Close(SchedulerBackgroundGenerationCloseError),
    StillOpen {
        generation: OwnerEpoch,
    },
}

/// Preserve a typed scheduler-controller failure beside composition invariants.
#[derive(Debug, Eq, PartialEq)]
pub enum ApplicationSchedulerControlError<Source> {
    Generation(SchedulerGenerationInvariantError),
    Scheduler(Source),
}

/// Preserve owner observation, generation closure and typed submission binding failures.
#[derive(Debug, Eq, PartialEq)]
pub enum ApplicationSchedulerSubmissionError<LockError> {
    Control(ApplicationSchedulerControlError<SchedulerOwnerBoundaryError<LockError>>),
    Bind(SchedulerBackgroundSubmissionBindError),
}

/// Keep observed scheduler-submission results readable at the runtime boundary.
pub type ApplicationSchedulerSubmissionResult<Output, DirectPorts, PhysicalSubmit, LockError> =
    Result<(Output, DirectPorts, PhysicalSubmit), ApplicationSchedulerSubmissionError<LockError>>;

/// Report whether shutdown released an acquired dedicated owner session.
#[derive(Debug, Eq, PartialEq)]
pub enum ApplicationOwnerRelease<LockError> {
    NotAttempted,
    NoBoundOwner,
    Released,
    Failed(SchedulerOwnerReleaseError<LockError>),
}

/// Preserve shutdown results without hiding scheduler close or release failures.
#[derive(Debug, Eq, PartialEq)]
pub struct ApplicationShutdownOutcome<LockError> {
    pub drain: Option<DrainResult>,
    pub scheduler_transition: Option<TransitionError>,
    pub generation_close: Option<SchedulerBackgroundGenerationCloseError>,
    pub owner_release: ApplicationOwnerRelease<LockError>,
}

/// Race a tracked registry against the lifecycle's one absolute monotonic deadline.
pub trait ApplicationBackgroundDrainEffects {
    /// Await the supplied registry without replacing or extending its deadline.
    fn wait_background<'a>(
        &'a mut self,
        scope: ApplicationBackgroundScope,
        wait: BackgroundWait<'a>,
        deadline: Duration,
    ) -> impl Future<Output = bool> + Send + 'a;
}

/// Cancel only physical sources and cooperative effects for one closed owner generation.
pub trait SchedulerGenerationEffects {
    /// Notify already admitted scheduler work that this generation is closed.
    fn abort_cooperative_scheduler(&mut self, epoch: OwnerEpoch);

    /// Cancel this generation's deferred and recurring timer sources.
    fn cancel_scheduler_sources(&mut self, epoch: OwnerEpoch);
}

/// Keep transport and runtime mechanics outside the source-only lifecycle controller.
pub trait ApplicationLifecycleEffects:
    ApplicationBackgroundDrainEffects + SchedulerGenerationEffects
{
    /// Record one bounded lifecycle stage without payload data.
    fn record(&mut self, stage: DrainTelemetry);

    /// Sample monotonic time for the one application drain deadline.
    fn now(&mut self) -> Duration;

    /// Stop new HTTP admission without waiting for connection completion.
    fn start_http_close(&mut self);

    /// Close currently idle HTTP connections.
    fn close_idle_http(&mut self);

    /// Notify admitted request-driven tasks of application drain.
    fn abort_cooperative_application(&mut self);

    /// Cancel non-scheduler application timers after admission closes.
    fn cancel_application_timers(&mut self);

    /// Await HTTP connection closure against the supplied absolute deadline.
    fn wait_http_closed(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;

    /// Close optional development resources against the same deadline.
    fn close_development(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;

    /// Close database resources last against the same deadline.
    fn close_database(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;

    /// Force remaining HTTP connections only after ordered drain attempts finish.
    fn force_close_http(&mut self);
}

#[derive(Debug)]
struct ApplicationSchedulerGeneration {
    background: SchedulerBackgroundGeneration,
    effects_stopped: bool,
}

impl ApplicationSchedulerGeneration {
    /// Create a fresh admission registry only after explicit owner activation.
    fn active(epoch: OwnerEpoch) -> Self {
        Self {
            background: SchedulerBackgroundGeneration::new(epoch),
            effects_stopped: false,
        }
    }

    /// Abort and cancel physical generation sources exactly once after admission closes.
    fn stop_effects(&mut self, effects: &mut impl SchedulerGenerationEffects) {
        // avoid duplicate cancellation when loss and shutdown race on the control task
        if !self.effects_stopped {
            effects.abort_cooperative_scheduler(self.background.epoch());
            effects.cancel_scheduler_sources(self.background.epoch());
            self.effects_stopped = true;
        }
    }
}

/// Own application-wide admission plus the sole live scheduler generation.
pub struct ApplicationLifecycleControl<Session> {
    application_background: BackgroundAdmission,
    drain: ApplicationDrain,
    readiness: ReadinessCoordinator,
    scheduler: SchedulerOwnerControl<Session>,
    scheduler_generation: Option<ApplicationSchedulerGeneration>,
    web_state: ApplicationWebState,
}

impl<Session> ApplicationLifecycleControl<Session> {
    /// Start with readiness, request background and every scheduler callback unexposed.
    pub fn booting() -> Self {
        Self {
            application_background: BackgroundAdmission::default(),
            drain: ApplicationDrain::default(),
            readiness: ReadinessCoordinator::new(),
            scheduler: SchedulerOwnerControl::booting(),
            scheduler_generation: None,
            web_state: ApplicationWebState::Booting,
        }
    }

    /// Report web admission without conflating scheduler health or leadership.
    pub const fn web_state(&self) -> ApplicationWebState {
        self.web_state
    }

    /// Report scheduler health independently from web readiness.
    pub const fn scheduler_state(&self) -> SchedulerState {
        self.scheduler.state()
    }

    /// Share readiness query coordination without granting lifecycle mutation.
    pub const fn readiness(&self) -> &ReadinessCoordinator {
        &self.readiness
    }

    /// Open web readiness and request background while leaving scheduler admission passive.
    pub fn complete_web_initialization(&mut self) -> Result<(), ApplicationInitializationError> {
        // only the boot transaction may publish the web-ready boundary
        if self.web_state != ApplicationWebState::Booting {
            return Err(ApplicationInitializationError::UnexpectedState(
                self.web_state,
            ));
        }
        self.scheduler
            .mark_web_ready()
            .map_err(ApplicationInitializationError::Scheduler)?;
        self.readiness.mark_initialized();
        self.web_state = ApplicationWebState::WebReady;
        Ok(())
    }

    /// Share request-driven admission only after web initialization and before drain.
    pub fn application_background_gate(&self) -> Option<BackgroundGate> {
        // passive and scheduler-lost web service still admits request-owned work
        if self.web_state == ApplicationWebState::WebReady {
            Some(self.application_background.gate())
        } else {
            None
        }
    }

    /// Attempt one explicit dedicated-session acquisition without polling or inference.
    pub fn observe_scheduler_acquisition<LockPort>(
        &mut self,
        lock_port: &mut LockPort,
    ) -> Result<
        SchedulerOwnerAcquisitionOutcome,
        ApplicationSchedulerAcquisitionError<LockPort::Error>,
    >
    where
        LockPort: SchedulerOwnerLockPort<Session>,
    {
        // old task custody must settle before another owner generation is considered
        if let Some(generation) = self.scheduler_generation.as_ref() {
            return Err(
                ApplicationSchedulerAcquisitionError::PreviousGenerationNotDrained(
                    generation.background.epoch(),
                ),
            );
        }
        self.scheduler
            .observe_acquisition(lock_port)
            .map_err(ApplicationSchedulerAcquisitionError::Scheduler)
    }

    /// Activate only after explicit lock and quarantine evidence, then create a fresh gate.
    pub fn activate_scheduler_after_quarantine<LockPort, QuarantinePort>(
        &mut self,
        lock_port: &mut LockPort,
        quarantine_port: &mut QuarantinePort,
        google: GoogleMonitoringRegistrationConfig<'_>,
        recurring_horizon_end_utc_ms: i64,
    ) -> Result<
        SchedulerOwnerActivationOutcome,
        ApplicationSchedulerActivationError<LockPort::Error, QuarantinePort::Error>,
    >
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        QuarantinePort: SchedulerEffectQuarantinePort<Session>,
    {
        // a closed gate is retired rather than recycled for a replacement owner
        if let Some(generation) = self.scheduler_generation.as_ref() {
            return Err(
                ApplicationSchedulerActivationError::PreviousGenerationNotDrained(
                    generation.background.epoch(),
                ),
            );
        }
        let outcome = self
            .scheduler
            .activate_after_quarantine(
                lock_port,
                quarantine_port,
                google,
                recurring_horizon_end_utc_ms,
            )
            .map_err(ApplicationSchedulerActivationError::Scheduler)?;
        // only a proven active owner receives scheduler background admission
        if let SchedulerOwnerActivationOutcome::Activated { epoch } = outcome {
            self.scheduler_generation = Some(ApplicationSchedulerGeneration::active(epoch));
        }
        Ok(outcome)
    }

    /// Construct scheduler submission only inside an observed dispatcher boundary.
    pub fn with_observed_scheduler_submission<
        LockPort,
        Effects,
        DirectPorts,
        PhysicalSubmit,
        Output,
    >(
        &mut self,
        lock_port: &mut LockPort,
        effects: &mut Effects,
        direct_ports: DirectPorts,
        physical_submit: PhysicalSubmit,
        operation: impl FnOnce(
            &SchedulerOwnership,
            &mut CurrentSchedulerOwnerDispatch,
            &mut SchedulerBackgroundSubmission<'_, DirectPorts, PhysicalSubmit>,
        ) -> Output,
    ) -> ApplicationSchedulerSubmissionResult<Output, DirectPorts, PhysicalSubmit, LockPort::Error>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        Effects: SchedulerGenerationEffects,
    {
        let active =
            self.scheduler
                .active_epoch()
                .ok_or(ApplicationSchedulerSubmissionError::Control(
                    ApplicationSchedulerControlError::Generation(
                        SchedulerGenerationInvariantError::Missing {
                            active: self.scheduler.active_epoch(),
                        },
                    ),
                ))?;
        self.require_scheduler_generation(active).map_err(|error| {
            ApplicationSchedulerSubmissionError::Control(
                ApplicationSchedulerControlError::Generation(error),
            )
        })?;
        let generation = self
            .scheduler_generation
            .as_mut()
            .expect("generation was checked before submission observation");
        let gate = generation.background.gate();
        let mut close_error = None;
        let result = self.scheduler.with_observed_dispatch(
            lock_port,
            |ownership| match generation.background.close_observed(ownership) {
                Ok(()) => generation.stop_effects(effects),
                Err(error) => close_error = Some(error),
            },
            |ownership, dispatch| {
                let mut submission = SchedulerBackgroundSubmission::new(
                    ownership,
                    direct_ports,
                    gate,
                    physical_submit,
                )?;
                let output = operation(ownership, dispatch, &mut submission);
                let (direct_ports, physical_submit) = submission.into_parts();
                Ok((output, direct_ports, physical_submit))
            },
        );
        // composition errors take precedence because the generation may still admit work
        if let Some(error) = close_error {
            return Err(ApplicationSchedulerSubmissionError::Control(
                ApplicationSchedulerControlError::Generation(
                    SchedulerGenerationInvariantError::Close(error),
                ),
            ));
        }
        result
            .map_err(|error| {
                ApplicationSchedulerSubmissionError::Control(
                    ApplicationSchedulerControlError::Scheduler(error),
                )
            })?
            .map_err(ApplicationSchedulerSubmissionError::Bind)
    }

    /// Bind physical task start to a fresh owner observation and generation-close callback.
    pub fn scheduler_background_owner_observation<'a, LockPort, Effects>(
        &'a mut self,
        lock_port: &'a mut LockPort,
        effects: &'a mut Effects,
    ) -> Result<
        SchedulerBackgroundOwnerObservation<
            'a,
            Session,
            LockPort,
            impl for<'ownership> FnMut(&'ownership SchedulerOwnership) + 'a,
        >,
        SchedulerGenerationInvariantError,
    >
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        Effects: SchedulerGenerationEffects,
    {
        let active =
            self.scheduler
                .active_epoch()
                .ok_or(SchedulerGenerationInvariantError::Missing {
                    active: self.scheduler.active_epoch(),
                })?;
        self.require_scheduler_generation(active)?;
        let generation = self
            .scheduler_generation
            .as_mut()
            .expect("generation was checked before physical owner observation");
        Ok(SchedulerBackgroundOwnerObservation::new(
            &mut self.scheduler,
            lock_port,
            move |ownership: &SchedulerOwnership| {
                // the returned observation exclusively borrows controller and exact generation
                generation
                    .background
                    .close_observed(ownership)
                    .expect("exclusive active generation must match closed ownership");
                generation.stop_effects(effects);
            },
        ))
    }

    /// Close one explicitly lost owner before cancelling its scheduler sources.
    pub fn record_scheduler_owner_loss<Effects>(
        &mut self,
        expected: OwnerEpoch,
        effects: &mut Effects,
    ) -> Result<(), ApplicationSchedulerControlError<TransitionError>>
    where
        Effects: SchedulerGenerationEffects,
    {
        self.require_scheduler_generation(expected)
            .map_err(ApplicationSchedulerControlError::Generation)?;
        let generation = self
            .scheduler_generation
            .as_mut()
            .expect("generation was checked before owner loss");
        let mut close_error = None;
        let result = self.scheduler.record_owner_loss(expected, |ownership| {
            match generation.background.close_observed(ownership) {
                Ok(()) => generation.stop_effects(effects),
                Err(error) => close_error = Some(error),
            }
        });
        // never hide a gate that failed to close with its controller state
        if let Some(error) = close_error {
            return Err(ApplicationSchedulerControlError::Generation(
                SchedulerGenerationInvariantError::Close(error),
            ));
        }
        result.map_err(ApplicationSchedulerControlError::Scheduler)
    }

    /// Close one healthy owner while retaining its session through bounded generation drain.
    pub fn begin_scheduler_owner_stop<Effects>(
        &mut self,
        expected: OwnerEpoch,
        effects: &mut Effects,
    ) -> Result<(), ApplicationSchedulerControlError<SchedulerOwnerStopError>>
    where
        Effects: SchedulerGenerationEffects,
    {
        self.require_scheduler_generation(expected)
            .map_err(ApplicationSchedulerControlError::Generation)?;
        let generation = self
            .scheduler_generation
            .as_mut()
            .expect("generation was checked before owner stop");
        let mut close_error = None;
        let result = self.scheduler.begin_owner_stop(expected, |ownership| {
            match generation.background.close_observed(ownership) {
                Ok(()) => generation.stop_effects(effects),
                Err(error) => close_error = Some(error),
            }
        });
        // never hide a gate that failed to close with its controller state
        if let Some(error) = close_error {
            return Err(ApplicationSchedulerControlError::Generation(
                SchedulerGenerationInvariantError::Close(error),
            ));
        }
        result.map_err(ApplicationSchedulerControlError::Scheduler)
    }

    /// Drain and retire a closed scheduler generation before any replacement acquisition.
    pub async fn drain_scheduler_generation(
        &mut self,
        deadline: Duration,
        effects: &mut impl ApplicationBackgroundDrainEffects,
    ) -> Result<bool, SchedulerGenerationInvariantError> {
        let Some(generation) = self.scheduler_generation.as_mut() else {
            return Ok(true);
        };
        let epoch = generation.background.epoch();
        let Some(wait) = generation.background.drained() else {
            return Err(SchedulerGenerationInvariantError::StillOpen { generation: epoch });
        };
        let drained = effects
            .wait_background(ApplicationBackgroundScope::Scheduler(epoch), wait, deadline)
            .await;
        // a timed-out registry remains retained for later explicit drain or shutdown
        if drained {
            self.scheduler_generation.take();
        }
        Ok(drained)
    }

    /// Release a stopped owner's session only after its generation has fully drained.
    pub fn release_stopped_scheduler_owner<LockPort>(
        &mut self,
        lock_port: &mut LockPort,
    ) -> Result<bool, ApplicationSchedulerReleaseError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
    {
        // retained task custody keeps the lock bound until explicit drain succeeds
        if let Some(generation) = self.scheduler_generation.as_ref() {
            return Err(
                ApplicationSchedulerReleaseError::PreviousGenerationNotDrained(
                    generation.background.epoch(),
                ),
            );
        }
        self.scheduler
            .release_bound_owner(lock_port)
            .map_err(ApplicationSchedulerReleaseError::Scheduler)
    }

    /// Fail closed on initialization error through the normal one-deadline shutdown path.
    pub async fn initialization_failed<LockPort, Effects>(
        &mut self,
        lock_port: &mut LockPort,
        effects: &mut Effects,
    ) -> ApplicationShutdownOutcome<LockPort::Error>
    where
        LockPort: SchedulerOwnerLockPort<Session> + Send,
        Effects: ApplicationLifecycleEffects + Send,
        Session: Send,
        LockPort::Error: Send,
    {
        self.shutdown(ShutdownSignal::Terminate, lock_port, effects)
            .await
    }

    /// Run the existing ordered HTTP/background/development/database drain once.
    pub async fn shutdown<LockPort, Effects>(
        &mut self,
        signal: ShutdownSignal,
        lock_port: &mut LockPort,
        effects: &mut Effects,
    ) -> ApplicationShutdownOutcome<LockPort::Error>
    where
        LockPort: SchedulerOwnerLockPort<Session> + Send,
        Effects: ApplicationLifecycleEffects + Send,
        Session: Send,
        LockPort::Error: Send,
    {
        let mut adapter = ApplicationShutdownEffects {
            application_background: &mut self.application_background,
            effects,
            generation_close: None,
            lock_port,
            owner_release: ApplicationOwnerRelease::NotAttempted,
            readiness: &self.readiness,
            scheduler: &mut self.scheduler,
            scheduler_generation: &mut self.scheduler_generation,
            scheduler_transition: None,
            web_state: &mut self.web_state,
        };
        let drain = self.drain.shutdown(signal, &mut adapter).await;
        ApplicationShutdownOutcome {
            drain,
            scheduler_transition: adapter.scheduler_transition,
            generation_close: adapter.generation_close,
            owner_release: adapter.owner_release,
        }
    }

    /// Validate that the controller's active epoch owns the matching live gate.
    fn require_scheduler_generation(
        &self,
        active: OwnerEpoch,
    ) -> Result<&ApplicationSchedulerGeneration, SchedulerGenerationInvariantError> {
        let generation = self.scheduler_generation.as_ref().ok_or(
            SchedulerGenerationInvariantError::Missing {
                active: Some(active),
            },
        )?;
        // exact matching prevents a prior generation gate authorizing replacement work
        if generation.background.epoch() != active {
            return Err(SchedulerGenerationInvariantError::EpochMismatch {
                active,
                generation: generation.background.epoch(),
            });
        }
        Ok(generation)
    }
}

impl<Session> Default for ApplicationLifecycleControl<Session> {
    /// Use the fail-closed booting state as the only default.
    fn default() -> Self {
        Self::booting()
    }
}

struct ApplicationShutdownEffects<'a, Session, LockPort, Effects>
where
    LockPort: SchedulerOwnerLockPort<Session>,
{
    application_background: &'a mut BackgroundAdmission,
    effects: &'a mut Effects,
    generation_close: Option<SchedulerBackgroundGenerationCloseError>,
    lock_port: &'a mut LockPort,
    owner_release: ApplicationOwnerRelease<LockPort::Error>,
    readiness: &'a ReadinessCoordinator,
    scheduler: &'a mut SchedulerOwnerControl<Session>,
    scheduler_generation: &'a mut Option<ApplicationSchedulerGeneration>,
    scheduler_transition: Option<TransitionError>,
    web_state: &'a mut ApplicationWebState,
}

impl<Session, LockPort, Effects> DrainEffects
    for ApplicationShutdownEffects<'_, Session, LockPort, Effects>
where
    LockPort: SchedulerOwnerLockPort<Session> + Send,
    Effects: ApplicationLifecycleEffects + Send,
    Session: Send,
    LockPort::Error: Send,
{
    /// Refuse readiness before any transport or background close starts.
    fn mark_unready(&mut self) {
        self.readiness.mark_draining();
        *self.web_state = ApplicationWebState::Draining;
    }

    /// Delegate bounded-cardinality lifecycle telemetry.
    fn record(&mut self, stage: DrainTelemetry) {
        self.effects.record(stage);
    }

    /// Sample monotonic time once for the existing absolute 25-second deadline.
    fn now(&mut self) -> Duration {
        self.effects.now()
    }

    /// Start physical HTTP close through the inert transport port.
    fn start_http_close(&mut self) {
        self.effects.start_http_close();
    }

    /// Close idle HTTP connections without owning a transport implementation.
    fn close_idle_http(&mut self) {
        self.effects.close_idle_http();
    }

    /// Close both admission domains, cancel sources, await custody, then release ownership.
    async fn stop_background(&mut self, deadline: Duration) -> bool {
        let application_background = &mut *self.application_background;
        let effects = &mut *self.effects;
        let scheduler_generation = &mut *self.scheduler_generation;
        let generation_close = &mut self.generation_close;
        let transition = self.scheduler.begin_draining(|ownership| {
            // scheduler admission closes before application-wide cancellation starts
            if let Some(generation) = scheduler_generation.as_mut()
                && let Err(error) = generation.background.close_observed(ownership)
            {
                *generation_close = Some(error);
            }
            application_background.stop_admission();
            // both gates are closed before physical scheduler sources are cancelled
            if generation_close.is_none()
                && let Some(generation) = scheduler_generation.as_mut()
            {
                generation.stop_effects(effects);
            }
        });
        self.scheduler_transition = transition.err();
        // fail closed even if an internal transition invariant rejected drain
        application_background.stop_admission();
        effects.abort_cooperative_application();
        effects.cancel_application_timers();

        let scheduler_drained = match scheduler_generation.as_mut() {
            Some(generation) => {
                let epoch = generation.background.epoch();
                match generation.background.drained() {
                    Some(wait) => {
                        effects
                            .wait_background(
                                ApplicationBackgroundScope::Scheduler(epoch),
                                wait,
                                deadline,
                            )
                            .await
                    }
                    None => false,
                }
            }
            None => true,
        };
        let application_wait = application_background
            .drained()
            .expect("shutdown closes application background before waiting");
        let application_drained = effects
            .wait_background(
                ApplicationBackgroundScope::Application,
                application_wait,
                deadline,
            )
            .await;
        let release_ok = match self.scheduler.release_bound_owner(self.lock_port) {
            Ok(true) => {
                self.owner_release = ApplicationOwnerRelease::Released;
                true
            }
            Ok(false) => {
                self.owner_release = ApplicationOwnerRelease::NoBoundOwner;
                true
            }
            Err(error) => {
                self.owner_release = ApplicationOwnerRelease::Failed(error);
                false
            }
        };
        self.scheduler_transition.is_none()
            && self.generation_close.is_none()
            && scheduler_drained
            && application_drained
            && release_ok
    }

    /// Await HTTP closure against the same absolute deadline.
    fn wait_http_closed(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        self.effects.wait_http_closed(deadline)
    }

    /// Close optional development resources after HTTP and background attempts.
    fn close_development(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        self.effects.close_development(deadline)
    }

    /// Close the database last even after an earlier timeout or failure.
    fn close_database(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        self.effects.close_database(deadline)
    }

    /// Force only HTTP transport connections after ordered cleanup was attempted.
    fn force_close_http(&mut self) {
        self.effects.force_close_http();
    }
}

#[cfg(test)]
#[path = "application_lifecycle_control_tests.rs"]
mod tests;
