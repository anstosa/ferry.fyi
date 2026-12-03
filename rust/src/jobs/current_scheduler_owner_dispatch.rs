//! Compose current owner startup and recurring registration without owning a timer runtime.

extern crate alloc;

use alloc::vec::Vec;
use core::convert::Infallible;

use super::{
    current_scheduler_clock::{JAVASCRIPT_DATE_LIMIT_MS, SchedulerOffsetSpanPort},
    current_scheduler_queue::{
        CurrentSchedulerQueue, CurrentSchedulerQueueError, DueSchedulerRegistration,
    },
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig, RegistrationTiming,
        SchedulerProcessRole, current_scheduler_registrations,
    },
    current_scheduler_startup::{
        CurrentSchedulerDeferredArming, CurrentSchedulerStartup, CurrentSchedulerStartupClock,
        CurrentSchedulerStartupDispatch, CurrentSchedulerStartupError,
        CurrentSchedulerStartupExecution, CurrentSchedulerStartupPrepareError,
        CurrentSchedulerStartupRegistration, startup_execution,
    },
    ownership::{AdmissionError, AdmissionTicket, OwnerEpoch, SchedulerOwnership},
};

/// Sample wall-clock UTC independently for each recurring source registration.
pub trait CurrentSchedulerRegistrationUtcClock {
    type Error;

    /// Return the current JavaScript-date millisecond cutoff for this exact registration.
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error>;
}

/// Receive one owner-validated invocation at the existing job or admin-operation boundary.
pub trait CurrentSchedulerDispatchSink {
    type Error;

    /// Consume one invocation exactly once; an error or unknown outcome is never replayed here.
    fn dispatch(&mut self, invocation: CurrentSchedulerOwnerInvocation) -> Result<(), Self::Error>;
}

/// Preserve source-specific effect metadata without exposing an owner admission permit.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerOwnerInvocationSource {
    Startup(CurrentSchedulerStartupDispatch),
    Recurring {
        registration: CurrentSchedulerRegistration,
        fire_utc_ms: i64,
    },
}

/// Seal one consumed occurrence to the exact owner generation that admitted it.
#[derive(Debug, Eq, PartialEq)]
pub struct CurrentSchedulerOwnerInvocation {
    pub(super) source: CurrentSchedulerOwnerInvocationSource,
    pub(super) ticket: AdmissionTicket,
}

impl CurrentSchedulerOwnerInvocation {
    /// Inspect source timing and execution policy without gaining a replayable owner ticket.
    pub const fn source(&self) -> &CurrentSchedulerOwnerInvocationSource {
        &self.source
    }

    /// Return the canonical source registration carried by this occurrence.
    pub const fn registration(&self) -> CurrentSchedulerRegistration {
        // preserve one common registration accessor for every sealed source
        match &self.source {
            CurrentSchedulerOwnerInvocationSource::Startup(dispatch) => dispatch.registration(),
            CurrentSchedulerOwnerInvocationSource::Recurring { registration, .. } => *registration,
        }
    }

    /// Return the admitting owner generation for diagnostics only.
    pub const fn owner_epoch(&self) -> OwnerEpoch {
        self.ticket.epoch()
    }

    /// Seal one already-validated startup occurrence to the dispatcher's original permit.
    fn startup(ticket: AdmissionTicket, dispatch: CurrentSchedulerStartupDispatch) -> Self {
        Self {
            source: CurrentSchedulerOwnerInvocationSource::Startup(dispatch),
            ticket,
        }
    }

    /// Seal one consumed recurring occurrence to the dispatcher's original permit.
    fn recurring(
        ticket: AdmissionTicket,
        registration: CurrentSchedulerRegistration,
        fire_utc_ms: i64,
    ) -> Self {
        Self {
            source: CurrentSchedulerOwnerInvocationSource::Recurring {
                registration,
                fire_utc_ms,
            },
            ticket,
        }
    }
}

/// Report one committed registration step without exposing a replayable effect permit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerOwnerRegistrationStep {
    Complete,
    ImmediateDispatched(CurrentSchedulerRegistration),
    DeferredArmed(CurrentSchedulerDeferredArming),
    RecurringRegistered(CurrentSchedulerRegistration),
}

