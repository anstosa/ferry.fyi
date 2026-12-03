//! Owner-fenced immediate and deferred startup registration without executing work.

extern crate alloc;

use alloc::vec::Vec;
use core::convert::Infallible;

use super::{
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, DirectSchedulerTask, GoogleMonitoringRegistrationConfig,
        RegistrationTiming, SchedulerProcessRole, SchedulerTask, current_scheduler_registrations,
    },
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
};
use crate::api::admin_operations_route::AdminOperationName;

/// Sample an elapsed-time source without reading wall-clock or calendar state.
pub trait CurrentSchedulerStartupClock {
    type Error;

    /// Return the current monotonic elapsed milliseconds for one deferred registration.
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error>;
}

/// Identify the source lifecycle owner for one startup effect after admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerStartupExecution {
    Synchronous,
    TrackedBackground,
    UntrackedDeferredCallback,
}

/// Reject a startup plan that is not the exact current scheduler-owner branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerStartupPrepareError {
    Ownership(AdmissionError),
    InvalidRegistration(&'static str),
}

/// Preserve owner, clock and one-shot sequencing failures without executing a fallback.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerStartupError<E> {
    Ownership(AdmissionError),
    Clock(E),
    ClockRegressed { previous: u64, observed: u64 },
    DeadlineOverflow,
    SequenceExhausted,
    RegistrationIncomplete,
}

/// Carry an admitted startup registration to one final owner check at its effect boundary.
#[derive(Debug, Eq, PartialEq)]
pub struct CurrentSchedulerStartupHandoff {
    execution: CurrentSchedulerStartupExecution,
    registration: CurrentSchedulerRegistration,
    ticket: AdmissionTicket,
}

impl CurrentSchedulerStartupHandoff {
    /// Consume the handoff and expose work only if the exact admitting owner remains active.
    pub fn into_dispatch(
        self,
        ownership: &SchedulerOwnership,
    ) -> Result<CurrentSchedulerStartupDispatch, AdmissionError> {
        ownership.validate(self.ticket)?;
        Ok(CurrentSchedulerStartupDispatch {
            execution: self.execution,
            registration: self.registration,
        })
    }
}

/// Expose one validated startup effect without granting a replayable owner ticket.
#[derive(Debug, Eq, PartialEq)]
pub struct CurrentSchedulerStartupDispatch {
    execution: CurrentSchedulerStartupExecution,
    registration: CurrentSchedulerRegistration,
}

impl CurrentSchedulerStartupDispatch {
    /// Return the canonical source registration selected for this effect.
    pub const fn registration(&self) -> CurrentSchedulerRegistration {
        self.registration
    }

    /// Return whether the source runs synchronously or through background ownership.
    pub const fn execution(&self) -> CurrentSchedulerStartupExecution {
        self.execution
    }
}

/// Describe one inert tracked and unreferenced timer registered in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentSchedulerDeferredArming {
    armed_at_ms: u64,
    due_at_ms: u64,
    registration: CurrentSchedulerRegistration,
    sequence: u64,
    timer_tracked: bool,
    timer_unref: bool,
}

impl CurrentSchedulerDeferredArming {
    /// Return the monotonic time sampled when this registration was armed.
    pub const fn armed_at_ms(&self) -> u64 {
        self.armed_at_ms
    }

    /// Return the exact checked monotonic deadline for this deferred registration.
    pub const fn due_at_ms(&self) -> u64 {
        self.due_at_ms
    }

    /// Return the canonical registration whose timer was armed.
    pub const fn registration(&self) -> CurrentSchedulerRegistration {
        self.registration
    }

    /// Return the source-order FIFO sequence used when deadlines are equal.
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// Return whether shutdown owns the not-yet-fired timer handle.
    pub const fn timer_tracked(&self) -> bool {
        self.timer_tracked
    }

    /// Return whether the source timer permits process exit before it fires.
    pub const fn timer_unref(&self) -> bool {
        self.timer_unref
    }
}

