//! Offline dispatch ordering for externally supplied calendar occurrences.

/// Bounds the source-only model above the current direct scheduler declarations.
const SLOT_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClockSample {
    pub wall_ms: i64,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slot {
    /// One registration, not the shared operation or downstream provider identity.
    pub registration: usize,
    pub wall_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Full,
    AlreadyPending,
    NonMonotonicSample,
    ElapsedOverflow,
}

/// One earliest wake, independent of wall-clock changes between timer operations.
/// This does not compute civil recurrences or acquire authority to run a job.
pub struct DispatchQueue {
    // latest deadline first; the newest equal deadline is closest to the end
    pending: Vec<Slot>,
    alarm: Option<u64>,
    last_elapsed: u64,
}

impl DispatchQueue {
    // reserve the bounded queue once rather than growing it at dispatch
    pub fn new() -> Self {
        Self {
            pending: Vec::with_capacity(SLOT_LIMIT),
            alarm: None,
            last_elapsed: 0,
        }
    }

    // expose the elapsed timer deadline without coupling it to civil recurrence
    pub fn alarm(&self) -> Option<u64> {
        self.alarm
    }

    /// Insert one calendar occurrence. On a tie the newer insertion comes first.
    pub fn enqueue(&mut self, now: ClockSample, slot: Slot) -> Result<(), Hold> {
        self.check_sample(now)?;
        // each registration contributes at most one next occurrence
        if self
            .pending
            .iter()
            .any(|old| old.registration == slot.registration)
        {
            return Err(Hold::AlreadyPending);
        }
        // do not let the model grow its allocation under a queue error
        if self.pending.len() == SLOT_LIMIT {
            return Err(Hold::Full);
        }
        let index = self
            .pending
            .partition_point(|old| old.wall_ms >= slot.wall_ms);
        // only a changed head replaces the armed timer
        if index == self.pending.len() {
            self.alarm = Some(deadline(now, slot.wall_ms)?);
        }
        self.pending.insert(index, slot);
        self.last_elapsed = now.elapsed_ms;
        Ok(())
    }

    /// Pop one due occurrence once the elapsed timer wakes and wall time agrees.
    /// The caller may enqueue the next occurrence relative to this scheduled slot.
    pub fn poll(&mut self, now: ClockSample) -> Result<Option<Slot>, Hold> {
        self.check_sample(now)?;
        // a forward wall jump alone does not wake the elapsed timer
        if self.alarm.is_none_or(|alarm| now.elapsed_ms < alarm) {
            self.last_elapsed = now.elapsed_ms;
            return Ok(None);
        }
        let next = *self.pending.last().expect("armed queue has a pending slot");
        // a backward wall jump rearms rather than dispatching early
        if now.wall_ms < next.wall_ms {
            self.alarm = Some(deadline(now, next.wall_ms)?);
            self.last_elapsed = now.elapsed_ms;
            return Ok(None);
        }
        self.alarm = self
            .pending
            .iter()
            .rev()
            .nth(1)
            .map(|slot| deadline(now, slot.wall_ms))
            .transpose()?;
        let fired = self.pending.pop();
        self.last_elapsed = now.elapsed_ms;
        Ok(fired)
    }

    // keep elapsed monotonic even when the wall clock moves in either direction
    fn check_sample(&self, now: ClockSample) -> Result<(), Hold> {
        // refuse a reordered sample without changing the pending entries
        if now.elapsed_ms < self.last_elapsed {
            return Err(Hold::NonMonotonicSample);
        }
        Ok(())
    }
}

impl Default for DispatchQueue {
    // start with no persisted backlog or elapsed timer
    fn default() -> Self {
        Self::new()
    }
}

// model the installed scheduler's one-millisecond floor for due work
fn deadline(now: ClockSample, scheduled: i64) -> Result<u64, Hold> {
    let delay = match scheduled.cmp(&now.wall_ms) {
        std::cmp::Ordering::Greater => scheduled.abs_diff(now.wall_ms),
        _ => 1,
    };
    now.elapsed_ms
        .checked_add(delay)
        .ok_or(Hold::ElapsedOverflow)
}

#[cfg(test)]
#[path = "scheduler_slots_tests.rs"]
mod tests;
