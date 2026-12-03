//! Preserve the public schedule request race without owning a timer or executor.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
    task::{Context, Poll, Waker},
};

/// Match the current public schedule request wait before returning `refreshing`.
pub const PUBLIC_FORECAST_WAIT_MILLIS: u64 = 800;

/// Identify the first notification observed by one public schedule request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicForecastWaitOutcome {
    Finished,
    TimedOut,
}

/// Retain one request-local race result and its currently registered task.
#[derive(Default)]
struct PublicForecastObservation {
    outcome: Option<PublicForecastWaitOutcome>,
    waker: Option<Waker>,
}

/// Retain completion and only the observers still waiting on this worker.
#[derive(Default)]
struct PublicForecastSignalState {
    finished: bool,
    next_observer_id: u64,
    observers: BTreeMap<u64, Weak<RefCell<PublicForecastObservation>>>,
}

/// Observe one shared refresh without acquiring its completion authority.
#[derive(Clone)]
pub struct PublicForecastSignal {
    state: Rc<RefCell<PublicForecastSignalState>>,
}

/// Own the one authority to notify observers that this refresh finished.
pub struct PublicForecastNotifier {
    state: Rc<RefCell<PublicForecastSignalState>>,
}

impl PublicForecastSignal {
    /// Create an observed signal and its separate worker-owner notifier.
    pub fn channel() -> (Self, PublicForecastNotifier) {
        let state = Rc::new(RefCell::new(PublicForecastSignalState::default()));
        (
            Self {
                state: Rc::clone(&state),
            },
            PublicForecastNotifier { state },
        )
    }

    /// Register one independent request race against this worker's completion.
    pub fn observe(&self) -> (PublicForecastWaiter, PublicForecastTimeout) {
        let observation = Rc::new(RefCell::new(PublicForecastObservation::default()));
        let observer_id = {
            let mut state = self.state.borrow_mut();
            // late observers inherit the durable worker completion notification
            if state.finished {
                observation.borrow_mut().outcome = Some(PublicForecastWaitOutcome::Finished);
                None
            } else {
                let observer_id = state.next_observer_id;
                state.next_observer_id = state
                    .next_observer_id
                    .checked_add(1)
                    .expect("public forecast observer id exhausted");
                state
                    .observers
                    .insert(observer_id, Rc::downgrade(&observation));
                Some(observer_id)
            }
        };
        (
            PublicForecastWaiter {
                observer_id,
                observation: Rc::clone(&observation),
                signal: Rc::downgrade(&self.state),
            },
            PublicForecastTimeout {
                observation: Rc::downgrade(&observation),
            },
        )
    }
}

impl PublicForecastNotifier {
    /// Record worker completion once and notify every request that is still observing it.
    pub fn mark_finished(&self) {
        let observers = {
            let mut state = self.state.borrow_mut();
            // repeated worker callbacks cannot replace an earlier notification
            if state.finished {
                return;
            }
            state.finished = true;
            std::mem::take(&mut state.observers)
        };
        let mut wakers = Vec::with_capacity(observers.len());
        // settle each live request before invoking any potentially re-entrant executor wake
        for observation in observers.into_values() {
            // dropped request futures leave only dead weak registrations
            if let Some(observation) = observation.upgrade() {
                let mut observation = observation.borrow_mut();
                // the timer callback wins when it was the first notification
                if observation.outcome.is_none() {
                    observation.outcome = Some(PublicForecastWaitOutcome::Finished);
                    wakers.extend(observation.waker.take());
                }
            }
        }
        // no signal or observation borrow remains while task code may be scheduled
        for waker in wakers {
            waker.wake();
        }
    }
}

/// Resolve one public request with whichever notification arrived first.
pub struct PublicForecastWaiter {
    observer_id: Option<u64>,
    observation: Rc<RefCell<PublicForecastObservation>>,
    signal: Weak<RefCell<PublicForecastSignalState>>,
}

impl Future for PublicForecastWaiter {
    type Output = PublicForecastWaitOutcome;

    /// Return the retained first notification or register the current task once.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut observation = self.observation.borrow_mut();
        // a selected outcome remains stable even when polling was delayed
        if let Some(outcome) = observation.outcome {
            return Poll::Ready(outcome);
        }
        // retain only a materially different task registration
        match observation.waker.as_ref() {
            Some(waker) if waker.will_wake(context.waker()) => {}
            _ => observation.waker = Some(context.waker().clone()),
        }
        Poll::Pending
    }
}

impl Drop for PublicForecastWaiter {
    /// Unregister this request and release its possibly stale task waker.
    fn drop(&mut self) {
        self.observation.borrow_mut().waker = None;
        let Some(observer_id) = self.observer_id.take() else {
            return;
        };
        // the worker may already have completed and released its observer registry
        if let Some(signal) = self.signal.upgrade() {
            signal.borrow_mut().observers.remove(&observer_id);
        }
    }
}

/// Deliver one external 800ms timer callback to its request only.
pub struct PublicForecastTimeout {
    observation: Weak<RefCell<PublicForecastObservation>>,
}

impl PublicForecastTimeout {
    /// Record elapsed time without cancelling or settling the shared worker.
    pub fn report_elapsed(self) {
        let Some(observation) = self.observation.upgrade() else {
            return;
        };
        let waker = {
            let mut observation = observation.borrow_mut();
            // worker completion remains authoritative when it arrived first
            if observation.outcome.is_some() {
                return;
            }
            observation.outcome = Some(PublicForecastWaitOutcome::TimedOut);
            observation.waker.take()
        };
        // request task code cannot observe an active RefCell borrow
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(test)]
#[path = "forecast_public_wait_tests.rs"]
mod tests;