/// Return either one consumed immediate handoff or one newly armed inert timer.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerStartupRegistration {
    Immediate(CurrentSchedulerStartupHandoff),
    DeferredArmed(CurrentSchedulerDeferredArming),
}

#[derive(Clone, Copy)]
struct StartupRecord {
    execution: CurrentSchedulerStartupExecution,
    registration: CurrentSchedulerRegistration,
}

struct DeferredSlot {
    arming: CurrentSchedulerDeferredArming,
    execution: CurrentSchedulerStartupExecution,
}

/// Traverse current owner startup once and retain due deferred work until handoff.
pub struct CurrentSchedulerStartup {
    armed: Vec<DeferredSlot>,
    cursor: usize,
    last_armed_at_ms: Option<u64>,
    next_sequence: u64,
    records: Vec<StartupRecord>,
    ticket: AdmissionTicket,
}

impl CurrentSchedulerStartup {
    /// Freeze the current scheduler-owner one-shot branch under one active owner epoch.
    pub fn prepare(
        ownership: &SchedulerOwnership,
        google: GoogleMonitoringRegistrationConfig<'_>,
    ) -> Result<Self, CurrentSchedulerStartupPrepareError> {
        let ticket = ownership
            .admit()
            .map_err(CurrentSchedulerStartupPrepareError::Ownership)?;
        let registrations =
            current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, google);
        let mut records = Vec::new();
        // retain the original relative order while excluding recurring registration only
        for registration in registrations {
            let Some(execution) = startup_execution(registration)? else {
                continue;
            };
            records.push(StartupRecord {
                execution,
                registration,
            });
        }
        let mut startup = Self::empty(ticket, records.len());
        startup.records = records;
        Ok(startup)
    }

    /// Construct an inert one-shot scheduler for incremental source-order registration.
    pub(super) fn empty(ticket: AdmissionTicket, capacity: usize) -> Self {
        Self {
            armed: Vec::with_capacity(capacity),
            cursor: 0,
            last_armed_at_ms: None,
            next_sequence: 0,
            records: Vec::new(),
            ticket,
        }
    }

    /// Consume the next source registration, sampling time only for a deferred timer.
    ///
    /// The future runtime must synchronously consume an `Immediate` permit before asking for the
    /// next registration because this inert state machine cannot observe an external handoff.
    pub fn advance<C: CurrentSchedulerStartupClock>(
        &mut self,
        ownership: &SchedulerOwnership,
        clock: &mut C,
    ) -> Result<Option<CurrentSchedulerStartupRegistration>, CurrentSchedulerStartupError<C::Error>>
    {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerStartupError::Ownership)?;
        let Some(record) = self.records.get(self.cursor).copied() else {
            return Ok(None);
        };
        let registered =
            self.register_one(ownership, record.registration, record.execution, clock)?;
        self.cursor += 1;
        Ok(Some(registered))
    }

    /// Register one classified one-shot record without advancing an outer source cursor.
    pub(super) fn register_one<C: CurrentSchedulerStartupClock>(
        &mut self,
        ownership: &SchedulerOwnership,
        registration: CurrentSchedulerRegistration,
        execution: CurrentSchedulerStartupExecution,
        clock: &mut C,
    ) -> Result<CurrentSchedulerStartupRegistration, CurrentSchedulerStartupError<C::Error>> {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerStartupError::Ownership)?;
        match registration.timing {
            RegistrationTiming::Immediate => Ok(CurrentSchedulerStartupRegistration::Immediate(
                CurrentSchedulerStartupHandoff {
                    execution,
                    registration,
                    ticket: self.ticket,
                },
            )),
            RegistrationTiming::Deferred {
                delay_ms,
                tracked,
                unref,
            } => {
                let armed_at_ms = clock
                    .monotonic_millis()
                    .map_err(CurrentSchedulerStartupError::Clock)?;
                // reject a port that violates the promised monotonic clock contract
                if let Some(previous) = self.last_armed_at_ms
                    && armed_at_ms < previous
                {
                    return Err(CurrentSchedulerStartupError::ClockRegressed {
                        previous,
                        observed: armed_at_ms,
                    });
                }
                let due_at_ms = armed_at_ms
                    .checked_add(delay_ms)
                    .ok_or(CurrentSchedulerStartupError::DeadlineOverflow)?;
                let sequence = self
                    .next_sequence
                    .checked_add(1)
                    .ok_or(CurrentSchedulerStartupError::SequenceExhausted)?;
                let arming = CurrentSchedulerDeferredArming {
                    armed_at_ms,
                    due_at_ms,
                    registration,
                    sequence,
                    timer_tracked: tracked,
                    timer_unref: unref,
                };
                // publish the armed timer only after every fallible calculation succeeds
                self.armed.push(DeferredSlot { arming, execution });
                self.last_armed_at_ms = Some(armed_at_ms);
                self.next_sequence = sequence;
                Ok(CurrentSchedulerStartupRegistration::DeferredArmed(arming))
            }
            RegistrationTiming::Scheduled(_) => {
                unreachable!("only classified one-shot records reach startup registration")
            }
        }
    }

    /// Report whether every immediate handoff and deferred arming has been emitted once.
    pub fn registration_complete(&self) -> bool {
        self.cursor == self.records.len()
    }

    /// Remove one due timer in deadline then source FIFO order, without executing its task.
    pub fn pop_due(
        &mut self,
        ownership: &SchedulerOwnership,
        now_ms: u64,
    ) -> Result<Option<CurrentSchedulerStartupHandoff>, CurrentSchedulerStartupError<Infallible>>
    {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerStartupError::Ownership)?;
        // no deferred callback may overtake the source registration pass
        if !self.registration_complete() {
            return Err(CurrentSchedulerStartupError::RegistrationIncomplete);
        }
        let next = self
            .armed
            .iter()
            .enumerate()
            .min_by_key(|(_, slot)| (slot.arming.due_at_ms, slot.arming.sequence));
        let Some((index, slot)) = next else {
            return Ok(None);
        };
        // early polling leaves the deferred record intact
        if slot.arming.due_at_ms > now_ms {
            return Ok(None);
        }
        let slot = self.armed.remove(index);
        Ok(Some(CurrentSchedulerStartupHandoff {
            execution: slot.execution,
            registration: slot.arming.registration,
            ticket: self.ticket,
        }))
    }
}

