//! Direct tests for the request flight and the ordinary vessel envelope.

#![forbid(unsafe_code)]

#[path = "../contract/mod.rs"]
pub mod contract;
pub mod request_refresh_flight;
pub mod vessel_refresh;
pub mod vessels;

use contract::{VesselSnapshot, WsfStatus};
use std::collections::VecDeque;
use std::future::{Future, poll_fn, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use vessel_refresh::{
    VesselRefreshAdmission, VesselRefreshEffects, VesselRefreshGate, VesselRefreshTask,
    VesselRefreshWait, VesselRefreshWorkerStopped,
};
use vessels::{VesselApiEnvelope, VesselErrorBody, VesselResponse, VesselResponseBody};

type FixtureResult<T> = Result<T, &'static str>;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: None,
};

#[derive(Default)]
struct Effects {
    update_result: Mutex<Option<FixtureResult<()>>>,
    reads: Mutex<VecDeque<FixtureResult<VesselSnapshot>>>,
    calls: Mutex<Vec<&'static str>>,
}

impl VesselRefreshEffects for Effects {
    type UpstreamError = &'static str;
    type SnapshotError = &'static str;

    /// Hold the detached update until the test publishes its result.
    fn update_vessel_status(&self) -> impl Future<Output = FixtureResult<()>> + Send {
        self.calls.lock().unwrap().push("update");
        poll_fn(|_| {
            self.update_result
                .lock()
                .unwrap()
                .take()
                .map_or(Poll::Pending, Poll::Ready)
        })
    }

    /// Consume a different preloaded publication for each request.
    fn read_snapshot(&self) -> impl Future<Output = FixtureResult<VesselSnapshot>> + Send {
        self.calls.lock().unwrap().push("read");
        ready(
            self.reads
                .lock()
                .unwrap()
                .pop_front()
                .expect("queued snapshot"),
        )
    }

    /// Observe response metadata after the request's data read.
    fn wsf_status(&self) -> WsfStatus {
        self.calls.lock().unwrap().push("status");
        STATUS
    }
}

/// Settle one immediate fixture response without using a production executor.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut value = pin!(future);
    match value.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}

/// Require admission to create one new request worker.
fn start(gate: &VesselRefreshGate) -> (VesselRefreshTask, VesselRefreshWait) {
    let VesselRefreshAdmission::Start { task, wait } = gate.admit() else {
        panic!("expected a new worker")
    };
    (task, wait)
}

/// Require admission to join the existing worker.
fn join(gate: &VesselRefreshGate) -> VesselRefreshWait {
    let VesselRefreshAdmission::Join(wait) = gate.admit() else {
        panic!("expected a shared worker")
    };
    wait
}

/// Build a canonical empty fleet snapshot with its own observed source time.
fn snapshot(timestamp: f64) -> VesselSnapshot {
    VesselSnapshot {
        source_updated_at: Some(timestamp),
        vessels: Default::default(),
    }
}

/// Assert the ordinary envelope and cache rules for a handled refresh error.
fn assert_refresh_error(reply: VesselResponse) {
    assert_eq!(reply.metadata.status, 502);
    assert_eq!(reply.metadata.cache_control, "no-store");
    assert_eq!(reply.metadata.cdn_cache_control, "no-store");
    assert_eq!(reply.metadata.surrogate_control, "no-store");
    assert_eq!(reply.metadata.x_robots_tag, Some("noindex, noarchive"));
    assert_eq!(
        reply.metadata.content_type,
        "application/json; charset=utf-8"
    );
    assert_eq!(
        VesselErrorBody::RefreshUnavailable.value(),
        "Unable to refresh vessel data"
    );
    assert_eq!(
        reply.envelope,
        VesselApiEnvelope::Route {
            wsf_status: STATUS,
            body: VesselResponseBody::Error(VesselErrorBody::RefreshUnavailable)
        }
    );
}

/// A shared update must not share a response snapshot or require the first socket.
#[test]
fn shared_update_survives_disconnect_and_reads_independent_snapshots() {
    let effects = Effects::default();
    let gate = VesselRefreshGate::default();
    effects
        .reads
        .lock()
        .unwrap()
        .extend([Ok(snapshot(1.0)), Ok(snapshot(2.0))]);
    let (task, disconnected) = start(&gate);
    let mut worker = pin!(task.run(&effects));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(worker.as_mut().poll(&mut cx).is_pending());
    let first = join(&gate);
    let second = join(&gate);
    drop(disconnected);
    assert_eq!(*effects.calls.lock().unwrap(), ["update"]);
    *effects.update_result.lock().unwrap() = Some(Ok(()));
    assert_eq!(worker.as_mut().poll(&mut cx), Poll::Ready(()));
    // both requests read their own snapshot after the single update
    for (wait, timestamp) in [(first, 1.0), (second, 2.0)] {
        let reply = settle(wait.response(&effects)).unwrap();
        assert_eq!(reply.metadata.status, 200);
        assert_eq!(
            reply.envelope,
            VesselApiEnvelope::Route {
                wsf_status: STATUS,
                body: VesselResponseBody::Snapshot(snapshot(timestamp))
            }
        );
    }
    assert_eq!(
        *effects.calls.lock().unwrap(),
        ["update", "read", "status", "read", "status"]
    );
}

/// An upstream rejection must not read the snapshot and must release the slot.
#[test]
fn rejection_has_one_hop_and_later_post_can_start() {
    let effects = Effects::default();
    let gate = VesselRefreshGate::default();
    let (task, first) = start(&gate);
    let second = join(&gate);
    *effects.update_result.lock().unwrap() = Some(Err("private provider failure"));
    settle(task.run(&effects));
    assert_refresh_error(settle(first.response(&effects)).unwrap());
    assert_refresh_error(settle(second.response(&effects)).unwrap());
    assert_eq!(
        *effects.calls.lock().unwrap(),
        ["update", "status", "status"]
    );
    let (retry, _retry_wait) = start(&gate);
    *effects.update_result.lock().unwrap() = Some(Ok(()));
    settle(retry.run(&effects));
}

/// A failed snapshot read on one request must not poison another caller.
#[test]
fn snapshot_rejection_maps_to_route_502_only_for_that_request() {
    let effects = Effects::default();
    let gate = VesselRefreshGate::default();
    let (task, first) = start(&gate);
    let second = join(&gate);
    *effects.update_result.lock().unwrap() = Some(Ok(()));
    effects
        .reads
        .lock()
        .unwrap()
        .extend([Err("private read failure"), Ok(snapshot(5.0))]);
    settle(task.run(&effects));
    assert_refresh_error(settle(first.response(&effects)).unwrap());
    assert_eq!(
        settle(second.response(&effects)).unwrap().metadata.status,
        200
    );
    assert_eq!(
        *effects.calls.lock().unwrap(),
        ["update", "read", "status", "read", "status"]
    );
}

/// Hold last unknown effect and never assign it a guessed response or retry.
#[test]
fn worker_abandonment_holds_later_refreshes() {
    let effects = Effects::default();
    let gate = VesselRefreshGate::default();
    let (task, first) = start(&gate);
    drop(task);
    assert_eq!(
        settle(first.response(&effects)),
        Err(VesselRefreshWorkerStopped)
    );
    assert_eq!(
        settle(join(&gate).response(&effects)),
        Err(VesselRefreshWorkerStopped)
    );
    assert!(effects.calls.lock().unwrap().is_empty());
}
