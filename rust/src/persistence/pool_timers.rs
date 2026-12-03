//! Deterministic timer reducer for the isolated Sequelize pool policy.
//!
//! The reducer owns no background thread or wall clock. An adapter advances its
//! monotonic time, executes one ready callback at a time, and applies callback
//! results back to the pool and timer reducers.

use std::collections::{BTreeMap, HashMap, VecDeque};

use super::pool_policy::{AcquireRequestId, AcquireTimerEffect};

/// Installed sequelize-pool idle eviction cadence after Sequelize defaults.
pub const IDLE_REAP_INTERVAL_MS: u64 = 1_000;
/// Exact installed Deferred timeout configured by the Ferry pool.
pub const ACQUIRE_TIMEOUT_MS: u64 = 60_000;

/// Opaque identity preserving FIFO order between next-turn callbacks.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct NextTurnId(pub u64);

/// The only next-turn pool action currently emitted by create failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NextTurnCommand {
    pub id: NextTurnId,
}

/// One adapter wake requirement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NextWake {
    Immediate,
    AtMillis(u64),
}

/// Exact acquire timer transition without stale cancellation side effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquireTimerTransition {
    Scheduled { due_at_ms: u64 },
    AlreadyScheduled,
    Cancelled,
    NotScheduled,
}

/// Idle reap scheduling transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdleReapTransition {
    Armed { due_at_ms: u64 },
    AlreadyArmed { due_at_ms: u64 },
    Cancelled,
    NotArmed,
    Stopped,
}

/// One callback ready for serialized adapter execution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoolTimerCallback {
    NextTurn(NextTurnCommand),
    AcquireExpired(AcquireRequestId),
    IdleReap,
}

/// Sanitized deterministic scheduling failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoolTimerError {
    ClockOverflow,
    ClockWentBackward,
    ReusedAcquireIdentity,
    SequenceExhausted,
    UnexpectedAcquireDelay,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ScheduledTimer {
    Acquire(AcquireRequestId),
    IdleReap,
}

type TimerKey = (u64, u64);

/// Fake-clock scheduler preserving Node timer and nextTick ordering.
#[derive(Debug)]
pub struct PoolTimerReducer {
    now_ms: u64,
    next_sequence: u64,
    timers: BTreeMap<TimerKey, ScheduledTimer>,
    acquire_timers: HashMap<AcquireRequestId, TimerKey>,
    acquire_watermark: Option<AcquireRequestId>,
    idle_reap: Option<TimerKey>,
    next_turn: VecDeque<NextTurnCommand>,
}

impl PoolTimerReducer {
    /// Starts one deterministic scheduler at an adapter-supplied monotonic time.
    pub fn new(now_ms: u64) -> Self {
        Self {
            now_ms,
            next_sequence: 0,
            timers: BTreeMap::new(),
            acquire_timers: HashMap::new(),
            acquire_watermark: None,
            idle_reap: None,
            next_turn: VecDeque::new(),
        }
    }

    /// Returns the current monotonic fake-clock value.
    pub const fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// Counts only currently live acquire timers.
    pub fn active_acquire_timers(&self) -> usize {
        self.acquire_timers.len()
    }

    /// Counts all live timer entries without retaining settled identities.
    pub fn scheduled_timers(&self) -> usize {
        self.timers.len()
    }

    /// Returns the one-value boundary preventing stale identity reuse.
    pub const fn acquire_watermark(&self) -> Option<AcquireRequestId> {
        self.acquire_watermark
    }

    /// Advances time without executing callbacks or permitting clock reversal.
    pub fn advance_to(&mut self, now_ms: u64) -> Result<(), PoolTimerError> {
        // monotonic adapters cannot replay already-observed time
        if now_ms < self.now_ms {
            return Err(PoolTimerError::ClockWentBackward);
        }
        self.now_ms = now_ms;
        Ok(())
    }

    /// Applies one exact acquire Schedule or Cancel effect from PoolState.
    pub fn apply_acquire_effect(
        &mut self,
        effect: AcquireTimerEffect,
    ) -> Result<AcquireTimerTransition, PoolTimerError> {
        match effect {
            AcquireTimerEffect::ScheduleAfter { request, delay_ms } => {
                // the canonical pool admits no alternate acquire timeout
                if delay_ms != ACQUIRE_TIMEOUT_MS {
                    return Err(PoolTimerError::UnexpectedAcquireDelay);
                }
                self.schedule_acquire(request)
            }
            AcquireTimerEffect::Cancel { request } => Ok(self.cancel_acquire(request)),
        }
    }

    /// Enqueues one process.nextTick-equivalent callback without a queue cap.
    pub fn enqueue_next_turn(&mut self, command: NextTurnCommand) {
        self.next_turn.push_back(command);
    }

