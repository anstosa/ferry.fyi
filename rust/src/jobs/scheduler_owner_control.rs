//! Bind scheduler admission and the current source roster to one observed lock session.

use super::{
    current_scheduler_owner_dispatch::{
        CurrentSchedulerOwnerDispatch, CurrentSchedulerOwnerPrepareError,
    },
    current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
    ownership::{OwnerEpoch, SchedulerOwnership, SchedulerState, TransitionError},
};

/// Report one explicit dedicated-session acquisition attempt.
#[derive(Debug, Eq, PartialEq)]
pub enum SchedulerOwnerLockAcquisition<Session> {
    NotAcquired,
    Acquired { session: Session, epoch: OwnerEpoch },
}

/// Report whether the exact previously acquired session still owns its lock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerOwnerLockObservation {
    Held,
    Lost,
}

/// Borrow an opaque dedicated-session handle with its local owner generation.
#[derive(Clone, Copy, Debug)]
pub struct SchedulerOwnerSession<'a, Session> {
    session: &'a Session,
    epoch: OwnerEpoch,
}

impl<'a, Session> SchedulerOwnerSession<'a, Session> {
    /// Expose the opaque handle only to physical lock and quarantine adapters.
    pub const fn session(&self) -> &'a Session {
        self.session
    }

    /// Expose the process-local generation bound to this exact session.
    pub const fn epoch(&self) -> OwnerEpoch {
        self.epoch
    }
}

/// Own the physical dedicated-session advisory-lock boundary.
///
/// A production adapter must keep `Session` bound to the same live database connection, return
/// `Acquired` only after that connection acquires the configured lock, recheck that exact session
/// in `observe_owner`, and close the session on handle drop. Implementations must not synthesize
/// ownership from an epoch, environment value, process role, or desired replica state.
pub trait SchedulerOwnerLockPort<Session> {
    type Error;

    /// Attempt acquisition once without polling or retrying inside the controller.
    fn try_acquire_owner(&mut self) -> Result<SchedulerOwnerLockAcquisition<Session>, Self::Error>;

    /// Reobserve the exact acquired session before one scheduler boundary.
    fn observe_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, Session>,
    ) -> Result<SchedulerOwnerLockObservation, Self::Error>;

    /// Release or close one already admission-closed dedicated session.
    fn release_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, Session>,
    ) -> Result<(), Self::Error>;
}

/// Report explicit effect-family takeover evidence without elapsed-time inference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerEffectQuarantineObservation {
    Pending { effect_family: &'static str },
    Complete,
}

/// Own effect-specific lease, fixed-slot, unknown-outcome and reconciliation evidence.
///
/// `Complete` means every classified scheduler effect family satisfied its takeover policy.
/// Unknown outcomes without a finite bound stay pending until manual reconciliation or separately
/// recorded risk acceptance; this port does not create that record.
pub trait SchedulerEffectQuarantinePort<Session> {
    type Error;

    /// Recheck every effect family for the exact acquired replacement session.
    fn observe_effect_quarantine(
        &mut self,
        owner: SchedulerOwnerSession<'_, Session>,
        previous_owner_epoch: Option<OwnerEpoch>,
    ) -> Result<SchedulerEffectQuarantineObservation, Self::Error>;
}

/// Describe one explicit lock acquisition request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerOwnerAcquisitionOutcome {
    NotAcquired,
    AwaitingQuarantine { epoch: OwnerEpoch },
}

/// Reject acquisition without changing scheduler admission.
#[derive(Debug, Eq, PartialEq)]
pub enum SchedulerOwnerAcquisitionError<LockError> {
    Closed(SchedulerState),
    OwnerAlreadyBound { epoch: OwnerEpoch },
    Lock(LockError),
}

/// Describe explicit quarantine completion and dispatcher preparation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerOwnerActivationOutcome {
    QuarantinePending { effect_family: &'static str },
    Activated { epoch: OwnerEpoch },
}

