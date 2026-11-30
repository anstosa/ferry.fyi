//! Compile and execute the application lifecycle with inert scheduler and transport ports.

#![forbid(unsafe_code)]

#[path = "background.rs"]
pub mod background;
#[path = "coordinated_readiness.rs"]
pub mod coordinated_readiness;
#[path = "lifecycle.rs"]
pub mod lifecycle;
#[path = "../jobs/ownership.rs"]
pub mod oracle_ownership;
#[path = "readiness.rs"]
pub mod readiness;

/// Match the production module path while retaining a small focused compilation graph.
pub mod http {
    pub use crate::background;
    pub use crate::coordinated_readiness;
    pub use crate::lifecycle;
    pub use crate::readiness;
}

/// Supply inert scheduler contracts with the exact application-facing interface.
pub mod jobs {
    pub mod ownership {
        pub use crate::oracle_ownership::*;
    }

    pub mod current_scheduler_owner_dispatch {
        /// Stand in for source deadlines without registering a timer.
        #[derive(Default)]
        pub struct CurrentSchedulerOwnerDispatch;
    }

    pub mod current_scheduler_registrations {
        /// Preserve the application-facing configuration shape without reading environment.
        #[derive(Clone, Copy)]
        pub struct GoogleMonitoringRegistrationConfig<'a> {
            pub monitoring_project_id: Option<&'a str>,
            pub workload_identity_provider: Option<&'a str>,
            pub aws_region: Option<&'a str>,
        }
    }

    pub mod scheduler_background {
        use crate::{
            http::background::{BackgroundAdmission, BackgroundWait},
            jobs::ownership::{OwnerEpoch, SchedulerOwnership, SchedulerState},
        };

        /// Match generation close failures from the source-only scheduler composition.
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

        /// Own inert scheduler admission for one exact owner generation.
        #[derive(Debug)]
        pub struct SchedulerBackgroundGeneration {
            admission: BackgroundAdmission,
            epoch: OwnerEpoch,
        }

        impl SchedulerBackgroundGeneration {
            /// Create a fresh inert generation without starting work.
            pub fn new(epoch: OwnerEpoch) -> Self {
                Self {
                    admission: BackgroundAdmission::default(),
                    epoch,
                }
            }

            /// Return the exact generation identity.
            pub const fn epoch(&self) -> OwnerEpoch {
                self.epoch
            }

            /// Share an inert typed gate.
            pub fn gate(&self) -> SchedulerBackgroundGenerationGate {
                SchedulerBackgroundGenerationGate
            }

            /// Close only after the matching scheduler ownership transition.
            pub fn close_observed(
                &self,
                ownership: &SchedulerOwnership,
            ) -> Result<(), SchedulerBackgroundGenerationCloseError> {
                // active ownership must close before generation admission
                if ownership.state() == SchedulerState::SchedulerActive {
                    return Err(SchedulerBackgroundGenerationCloseError::OwnerStillActive {
                        epoch: self.epoch,
                    });
                }
                // a different retained generation cannot close this gate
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

            /// Await only after the inert gate closes.
            pub fn drained(&mut self) -> Option<BackgroundWait<'_>> {
                self.admission.drained()
            }
        }

        /// Represent the typed generation gate without exposing admission in this fixture.
        pub struct SchedulerBackgroundGenerationGate;

        /// Retain inert physical observation ports and one generation-close callback.
        pub struct SchedulerBackgroundOwnerObservation<'a, Session, LockPort, CloseGeneration> {
            _control: &'a mut crate::jobs::scheduler_owner_control::SchedulerOwnerControl<Session>,
            _lock_port: &'a mut LockPort,
            _close_generation: CloseGeneration,
        }

        impl<'a, Session, LockPort, CloseGeneration>
            SchedulerBackgroundOwnerObservation<'a, Session, LockPort, CloseGeneration>
        {
            /// Bind inert observation custody without invoking the close callback.
            pub const fn new(
                control: &'a mut crate::jobs::scheduler_owner_control::SchedulerOwnerControl<
                    Session,
                >,
                lock_port: &'a mut LockPort,
                close_generation: CloseGeneration,
            ) -> Self {
                Self {
                    _control: control,
                    _lock_port: lock_port,
                    _close_generation: close_generation,
                }
            }
        }

        /// Retain application-supplied ports without starting work.
        pub struct SchedulerBackgroundSubmission<'ownership, DirectPorts, PhysicalSubmit> {
            ownership: &'ownership crate::jobs::ownership::SchedulerOwnership,
            direct_ports: DirectPorts,
            physical_submit: PhysicalSubmit,
        }

        /// Reject binding outside exact active generation ownership.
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
            /// Bind inert ports to a typed generation gate.
            pub fn new(
                ownership: &'ownership crate::jobs::ownership::SchedulerOwnership,
                direct_ports: DirectPorts,
                _gate: SchedulerBackgroundGenerationGate,
                physical_submit: PhysicalSubmit,
            ) -> Result<Self, SchedulerBackgroundSubmissionBindError> {
                // the focused application fixture constructs only inside active observation
                if ownership.state() != SchedulerState::SchedulerActive {
                    return Err(SchedulerBackgroundSubmissionBindError::Inactive(
                        ownership.state(),
                    ));
                }
                Ok(Self {
                    ownership,
                    direct_ports,
                    physical_submit,
                })
            }

            /// Recover fixture ports to prove construction had no side effect.
            pub fn into_parts(self) -> (DirectPorts, PhysicalSubmit) {
                let _ = self.ownership;
                (self.direct_ports, self.physical_submit)
            }
        }
    }

    pub mod scheduler_owner_control {
        use super::{
            current_scheduler_owner_dispatch::CurrentSchedulerOwnerDispatch,
            current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
            ownership::{OwnerEpoch, SchedulerOwnership, SchedulerState, TransitionError},
        };

        /// Report one explicit inert lock acquisition.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerLockAcquisition<Session> {
            NotAcquired,
            Acquired { session: Session, epoch: OwnerEpoch },
        }

        /// Report whether one exact inert session remains held.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerLockObservation {
            Held,
            Lost,
        }

        /// Borrow an opaque session with its generation.
        #[derive(Clone, Copy)]
        pub struct SchedulerOwnerSession<'a, Session> {
            session: &'a Session,
            epoch: OwnerEpoch,
        }

        impl<'a, Session> SchedulerOwnerSession<'a, Session> {
            /// Return the opaque fixture session.
            pub const fn session(&self) -> &'a Session {
                self.session
            }

            /// Return the session generation.
            pub const fn epoch(&self) -> OwnerEpoch {
                self.epoch
            }
        }

        /// Own explicit acquisition, observation and release effects.
        pub trait SchedulerOwnerLockPort<Session> {
            type Error;

            /// Attempt one explicit acquisition.
            fn try_acquire_owner(
                &mut self,
            ) -> Result<SchedulerOwnerLockAcquisition<Session>, Self::Error>;

            /// Observe the exact held session.
            fn observe_owner(
                &mut self,
                owner: SchedulerOwnerSession<'_, Session>,
            ) -> Result<SchedulerOwnerLockObservation, Self::Error>;

            /// Release the exact admission-closed session.
            fn release_owner(
                &mut self,
                owner: SchedulerOwnerSession<'_, Session>,
            ) -> Result<(), Self::Error>;
        }

        /// Represent explicit effect-family quarantine evidence.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum SchedulerEffectQuarantineObservation {
            Pending { effect_family: &'static str },
            Complete,
        }

        /// Observe explicit quarantine for one candidate session.
        pub trait SchedulerEffectQuarantinePort<Session> {
            type Error;

            /// Observe explicit effect-family evidence for this candidate.
            fn observe_effect_quarantine(
                &mut self,
                owner: SchedulerOwnerSession<'_, Session>,
                previous_owner_epoch: Option<OwnerEpoch>,
            ) -> Result<SchedulerEffectQuarantineObservation, Self::Error>;
        }

        /// Report one explicit acquisition decision.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerAcquisitionOutcome {
            NotAcquired,
            AwaitingQuarantine { epoch: OwnerEpoch },
        }

        /// Preserve an inert acquisition failure.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerAcquisitionError<LockError> {
            Closed(SchedulerState),
            Lock(LockError),
        }

        /// Report activation only after explicit quarantine.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerActivationOutcome {
            QuarantinePending { effect_family: &'static str },
            Activated { epoch: OwnerEpoch },
        }

        /// Preserve an inert activation failure.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerActivationError<LockError, QuarantineError> {
            Closed(SchedulerState),
            Lock(LockError),
            Quarantine(QuarantineError),
            Transition(TransitionError),
        }

        /// Preserve boundary loss without performing physical effects.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerBoundaryError<LockError> {
            Inactive(SchedulerState),
            OwnerLost { epoch: OwnerEpoch },
            Lock(LockError),
        }

        /// Preserve a planned stop failure.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerStopError {
            Transition(TransitionError),
        }

        /// Preserve release failure after admission closes.
        #[derive(Debug, Eq, PartialEq)]
        pub enum SchedulerOwnerReleaseError<LockError> {
            OwnerStillActive { epoch: OwnerEpoch },
            Lock(LockError),
        }

        /// Exercise application composition without a database, timer or provider.
        pub struct SchedulerOwnerControl<Session> {
            bound: Option<(Session, OwnerEpoch)>,
            dispatch: CurrentSchedulerOwnerDispatch,
            ownership: SchedulerOwnership,
        }

        impl<Session> SchedulerOwnerControl<Session> {
            /// Start with scheduler admission closed.
            pub fn booting() -> Self {
                Self {
                    bound: None,
                    dispatch: CurrentSchedulerOwnerDispatch,
                    ownership: SchedulerOwnership::booting(),
                }
            }

            /// Report the current scheduler state.
            pub const fn state(&self) -> SchedulerState {
                self.ownership.state()
            }

            /// Report only the active generation.
            pub const fn active_epoch(&self) -> Option<OwnerEpoch> {
                // retained passive epochs are not active ownership
                if matches!(self.ownership.state(), SchedulerState::SchedulerActive) {
                    self.ownership.epoch()
                } else {
                    None
                }
            }

            /// Reach passive web service without opening scheduler admission.
            pub fn mark_web_ready(&mut self) -> Result<(), TransitionError> {
                self.ownership.mark_web_ready()
            }

            /// Attempt one explicit acquisition.
            pub fn observe_acquisition<LockPort>(
                &mut self,
                lock_port: &mut LockPort,
            ) -> Result<
                SchedulerOwnerAcquisitionOutcome,
                SchedulerOwnerAcquisitionError<LockPort::Error>,
            >
            where
                LockPort: SchedulerOwnerLockPort<Session>,
            {
                let acquisition = lock_port
                    .try_acquire_owner()
                    .map_err(SchedulerOwnerAcquisitionError::Lock)?;
                match acquisition {
                    SchedulerOwnerLockAcquisition::NotAcquired => {
                        Ok(SchedulerOwnerAcquisitionOutcome::NotAcquired)
                    }
                    SchedulerOwnerLockAcquisition::Acquired { session, epoch } => {
                        self.bound = Some((session, epoch));
                        Ok(SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine { epoch })
                    }
                }
            }

            /// Activate only after explicit held-lock and complete quarantine observations.
            pub fn activate_after_quarantine<LockPort, QuarantinePort>(
                &mut self,
                lock_port: &mut LockPort,
                quarantine_port: &mut QuarantinePort,
                _google: GoogleMonitoringRegistrationConfig<'_>,
                _horizon: i64,
            ) -> Result<
                SchedulerOwnerActivationOutcome,
                SchedulerOwnerActivationError<LockPort::Error, QuarantinePort::Error>,
            >
            where
                LockPort: SchedulerOwnerLockPort<Session>,
                QuarantinePort: SchedulerEffectQuarantinePort<Session>,
            {
                let (session, epoch) =
                    self.bound
                        .as_ref()
                        .ok_or(SchedulerOwnerActivationError::Closed(
                            self.ownership.state(),
                        ))?;
                lock_port
                    .observe_owner(SchedulerOwnerSession {
                        session,
                        epoch: *epoch,
                    })
                    .map_err(SchedulerOwnerActivationError::Lock)?;
                let quarantine = quarantine_port
                    .observe_effect_quarantine(
                        SchedulerOwnerSession {
                            session,
                            epoch: *epoch,
                        },
                        self.ownership.epoch(),
                    )
                    .map_err(SchedulerOwnerActivationError::Quarantine)?;
                // pending evidence never opens scheduler admission
                if let SchedulerEffectQuarantineObservation::Pending { effect_family } = quarantine
                {
                    return Ok(SchedulerOwnerActivationOutcome::QuarantinePending {
                        effect_family,
                    });
                }
                self.ownership
                    .activate(*epoch)
                    .map_err(SchedulerOwnerActivationError::Transition)?;
                Ok(SchedulerOwnerActivationOutcome::Activated { epoch: *epoch })
            }

            /// Reobserve one active ownership boundary.
            pub fn with_observed_ownership<LockPort, Close, Output>(
                &mut self,
                lock_port: &mut LockPort,
                close: Close,
                operation: impl FnOnce(&SchedulerOwnership) -> Output,
            ) -> Result<Output, SchedulerOwnerBoundaryError<LockPort::Error>>
            where
                LockPort: SchedulerOwnerLockPort<Session>,
                Close: FnOnce(&SchedulerOwnership),
            {
                self.observe_boundary(lock_port, close)?;
                Ok(operation(&self.ownership))
            }

            /// Reobserve one active dispatcher boundary.
            pub fn with_observed_dispatch<LockPort, Close, Output>(
                &mut self,
                lock_port: &mut LockPort,
                close: Close,
                operation: impl FnOnce(
                    &SchedulerOwnership,
                    &mut CurrentSchedulerOwnerDispatch,
                ) -> Output,
            ) -> Result<Output, SchedulerOwnerBoundaryError<LockPort::Error>>
            where
                LockPort: SchedulerOwnerLockPort<Session>,
                Close: FnOnce(&SchedulerOwnership),
            {
                self.observe_boundary(lock_port, close)?;
                Ok(operation(&self.ownership, &mut self.dispatch))
            }

            /// Close explicit loss before invoking the generation callback.
            pub fn record_owner_loss<Close>(
                &mut self,
                expected: OwnerEpoch,
                close: Close,
            ) -> Result<(), TransitionError>
            where
                Close: FnOnce(&SchedulerOwnership),
            {
                self.ownership.lose_owner(expected)?;
                close(&self.ownership);
                self.bound.take();
                Ok(())
            }

            /// Close one healthy owner while retaining its bound session.
            pub fn begin_owner_stop<Close>(
                &mut self,
                expected: OwnerEpoch,
                close: Close,
            ) -> Result<(), SchedulerOwnerStopError>
            where
                Close: FnOnce(&SchedulerOwnership),
            {
                self.ownership
                    .stop_owner(expected)
                    .map_err(SchedulerOwnerStopError::Transition)?;
                close(&self.ownership);
                Ok(())
            }

            /// Seal drain state before invoking the generation callback.
            pub fn begin_draining<Close>(&mut self, close: Close) -> Result<(), TransitionError>
            where
                Close: FnOnce(&SchedulerOwnership),
            {
                self.ownership.begin_draining(self.active_epoch())?;
                close(&self.ownership);
                Ok(())
            }

            /// Release one admission-closed bound session.
            pub fn release_bound_owner<LockPort>(
                &mut self,
                lock_port: &mut LockPort,
            ) -> Result<bool, SchedulerOwnerReleaseError<LockPort::Error>>
            where
                LockPort: SchedulerOwnerLockPort<Session>,
            {
                let Some((session, epoch)) = self.bound.as_ref() else {
                    return Ok(false);
                };
                // active sessions cannot be released through the drain adapter
                if self.ownership.state() == SchedulerState::SchedulerActive {
                    return Err(SchedulerOwnerReleaseError::OwnerStillActive { epoch: *epoch });
                }
                lock_port
                    .release_owner(SchedulerOwnerSession {
                        session,
                        epoch: *epoch,
                    })
                    .map_err(SchedulerOwnerReleaseError::Lock)?;
                self.bound.take();
                Ok(true)
            }

            /// Reobserve the bound session and close on explicit loss.
            fn observe_boundary<LockPort, Close>(
                &mut self,
                lock_port: &mut LockPort,
                close: Close,
            ) -> Result<(), SchedulerOwnerBoundaryError<LockPort::Error>>
            where
                LockPort: SchedulerOwnerLockPort<Session>,
                Close: FnOnce(&SchedulerOwnership),
            {
                let epoch = self
                    .active_epoch()
                    .ok_or(SchedulerOwnerBoundaryError::Inactive(
                        self.ownership.state(),
                    ))?;
                let (session, _) =
                    self.bound
                        .as_ref()
                        .ok_or(SchedulerOwnerBoundaryError::Inactive(
                            self.ownership.state(),
                        ))?;
                let observation = lock_port
                    .observe_owner(SchedulerOwnerSession { session, epoch })
                    .map_err(SchedulerOwnerBoundaryError::Lock)?;
                // explicit loss closes lifecycle before generation admission
                if observation == SchedulerOwnerLockObservation::Lost {
                    self.ownership.lose_owner(epoch).unwrap();
                    close(&self.ownership);
                    self.bound.take();
                    return Err(SchedulerOwnerBoundaryError::OwnerLost { epoch });
                }
                Ok(())
            }
        }
    }
}

#[path = "application_lifecycle_control.rs"]
pub mod application_lifecycle_control;

/// The non-test oracle has no side effects.
fn main() {}
