//! Bind scheduler source lifetimes to generation-scoped drain admission without a runtime.

use super::{
    admin_operation_acquisition::{
        AdminOperationAcquisitionDatabase, AdminOperationAcquisitionInputs,
    },
    current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts,
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobMetadata, CurrentSchedulerJobSubmission,
        CurrentSchedulerTrackedWork,
    },
    current_scheduler_worker::{
        CurrentSchedulerImmediateDirectDispatch, CurrentSchedulerTrackedWorkerDispatch,
        CurrentSchedulerTrackedWorkerError, dispatch_current_scheduler_tracked,
        run_current_scheduler_synchronous, run_current_scheduler_untracked_deferred,
    },
    ownership::{OwnerEpoch, SchedulerOwnership, SchedulerState},
    scheduler_owner_control::{
        SchedulerOwnerBoundaryError, SchedulerOwnerControl, SchedulerOwnerLockPort,
    },
};
use crate::http::background::{
    BackgroundAdmission, BackgroundGate, BackgroundPermit, BackgroundWait,
};

/// Reject closing a scheduler admission generation before or outside its owner transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerBackgroundGenerationCloseError {
    OwnerStillActive {
        epoch: OwnerEpoch,
    },
    GenerationMismatch {
        expected: OwnerEpoch,
        observed: Option<OwnerEpoch>,
    },
}

/// Own irreversible scheduler-only admission for one exact owner generation.
#[derive(Debug)]
pub struct SchedulerBackgroundGeneration {
    epoch: OwnerEpoch,
    admission: BackgroundAdmission,
}

impl SchedulerBackgroundGeneration {
    /// Create one fresh gate only after the owner controller activates this generation.
    pub fn new(epoch: OwnerEpoch) -> Self {
        Self {
            epoch,
            admission: BackgroundAdmission::default(),
        }
    }

    /// Report the exact owner generation without exposing admission authority.
    pub const fn epoch(&self) -> OwnerEpoch {
        self.epoch
    }

    /// Share a typed gate that cannot be confused with request-driven background admission.
    pub fn gate(&self) -> SchedulerBackgroundGenerationGate {
        SchedulerBackgroundGenerationGate {
            epoch: self.epoch,
            gate: self.admission.gate(),
        }
    }

    /// Close this irreversible gate only inside the matching owner-control close callback.
    pub fn close_observed(
        &self,
        ownership: &SchedulerOwnership,
    ) -> Result<(), SchedulerBackgroundGenerationCloseError> {
        // ownership state must close before scheduler-originated admission closes
        if ownership.state() == SchedulerState::SchedulerActive {
            return Err(SchedulerBackgroundGenerationCloseError::OwnerStillActive {
                epoch: self.epoch,
            });
        }
        // a different retained epoch must never close or substitute this generation
        if ownership.epoch() != Some(self.epoch) {
            return Err(
                SchedulerBackgroundGenerationCloseError::GenerationMismatch {
                    expected: self.epoch,
                    observed: ownership.epoch(),
                },
            );
        }
        self.admission.stop_admission();
        Ok(())
    }

    /// Await only this closed generation while newer or request-driven gates remain independent.
    pub fn drained(&mut self) -> Option<BackgroundWait<'_>> {
        self.admission.drained()
    }
}

/// Carry one generation-bound scheduler gate without authority to close or reopen it.
#[derive(Clone, Debug)]
pub struct SchedulerBackgroundGenerationGate {
    epoch: OwnerEpoch,
    gate: BackgroundGate,
}

impl SchedulerBackgroundGenerationGate {
    /// Report which owner generation supplied this gate for diagnostics and composition checks.
    pub const fn epoch(&self) -> OwnerEpoch {
        self.epoch
    }

    /// Admit one scheduler task or bounded timer registration in this exact generation.
    fn admit(&self) -> Option<BackgroundPermit> {
        self.gate.admit()
    }
}

/// Reobserve the live dedicated owner session before one physical scheduler effect boundary.
pub struct SchedulerBackgroundOwnerObservation<'a, Session, LockPort, CloseGeneration> {
    control: &'a mut SchedulerOwnerControl<Session>,
    lock_port: &'a mut LockPort,
    close_generation: CloseGeneration,
}