/// Reject activation while preserving closed admission and the observed session.
#[derive(Debug, Eq, PartialEq)]
pub enum SchedulerOwnerActivationError<LockError, QuarantineError> {
    Closed(SchedulerState),
    NoObservedOwner,
    OwnerNotAwaitingQuarantine { epoch: OwnerEpoch },
    Lock(LockError),
    LockLost { epoch: OwnerEpoch },
    Quarantine(QuarantineError),
    Transition(TransitionError),
    Prepare(CurrentSchedulerOwnerPrepareError),
}

/// Identify an impossible mismatch inside the controller-owned lifecycle graph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerOwnerInvariantError {
    ActiveEpochMissing,
    ActiveSessionMissing,
    ActiveDispatcherMissing,
    ActiveSessionEpochMismatch {
        lifecycle: OwnerEpoch,
        session: OwnerEpoch,
    },
    Transition(TransitionError),
}

/// Reject a scheduling or effect boundary before exposing controller-owned state.
#[derive(Debug, Eq, PartialEq)]
pub enum SchedulerOwnerBoundaryError<LockError> {
    Inactive(SchedulerState),
    OwnerLost { epoch: OwnerEpoch },
    Lock(LockError),
    Invariant(SchedulerOwnerInvariantError),
}

/// Reject a planned stop before changing its active generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerOwnerStopError {
    Transition(TransitionError),
    Invariant(SchedulerOwnerInvariantError),
}

