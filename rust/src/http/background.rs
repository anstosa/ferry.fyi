//! Drain-aware admission for local work; cancel timers and jobs at their owner.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

#[derive(Default, Debug)]
struct State {
    closed: bool,
    active: usize,
    waiter: Option<Waker>,
}

#[derive(Default, Debug)]
pub struct BackgroundAdmission {
    state: Arc<Mutex<State>>,
}

#[derive(Clone, Debug)]
pub struct BackgroundGate {
    state: Arc<Mutex<State>>,
}

#[derive(Debug)]
pub struct BackgroundPermit {
    state: Arc<Mutex<State>>,
}

#[derive(Debug)]
pub struct BackgroundWait<'a>(&'a mut BackgroundAdmission);

impl BackgroundAdmission {
    /// Share admission without sharing authority to close or await the registry.
    pub fn gate(&self) -> BackgroundGate {
        BackgroundGate {
            state: Arc::clone(&self.state),
        }
    }

    /// Stop admission before the owner cancels its timers and scheduled jobs.
    pub fn stop_admission(&self) {
        self.state.lock().unwrap().closed = true;
    }

    /// Allow one drain waiter; the caller races this against the shared drain deadline.
    pub fn drained(&mut self) -> Option<BackgroundWait<'_>> {
        // a caller cannot report drain before the admission gate has closed
        if !self.state.lock().unwrap().closed {
            return None;
        }
        Some(BackgroundWait(self))
    }
}

impl BackgroundGate {
    /// Admit before invoking a task factory and retain the permit until it settles.
    #[must_use]
    pub fn admit(&self) -> Option<BackgroundPermit> {
        let mut state = self.state.lock().unwrap();
        // serialize the first drain signal with admission
        if state.closed {
            return None;
        }
        state.active = state.active.checked_add(1)?;
        Some(BackgroundPermit {
            state: Arc::clone(&self.state),
        })
    }
}

impl BackgroundPermit {
    /// Observe cooperative cancellation without pretending an effect was aborted.
    pub fn cancellation_requested(&self) -> bool {
        self.state.lock().unwrap().closed
    }
}

impl Drop for BackgroundPermit {
    // retire each permit exactly once on completion, error or unwinding
    fn drop(&mut self) {
        let waiter = {
            let mut state = self.state.lock().unwrap();
            state.active -= 1;
            // only the final task needs to wake the waiter
            if state.active == 0 {
                state.waiter.take()
            } else {
                None
            }
        };
        // never invoke an executor waker while holding the accounting lock
        if let Some(waiter) = waiter {
            waiter.wake();
        }
    }
}

impl Future for BackgroundWait<'_> {
    type Output = ();

    // publish a waker under the same lock that retires the final task
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let waker = context.waker().clone();
        let previous = {
            let mut state = self.0.state.lock().unwrap();
            // caller may first poll after all work already settled
            if state.active == 0 {
                return Poll::Ready(());
            }
            state.waiter.replace(waker)
        };
        drop(previous);
        Poll::Pending
    }
}

impl Drop for BackgroundWait<'_> {
    // releasing a timed-out waiter neither aborts nor retires active permits
    fn drop(&mut self) {
        let waiter = self.0.state.lock().unwrap().waiter.take();
        drop(waiter);
    }
}