/// Reject owner composition before any clock, timer, or effect port is consulted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentSchedulerOwnerPrepareError {
    Ownership(AdmissionError),
    InvalidHorizon,
    InvalidRegistration(&'static str),
}

/// Preserve the exact precommit source or the consumed sink failure.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerOwnerAdvanceError<StartupClockError, UtcClockError, OffsetError, SinkError>
{
    Ownership(AdmissionError),
    Startup(CurrentSchedulerStartupError<StartupClockError>),
    UtcClock(UtcClockError),
    Recurring(CurrentSchedulerQueueError<OffsetError>),
    Sink(SinkError),
    InvalidRegistration(&'static str),
}

/// Keep the four independent registration error owners readable at call sites.
pub type CurrentSchedulerOwnerAdvanceResult<
    StartupClockError,
    UtcClockError,
    OffsetError,
    SinkError,
> = Result<
    CurrentSchedulerOwnerRegistrationStep,
    CurrentSchedulerOwnerAdvanceError<StartupClockError, UtcClockError, OffsetError, SinkError>,
>;

/// Preserve due-delivery failures while keeping deferred and recurring clocks separate.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerOwnerDueError<SourceError, SinkError> {
    Ownership(AdmissionError),
    RegistrationIncomplete,
    Startup(CurrentSchedulerStartupError<Infallible>),
    Recurring(CurrentSchedulerQueueError<SourceError>),
    Sink(SinkError),
}

#[derive(Clone, Copy)]
enum CurrentSchedulerSourceEntry {
    Recurring(CurrentSchedulerRegistration),
    Startup {
        execution: CurrentSchedulerStartupExecution,
        registration: CurrentSchedulerRegistration,
    },
}

/// Own one source-ordered scheduler-owner registration pass for one admitted epoch.
///
/// The future runtime must keep a single instance per owner epoch. This type never starts a
/// timer, provider, job, database request, or lease by itself.
pub struct CurrentSchedulerOwnerDispatch {
    cursor: usize,
    entries: Vec<CurrentSchedulerSourceEntry>,
    recurring: CurrentSchedulerQueue,
    startup: CurrentSchedulerStartup,
    ticket: AdmissionTicket,
}