/// Reject release before admission closes or preserve a physical adapter failure.
#[derive(Debug, Eq, PartialEq)]
pub enum SchedulerOwnerReleaseError<LockError> {
    OwnerStillActive { epoch: OwnerEpoch },
    Lock(LockError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BoundOwnerPhase {
    AwaitingQuarantine,
    Active,
    ReleasePending,
}

#[derive(Debug)]
struct BoundOwner<Session> {
    epoch: OwnerEpoch,
    phase: BoundOwnerPhase,
    session: Session,
}

/// Own the sole live scheduler lifecycle and generation-bound deadline queues.
///
/// This controller never opens a database session, starts a timer, polls for ownership, or invokes
/// a provider. Callers request every acquisition and dispatcher boundary explicitly. Snapshots
/// copied inside a callback are diagnostic only and never replace a later observed recheck.
pub struct SchedulerOwnerControl<Session> {
    bound_owner: Option<BoundOwner<Session>>,
    dispatch: Option<CurrentSchedulerOwnerDispatch>,
    ownership: SchedulerOwnership,
}

impl<Session> SchedulerOwnerControl<Session> {
    /// Start with web readiness and all scheduler work closed.
    pub const fn booting() -> Self {
        Self {
            bound_owner: None,
            dispatch: None,
            ownership: SchedulerOwnership::booting(),
        }
    }

    /// Report the live controller-owned lifecycle without mutable admission access.
    pub const fn state(&self) -> SchedulerState {
        self.ownership.state()
    }

    /// Report the active generation only while scheduler admission is open.
    pub const fn active_epoch(&self) -> Option<OwnerEpoch> {
        // hide retained lost and stopped generations from active-owner consumers
        if matches!(self.ownership.state(), SchedulerState::SchedulerActive) {
            self.ownership.epoch()
        } else {
            None
        }
    }

    /// Report a bound generation without treating it as current ownership proof.
    pub fn bound_owner_epoch(&self) -> Option<OwnerEpoch> {
        self.bound_owner.as_ref().map(|owner| owner.epoch)
    }

    /// Make HTTP ready while leaving lock, clocks, registration and effects untouched.
    pub fn mark_web_ready(&mut self) -> Result<(), TransitionError> {
        self.ownership.mark_web_ready()
    }

    /// Perform one caller-requested acquisition and retain only an acquired session.
    pub fn observe_acquisition<LockPort>(
        &mut self,
        lock_port: &mut LockPort,
    ) -> Result<SchedulerOwnerAcquisitionOutcome, SchedulerOwnerAcquisitionError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
    {
        // acquisition is unavailable during boot, active service, or drain
        if !matches!(
            self.ownership.state(),
            SchedulerState::WebReadySchedulerPassive | SchedulerState::SchedulerLost
        ) {
            return Err(SchedulerOwnerAcquisitionError::Closed(
                self.ownership.state(),
            ));
        }
        // resolve a pending, active, or release-pending session before another attempt
        if let Some(owner) = self.bound_owner.as_ref() {
            return Err(SchedulerOwnerAcquisitionError::OwnerAlreadyBound { epoch: owner.epoch });
        }
        let acquisition = lock_port
            .try_acquire_owner()
            .map_err(SchedulerOwnerAcquisitionError::Lock)?;
        match acquisition {
            SchedulerOwnerLockAcquisition::NotAcquired => {
                Ok(SchedulerOwnerAcquisitionOutcome::NotAcquired)
            }
            SchedulerOwnerLockAcquisition::Acquired { session, epoch } => {
                self.bound_owner = Some(BoundOwner {
                    epoch,
                    phase: BoundOwnerPhase::AwaitingQuarantine,
                    session,
                });
                Ok(SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine { epoch })
            }
        }
    }

    /// Reobserve the session, prove effect quarantine and atomically publish dispatch.
    pub fn activate_after_quarantine<LockPort, QuarantinePort>(
        &mut self,
        lock_port: &mut LockPort,
        quarantine_port: &mut QuarantinePort,
        google: GoogleMonitoringRegistrationConfig<'_>,
        recurring_horizon_end_utc_ms: i64,
    ) -> Result<
        SchedulerOwnerActivationOutcome,
        SchedulerOwnerActivationError<LockPort::Error, QuarantinePort::Error>,
    >
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        QuarantinePort: SchedulerEffectQuarantinePort<Session>,
    {
        // only passive or explicitly lost lifecycles may complete a takeover
        if !matches!(
            self.ownership.state(),
            SchedulerState::WebReadySchedulerPassive | SchedulerState::SchedulerLost
        ) {
            return Err(SchedulerOwnerActivationError::Closed(
                self.ownership.state(),
            ));
        }
        let Some(owner) = self.bound_owner.as_ref() else {
            return Err(SchedulerOwnerActivationError::NoObservedOwner);
        };
        // stopped or draining release handles require a new later acquisition
        if owner.phase != BoundOwnerPhase::AwaitingQuarantine {
            return Err(SchedulerOwnerActivationError::OwnerNotAwaitingQuarantine {
                epoch: owner.epoch,
            });
        }
        let epoch = owner.epoch;
        let lock_observation = lock_port
            .observe_owner(SchedulerOwnerSession {
                session: &owner.session,
                epoch,
            })
            .map_err(SchedulerOwnerActivationError::Lock)?;
        // losing a candidate cannot open admission or remain eligible for activation
        if lock_observation == SchedulerOwnerLockObservation::Lost {
            self.bound_owner.take();
            return Err(SchedulerOwnerActivationError::LockLost { epoch });
        }
        let previous_owner_epoch = self.ownership.epoch();
        let quarantine = quarantine_port
            .observe_effect_quarantine(
                SchedulerOwnerSession {
                    session: &owner.session,
                    epoch,
                },
                previous_owner_epoch,
            )
            .map_err(SchedulerOwnerActivationError::Quarantine)?;
        // pending evidence retains the lock but prepares and registers no source
        if let SchedulerEffectQuarantineObservation::Pending { effect_family } = quarantine {
            return Ok(SchedulerOwnerActivationOutcome::QuarantinePending { effect_family });
        }

        // an unexposed prospective lifecycle cannot authorize clocks or external effects
        let mut prospective = self.ownership;
        if prospective.state() == SchedulerState::SchedulerLost {
            let previous_epoch =
                prospective
                    .epoch()
                    .ok_or(SchedulerOwnerActivationError::Transition(
                        TransitionError::EpochMismatch {
                            expected: epoch,
                            observed: None,
                        },
                    ))?;
            prospective
                .finish_takeover_quarantine(previous_epoch)
                .map_err(SchedulerOwnerActivationError::Transition)?;
        }
        prospective
            .activate(epoch)
            .map_err(SchedulerOwnerActivationError::Transition)?;
        let dispatch = CurrentSchedulerOwnerDispatch::prepare(
            &prospective,
            google,
            recurring_horizon_end_utc_ms,
        )
        .map_err(SchedulerOwnerActivationError::Prepare)?;

        // publish the live state and its same-generation dispatcher together
        self.ownership = prospective;
        self.dispatch = Some(dispatch);
        self.bound_owner
            .as_mut()
            .expect("observed owner remains bound during inert preparation")
            .phase = BoundOwnerPhase::Active;
        Ok(SchedulerOwnerActivationOutcome::Activated { epoch })
    }

    /// Reobserve the active session before one admission or first-effect boundary.
    pub fn with_observed_ownership<LockPort, CloseSchedulerGeneration, Output>(
        &mut self,
        lock_port: &mut LockPort,
        close_scheduler_generation: CloseSchedulerGeneration,
        operation: impl FnOnce(&SchedulerOwnership) -> Output,
    ) -> Result<Output, SchedulerOwnerBoundaryError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        self.observe_active_boundary(lock_port, close_scheduler_generation)?;
        Ok(operation(&self.ownership))
    }

    /// Reobserve the active session before one registration, deadline, or dispatch boundary.
    pub fn with_observed_dispatch<LockPort, CloseSchedulerGeneration, Output>(
        &mut self,
        lock_port: &mut LockPort,
        close_scheduler_generation: CloseSchedulerGeneration,
        operation: impl FnOnce(&SchedulerOwnership, &mut CurrentSchedulerOwnerDispatch) -> Output,
    ) -> Result<Output, SchedulerOwnerBoundaryError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        self.observe_active_boundary(lock_port, close_scheduler_generation)?;
        let dispatch = self
            .dispatch
            .as_mut()
            .ok_or(SchedulerOwnerBoundaryError::Invariant(
                SchedulerOwnerInvariantError::ActiveDispatcherMissing,
            ))?;
        Ok(operation(&self.ownership, dispatch))
    }

