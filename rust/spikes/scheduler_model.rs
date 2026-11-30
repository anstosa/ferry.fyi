//! Compose the offline calendar search with one elapsed dispatch queue.

#[path = "scheduler_calendar_span.rs"]
mod calendar;
#[path = "scheduler_slots.rs"]
mod queue;

pub use calendar::{Hold as CalendarHold, OffsetWindow, Rule};
pub use queue::{ClockSample, Hold as QueueHold, Slot};

/// Keep process-local rules distinct from rules with an explicit Pacific zone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Zone {
    Process,
    Pacific,
}

/// Two rules may target the same operation without being the same registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Registration {
    pub rule: Rule,
    pub zone: Zone,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Calendar {
        registration: usize,
        cause: CalendarHold,
    },
    Queue(QueueHold),
    Interrupted,
}

/// This model returns ordered evidence only; the caller cannot run jobs through it.
/// Bind both zones and their database for the lifetime of the model.
pub struct SchedulerModel<'a, Z> {
    registrations: &'a [Registration],
    queue: queue::DispatchQueue,
    held: Option<Hold>,
    offset_at: Z,
}

impl<'a, Z: FnMut(Zone, i64) -> Option<OffsetWindow>> SchedulerModel<'a, Z> {
    // compute the first strictly future occurrence for each fresh registration
    pub fn new(
        registrations: &'a [Registration],
        now: ClockSample,
        offset_at: Z,
    ) -> Result<Self, Hold> {
        let mut model = Self {
            registrations,
            queue: queue::DispatchQueue::new(),
            held: None,
            offset_at,
        };
        // preserve insertion order from the corresponding source profile
        for index in 0..registrations.len() {
            model.add_successor(index, now.wall_ms, now)?;
        }
        Ok(model)
    }

    // expose no future alarm after any failed scheduling proof
    pub fn alarm(&self) -> Result<Option<u64>, Hold> {
        match self.held {
            Some(reason) => Err(reason),
            None => Ok(self.queue.alarm()),
        }
    }

    /// Return one occurrence only after its exact scheduled successor is queued.
    /// This is not provider admission, permission to catch up after restart, or a lease.
    pub fn poll(&mut self, now: ClockSample) -> Result<Option<Slot>, Hold> {
        // an incomplete recurrence never turns into continued dispatch
        if let Some(reason) = self.held {
            return Err(reason);
        }
        // a resolver unwind after popping the head must not resume dispatch
        self.held = Some(Hold::Interrupted);
        let response = self.advance(now);
        self.held = response.as_ref().err().copied();
        response
    }

    // reschedule against the slot's wall timestamp rather than the observed time
    fn advance(&mut self, now: ClockSample) -> Result<Option<Slot>, Hold> {
        let picked = self.queue.poll(now).map_err(Hold::Queue)?;
        // one elapsed wake can select at most one occurrence
        if let Some(slot) = picked {
            self.add_successor(slot.registration, slot.wall_ms, now)?;
        }
        Ok(picked)
    }

    // resolve calendar placement for this registration only
    fn add_successor(
        &mut self,
        registration: usize,
        after_ms: i64,
        now: ClockSample,
    ) -> Result<(), Hold> {
        let entry = self.registrations[registration];
        let wall_ms = entry
            .rule
            .next_after(after_ms, |cursor| (self.offset_at)(entry.zone, cursor))
            .map_err(|cause| Hold::Calendar {
                registration,
                cause,
            })?;
        self.queue
            .enqueue(
                now,
                Slot {
                    registration,
                    wall_ms,
                },
            )
            .map_err(Hold::Queue)
    }
}

#[cfg(test)]
#[path = "scheduler_model_tests.rs"]
mod tests;
