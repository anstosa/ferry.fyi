//! First-settled navigation results without taking ownership of cache fill work.

use std::{
    future::Future,
    mem,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// The two contenders and one safe terminal rejection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationResult<T> {
    Ready(T),
    Deadline,
    Rejected,
}

enum State<T> {
    Waiting(Option<Waker>),
    Settled(NavigationResult<T>),
    Dropped,
}

/// The response waits independently of the cache fill and timeout registrations.
pub struct BrowserNavigationWait<T> {
    state: Arc<Mutex<State<T>>>,
}

/// Publish events from an independent cache fill and one deadline.
pub struct BrowserNavigationSignals<T> {
    state: Arc<Mutex<State<T>>>,
}

impl<T> Clone for BrowserNavigationSignals<T> {
    /// Let separately owned timer and cache work publish to the same response.
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

/// Create one passive response waiter and the matching event publisher.
///
/// The adapter starts the document work before arming the timeout, publishes
/// settlements in observation order, and clears its timer when the wait ends.
/// The waiter has no ability to cancel a continuing cache fill.
pub fn browser_navigation_wait<T>() -> (BrowserNavigationWait<T>, BrowserNavigationSignals<T>) {
    let state = Arc::new(Mutex::new(State::Waiting(None)));
    (
        BrowserNavigationWait {
            state: Arc::clone(&state),
        },
        BrowserNavigationSignals { state },
    )
}

impl<T> BrowserNavigationSignals<T> {
    /// Publish only the first event; silently release late response references.
    pub fn settle(&self, value: NavigationResult<T>) -> bool {
        let wake = {
            let mut state = self.state.lock().expect("navigation lock is private");
            // late render work remains owned by the shared document cache
            let State::Waiting(waker) = &mut *state else {
                return false;
            };
            let wake = waker.take();
            *state = State::Settled(value);
            wake
        };
        // waking can execute user code, so do it after releasing the lock
        if let Some(wake) = wake {
            wake.wake();
        }
        true
    }
}

impl<T> Future for BrowserNavigationWait<T> {
    type Output = NavigationResult<T>;

    /// Consume one settled event or register the current response waker.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let current = context.waker().clone();
        let mut state = self.state.lock().expect("navigation lock is private");
        // drop any replaced waker only after giving up the lock
        if let State::Waiting(previous) = &mut *state {
            let old = previous.replace(current);
            drop(state);
            drop(old);
            return Poll::Pending;
        }
        let previous = mem::replace(&mut *state, State::Dropped);
        drop(state);
        match previous {
            State::Settled(value) => Poll::Ready(value),
            State::Waiting(_) | State::Dropped => panic!("polled a completed navigation"),
        }
    }
}

impl<T> Drop for BrowserNavigationWait<T> {
    /// Release the response state without signalling cancellation to the cache.
    fn drop(&mut self) {
        let previous = {
            let mut state = self.state.lock().expect("navigation lock is private");
            mem::replace(&mut *state, State::Dropped)
        };
        drop(previous);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

    #[derive(Default)]
    struct Counter(AtomicUsize);

    impl Wake for Counter {
        /// Count response wakes without using a thread or an actual timer.
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The first notification remains authoritative after waiter scheduling delay.
    #[test]
    fn deadline_first_releases_response_without_replacing_it_with_late_work() {
        let (mut wait, signals) = browser_navigation_wait();
        let counter = Arc::new(Counter::default());
        let waker = Waker::from(Arc::clone(&counter));
        let mut context = Context::from_waker(&waker);
        assert_eq!(Pin::new(&mut wait).poll(&mut context), Poll::Pending);
        assert!(signals.settle(NavigationResult::Deadline));
        assert!(
            !signals
                .clone()
                .settle(NavigationResult::Ready("late cached document"))
        );
        assert_eq!(counter.0.load(Ordering::Relaxed), 1);
        assert_eq!(
            Pin::new(&mut wait).poll(&mut context),
            Poll::Ready(NavigationResult::Deadline)
        );
        assert!(!signals.settle(NavigationResult::Rejected));
    }

    /// A completed render cannot be overwritten by a later deadline notification.
    #[test]
    fn already_ready_work_is_returned_before_a_late_deadline() {
        let (mut wait, signals) = browser_navigation_wait();
        assert!(signals.settle(NavigationResult::Ready("finished")));
        assert!(!signals.settle(NavigationResult::Deadline));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(
            Pin::new(&mut wait).poll(&mut context),
            Poll::Ready(NavigationResult::Ready("finished"))
        );
    }

    /// Dropping a connection waiter never cancels the independently owned cache work.
    #[test]
    fn disconnect_ignores_results_without_requiring_cancellation() {
        let (wait, signals) = browser_navigation_wait();
        let independent_completion = signals.clone();
        drop(wait);
        assert!(!independent_completion.settle(NavigationResult::Ready("cache was filled")));
        assert!(!signals.settle(NavigationResult::Deadline));
    }
}
