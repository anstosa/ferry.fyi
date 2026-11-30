use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

#[derive(Default)]
struct Marker {
    now: Cell<i64>,
    clock_reads: Cell<usize>,
    reads: Cell<usize>,
    timestamp: Cell<Option<f64>>,
    queued: RefCell<VecDeque<Option<f64>>>,
}

impl BulletinFreshness for Marker {
    /// Return queued values first to observe the post-branch reread.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        self.reads.set(self.reads.get() + 1);
        self.queued
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| self.timestamp.get())
    }

    /// Record refresh clock usage separately from marker access.
    fn now_ms(&self) -> i64 {
        self.clock_reads.set(self.clock_reads.get() + 1);
        self.now.get()
    }
}

#[derive(Default)]
struct Counter(AtomicUsize);

impl Wake for Counter {
    /// Count the executor wake without repolling from the effect callback.
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct RefreshPort(Mutex<Vec<bool>>);

impl BulletinRefreshEffects for RefreshPort {
    type Error = ();

    /// Record the force flag at the synthetic terminal refresh boundary.
    fn refresh_terminals(
        &self,
        force_bulletins: bool,
    ) -> impl Future<Output = Result<(), ()>> + Send {
        self.0.lock().unwrap().push(force_bulletins);
        std::future::ready(Ok(()))
    }
}

/// Extract the unique detached worker from new stale work.
fn start(admission: BulletinRefreshAdmission) -> (BulletinRefreshTask, BulletinRefreshWait) {
    let BulletinRefreshAdmission::Start { task, wait } = admission else {
        panic!("expected a new flight")
    };
    (task, wait)
}

/// Extract only a waiter from a previously admitted stale flight.
fn join(admission: BulletinRefreshAdmission) -> BulletinRefreshWait {
    let BulletinRefreshAdmission::Join(wait) = admission else {
        panic!("expected to join")
    };
    wait
}

/// Check side-effect-free GET and its implicit HEAD variant.
#[test]
fn read_never_consults_refresh_clock() {
    let marker = Marker::default();
    assert_eq!(BULLETIN_FRESHNESS_FIELD, "sourceUpdatedAt");
    assert_eq!(
        read_bulletin_freshness(BulletinReadMethod::Get, &marker),
        BulletinFreshnessReply {
            source_updated_at: None,
            suppress_body: false
        }
    );
    marker.timestamp.set(Some(1_800_000_000.25));
    let reply = read_bulletin_freshness(BulletinReadMethod::Head, &marker);
    assert_eq!(reply.source_updated_at, marker.timestamp.get());
    assert!(reply.suppress_body);
    assert_eq!(marker.reads.get(), 2);
    assert_eq!(marker.clock_reads.get(), 0);
}

/// Test exact sixty-second, fractional, future and unordered comparisons.
#[test]
fn fresh_window_keeps_unrounded_and_unordered_javascript_comparison() {
    let marker = Marker::default();
    let gate = BulletinRefreshGate::default();
    marker.now.set(1_800_000_000_000);
    for (timestamp, output) in [
        (1_799_999_940.0, Some(1_799_999_940.0)),
        (1_799_999_940.001, Some(1_799_999_940.001)),
        (1_800_000_100.0, Some(1_800_000_100.0)),
        (f64::NAN, None),
    ] {
        marker.timestamp.set(Some(timestamp));
        let BulletinRefreshAdmission::Fresh(reply) = gate.admit(&marker) else {
            panic!("expected a fresh wire response")
        };
        assert_eq!(reply.source_updated_at, output);
    }
    marker.now.set(1_800_000_000_001);
    marker.timestamp.set(Some(1_799_999_940.0));
    let (task, _wait) = start(gate.admit(&marker));
    let effects = RefreshPort::default();
    let mut worker = std::pin::pin!(task.run(&effects));
    assert_eq!(
        worker
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(())
    );
    assert_eq!(*effects.0.lock().unwrap(), [true]);
    assert_eq!(marker.clock_reads.get(), 5);
}

/// Match the controller's second read rather than echoing the freshness check.
#[test]
fn fresh_response_uses_the_second_service_read() {
    let marker = Marker::default();
    marker.queued.borrow_mut().extend([Some(0.0), Some(0.25)]);
    let BulletinRefreshAdmission::Fresh(reply) = BulletinRefreshGate::default().admit(&marker)
    else {
        panic!("expected a fresh wire response")
    };
    assert_eq!(reply.source_updated_at, Some(0.25));
    assert_eq!(marker.reads.get(), 2);
}

/// Confirm that cancellation of either request does not own the detached task.
#[test]
fn cancelled_waiters_are_retired_without_cancelling_refresh() {
    let marker = Marker::default();
    let gate = BulletinRefreshGate::default();
    let (task, mut initiating) = start(gate.admit(&marker));
    let mut follower = join(gate.admit(&marker));
    let mut connected = join(gate.admit(&marker));
    let live = Arc::new(Counter::default());
    let gone = Arc::new(Counter::default());
    let live_waker = Waker::from(Arc::clone(&live));
    let gone_waker = Waker::from(Arc::clone(&gone));
    assert!(
        Pin::new(&mut initiating)
            .poll(&mut Context::from_waker(&gone_waker))
            .is_pending()
    );
    assert!(
        Pin::new(&mut follower)
            .poll(&mut Context::from_waker(&gone_waker))
            .is_pending()
    );
    assert!(
        Pin::new(&mut connected)
            .poll(&mut Context::from_waker(&live_waker))
            .is_pending()
    );
    drop(initiating);
    drop(follower);
    task.complete(Ok::<_, ()>(()));
    assert_eq!(gone.0.load(Ordering::Relaxed), 0);
    assert_eq!(live.0.load(Ordering::Relaxed), 1);
    marker.timestamp.set(Some(20.0));
    let mut response = std::pin::pin!(connected.response(&marker));
    assert_eq!(
        response
            .as_mut()
            .poll(&mut Context::from_waker(&live_waker)),
        Poll::Ready(Ok(BulletinFreshnessReply {
            source_updated_at: Some(20.0),
            suppress_body: false
        }))
    );
}

/// Clear the flight on upstream rejection and preserve its precise wire error.
#[test]
fn rejection_releases_before_its_waiters_complete() {
    let marker = Marker::default();
    let gate = BulletinRefreshGate::default();
    let (task, mut primary) = start(gate.admit(&marker));
    let mut secondary = join(gate.admit(&marker));
    task.complete(Err("private upstream error"));
    let (new_task, _new_waiter) = start(gate.admit(&marker));
    let mut context = Context::from_waker(Waker::noop());
    // both requests report only the canonical domain rejection
    for wait in [&mut primary, &mut secondary] {
        assert_eq!(
            Pin::new(wait).poll(&mut context),
            Poll::Ready(Err(BulletinRefreshFailure::Rejected))
        );
    }
    assert_eq!(
        BulletinRefreshFailure::Rejected.route_error(),
        Some((502, "Unable to refresh bulletins"))
    );
    new_task.complete(Ok::<_, ()>(()));
}

/// Refuse to replay an interrupted worker with an unknown effect outcome.
#[test]
fn dropped_worker_holds_slot_without_inventing_a_wire_result() {
    let marker = Marker::default();
    let gate = BulletinRefreshGate::default();
    let (task, mut wait) = start(gate.admit(&marker));
    drop(task);
    let mut later = join(gate.admit(&marker));
    // existing and later stale requests see the same held result
    for pending in [&mut wait, &mut later] {
        assert_eq!(
            Pin::new(pending).poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Err(BulletinRefreshFailure::WorkerStopped))
        );
    }
    marker.timestamp.set(Some(0.0));
    assert!(matches!(
        gate.admit(&marker),
        BulletinRefreshAdmission::Fresh(_)
    ));
    assert_eq!(BulletinRefreshFailure::WorkerStopped.route_error(), None);
}