/// Project only exact current one-shot registrations and their lifecycle owner.
pub(super) fn startup_execution(
    registration: CurrentSchedulerRegistration,
) -> Result<Option<CurrentSchedulerStartupExecution>, CurrentSchedulerStartupPrepareError> {
    match (registration.timing, registration.task) {
        (RegistrationTiming::Scheduled(_), _) => Ok(None),
        (
            RegistrationTiming::Immediate,
            SchedulerTask::Direct(DirectSchedulerTask::InitializeWsfSeed),
        ) => Ok(Some(CurrentSchedulerStartupExecution::Synchronous)),
        (
            RegistrationTiming::Immediate,
            SchedulerTask::OwnerOperation(AdminOperationName::WsfNotifyingRefresh),
        ) => Ok(Some(CurrentSchedulerStartupExecution::TrackedBackground)),
        (
            RegistrationTiming::Deferred { .. },
            SchedulerTask::Direct(DirectSchedulerTask::AutomaticLeaderboardCleanup),
        ) => Ok(Some(
            CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
        )),
        (
            RegistrationTiming::Deferred { .. },
            SchedulerTask::OwnerOperation(
                AdminOperationName::FareCatalogRefresh
                | AdminOperationName::DemandEventsRefresh
                | AdminOperationName::CameraLineDetectionRefresh,
            ),
        ) => Ok(Some(CurrentSchedulerStartupExecution::TrackedBackground)),
        (RegistrationTiming::Immediate | RegistrationTiming::Deferred { .. }, _) => Err(
            CurrentSchedulerStartupPrepareError::InvalidRegistration(registration.name),
        ),
    }
}

#[cfg(test)]
#[path = "current_scheduler_startup_tests.rs"]
mod tests;