impl<'a, Session, LockPort, CloseGeneration>
    SchedulerBackgroundOwnerObservation<'a, Session, LockPort, CloseGeneration>
{
    /// Bind one controller, its exact physical lock port, and generation-close callback.
    pub const fn new(
        control: &'a mut SchedulerOwnerControl<Session>,
        lock_port: &'a mut LockPort,
        close_generation: CloseGeneration,
    ) -> Self {
        Self {
            control,
            lock_port,
            close_generation,
        }
    }

    /// Invoke the effect boundary only after the exact dedicated owner session is reobserved.
    fn observe_current_ownership<R>(
        &mut self,
        use_ownership: impl FnOnce(&SchedulerOwnership) -> R,
    ) -> Result<R, SchedulerOwnerBoundaryError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseGeneration: FnMut(&SchedulerOwnership),
    {
        let close_generation = &mut self.close_generation;
        self.control.with_observed_ownership(
            self.lock_port,
            |ownership| close_generation(ownership),
            use_ownership,
        )
    }
}

/// Preserve exact scheduler custody when live owner observation fails before invocation.
#[must_use = "an observation failure retains work that never reached its effect boundary"]
pub struct SchedulerBackgroundObservationFailure<Source, Custody> {
    source: Source,
    custody: Custody,
}

impl<Source, Custody> SchedulerBackgroundObservationFailure<Source, Custody> {
    /// Borrow the owner-boundary failure without releasing retained custody.
    pub const fn source(&self) -> &Source {
        &self.source
    }

    /// Borrow the exact unstarted task or callback without granting a retry path.
    pub const fn custody(&self) -> &Custody {
        &self.custody
    }
}

/// Bound a failed live-owner observation while retaining the exact tracked task off stack.
pub type SchedulerBackgroundTrackedObservationFailure<LockError> =
    SchedulerBackgroundObservationFailure<
        SchedulerOwnerBoundaryError<LockError>,
        Box<SchedulerBackgroundTrackedTask>,
    >;

/// Retain one timer callback when live-owner observation fails before it fires.
pub type SchedulerBackgroundDeferredObservationFailure<LockError> =
    SchedulerBackgroundObservationFailure<
        SchedulerOwnerBoundaryError<LockError>,
        SchedulerUntrackedDeferredCallback,
    >;

/// Name the complete tracked observation result without hiding any typed worker failure.
pub type SchedulerBackgroundTrackedObservationResult<P, InputError, DatabaseError, LockError> =
    Result<
        SchedulerBackgroundTrackedStart<P, InputError, DatabaseError>,
        SchedulerBackgroundTrackedObservationFailure<LockError>,
    >;

/// Name the complete deferred observation result and its retained-callback failure.
pub type SchedulerBackgroundDeferredObservationResult<P, LockError> = Result<
    CurrentSchedulerImmediateDirectDispatch<P>,
    SchedulerBackgroundDeferredObservationFailure<LockError>,
>;

/// Preserve exact custody when known unaccepted or classify ownership-transfer uncertainty.
#[must_use = "a failed physical submission must be observed without replay"]
pub enum SchedulerPhysicalSubmitFailure<Source, Custody> {
    NotAccepted { source: Source, custody: Custody },
    OutcomeUnknown { source: Source },
}

impl<Source, Custody> SchedulerPhysicalSubmitFailure<Source, Custody> {
    /// Construct a known non-acceptance without weakening the no-retry boundary.
    pub const fn not_accepted(source: Source, custody: Custody) -> Self {
        Self::NotAccepted { source, custody }
    }

    /// Classify uncertainty only after the physical runtime retained transferred custody.
    pub const fn outcome_unknown(source: Source) -> Self {
        Self::OutcomeUnknown { source }
    }

    /// Borrow the adapter failure for logging or classification.
    pub const fn source(&self) -> &Source {
        // both outcomes retain the physical adapter's exact failure value
        match self {
            Self::NotAccepted { source, .. } | Self::OutcomeUnknown { source } => source,
        }
    }

    /// Borrow exact sealed custody only when ownership never transferred.
    pub const fn custody(&self) -> Option<&Custody> {
        // unknown transfer keeps custody in the physical runtime and exposes no retry handle
        match self {
            Self::NotAccepted { custody, .. } => Some(custody),
            Self::OutcomeUnknown { .. } => None,
        }
    }
}

/// Accept only typed scheduler tasks; the implementation owns runtime and timer mechanics.
pub trait SchedulerBackgroundPhysicalSubmit {
    type Error;

