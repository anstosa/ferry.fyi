//! Share one readiness probe settlement without sharing query or timer ownership.

use super::readiness::{Probe, ReadinessPoll, WebReadiness};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
    time::Instant,
};

type Waiters = HashMap<u64, Waker>;

#[derive(Default)]
struct Settlement {
    ready: Option<bool>,
    next_waiter: u64,
    waiters: Waiters,
}

struct Flight {
    probe: Probe,
    settlement: Arc<Mutex<Settlement>>,
}

impl Flight {
    /// Bind query and timer callbacks to this exact flight instance.
    fn effect(&self) -> ReadinessEffect {
        ReadinessEffect {
            probe: self.probe,
            settlement: Arc::clone(&self.settlement),
        }
    }

    /// Refuse a token from another service even if its numeric id matches.
    fn accepts(&self, effect: &ReadinessEffect) -> bool {
        self.probe == effect.probe && Arc::ptr_eq(&self.settlement, &effect.settlement)
    }

    /// Give another HTTP request a waiter without granting probe authority.
    fn wait(&self) -> ReadinessWait {
        ReadinessWait {
            settlement: Arc::clone(&self.settlement),
            registration: None,
        }
    }

    /// Commit the one outcome while retaining wakers for unlocked notification.
    fn settle(self, ready: bool) -> Waiters {
        let mut state = self.settlement.lock().unwrap();
        state.ready = Some(ready);
        std::mem::take(&mut state.waiters)
    }
}

struct CoordinatorState {
    readiness: WebReadiness,
    current: Option<Flight>,
}

/// The web control surface owns readiness independently of scheduler admission.
pub struct ReadinessCoordinator {
    state: Mutex<CoordinatorState>,
}

/// Only an initiating request asks its adapter to start the database read and timer.
pub enum ReadinessRequest {
    Resolved(bool),
    Initiate {
        effect: ReadinessEffect,
        wait: ReadinessWait,
    },
    Join(ReadinessWait),
}

/// Only the initiating controller can create a token for its exact pending flight.
#[derive(Clone)]
pub struct ReadinessEffect {
    probe: Probe,
    settlement: Arc<Mutex<Settlement>>,
}

impl ReadinessEffect {
    /// Give the adapter one absolute deadline for its independent timer.
    pub const fn deadline(&self) -> Instant {
        self.probe.deadline
    }
}

/// Await a shared outcome without carrying power to cancel the query or timer.
pub struct ReadinessWait {
    settlement: Arc<Mutex<Settlement>>,
    registration: Option<u64>,
}

impl ReadinessCoordinator {
    /// Start with web readiness unavailable and no outstanding effects.
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(CoordinatorState {
                readiness: WebReadiness::new(),
                current: None,
            }),
        }
    }

    /// Enable database probes after web initialization.
    pub fn mark_initialized(&self) {
        self.state.lock().unwrap().readiness.mark_initialized();
    }

    /// Refuse new probes and let already waiting requests settle false.
    pub fn mark_draining(&self) {
        // the existing query and absolute deadline are not cancelled by draining
        self.state.lock().unwrap().readiness.mark_draining();
    }

    /// Resolve from cache or hand one caller the exact independent probe ticket.
    pub fn request(&self, now: Instant) -> ReadinessRequest {
        let (result, notify) = {
            let mut state = self.state.lock().unwrap();
            match state.readiness.poll(now) {
                ReadinessPoll::Ready(ready) => {
                    // a request observing expiry also releases older waiters
                    let notify = if state
                        .current
                        .as_ref()
                        .is_some_and(|flight| now >= flight.probe.deadline)
                    {
                        Some(take_outcome(&mut state, false))
                    } else {
                        None
                    };
                    (ReadinessRequest::Resolved(ready), notify)
                }
                ReadinessPoll::StartProbe(probe) => {
                    debug_assert!(state.current.is_none());
                    let flight = Flight {
                        probe,
                        settlement: Arc::new(Mutex::new(Settlement::default())),
                    };
                    let wait = flight.wait();
                    let effect = flight.effect();
                    state.current = Some(flight);
                    (ReadinessRequest::Initiate { effect, wait }, None)
                }
                ReadinessPoll::WaitForProbe(probe) => {
                    let flight = state
                        .current
                        .as_ref()
                        .expect("coordinator owns the pending probe");
                    debug_assert_eq!(flight.probe, probe);
                    (ReadinessRequest::Join(flight.wait()), None)
                }
            }
        };
        // cached responses don't allocate or initialize a wake registry
        if let Some(notify) = notify {
            wake(notify);
        }
        result
    }

    /// Publish completion for the exact query, including a typed failure.
    pub fn finish_probe(&self, effect: &ReadinessEffect, ok: bool, now: Instant) -> bool {
        let notify = {
            let mut state = self.state.lock().unwrap();
            // a callback for an old completed or expired generation has no effect
            if !state
                .current
                .as_ref()
                .is_some_and(|flight| flight.accepts(effect))
            {
                return false;
            }
            let ready = state.readiness.finish_probe(effect.probe.id, ok, now);
            take_outcome(&mut state, ready)
        };
        wake(notify);
        true
    }

    /// Publish expiry without depending on another request or a query result.
    pub fn expire_probe(&self, effect: &ReadinessEffect, now: Instant) -> bool {
        let notify = {
            let mut state = self.state.lock().unwrap();
            // only the exact pending probe can expire, at or after its deadline
            if !state
                .current
                .as_ref()
                .is_some_and(|flight| flight.accepts(effect) && now >= flight.probe.deadline)
            {
                return false;
            }
            state.readiness.expire_probe(effect.probe.id, now);
            take_outcome(&mut state, false)
        };
        wake(notify);
        true
    }
}

impl Default for ReadinessCoordinator {
    /// Start with the normal uninitialized readiness state.
    fn default() -> Self {
        Self::new()
    }
}

/// Commit the shared response before releasing the current probe slot.
fn take_outcome(state: &mut CoordinatorState, ready: bool) -> Waiters {
    state
        .current
        .take()
        .expect("exact current probe was checked")
        .settle(ready)
}

/// Notify callers only after both state locks have been released.
fn wake(waiters: Waiters) {
    // each still registered response receives at most one completion wake
    for waiter in waiters.into_values() {
        waiter.wake();
    }
}

impl Future for ReadinessWait {
    type Output = bool;

    /// Return the outcome or register exactly one waker for this response.
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let waker = cx.waker().clone();
        let mut state = this.settlement.lock().unwrap();
        // any prior settlement is authoritative, even if this response first polls late
        if let Some(ready) = state.ready {
            return Poll::Ready(ready);
        }
        let id = match this.registration {
            Some(id) => id,
            None => {
                let Some(next) = state.next_waiter.checked_add(1) else {
                    // a waiter id is never reused while this generation remains pending
                    return Poll::Ready(false);
                };
                state.next_waiter = next;
                this.registration = Some(next);
                next
            }
        };
        let previous = state.waiters.insert(id, waker);
        drop(state);
        drop(previous);
        Poll::Pending
    }
}

impl Drop for ReadinessWait {
    /// Remove disconnected wakers without changing the shared probe lifetime.
    fn drop(&mut self) {
        let previous = self
            .registration
            .and_then(|id| self.settlement.lock().unwrap().waiters.remove(&id));
        drop(previous);
    }
}

#[cfg(test)]
#[path = "coordinated_readiness_tests.rs"]
mod tests;