    /// Close an explicitly lost owner before scheduler-generation and deadline admission disappear.
    pub fn record_owner_loss<CloseSchedulerGeneration>(
        &mut self,
        expected: OwnerEpoch,
        close_scheduler_generation: CloseSchedulerGeneration,
    ) -> Result<(), TransitionError>
    where
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        self.ownership.lose_owner(expected)?;
        close_scheduler_generation(&self.ownership);
        // the generation closes after ownership and before queued deadlines are discarded
        self.dispatch.take();
        self.bound_owner.take();
        Ok(())
    }

    /// Close a healthy owner and retain its session through bounded generation drain.
    pub fn begin_owner_stop<CloseSchedulerGeneration>(
        &mut self,
        expected: OwnerEpoch,
        close_scheduler_generation: CloseSchedulerGeneration,
    ) -> Result<(), SchedulerOwnerStopError>
    where
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        self.require_active_bound_owner(expected)
            .map_err(SchedulerOwnerStopError::Invariant)?;
        self.ownership
            .stop_owner(expected)
            .map_err(SchedulerOwnerStopError::Transition)?;
        close_scheduler_generation(&self.ownership);
        // ownership and scheduler-generation admission close before the generation's occurrences are discarded
        self.dispatch.take();
        self.bound_owner
            .as_mut()
            .expect("active owner was checked before stop")
            .phase = BoundOwnerPhase::ReleasePending;
        Ok(())
    }

    /// Seal shutdown admission before scheduler-generation and deadline state are discarded.
    pub fn begin_draining<CloseSchedulerGeneration>(
        &mut self,
        close_scheduler_generation: CloseSchedulerGeneration,
    ) -> Result<(), TransitionError>
    where
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        let active_epoch = self.active_epoch();
        self.ownership.begin_draining(active_epoch)?;
        close_scheduler_generation(&self.ownership);
        // draining and scheduler-generation closure are visible before deadlines disappear
        self.dispatch.take();
        if let Some(owner) = self.bound_owner.as_mut() {
            owner.phase = BoundOwnerPhase::ReleasePending;
        }
        Ok(())
    }

    /// Release an admission-closed pending or draining session once per explicit call.
    pub fn release_bound_owner<LockPort>(
        &mut self,
        lock_port: &mut LockPort,
    ) -> Result<bool, SchedulerOwnerReleaseError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
    {
        let Some(owner) = self.bound_owner.as_ref() else {
            return Ok(false);
        };
        // never release a healthy lock before scheduler admission closes
        if owner.phase == BoundOwnerPhase::Active {
            return Err(SchedulerOwnerReleaseError::OwnerStillActive { epoch: owner.epoch });
        }
        lock_port
            .release_owner(SchedulerOwnerSession {
                session: &owner.session,
                epoch: owner.epoch,
            })
            .map_err(SchedulerOwnerReleaseError::Lock)?;
        self.bound_owner.take();
        Ok(true)
    }

    /// Reobserve the exact session and fail closed on loss or unknown status.
    fn observe_active_boundary<LockPort, CloseSchedulerGeneration>(
        &mut self,
        lock_port: &mut LockPort,
        close_scheduler_generation: CloseSchedulerGeneration,
    ) -> Result<(), SchedulerOwnerBoundaryError<LockPort::Error>>
    where
        LockPort: SchedulerOwnerLockPort<Session>,
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        // inactive callers cannot touch a clock, scheduled gate, or effect port
        if self.ownership.state() != SchedulerState::SchedulerActive {
            return Err(SchedulerOwnerBoundaryError::Inactive(
                self.ownership.state(),
            ));
        }
        let epoch = self
            .ownership
            .epoch()
            .ok_or(SchedulerOwnerBoundaryError::Invariant(
                SchedulerOwnerInvariantError::ActiveEpochMissing,
            ))?;
        self.require_active_bound_owner(epoch)
            .map_err(SchedulerOwnerBoundaryError::Invariant)?;
        let owner = self
            .bound_owner
            .as_ref()
            .ok_or(SchedulerOwnerBoundaryError::Invariant(
                SchedulerOwnerInvariantError::ActiveSessionMissing,
            ))?;
        let observation = lock_port.observe_owner(SchedulerOwnerSession {
            session: &owner.session,
            epoch,
        });
        match observation {
            Ok(SchedulerOwnerLockObservation::Held) => Ok(()),
            Ok(SchedulerOwnerLockObservation::Lost) => {
                self.close_active_owner(epoch, close_scheduler_generation)
                    .map_err(SchedulerOwnerBoundaryError::Invariant)?;
                Err(SchedulerOwnerBoundaryError::OwnerLost { epoch })
            }
            Err(error) => {
                self.close_active_owner(epoch, close_scheduler_generation)
                    .map_err(SchedulerOwnerBoundaryError::Invariant)?;
                Err(SchedulerOwnerBoundaryError::Lock(error))
            }
        }
    }

    /// Check the active lifecycle against its exact bound session generation.
    fn require_active_bound_owner(
        &self,
        expected: OwnerEpoch,
    ) -> Result<(), SchedulerOwnerInvariantError> {
        let owner = self
            .bound_owner
            .as_ref()
            .ok_or(SchedulerOwnerInvariantError::ActiveSessionMissing)?;
        // active dispatch cannot use a candidate or admission-closed session
        if owner.phase != BoundOwnerPhase::Active {
            return Err(SchedulerOwnerInvariantError::ActiveSessionMissing);
        }
        // exact equality prevents a previous session authorizing replacement work
        if owner.epoch != expected {
            return Err(SchedulerOwnerInvariantError::ActiveSessionEpochMismatch {
                lifecycle: expected,
                session: owner.epoch,
            });
        }
        Ok(())
    }

    /// Close live ownership, then its scheduler-generation gate, then its deadlines.
    fn close_active_owner<CloseSchedulerGeneration>(
        &mut self,
        expected: OwnerEpoch,
        close_scheduler_generation: CloseSchedulerGeneration,
    ) -> Result<(), SchedulerOwnerInvariantError>
    where
        CloseSchedulerGeneration: FnOnce(&SchedulerOwnership),
    {
        self.ownership
            .lose_owner(expected)
            .map_err(SchedulerOwnerInvariantError::Transition)?;
        close_scheduler_generation(&self.ownership);
        self.dispatch.take();
        self.bound_owner.take();
        Ok(())
    }
}

#[cfg(test)]
#[path = "scheduler_owner_control_tests.rs"]
mod tests;