    /// Transfer one admitted drain-owned task to its physical worker.
    fn submit_tracked(
        &mut self,
        task: SchedulerBackgroundTrackedTask,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerBackgroundTrackedTask>>;

    /// Transfer one timer-owned callback without promoting it to background task custody.
    fn submit_untracked_deferred(
        &mut self,
        callback: SchedulerUntrackedDeferredCallback,
    ) -> Result<(), SchedulerPhysicalSubmitFailure<Self::Error, SchedulerUntrackedDeferredCallback>>;
}

/// Hold original scheduler work and its process-drain permit until final actor completion.
#[must_use = "tracked scheduler custody must be submitted, started, or retained"]
pub struct SchedulerBackgroundTrackedTask {
    work: CurrentSchedulerTrackedWork,
    permit: BackgroundPermit,
}

impl SchedulerBackgroundTrackedTask {
    /// Return immutable source telemetry without exposing either owner permit.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.work.metadata()
    }

    /// Observe process drain without converting it into proof that effects stopped.
    pub fn cancellation_requested(&self) -> bool {
        self.permit.cancellation_requested()
    }

    /// Reobserve the physical owner before starting the actual worker exactly once.
    pub fn start<Session, LockPort, CloseGeneration, I, D, P>(
        self,
        observation: &mut SchedulerBackgroundOwnerObservation<
            '_,
            Session,
            LockPort,
            CloseGeneration,
        >,
        acquisition_inputs: &mut I,
        acquisition_database: &mut D,
        direct_ports: &mut P,
    ) -> SchedulerBackgroundTrackedObservationResult<P, I::Error, D::Error, LockPort::Error>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseGeneration: FnMut(&SchedulerOwnership),
        I: AdminOperationAcquisitionInputs,
        D: AdminOperationAcquisitionDatabase,
        P: CurrentSchedulerDirectJobPorts,
    {
        // closure before worker start preserves exact work and performs no provider effect
        if self.permit.cancellation_requested() {
            return Ok(SchedulerBackgroundTrackedStart::Cancelled(self));
        }
        let mut retained = Some(self);
        let observed = observation.observe_current_ownership(|ownership| {
            let task = retained
                .take()
                .expect("owner observation invokes one scheduler boundary at most once");
            task.start_observed(
                ownership,
                acquisition_inputs,
                acquisition_database,
                direct_ports,
            )
        });
        // an observation error occurs before the callback and therefore retains exact custody
        match observed {
            Ok(started) => Ok(started),
            Err(source) => Err(SchedulerBackgroundObservationFailure {
                source,
                custody: Box::new(
                    retained.expect("failed observation retains unstarted scheduler custody"),
                ),
            }),
        }
    }

    /// Dispatch only inside one freshly observed owner-controller callback.
    fn start_observed<I, D, P>(
        self,
        ownership: &SchedulerOwnership,
        acquisition_inputs: &mut I,
        acquisition_database: &mut D,
        direct_ports: &mut P,
    ) -> SchedulerBackgroundTrackedStart<P, I::Error, D::Error>
    where
        I: AdminOperationAcquisitionInputs,
        D: AdminOperationAcquisitionDatabase,
        P: CurrentSchedulerDirectJobPorts,
    {
        let Self { work, permit } = self;
        // the actual worker validates original generation before every effect boundary
        match dispatch_current_scheduler_tracked(
            work,
            ownership,
            acquisition_inputs,
            acquisition_database,
            direct_ports,
        ) {
            Ok(dispatch) => {
                SchedulerBackgroundTrackedStart::Dispatched(SchedulerBackgroundTrackedCustody {
                    dispatch,
                    permit,
                })
            }
            Err(source) => {
                SchedulerBackgroundTrackedStart::Failed(SchedulerBackgroundTrackedFailure {
                    source,
                    permit,
                })
            }
        }
    }
}

/// Preserve the drain permit beside the real worker/actor dispatch for its entire lifetime.
#[must_use = "dropping custody declares the worker and every retained actor complete"]
pub struct SchedulerBackgroundTrackedCustody<P: CurrentSchedulerDirectJobPorts> {
    dispatch: CurrentSchedulerTrackedWorkerDispatch<P>,
    permit: BackgroundPermit,
}