impl CurrentSchedulerOwnerDispatch {
    /// Freeze the exact active-owner roster while preserving one common bounded UTC horizon.
    pub fn prepare(
        ownership: &SchedulerOwnership,
        google: GoogleMonitoringRegistrationConfig<'_>,
        recurring_horizon_end_utc_ms: i64,
    ) -> Result<Self, CurrentSchedulerOwnerPrepareError> {
        let ticket = ownership
            .admit()
            .map_err(CurrentSchedulerOwnerPrepareError::Ownership)?;
        // reject invalid scheduler configuration before exposing even the synchronous seed
        if !(-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS)
            .contains(&recurring_horizon_end_utc_ms)
        {
            return Err(CurrentSchedulerOwnerPrepareError::InvalidHorizon);
        }
        let registrations =
            current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, google);
        let mut startup_count = 0usize;
        let mut recurring_count = 0usize;
        let mut entries = Vec::with_capacity(registrations.len());
        // validate every one-shot classification before any incremental effect can be exposed
        for registration in registrations {
            match registration.timing {
                RegistrationTiming::Scheduled(_) => {
                    recurring_count += 1;
                    entries.push(CurrentSchedulerSourceEntry::Recurring(registration));
                }
                RegistrationTiming::Immediate | RegistrationTiming::Deferred { .. } => {
                    match startup_execution(registration) {
                        Ok(Some(execution)) => {
                            startup_count += 1;
                            entries.push(CurrentSchedulerSourceEntry::Startup {
                                execution,
                                registration,
                            });
                        }
                        Ok(None) => {
                            return Err(CurrentSchedulerOwnerPrepareError::InvalidRegistration(
                                registration.name,
                            ));
                        }
                        Err(CurrentSchedulerStartupPrepareError::InvalidRegistration(name)) => {
                            return Err(CurrentSchedulerOwnerPrepareError::InvalidRegistration(
                                name,
                            ));
                        }
                        Err(CurrentSchedulerStartupPrepareError::Ownership(error)) => {
                            return Err(CurrentSchedulerOwnerPrepareError::Ownership(error));
                        }
                    }
                }
            }
        }
        Ok(Self {
            cursor: 0,
            entries,
            recurring: CurrentSchedulerQueue::empty(
                ticket,
                recurring_horizon_end_utc_ms,
                recurring_count,
            ),
            startup: CurrentSchedulerStartup::empty(ticket, startup_count),
            ticket,
        })
    }

    /// Return the exact owner generation bound to this singleton registration pass.
    pub const fn owner_epoch(&self) -> OwnerEpoch {
        self.ticket.epoch()
    }

    /// Report whether every source registration has been committed exactly once.
    pub fn registration_complete(&self) -> bool {
        self.cursor == self.entries.len()
    }

    /// Commit one source registration, dispatching an immediate effect before returning.
    ///
    /// Startup monotonic time is sampled only for deferred timers. UTC time and offset evidence
    /// are sampled only for recurring records and may move backward between source registrations.
    pub fn advance_registration<StartupClock, UtcClock, OffsetPort, Sink>(
        &mut self,
        ownership: &SchedulerOwnership,
        startup_clock: &mut StartupClock,
        utc_clock: &mut UtcClock,
        offset_port: &mut OffsetPort,
        sink: &mut Sink,
    ) -> CurrentSchedulerOwnerAdvanceResult<
        StartupClock::Error,
        UtcClock::Error,
        OffsetPort::Error,
        Sink::Error,
    >
    where
        StartupClock: CurrentSchedulerStartupClock,
        UtcClock: CurrentSchedulerRegistrationUtcClock,
        OffsetPort: SchedulerOffsetSpanPort,
        Sink: CurrentSchedulerDispatchSink,
    {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerOwnerAdvanceError::Ownership)?;
        let Some(entry) = self.entries.get(self.cursor).copied() else {
            return Ok(CurrentSchedulerOwnerRegistrationStep::Complete);
        };
        match entry {
            CurrentSchedulerSourceEntry::Recurring(registration) => {
                let cutoff_utc_ms = utc_clock
                    .utc_cutoff_millis(registration)
                    .map_err(CurrentSchedulerOwnerAdvanceError::UtcClock)?;
                self.recurring
                    .register_one(registration, cutoff_utc_ms, offset_port)
                    .map_err(CurrentSchedulerOwnerAdvanceError::Recurring)?;
                // publish the source step only after all clock and projection work succeeds
                self.cursor += 1;
                Ok(CurrentSchedulerOwnerRegistrationStep::RecurringRegistered(
                    registration,
                ))
            }
            CurrentSchedulerSourceEntry::Startup {
                execution,
                registration,
            } => {
                let registered = self
                    .startup
                    .register_one(ownership, registration, execution, startup_clock)
                    .map_err(CurrentSchedulerOwnerAdvanceError::Startup)?;
                // a sink error or unknown external outcome consumes this exact source occurrence
                self.cursor += 1;
                match registered {
                    CurrentSchedulerStartupRegistration::DeferredArmed(arming) => {
                        Ok(CurrentSchedulerOwnerRegistrationStep::DeferredArmed(arming))
                    }
                    CurrentSchedulerStartupRegistration::Immediate(handoff) => {
                        let dispatch = handoff
                            .into_dispatch(ownership)
                            .map_err(CurrentSchedulerOwnerAdvanceError::Ownership)?;
                        sink.dispatch(CurrentSchedulerOwnerInvocation::startup(
                            self.ticket,
                            dispatch,
                        ))
                        .map_err(CurrentSchedulerOwnerAdvanceError::Sink)?;
                        Ok(CurrentSchedulerOwnerRegistrationStep::ImmediateDispatched(
                            registration,
                        ))
                    }
                }
            }
        }
    }

    /// Return the next recurring UTC deadline without comparing it to monotonic startup time.
    pub fn next_recurring_deadline(
        &self,
        ownership: &SchedulerOwnership,
    ) -> Result<Option<i64>, AdmissionError> {
        self.recurring.next_deadline(ownership)
    }

    /// Extend recurring timezone evidence without changing deferred monotonic deadlines.
    pub fn extend_recurring_horizon<OffsetPort: SchedulerOffsetSpanPort>(
        &mut self,
        ownership: &SchedulerOwnership,
        new_end_utc_ms: i64,
        offset_port: &mut OffsetPort,
    ) -> Result<(), CurrentSchedulerQueueError<OffsetPort::Error>> {
        self.recurring
            .extend_horizon(ownership, new_end_utc_ms, offset_port)
    }

    /// Return the recurring queue's exclusive UTC search bound.
    pub const fn recurring_horizon_end_utc_ms(&self) -> i64 {
        self.recurring.horizon_end_utc_ms()
    }

    /// Dispatch one due deferred callback after the complete source registration pass.
    pub fn dispatch_due_deferred<Sink: CurrentSchedulerDispatchSink>(
        &mut self,
        ownership: &SchedulerOwnership,
        now_monotonic_ms: u64,
        sink: &mut Sink,
    ) -> Result<
        Option<CurrentSchedulerRegistration>,
        CurrentSchedulerOwnerDueError<Infallible, Sink::Error>,
    > {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerOwnerDueError::Ownership)?;
        if !self.registration_complete() {
            return Err(CurrentSchedulerOwnerDueError::RegistrationIncomplete);
        }
        let Some(handoff) = self
            .startup
            .pop_due(ownership, now_monotonic_ms)
            .map_err(CurrentSchedulerOwnerDueError::Startup)?
        else {
            return Ok(None);
        };
        let dispatch = handoff
            .into_dispatch(ownership)
            .map_err(CurrentSchedulerOwnerDueError::Ownership)?;
        let registration = dispatch.registration();
        // the startup queue already consumed this occurrence before the sink is invoked
        sink.dispatch(CurrentSchedulerOwnerInvocation::startup(
            self.ticket,
            dispatch,
        ))
        .map_err(CurrentSchedulerOwnerDueError::Sink)?;
        Ok(Some(registration))
    }

    /// Dispatch one due recurring callback after rearming its successor.
    pub fn dispatch_due_recurring<OffsetPort, Sink>(
        &mut self,
        ownership: &SchedulerOwnership,
        now_utc_ms: i64,
        offset_port: &mut OffsetPort,
        sink: &mut Sink,
    ) -> Result<
        Option<CurrentSchedulerRegistration>,
        CurrentSchedulerOwnerDueError<OffsetPort::Error, Sink::Error>,
    >
    where
        OffsetPort: SchedulerOffsetSpanPort,
        Sink: CurrentSchedulerDispatchSink,
    {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerOwnerDueError::Ownership)?;
        if !self.registration_complete() {
            return Err(CurrentSchedulerOwnerDueError::RegistrationIncomplete);
        }
        let Some(due) = self
            .recurring
            .pop_due(ownership, now_utc_ms, offset_port)
            .map_err(CurrentSchedulerOwnerDueError::Recurring)?
        else {
            return Ok(None);
        };
        self.dispatch_recurring(ownership, due, sink)
    }

    /// Recheck the exact owner immediately before exposing one consumed recurring occurrence.
    fn dispatch_recurring<SourceError, Sink: CurrentSchedulerDispatchSink>(
        &self,
        ownership: &SchedulerOwnership,
        due: DueSchedulerRegistration,
        sink: &mut Sink,
    ) -> Result<
        Option<CurrentSchedulerRegistration>,
        CurrentSchedulerOwnerDueError<SourceError, Sink::Error>,
    > {
        let fire_utc_ms = due.fire_utc_ms();
        let registration = due
            .into_registration(ownership)
            .map_err(CurrentSchedulerOwnerDueError::Ownership)?;
        sink.dispatch(CurrentSchedulerOwnerInvocation::recurring(
            self.ticket,
            registration,
            fire_utc_ms,
        ))
        .map_err(CurrentSchedulerOwnerDueError::Sink)?;
        Ok(Some(registration))
    }
}

#[cfg(test)]
#[path = "current_scheduler_owner_dispatch_tests.rs"]
mod tests;
