//! Owner-fenced recurring deadlines without a timer, task runner, or provider wiring.

extern crate alloc;

use alloc::{collections::BinaryHeap, vec::Vec};
use core::cmp::Reverse;

use super::{
    current_scheduler_clock::{
        CurrentSchedulerClockError, JAVASCRIPT_DATE_LIMIT_MS, SchedulerOffsetSpanPort,
        next_scheduled_invocation, next_scheduled_invocation_in_window,
    },
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig, RegistrationTiming,
        SchedulerProcessRole, current_scheduler_registrations,
    },
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
};

/// A clock or owner failure is observable and never consumes the current deadline.
#[derive(Debug, Eq, PartialEq)]
pub enum CurrentSchedulerQueueError<E> {
    Ownership(AdmissionError),
    Clock {
        registration: &'static str,
        error: CurrentSchedulerClockError<E>,
    },
    InsertionSequenceExhausted,
    InvalidHorizonExtension,
}

/// Keep the same deadline order as node-schedule, including ties between successors.
type Deadline = (Reverse<i64>, u64, usize);

/// Hold at most one deadline per recurring registration in an explicitly proven window.
pub struct CurrentSchedulerQueue {
    ticket: AdmissionTicket,
    registrations: Vec<CurrentSchedulerRegistration>,
    deadlines: BinaryHeap<Deadline>,
    pending_sequences: Vec<Option<u64>>,
    sequence: u64,
    horizon_end_utc_ms: i64,
}

/// One dequeued deadline; check its original owner again at the actual effect boundary.
#[derive(Debug)]
pub struct DueSchedulerRegistration {
    ticket: AdmissionTicket,
    registration: CurrentSchedulerRegistration,
    fire_utc_ms: i64,
}

impl DueSchedulerRegistration {
    /// Return the scheduled fire date, not the time at which the timer was serviced.
    pub const fn fire_utc_ms(&self) -> i64 {
        self.fire_utc_ms
    }

    /// Consume the invocation at the effect boundary under the authoritative ownership guard.
    pub fn into_registration(
        self,
        ownership: &SchedulerOwnership,
    ) -> Result<CurrentSchedulerRegistration, AdmissionError> {
        ownership.validate(self.ticket)?;
        Ok(self.registration)
    }
}

