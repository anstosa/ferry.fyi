//! Validate query ownership, expiry, waiter cleanup and safe drain.

use super::*;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    task::Wake,
    time::Duration,
};

#[derive(Default)]
struct Counter(AtomicUsize);

impl Wake for Counter {
    /// Observe wake delivery without installing an executor.
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Observe a single readiness waiter with its caller's replaceable waker.
fn poll(wait: &mut ReadinessWait, waker: &Waker) -> Poll<bool> {
    Pin::new(wait).poll(&mut Context::from_waker(waker))
}

/// Select the only response carrying a query initiation ticket.
fn initiate(coordinator: &ReadinessCoordinator, now: Instant) -> (ReadinessEffect, ReadinessWait) {
    let ReadinessRequest::Initiate { effect, wait } = coordinator.request(now) else {
        panic!("expected one initiating request");
    };
    (effect, wait)
}

/// Join an existing read without receiving any initiation ticket.
fn join(coordinator: &ReadinessCoordinator, now: Instant) -> ReadinessWait {
    let ReadinessRequest::Join(wait) = coordinator.request(now) else {
        panic!("expected a shared read");
    };
    wait
}

/// One settled success wakes both callers and stays ready for exactly five seconds.
#[test]
fn requests_coalesce_before_the_cached_interval() {
    let coordinator = ReadinessCoordinator::new();
    let now = Instant::now();
    assert!(matches!(
        coordinator.request(now),
        ReadinessRequest::Resolved(false)
    ));
    coordinator.mark_initialized();
    let (probe, mut first) = initiate(&coordinator, now);
    let mut second = join(&coordinator, now);
    assert!(Arc::ptr_eq(&first.settlement, &second.settlement));
    let first_count = Arc::new(Counter::default());
    let second_count = Arc::new(Counter::default());
    assert!(poll(&mut first, &Waker::from(Arc::clone(&first_count))).is_pending());
    assert!(poll(&mut second, &Waker::from(Arc::clone(&second_count))).is_pending());
    assert!(coordinator.finish_probe(&probe, true, now));
    assert_eq!(first_count.0.load(Ordering::SeqCst), 1);
    assert_eq!(second_count.0.load(Ordering::SeqCst), 1);
    assert_eq!(poll(&mut first, Waker::noop()), Poll::Ready(true));
    assert_eq!(poll(&mut second, Waker::noop()), Poll::Ready(true));
    assert!(matches!(
        coordinator.request(now + Duration::from_millis(4_999)),
        ReadinessRequest::Resolved(true)
    ));
    let (new, mut new_wait) = initiate(&coordinator, now + Duration::from_secs(5));
    assert_ne!(new.probe.id, probe.probe.id);
    assert!(!coordinator.finish_probe(&probe, true, now + Duration::from_secs(5)));
    assert!(poll(&mut new_wait, Waker::noop()).is_pending());
}

/// The absolute timer wakes readiness even if the query has not returned.
#[test]
fn exact_timer_settles_a_suspended_response_and_rejects_late_success() {
    let coordinator = ReadinessCoordinator::new();
    coordinator.mark_initialized();
    let now = Instant::now();
    let (probe, mut wait) = initiate(&coordinator, now);
    let count = Arc::new(Counter::default());
    assert!(poll(&mut wait, &Waker::from(Arc::clone(&count))).is_pending());
    assert!(!coordinator.expire_probe(&probe, probe.deadline() - Duration::from_millis(1)));
    assert_eq!(count.0.load(Ordering::SeqCst), 0);
    assert_eq!(probe.deadline() - now, Duration::from_millis(1_500));
    assert!(coordinator.expire_probe(&probe, probe.deadline()));
    assert_eq!(count.0.load(Ordering::SeqCst), 1);
    assert_eq!(poll(&mut wait, Waker::noop()), Poll::Ready(false));
    assert!(!coordinator.finish_probe(&probe, true, probe.deadline()));
    assert!(matches!(
        coordinator.request(probe.deadline()),
        ReadinessRequest::Resolved(false)
    ));
}

/// A later request that observes expiry may settle the older waiter first.
#[test]
fn request_observes_expiry_even_when_the_timer_event_is_delayed() {
    let coordinator = ReadinessCoordinator::new();
    coordinator.mark_initialized();
    let (probe, mut wait) = initiate(&coordinator, Instant::now());
    let count = Arc::new(Counter::default());
    assert!(poll(&mut wait, &Waker::from(Arc::clone(&count))).is_pending());
    assert!(matches!(
        coordinator.request(probe.deadline()),
        ReadinessRequest::Resolved(false)
    ));
    assert_eq!(count.0.load(Ordering::SeqCst), 1);
    assert_eq!(poll(&mut wait, Waker::noop()), Poll::Ready(false));
    assert!(!coordinator.expire_probe(&probe, probe.deadline()));
}

/// Disconnecting the initiating request never cancels or leaves its waker behind.
#[test]
fn disconnected_initiator_does_not_cancel_the_shared_probe() {
    let coordinator = ReadinessCoordinator::new();
    coordinator.mark_initialized();
    let now = Instant::now();
    let (probe, mut initiator) = initiate(&coordinator, now);
    let count = Arc::new(Counter::default());
    assert!(poll(&mut initiator, &Waker::from(Arc::clone(&count))).is_pending());
    drop(initiator);
    let mut follower = join(&coordinator, now);
    let old = Arc::new(Counter::default());
    let new = Arc::new(Counter::default());
    assert!(poll(&mut follower, &Waker::from(Arc::clone(&old))).is_pending());
    assert!(poll(&mut follower, &Waker::from(Arc::clone(&new))).is_pending());
    assert!(coordinator.finish_probe(&probe, true, now));
    assert_eq!(count.0.load(Ordering::SeqCst), 0);
    assert_eq!(old.0.load(Ordering::SeqCst), 0);
    assert_eq!(new.0.load(Ordering::SeqCst), 1);
    assert_eq!(poll(&mut follower, Waker::noop()), Poll::Ready(true));
}

/// Drain closes new readiness without converting an old successful query into a 200.
#[test]
fn draining_rejects_new_requests_and_forces_old_result_false() {
    let coordinator = ReadinessCoordinator::new();
    coordinator.mark_initialized();
    let now = Instant::now();
    let (probe, mut pending) = initiate(&coordinator, now);
    assert!(poll(&mut pending, Waker::noop()).is_pending());
    coordinator.mark_draining();
    assert!(matches!(
        coordinator.request(now),
        ReadinessRequest::Resolved(false)
    ));
    assert!(poll(&mut pending, Waker::noop()).is_pending());
    assert!(coordinator.finish_probe(&probe, true, now));
    assert_eq!(poll(&mut pending, Waker::noop()), Poll::Ready(false));
    coordinator.mark_initialized();
    assert!(matches!(
        coordinator.request(now + Duration::from_secs(60)),
        ReadinessRequest::Resolved(false)
    ));
}

/// Numeric identifiers may repeat between coordinators but callback authority does not.
#[test]
fn an_identical_counter_from_another_web_runtime_cannot_settle_the_probe() {
    let first = ReadinessCoordinator::new();
    let second = ReadinessCoordinator::new();
    first.mark_initialized();
    second.mark_initialized();
    let now = Instant::now();
    let (first_effect, mut wait) = initiate(&first, now);
    let (second_effect, _) = initiate(&second, now);
    assert_eq!(first_effect.probe, second_effect.probe);
    assert!(!first.finish_probe(&second_effect, true, now));
    assert!(!first.expire_probe(&second_effect, second_effect.deadline()));
    assert!(poll(&mut wait, Waker::noop()).is_pending());
    assert!(first.finish_probe(&first_effect, true, now));
    assert_eq!(poll(&mut wait, Waker::noop()), Poll::Ready(true));
}
