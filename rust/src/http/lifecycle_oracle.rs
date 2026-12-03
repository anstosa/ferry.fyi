//! Effect-free, source-parity fixture for drain sequencing.

#[cfg(test)]
mod background;
mod lifecycle;

use lifecycle::{ApplicationDrain, DrainEffects, DrainTelemetry, ShutdownSignal, Termination};
use std::future::{Future, ready};
#[cfg(test)]
use std::pin::Pin;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

struct Fixture<'a> {
    events: Vec<&'static str>,
    failure: &'a str,
    now: Duration,
    expected_deadline: Duration,
}

impl Fixture<'_> {
    // consume the budget on a simulated timeout without renewing later stages
    fn wait(&mut self, stage: &'static str, deadline: Duration) -> bool {
        assert_eq!(deadline, self.expected_deadline);
        self.events.push(stage);
        let success = self.failure != stage;
        // the simulated clock advances to expiration on a pending wait
        if !success && matches!(stage, "http" | "background") {
            self.now = deadline;
        }
        success
    }
}

impl DrainEffects for Fixture<'_> {
    // record web readiness before all close effects
    fn mark_unready(&mut self) {
        self.events.push("unready");
    }

    // retain the terminal outcome in the ordered trace
    fn record(&mut self, stage: DrainTelemetry) {
        self.events.push(match stage {
            DrainTelemetry::Started => "started",
            DrainTelemetry::Completed => "completed",
            DrainTelemetry::Forced => "forced",
        });
    }

    // return the fixture's monotonic time
    fn now(&mut self) -> Duration {
        self.now
    }

    // model a close that is started before awaiting background work
    fn start_http_close(&mut self) {
        self.events.push("start-http");
    }

    // model dropping idle transports without closing running requests
    fn close_idle_http(&mut self) {
        self.events.push("idle");
    }

    // model the drain owner awaiting background completion
    fn stop_background(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        ready(self.wait("background", deadline))
    }

    // model a bounded wait for the already-started transport close
    fn wait_http_closed(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        assert!(self.events.contains(&"start-http"));
        let result = self.wait("http", deadline);
        // fixtures record shared visible effects, not the quiet http await
        self.events.pop();
        ready(result)
    }

    // model development adapter cleanup
    fn close_development(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        ready(self.wait("development", deadline))
    }

    // model database adapter cleanup
    fn close_database(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send {
        ready(self.wait("database", deadline))
    }

    // model force closure without touching actual connections
    fn force_close_http(&mut self) {
        self.events.push("force-http");
    }
}

// poll injected settled effects without a production executor
fn settled<T>(future: impl Future<Output = T>) -> T {
    // fixture effects must be ready immediately
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("a settled fixture effect suspended"),
    }
}

// apply one case and verify a second signal has no terminal action
fn trace(
    signal: ShutdownSignal,
    failure: &str,
    now: Duration,
    deadline: Duration,
) -> Vec<&'static str> {
    let mut fixture = Fixture {
        events: Vec::new(),
        failure,
        now,
        expected_deadline: deadline,
    };
    let mut drain = ApplicationDrain::default();
    let result = settled(drain.shutdown(signal, &mut fixture)).unwrap();
    assert_eq!(result.fully_drained, failure == "none");
    fixture.events.push(match result.termination {
        Termination::ExitSuccess => "exit:0",
        Termination::Restart => "restart",
    });
    assert_eq!(
        settled(drain.shutdown(ShutdownSignal::Restart, &mut fixture)),
        None
    );
    fixture.events
}

// parse only checked fixture rows
fn cases() -> impl Iterator<Item = (&'static str, ShutdownSignal, &'static str)> {
    include_str!("lifecycle_cases.tsv").lines().map(|line| {
        let [label, signal, failure] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let signal = match signal {
            "terminate" => ShutdownSignal::Terminate,
            "interrupt" => ShutdownSignal::Interrupt,
            "restart" => ShutdownSignal::Restart,
            _ => panic!("unknown fixture signal"),
        };
        (label, signal, failure)
    })
}