impl CurrentSchedulerQueue {
    /// Prepare current owner recurring jobs from one cutoff without executing or arming anything.
    pub fn prepare<P: SchedulerOffsetSpanPort>(
        ownership: &SchedulerOwnership,
        google: GoogleMonitoringRegistrationConfig<'_>,
        cutoff_utc_ms: i64,
        horizon_end_utc_ms: i64,
        offset_port: &mut P,
    ) -> Result<Self, CurrentSchedulerQueueError<P::Error>> {
        let ticket = ownership
            .admit()
            .map_err(CurrentSchedulerQueueError::Ownership)?;
        Self::prepare_registrations(
            ticket,
            current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, google),
            cutoff_utc_ms,
            horizon_end_utc_ms,
            offset_port,
        )
    }

    /// Retain source insertion order and prepare only the recurring subset.
    fn prepare_registrations<P: SchedulerOffsetSpanPort>(
        ticket: AdmissionTicket,
        mut registrations: Vec<CurrentSchedulerRegistration>,
        cutoff_utc_ms: i64,
        horizon_end_utc_ms: i64,
        offset_port: &mut P,
    ) -> Result<Self, CurrentSchedulerQueueError<P::Error>> {
        registrations.retain(|record| matches!(record.timing, RegistrationTiming::Scheduled(_)));
        let mut queue = Self::empty(ticket, horizon_end_utc_ms, registrations.len());
        // register against one explicit bounded horizon in exact source order
        for registration in registrations {
            queue.register_one(registration, cutoff_utc_ms, offset_port)?;
        }
        Ok(queue)
    }

    /// Construct an inert recurring queue for incremental source-order registration.
    pub(super) fn empty(ticket: AdmissionTicket, horizon_end_utc_ms: i64, capacity: usize) -> Self {
        Self {
            ticket,
            deadlines: BinaryHeap::with_capacity(capacity),
            pending_sequences: Vec::with_capacity(capacity),
            registrations: Vec::with_capacity(capacity),
            sequence: 0,
            horizon_end_utc_ms,
        }
    }

    /// Register one recurring record atomically after proving its first bounded deadline.
    pub(super) fn register_one<P: SchedulerOffsetSpanPort>(
        &mut self,
        registration: CurrentSchedulerRegistration,
        cutoff_utc_ms: i64,
        offset_port: &mut P,
    ) -> Result<(), CurrentSchedulerQueueError<P::Error>> {
        // preserve the installed scheduler's most-recent insertion first on equal deadlines
        let sequence = self
            .sequence
            .checked_add(1)
            .ok_or(CurrentSchedulerQueueError::InsertionSequenceExhausted)?;
        let due_utc_ms = next_in_window(
            registration,
            cutoff_utc_ms,
            self.horizon_end_utc_ms,
            offset_port,
        )?;
        // publish no source slot until every fallible calculation has succeeded
        let index = self.registrations.len();
        self.registrations.push(registration);
        self.pending_sequences.push(None);
        self.sequence = sequence;
        // reserve source insertion order even when the bounded window has no occurrence
        if let Some(due_utc_ms) = due_utc_ms {
            self.deadlines.push((Reverse(due_utc_ms), sequence, index));
        } else {
            self.pending_sequences[index] = Some(sequence);
        }
        Ok(())
    }

    /// Return the exclusive search bound, not a claim of global timezone evidence.
    pub const fn horizon_end_utc_ms(&self) -> i64 {
        self.horizon_end_utc_ms
    }

    /// Return the next certified deadline only for the same active owner.
    pub fn next_deadline(
        &self,
        ownership: &SchedulerOwnership,
    ) -> Result<Option<i64>, AdmissionError> {
        ownership.validate(self.ticket)?;
        Ok(self.deadlines.peek().map(|&(Reverse(date), _, _)| date))
    }

    /// Extend the exclusive search bound and certify only still-pending successors.
    pub fn extend_horizon<P: SchedulerOffsetSpanPort>(
        &mut self,
        ownership: &SchedulerOwnership,
        new_end_utc_ms: i64,
        offset_port: &mut P,
    ) -> Result<(), CurrentSchedulerQueueError<P::Error>> {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerQueueError::Ownership)?;
        // refuse non-growth and dates that the installed JavaScript scheduler cannot represent
        if new_end_utc_ms <= self.horizon_end_utc_ms
            || !(-JAVASCRIPT_DATE_LIMIT_MS..=JAVASCRIPT_DATE_LIMIT_MS).contains(&new_end_utc_ms)
        {
            return Err(CurrentSchedulerQueueError::InvalidHorizonExtension);
        }
        let mut resolved = Vec::new();
        // query only successors that lack a deadline in the existing exclusive search bound
        for (index, pending) in self.pending_sequences.iter().enumerate() {
            let Some(sequence) = *pending else {
                continue;
            };
            let registration = self.registrations[index];
            // gather every result before mutating queue state so a later fault is atomic
            if let Some(due_utc_ms) = next_in_extension(
                registration,
                self.horizon_end_utc_ms,
                new_end_utc_ms,
                offset_port,
            )? {
                resolved.push((Reverse(due_utc_ms), sequence, index));
            }
        }
        // commit only fully proven additions while preserving each original insertion sequence
        for deadline in resolved {
            self.pending_sequences[deadline.2] = None;
            self.deadlines.push(deadline);
        }
        self.horizon_end_utc_ms = new_end_utc_ms;
        Ok(())
    }

    /// Take one due invocation and queue its successor before returning it to the caller.
    pub fn pop_due<P: SchedulerOffsetSpanPort>(
        &mut self,
        ownership: &SchedulerOwnership,
        now_utc_ms: i64,
        offset_port: &mut P,
    ) -> Result<Option<DueSchedulerRegistration>, CurrentSchedulerQueueError<P::Error>> {
        ownership
            .validate(self.ticket)
            .map_err(CurrentSchedulerQueueError::Ownership)?;
        // an empty or future deadline never consults the timezone port
        let Some(&(Reverse(fire_utc_ms), _, index)) = self.deadlines.peek() else {
            return Ok(None);
        };
        // early polls leave the deadline and its proof intact
        if fire_utc_ms > now_utc_ms {
            return Ok(None);
        }
        let registration = self.registrations[index];
        let successor_sequence = self
            .sequence
            .checked_add(1)
            .ok_or(CurrentSchedulerQueueError::InsertionSequenceExhausted)?;
        // whole-second JavaScript dates cannot overflow i64 on this one-second addition
        let next_date = if fire_utc_ms + 1_000 < self.horizon_end_utc_ms {
            // retain overdue invocations by advancing from the prior fire date
            next_in_window(
                registration,
                fire_utc_ms,
                self.horizon_end_utc_ms,
                offset_port,
            )?
        } else {
            // no searchable whole second remains but the current deadline is still valid
            None
        };
        // a failed projection leaves the queued deadline untouched
        self.deadlines.pop();
        self.sequence = successor_sequence;
        // queue or reserve the successor before releasing the current invocation
        if let Some(date) = next_date {
            self.deadlines
                .push((Reverse(date), successor_sequence, index));
        } else {
            self.pending_sequences[index] = Some(successor_sequence);
        }
        Ok(Some(DueSchedulerRegistration {
            ticket: self.ticket,
            registration,
            fire_utc_ms,
        }))
    }
}