    /// Arms the single installed one-second idle reap timer.
    pub fn arm_idle_reap(&mut self) -> Result<IdleReapTransition, PoolTimerError> {
        // sequelize-pool keeps at most one outstanding reap timer
        if let Some((due_at_ms, _)) = self.idle_reap {
            return Ok(IdleReapTransition::AlreadyArmed { due_at_ms });
        }
        let due_at_ms = self
            .now_ms
            .checked_add(IDLE_REAP_INTERVAL_MS)
            .ok_or(PoolTimerError::ClockOverflow)?;
        let key = self.reserve_key(due_at_ms)?;
        self.timers.insert(key, ScheduledTimer::IdleReap);
        self.idle_reap = Some(key);
        Ok(IdleReapTransition::Armed { due_at_ms })
    }

    /// Re-arms after an idle callback only while available resources remain.
    pub fn complete_idle_reap(
        &mut self,
        available_after_reap: usize,
    ) -> Result<IdleReapTransition, PoolTimerError> {
        // an empty available list stops the reap loop
        if available_after_reap == 0 {
            return Ok(IdleReapTransition::Stopped);
        }
        self.arm_idle_reap()
    }

    /// Cancels the live reap timer during destroy-all shutdown.
    pub fn cancel_idle_reap(&mut self) -> IdleReapTransition {
        // duplicate shutdown cancellation has no stale timer effect
        let Some(key) = self.idle_reap.take() else {
            return IdleReapTransition::NotArmed;
        };
        self.timers.remove(&key);
        IdleReapTransition::Cancelled
    }

    /// Returns the earliest required wake, prioritizing nextTurn work.
    pub fn next_wake(&self) -> Option<NextWake> {
        // Node drains process.nextTick before entering an elapsed timer callback
        if !self.next_turn.is_empty() {
            return Some(NextWake::Immediate);
        }
        self.timers
            .first_key_value()
            .map(|((due_at_ms, _), _)| NextWake::AtMillis(*due_at_ms))
    }

    /// Pops one callback so newly queued nextTurn work can preempt later timers.
    pub fn pop_ready(&mut self) -> Option<PoolTimerCallback> {
        // all queued nextTurn callbacks execute FIFO before timer-phase work
        if let Some(command) = self.next_turn.pop_front() {
            return Some(PoolTimerCallback::NextTurn(command));
        }
        let (&key, _) = self.timers.first_key_value()?;
        // future timers remain owned until the adapter advances to their deadline
        if key.0 > self.now_ms {
            return None;
        }
        let timer = self.timers.remove(&key)?;
        match timer {
            ScheduledTimer::Acquire(request) => {
                self.acquire_timers.remove(&request);
                Some(PoolTimerCallback::AcquireExpired(request))
            }
            ScheduledTimer::IdleReap => {
                self.idle_reap = None;
                Some(PoolTimerCallback::IdleReap)
            }
        }
    }

    /// Schedules one globally unique Deferred identity at the exact timeout.
    fn schedule_acquire(
        &mut self,
        request: AcquireRequestId,
    ) -> Result<AcquireTimerTransition, PoolTimerError> {
        // duplicate registration on the same live Deferred is a no-op
        if self.acquire_timers.contains_key(&request) {
            return Ok(AcquireTimerTransition::AlreadyScheduled);
        }
        // monotonic Deferred surrogates at or below the watermark are settled or stale
        if self
            .acquire_watermark
            .is_some_and(|watermark| request.0 <= watermark.0)
        {
            return Err(PoolTimerError::ReusedAcquireIdentity);
        }
        let due_at_ms = self
            .now_ms
            .checked_add(ACQUIRE_TIMEOUT_MS)
            .ok_or(PoolTimerError::ClockOverflow)?;
        let key = self.reserve_key(due_at_ms)?;
        self.timers.insert(key, ScheduledTimer::Acquire(request));
        self.acquire_timers.insert(request, key);
        self.acquire_watermark = Some(request);
        Ok(AcquireTimerTransition::Scheduled { due_at_ms })
    }

    /// Cancels only the currently live timer for one unique Deferred identity.
    fn cancel_acquire(&mut self, request: AcquireRequestId) -> AcquireTimerTransition {
        // stale and duplicate cancellation cannot remove a different timer
        let Some(key) = self.acquire_timers.remove(&request) else {
            return AcquireTimerTransition::NotScheduled;
        };
        self.timers.remove(&key);
        AcquireTimerTransition::Cancelled
    }

    /// Allocates one FIFO tiebreak sequence without partially scheduling.
    fn reserve_key(&mut self, due_at_ms: u64) -> Result<TimerKey, PoolTimerError> {
        let next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or(PoolTimerError::SequenceExhausted)?;
        let key = (due_at_ms, self.next_sequence);
        self.next_sequence = next_sequence;
        Ok(key)
    }
}