// emit deterministic traces for comparison with the canonical node function
#[cfg(not(test))]
fn main() {
    // evaluate each shared case in isolation
    for (label, signal, failure) in cases() {
        let result = trace(
            signal,
            failure,
            Duration::from_secs(100),
            Duration::from_secs(125),
        );
        println!("{label}\t{}", result.join(","));
    }
}

// every failure still attempts ordered development and database cleanup
#[test]
fn shares_deadline_and_keeps_original_signal() {
    // prove successful and forced paths emit one final outcome
    for (_, signal, failure) in cases() {
        let result = trace(
            signal,
            failure,
            Duration::from_secs(100),
            Duration::from_secs(125),
        );
        assert_eq!(
            &result[..7],
            [
                "unready",
                "started",
                "start-http",
                "idle",
                "background",
                "development",
                "database"
            ],
        );
        // force closure precedes the terminal action only after failed drain
        if failure == "none" {
            assert_eq!(result[7], "completed");
            assert_eq!(result.len(), 9);
        } else {
            assert_eq!(&result[7..9], ["forced", "force-http"]);
            assert_eq!(result.len(), 10);
        }
    }
}

// an unrepresentable cutoff must never wrap to a past deadline
#[test]
fn saturates_monotonic_clock_boundary() {
    let result = trace(
        ShutdownSignal::Restart,
        "http",
        Duration::MAX - Duration::from_secs(1),
        Duration::MAX,
    );
    assert_eq!(&result[7..], ["forced", "force-http", "restart"]);
}

// refuse factories after closing and preserve unfinished work on timeout
#[test]
fn expired_wait_keeps_outstanding_work() {
    let mut owner = background::BackgroundAdmission::default();
    let gate = owner.gate();
    let first = gate.admit().unwrap();
    let last = gate.admit().unwrap();
    let mut context = Context::from_waker(Waker::noop());
    assert!(!first.cancellation_requested());
    assert!(owner.drained().is_none());
    owner.stop_admission();
    owner.stop_admission();
    assert!(gate.admit().is_none());
    assert!(first.cancellation_requested());
    assert!(last.cancellation_requested());
    {
        let mut waiting = owner.drained().unwrap();
        assert!(Pin::new(&mut waiting).poll(&mut context).is_pending());
        assert!(gate.admit().is_none());
        // simulate a timeout taking the wait branch but not the work permits
        drop(waiting);
    }
    drop(first);
    let mut waiting = owner.drained().unwrap();
    assert!(Pin::new(&mut waiting).poll(&mut context).is_pending());
    drop(last);
    assert!(Pin::new(&mut waiting).poll(&mut context).is_ready());
    drop(waiting);
    settled(owner.drained().unwrap());
    assert!(gate.admit().is_none());
}

// an admitted thread retires a permit after observing cooperative cancellation
#[test]
fn waits_for_thread_owned_work_to_retire() {
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::task::Wake;
    use std::thread;

    struct FixtureWake(mpsc::Sender<()>);
    impl Wake for FixtureWake {
        // signal the polling thread without a runtime executor
        fn wake(self: Arc<Self>) {
            self.0.send(()).unwrap();
        }
    }

    let mut owner = background::BackgroundAdmission::default();
    let work = owner.gate().admit().unwrap();
    let (go, ready) = mpsc::channel();
    let (wake, woken) = mpsc::channel();
    let waker = Waker::from(Arc::new(FixtureWake(wake)));
    let mut context = Context::from_waker(&waker);
    thread::scope(|scope| {
        // own the permit until the injected task is done
        scope.spawn(move || {
            ready.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(work.cancellation_requested());
            drop(work);
        });
        owner.stop_admission();
        let mut waiting = owner.drained().unwrap();
        assert!(Pin::new(&mut waiting).poll(&mut context).is_pending());
        go.send(()).unwrap();
        woken.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(Pin::new(&mut waiting).poll(&mut context).is_ready());
    });
}