/// Project one pending registration only over newly added UTC evidence.
fn next_in_extension<P: SchedulerOffsetSpanPort>(
    registration: CurrentSchedulerRegistration,
    start_utc_ms: i64,
    end_utc_ms: i64,
    offset_port: &mut P,
) -> Result<Option<i64>, CurrentSchedulerQueueError<P::Error>> {
    // only scheduled records are retained by queue preparation
    let RegistrationTiming::Scheduled(cadence) = registration.timing else {
        unreachable!("only recurring registrations have deadlines");
    };
    match next_scheduled_invocation_in_window(cadence, start_utc_ms, end_utc_ms, offset_port) {
        Ok(deadline) => Ok(Some(deadline)),
        // a valid extension without a matching whole second keeps the sequence pending
        Err(CurrentSchedulerClockError::HorizonExhausted) => Ok(None),
        Err(error) => Err(CurrentSchedulerQueueError::Clock {
            registration: registration.name,
            error,
        }),
    }
}

/// Project one recurring record only within the caller's exclusive UTC horizon.
fn next_in_window<P: SchedulerOffsetSpanPort>(
    registration: CurrentSchedulerRegistration,
    cutoff_utc_ms: i64,
    horizon_end_utc_ms: i64,
    offset_port: &mut P,
) -> Result<Option<i64>, CurrentSchedulerQueueError<P::Error>> {
    // only scheduled records are admitted by preparation
    let RegistrationTiming::Scheduled(cadence) = registration.timing else {
        unreachable!("only recurring registrations have deadlines");
    };
    match next_scheduled_invocation(cadence, cutoff_utc_ms, horizon_end_utc_ms, offset_port) {
        Ok(deadline) => Ok(Some(deadline)),
        // the bounded clock proved that the requested window contains no occurrence
        Err(CurrentSchedulerClockError::HorizonExhausted) => Ok(None),
        Err(error) => Err(CurrentSchedulerQueueError::Clock {
            registration: registration.name,
            error,
        }),
    }
}

#[cfg(test)]
#[path = "current_scheduler_queue_tests.rs"]
mod tests;