impl<P: CurrentSchedulerDirectJobPorts> SchedulerBackgroundTrackedCustody<P> {
    /// Borrow the exact worker disposition without separating it from drain custody.
    pub const fn dispatch(&self) -> &CurrentSchedulerTrackedWorkerDispatch<P> {
        &self.dispatch
    }

    /// Mutate the retained actor while its drain permit remains in the same owner.
    pub fn dispatch_mut(&mut self) -> &mut CurrentSchedulerTrackedWorkerDispatch<P> {
        &mut self.dispatch
    }

    /// Observe cooperative drain while the physical worker retains actor custody.
    pub fn cancellation_requested(&self) -> bool {
        self.permit.cancellation_requested()
    }
}

/// Keep worker failure inside drain accounting until the physical owner observes it.
#[must_use = "a failed tracked worker still owns its drain permit until observed"]
pub struct SchedulerBackgroundTrackedFailure<InputError, DatabaseError> {
    source: CurrentSchedulerTrackedWorkerError<InputError, DatabaseError>,
    permit: BackgroundPermit,
}

impl<InputError, DatabaseError> SchedulerBackgroundTrackedFailure<InputError, DatabaseError> {
    /// Borrow the typed worker failure without releasing drain custody.
    pub const fn source(&self) -> &CurrentSchedulerTrackedWorkerError<InputError, DatabaseError> {
        &self.source
    }

    /// Observe drain while the failed worker remains unretired.
    pub fn cancellation_requested(&self) -> bool {
        self.permit.cancellation_requested()
    }
}

/// Distinguish untouched cancellation from actual worker or actor custody.
#[must_use = "the physical worker must retain every tracked start disposition"]
pub enum SchedulerBackgroundTrackedStart<P, InputError, DatabaseError>
where
    P: CurrentSchedulerDirectJobPorts,
{
    Cancelled(SchedulerBackgroundTrackedTask),
    Dispatched(SchedulerBackgroundTrackedCustody<P>),
    Failed(SchedulerBackgroundTrackedFailure<InputError, DatabaseError>),
}

/// Keep a deferred startup callback under timer custody rather than process-task custody.
#[must_use = "the deferred callback must remain owned by its timer until fired or cancelled"]
pub struct SchedulerUntrackedDeferredCallback {
    work: CurrentSchedulerDirectWork,
}

impl SchedulerUntrackedDeferredCallback {
    /// Return immutable timer-source telemetry without exposing the owner ticket.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.work.metadata()
    }

    /// Reobserve the physical owner before firing the actual deferred worker.
    pub fn fire<Session, LockPort, CloseGeneration, P>(
        self,
        observation: &mut SchedulerBackgroundOwnerObservation<
            '_,
            Session,
            LockPort,
            CloseGeneration,
        >,
        direct_ports: &mut P,
    ) -> SchedulerBackgroundDeferredObservationResult<P, LockPort::Error>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseGeneration: FnMut(&SchedulerOwnership),
        P: CurrentSchedulerDirectJobPorts,
    {
        let mut retained = Some(self);
        let observed = observation.observe_current_ownership(|ownership| {
            let callback = retained
                .take()
                .expect("owner observation invokes one deferred boundary at most once");
            run_current_scheduler_untracked_deferred(callback.work, ownership, direct_ports)
        });
        // physical owner loss happens before invocation and preserves the timer callback intact
        match observed {
            Ok(dispatch) => Ok(dispatch),
            Err(source) => Err(SchedulerBackgroundObservationFailure {
                source,
                custody: retained.expect("failed observation retains the deferred callback"),
            }),
        }
    }
}

/// Retain every source-lifetime failure without substituting or replaying its work.
#[must_use = "submission failures retain exact terminal evidence or sealed custody"]
pub enum SchedulerBackgroundSubmissionError<PhysicalError, P>
where
    P: CurrentSchedulerDirectJobPorts,
{
    Synchronous(CurrentSchedulerImmediateDirectDispatch<P>),
    TrackedAdmissionClosed(CurrentSchedulerTrackedWork),
    TrackedPhysical(SchedulerPhysicalSubmitFailure<PhysicalError, SchedulerBackgroundTrackedTask>),
    DeferredAdmissionClosed(CurrentSchedulerDirectWork),
    DeferredPhysical(
        SchedulerPhysicalSubmitFailure<PhysicalError, SchedulerUntrackedDeferredCallback>,
    ),
}

