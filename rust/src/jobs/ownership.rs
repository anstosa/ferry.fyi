//! Scheduler-owner lifecycle and epoch-bound admission.

/// Keep web readiness independent from scheduler ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerState {
    Booting,
    WebReadySchedulerPassive,
    SchedulerActive,
    SchedulerLost,
    Draining,
}

/// Identify one scheduler-owner generation without storing it in the database schema.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct OwnerEpoch(u64);

impl OwnerEpoch {
    /// Construct an externally allocated owner epoch.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Expose the epoch for logs and persistence adapters that already own a field.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Bind queued work to the owner generation that admitted it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmissionTicket {
    epoch: OwnerEpoch,
}

impl AdmissionTicket {
    /// Expose the ticket epoch for diagnostics without permitting mutation.
    pub const fn epoch(self) -> OwnerEpoch {
        self.epoch
    }
}

/// Reject lifecycle changes that could blur owner handoff boundaries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransitionError {
    EpochMismatch {
        expected: OwnerEpoch,
        observed: Option<OwnerEpoch>,
    },
    NonIncreasingEpoch {
        previous: OwnerEpoch,
        proposed: OwnerEpoch,
    },
    UnexpectedState {
        expected: SchedulerState,
        observed: SchedulerState,
    },
}

/// Reject provider and job work unless the exact admitting owner is still active.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionError {
    Closed(SchedulerState),
    EpochMismatch {
        active: OwnerEpoch,
        ticket: OwnerEpoch,
    },
}

/// Own the scheduler state machine without coupling it to HTTP readiness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchedulerOwnership {
    epoch: Option<OwnerEpoch>,
    state: SchedulerState,
}

impl SchedulerOwnership {
    /// Start with both web and scheduler admission closed.
    pub const fn booting() -> Self {
        Self {
            epoch: None,
            state: SchedulerState::Booting,
        }
    }

    /// Report the lifecycle state used by readiness and degraded-status surfaces.
    pub const fn state(&self) -> SchedulerState {
        self.state
    }

    /// Report the last allocated owner epoch, including after loss or stop.
    pub const fn epoch(&self) -> Option<OwnerEpoch> {
        self.epoch
    }

    /// Make request handling ready while leaving every job and provider start closed.
    pub fn mark_web_ready(&mut self) -> Result<(), TransitionError> {
        // only the boot sequence may establish initial passive readiness
        if self.state != SchedulerState::Booting {
            return Err(TransitionError::UnexpectedState {
                expected: SchedulerState::Booting,
                observed: self.state,
            });
        }
        self.state = SchedulerState::WebReadySchedulerPassive;
        Ok(())
    }

    /// Activate an explicitly acquired owner using a strictly newer epoch.
    pub fn activate(&mut self, epoch: OwnerEpoch) -> Result<(), TransitionError> {
        // lost ownership requires an explicit quarantine step before reactivation
        if self.state != SchedulerState::WebReadySchedulerPassive {
            return Err(TransitionError::UnexpectedState {
                expected: SchedulerState::WebReadySchedulerPassive,
                observed: self.state,
            });
        }
        // never recycle an epoch because old admission tickets must stay invalid
        if let Some(previous) = self.epoch
            && epoch <= previous
        {
            return Err(TransitionError::NonIncreasingEpoch {
                previous,
                proposed: epoch,
            });
        }
        self.epoch = Some(epoch);
        self.state = SchedulerState::SchedulerActive;
        Ok(())
    }

    /// Close admission immediately when the active lock or owner proof is lost.
    pub fn lose_owner(&mut self, expected: OwnerEpoch) -> Result<(), TransitionError> {
        self.require_active_epoch(expected)?;
        self.state = SchedulerState::SchedulerLost;
        Ok(())
    }

    /// Stop a healthy owner deliberately and return to passive web service.
    pub fn stop_owner(&mut self, expected: OwnerEpoch) -> Result<(), TransitionError> {
        self.require_active_epoch(expected)?;
        self.state = SchedulerState::WebReadySchedulerPassive;
        Ok(())
    }

    /// Record completed previous-owner quarantine before a separate activation.
    pub fn finish_takeover_quarantine(
        &mut self,
        expected_lost_epoch: OwnerEpoch,
    ) -> Result<(), TransitionError> {
        // quarantine completion is never inferred from elapsed time or a new contender
        if self.state != SchedulerState::SchedulerLost {
            return Err(TransitionError::UnexpectedState {
                expected: SchedulerState::SchedulerLost,
                observed: self.state,
            });
        }
        self.require_epoch(expected_lost_epoch)?;
        self.state = SchedulerState::WebReadySchedulerPassive;
        Ok(())
    }

    /// Seal all scheduler admission during process shutdown.
    pub fn begin_draining(
        &mut self,
        expected_active_epoch: Option<OwnerEpoch>,
    ) -> Result<(), TransitionError> {
        // active shutdown must name the owner it is stopping
        if self.state == SchedulerState::SchedulerActive {
            let expected = expected_active_epoch.ok_or(TransitionError::EpochMismatch {
                expected: self.epoch.expect("active scheduler has an epoch"),
                observed: None,
            })?;
            self.require_active_epoch(expected)?;
        }
        self.state = SchedulerState::Draining;
        Ok(())
    }

    /// Admit one job or provider start only while an owner is active.
    pub fn admit(&self) -> Result<AdmissionTicket, AdmissionError> {
        // passive, lost, booting and draining web processes must not start work
        if self.state != SchedulerState::SchedulerActive {
            return Err(AdmissionError::Closed(self.state));
        }
        Ok(AdmissionTicket {
            epoch: self.epoch.expect("active scheduler has an epoch"),
        })
    }

