//! Detached single-flight ownership for request-triggered writes.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefreshFailure {
    Rejected,
    WorkerStopped,
}

type TerminalResult = Result<(), RefreshFailure>;
type Slot = Mutex<Option<Arc<Flight>>>;

#[derive(Default)]
struct Flight {
    state: Mutex<FlightState>,
}

#[derive(Default)]
struct FlightState {
    result: Option<TerminalResult>,
    next_id: u64,
    waiters: HashMap<u64, Waker>,
}

/// Serialize one process-local Promise-equivalent slot for a registered route.
#[derive(Default)]
pub(super) struct RefreshSlot(Arc<Slot>);

pub(super) enum FlightAdmission {
    Join(RefreshWait),
    Start {
        task: RefreshTask,
        wait: RefreshWait,
    },
}

impl RefreshSlot {
    /// Either return a fresh read or claim a worker under the same lock.
    pub(super) fn admit<T>(
        &self,
        bypass: impl FnOnce() -> Option<T>,
    ) -> Result<FlightAdmission, T> {
        let mut active = self.0.lock().expect("request refresh slot poisoned");
        // an already-fresh request does not depend on older in-flight work
        if let Some(value) = bypass() {
            return Err(value);
        }
        // stale concurrent requests observe one detached operation
        if let Some(flight) = &*active {
            return Ok(FlightAdmission::Join(RefreshWait::new(flight)));
        }
        let flight = Arc::new(Flight::default());
        *active = Some(Arc::clone(&flight));
        Ok(FlightAdmission::Start {
            wait: RefreshWait::new(&flight),
            task: RefreshTask {
                slot: Arc::clone(&self.0),
                flight: Some(flight),
            },
        })
    }
}

/// Unique authority to settle one effect independently of the request.
#[must_use = "run the detached work or hold the effect through the task guard"]
pub(super) struct RefreshTask {
    slot: Arc<Slot>,
    flight: Option<Arc<Flight>>,
}

impl RefreshTask {
    /// Publish the service result to the HTTP waiters without exposing details.
    pub(super) fn complete<E>(mut self, upstream: Result<(), E>) {
        self.finish(upstream.map_err(|_| RefreshFailure::Rejected));
    }

    /// Release settled work like Promise.finally; do not replay abandoned effects.
    fn finish(&mut self, result: TerminalResult) {
        // a consumed completion must not publish again during drop
        let Some(flight) = self.flight.take() else {
            return;
        };
        // an interrupted worker may have crossed a persistence boundary
        if result != Err(RefreshFailure::WorkerStopped) {
            let mut active = self.slot.lock().expect("request refresh slot poisoned");
            assert!(
                active
                    .as_ref()
                    .is_some_and(|value| Arc::ptr_eq(value, &flight))
            );
            *active = None;
        }
        let pending = {
            let mut state = flight
                .state
                .lock()
                .expect("request refresh flight poisoned");
            state.result = Some(result);
            std::mem::take(&mut state.waiters)
        };
        // callbacks may re-enter the scheduler, so wake outside both locks
        for waiter in pending.into_values() {
            waiter.wake();
        }
    }
}

impl Drop for RefreshTask {
    /// Notify waiters without admitting a replay after supervisor cancellation.
    fn drop(&mut self) {
        self.finish(Err(RefreshFailure::WorkerStopped));
    }
}

/// Waiting is cancellable without cancelling the detached effect.
#[must_use = "await the operation or drop the waiter on disconnect"]
pub(super) struct RefreshWait {
    flight: Arc<Flight>,
    id: Option<u64>,
}

impl RefreshWait {
    /// Register only when an executor first polls this waiter.
    fn new(flight: &Arc<Flight>) -> Self {
        Self {
            flight: Arc::clone(flight),
            id: None,
        }
    }
}

impl Future for RefreshWait {
    type Output = TerminalResult;

    /// Update this request's waker without calling it under the state lock.
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<TerminalResult> {
        let this = self.get_mut();
        let candidate = cx.waker().clone();
        let old = {
            let mut state = this
                .flight
                .state
                .lock()
                .expect("request refresh flight poisoned");
            // completed flights have already retired all wakers
            if let Some(result) = state.result {
                return Poll::Ready(result);
            }
            let id = *this.id.get_or_insert_with(|| {
                let id = state.next_id;
                state.next_id = id
                    .checked_add(1)
                    .expect("request refresh waiter space exhausted");
                id
            });
            state.waiters.insert(id, candidate)
        };
        drop(old);
        Poll::Pending
    }
}

impl Drop for RefreshWait {
    /// Remove the cancelled request's retained task handle.
    fn drop(&mut self) {
        // an unpolled waiter holds no executor task
        if let Some(id) = self.id {
            let removed = self
                .flight
                .state
                .lock()
                .expect("request refresh flight poisoned")
                .waiters
                .remove(&id);
            drop(removed);
        }
    }
}