/// Compose current ownership, direct effects, drain admission and physical submission.
pub struct SchedulerBackgroundSubmission<'ownership, DirectPorts, PhysicalSubmit> {
    ownership: &'ownership SchedulerOwnership,
    direct_ports: DirectPorts,
    gate: SchedulerBackgroundGenerationGate,
    physical_submit: PhysicalSubmit,
}

/// Reject composing a scheduler sink with inactive or cross-generation admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerBackgroundSubmissionBindError {
    Inactive(SchedulerState),
    GenerationMismatch {
        gate: OwnerEpoch,
        observed: Option<OwnerEpoch>,
    },
}

impl<'ownership, DirectPorts, PhysicalSubmit>
    SchedulerBackgroundSubmission<'ownership, DirectPorts, PhysicalSubmit>
{
    /// Bind only active controller ownership to its exact scheduler-generation gate.
    pub fn new(
        ownership: &'ownership SchedulerOwnership,
        direct_ports: DirectPorts,
        gate: SchedulerBackgroundGenerationGate,
        physical_submit: PhysicalSubmit,
    ) -> Result<Self, SchedulerBackgroundSubmissionBindError> {
        // passive, lost and draining web processes cannot compose scheduler submission
        if ownership.state() != SchedulerState::SchedulerActive {
            return Err(SchedulerBackgroundSubmissionBindError::Inactive(
                ownership.state(),
            ));
        }
        // admission and original scheduler tickets must share the observed owner generation
        if ownership.epoch() != Some(gate.epoch()) {
            return Err(SchedulerBackgroundSubmissionBindError::GenerationMismatch {
                gate: gate.epoch(),
                observed: ownership.epoch(),
            });
        }
        Ok(Self {
            ownership,
            direct_ports,
            gate,
            physical_submit,
        })
    }

    /// Recover all process-owned ports after scheduler source dispatch stops.
    pub fn into_parts(self) -> (DirectPorts, PhysicalSubmit) {
        (self.direct_ports, self.physical_submit)
    }
}

impl<DirectPorts, PhysicalSubmit> CurrentSchedulerJobSubmission
    for SchedulerBackgroundSubmission<'_, DirectPorts, PhysicalSubmit>
where
    DirectPorts: CurrentSchedulerDirectJobPorts,
    PhysicalSubmit: SchedulerBackgroundPhysicalSubmit,
{
    type Error = SchedulerBackgroundSubmissionError<PhysicalSubmit::Error, DirectPorts>;

    /// Complete the exact synchronous seed before returning to startup registration.
    fn run_synchronous(&mut self, work: CurrentSchedulerDirectWork) -> Result<(), Self::Error> {
        let direct_ports = &mut self.direct_ports;
        let dispatch = run_current_scheduler_synchronous(work, self.ownership, direct_ports);
        // only a successful completed helper lets startup registration advance
        match dispatch {
            CurrentSchedulerImmediateDirectDispatch::Completed { result: Ok(_), .. } => Ok(()),
            terminal => Err(SchedulerBackgroundSubmissionError::Synchronous(terminal)),
        }
    }

    /// Admit before physical worker submission and return exact custody on known non-acceptance.
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error> {
        let Some(permit) = self.gate.admit() else {
            return Err(SchedulerBackgroundSubmissionError::TrackedAdmissionClosed(
                work,
            ));
        };
        let task = SchedulerBackgroundTrackedTask { work, permit };
        self.physical_submit
            .submit_tracked(task)
            .map_err(SchedulerBackgroundSubmissionError::TrackedPhysical)
    }

    /// Admit only timer registration, leaving the fired callback outside drain task accounting.
    fn submit_untracked_deferred(
        &mut self,
        work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error> {
        let Some(registration) = self.gate.admit() else {
            return Err(SchedulerBackgroundSubmissionError::DeferredAdmissionClosed(
                work,
            ));
        };
        let callback = SchedulerUntrackedDeferredCallback { work };
        let submitted = self
            .physical_submit
            .submit_untracked_deferred(callback)
            .map_err(SchedulerBackgroundSubmissionError::DeferredPhysical);
        // timer custody, not callback completion, closes this bounded registration admission
        drop(registration);
        submitted
    }
}

#[cfg(test)]
#[path = "scheduler_background_tests.rs"]
pub(crate) mod tests;