    /// Revalidate queued work immediately before its first external effect.
    pub fn validate(&self, ticket: AdmissionTicket) -> Result<(), AdmissionError> {
        // loss, stop or drain invalidates every previously admitted ticket
        if self.state != SchedulerState::SchedulerActive {
            return Err(AdmissionError::Closed(self.state));
        }
        let active = self.epoch.expect("active scheduler has an epoch");
        // a newer owner must never execute work queued by its predecessor
        if active != ticket.epoch {
            return Err(AdmissionError::EpochMismatch {
                active,
                ticket: ticket.epoch,
            });
        }
        Ok(())
    }

    /// Check both active state and the caller's exact owner generation.
    fn require_active_epoch(&self, expected: OwnerEpoch) -> Result<(), TransitionError> {
        // owner-specific transitions are invalid outside the active state
        if self.state != SchedulerState::SchedulerActive {
            return Err(TransitionError::UnexpectedState {
                expected: SchedulerState::SchedulerActive,
                observed: self.state,
            });
        }
        self.require_epoch(expected)
    }

    /// Compare an expected generation with the lifecycle's retained epoch.
    fn require_epoch(&self, expected: OwnerEpoch) -> Result<(), TransitionError> {
        // fail closed when the process cannot prove the exact owner generation
        if self.epoch != Some(expected) {
            return Err(TransitionError::EpochMismatch {
                expected,
                observed: self.epoch,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // prove web readiness cannot accidentally start scheduled work
    #[test]
    fn passive_web_readiness_keeps_admission_closed() {
        let mut ownership = SchedulerOwnership::booting();
        assert_eq!(
            ownership.admit(),
            Err(AdmissionError::Closed(SchedulerState::Booting))
        );
        ownership.mark_web_ready().unwrap();
        assert_eq!(
            ownership.admit(),
            Err(AdmissionError::Closed(
                SchedulerState::WebReadySchedulerPassive
            ))
        );
    }

    // prove activation is explicit and epochs cannot be recycled
    #[test]
    fn activation_requires_passive_state_and_increasing_epochs() {
        let mut ownership = SchedulerOwnership::booting();
        assert_eq!(
            ownership.activate(OwnerEpoch::new(1)),
            Err(TransitionError::UnexpectedState {
                expected: SchedulerState::WebReadySchedulerPassive,
                observed: SchedulerState::Booting,
            })
        );
        ownership.mark_web_ready().unwrap();
        ownership.activate(OwnerEpoch::new(7)).unwrap();
        ownership.stop_owner(OwnerEpoch::new(7)).unwrap();
        assert_eq!(
            ownership.activate(OwnerEpoch::new(7)),
            Err(TransitionError::NonIncreasingEpoch {
                previous: OwnerEpoch::new(7),
                proposed: OwnerEpoch::new(7),
            })
        );
        ownership.activate(OwnerEpoch::new(8)).unwrap();
        assert_eq!(ownership.state(), SchedulerState::SchedulerActive);
    }

    // prove loss closes starts and never auto-reactivates a contender
    #[test]
    fn loss_requires_quarantine_before_takeover() {
        let mut ownership = active(12);
        let old_ticket = ownership.admit().unwrap();
        ownership.lose_owner(OwnerEpoch::new(12)).unwrap();
        assert_eq!(
            ownership.admit(),
            Err(AdmissionError::Closed(SchedulerState::SchedulerLost))
        );
        assert_eq!(
            ownership.activate(OwnerEpoch::new(13)),
            Err(TransitionError::UnexpectedState {
                expected: SchedulerState::WebReadySchedulerPassive,
                observed: SchedulerState::SchedulerLost,
            })
        );
        ownership
            .finish_takeover_quarantine(OwnerEpoch::new(12))
            .unwrap();
        ownership.activate(OwnerEpoch::new(13)).unwrap();
        assert_eq!(
            ownership.validate(old_ticket),
            Err(AdmissionError::EpochMismatch {
                active: OwnerEpoch::new(13),
                ticket: OwnerEpoch::new(12),
            })
        );
    }

    // prove a stale process cannot stop or lose a different owner generation
    #[test]
    fn owner_transitions_require_the_exact_epoch() {
        let mut ownership = active(22);
        assert_eq!(
            ownership.stop_owner(OwnerEpoch::new(21)),
            Err(TransitionError::EpochMismatch {
                expected: OwnerEpoch::new(21),
                observed: Some(OwnerEpoch::new(22)),
            })
        );
        assert_eq!(ownership.state(), SchedulerState::SchedulerActive);
    }

    // prove shutdown seals admission and invalidates queued work
    #[test]
    fn draining_invalidates_existing_tickets() {
        let mut ownership = active(30);
        let ticket = ownership.admit().unwrap();
        ownership.begin_draining(Some(OwnerEpoch::new(30))).unwrap();
        assert_eq!(
            ownership.validate(ticket),
            Err(AdmissionError::Closed(SchedulerState::Draining))
        );
    }

    // construct an active owner without hiding transition steps from each test
    fn active(epoch: u64) -> SchedulerOwnership {
        let mut ownership = SchedulerOwnership::booting();
        ownership.mark_web_ready().unwrap();
        ownership.activate(OwnerEpoch::new(epoch)).unwrap();
        ownership
    }
}
