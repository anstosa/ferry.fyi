//! Exercise complete navigation with a deterministic or independently polled task.

use super::super::{
    assert_marker,
    browser_navigation::{
        BrowserDeadlineSignal, BrowserNavigationError, BrowserNavigationInput,
        BrowserNavigationTasks, BrowserNavigationTimer, dispatch_browser_document,
        plan_browser_navigation, run_browser_document, wait_for_browser_document,
    },
    browser_navigation_wait::NavigationResult,
    browser_ssr_response::BrowserSsrFailure,
    canonical_resolver::{CanonicalTerminalRow, CanonicalTerminalStore},
};
use super::*;
use std::{
    future::{Future, poll_fn, ready},
    pin::{Pin, pin},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    task::{Context, Poll, Waker},
};

const TIMER_TOKEN: u32 = 41;
type Work<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

#[derive(Default)]
struct ManualRuntime<'a> {
    work: Mutex<Option<Work<'a>>>,
    deadline: Mutex<Option<BrowserDeadlineSignal>>,
    trace: Mutex<Vec<&'static str>>,
    reject_start: bool,
    reject_timer: bool,
    ready_during_submission: bool,
}

impl ManualRuntime<'_> {
    /// Poll the independent work without driving the HTTP response.
    fn poll_work(&self) -> Poll<()> {
        let mut task = self.work.lock().unwrap().take().expect("accepted work");
        let result = task.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        // the task runner keeps unfinished work after this scheduling step
        if result.is_pending() {
            *self.work.lock().unwrap() = Some(task);
        }
        result
    }

    /// Deliver expiration explicitly, without a wall clock or real timer.
    fn fire(&self) -> bool {
        self.deadline
            .lock()
            .unwrap()
            .take()
            .expect("armed timer")
            .fire()
    }
}

impl<'a> BrowserNavigationTasks<'a> for ManualRuntime<'a> {
    /// Accept the task before the response starts its timer.
    fn start(
        &self,
        work: impl Future<Output = ()> + Send + 'a,
    ) -> Result<(), BrowserNavigationError> {
        self.trace.lock().unwrap().push("submit");
        // rejection transfers no task ownership
        if self.reject_start {
            return Err(BrowserNavigationError);
        }
        assert!(self.work.lock().unwrap().replace(Box::pin(work)).is_none());
        // an already ready task may settle before the timer is armed
        if self.ready_during_submission {
            assert!(self.poll_work().is_ready());
        }
        Ok(())
    }
}

impl BrowserNavigationTimer for ManualRuntime<'_> {
    type Registration = u32;

    /// Inspect the exact duration and retain only the deadline publisher.
    fn arm_unreferenced(
        &self,
        after_millis: u64,
        deadline: BrowserDeadlineSignal,
    ) -> Result<Self::Registration, BrowserNavigationError> {
        assert_eq!(after_millis, 15_000);
        self.trace.lock().unwrap().push("arm");
        // a failed registration never leaves an active timer
        if self.reject_timer {
            return Err(BrowserNavigationError);
        }
        assert!(self.deadline.lock().unwrap().replace(deadline).is_none());
        Ok(TIMER_TOKEN)
    }

    /// Drop the exact callback even when the timer has already fired.
    fn clear(&self, registration: Self::Registration) {
        assert_eq!(registration, TIMER_TOKEN);
        self.trace.lock().unwrap().push("clear");
        self.deadline.lock().unwrap().take();
    }
}

/// Poll HTTP once without waking the fixture worker or its virtual timer.
fn poll<T>(future: Pin<&mut impl Future<Output = T>>) -> Poll<T> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

/// Unwrap a result only after the test has delivered a terminal event.
fn completed<T>(value: Poll<T>) -> T {
    match value {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected observed settlement"),
    }
}

/// Build one normal browser request with no conditionals that can mask its status.
fn get() -> BrowserSsrRequest<'static> {
    BrowserSsrRequest {
        method: "GET",
        accept: None,
        freshness: Freshness::default(),
    }
}

/// Bind normal ferry navigation to its explicitly normalized transport origin.
fn input<'a>(path: &'a str, search: &'a str, enabled: bool) -> BrowserNavigationInput<'a> {
    BrowserNavigationInput {
        url: url("ferry.fyi", path, search),
        effective_origin: "https://ferry.fyi",
        ssr_enabled: enabled,
    }
}

struct GatedTerminals {
    requested: Arc<AtomicUsize>,
    ready: Arc<AtomicBool>,
}

impl CanonicalTerminalStore for GatedTerminals {
    type Error = &'static str;

    /// Pause inside real canonical admission until the fixture permits the read.
    fn load_terminals(
        &mut self,
    ) -> impl Future<Output = Result<Vec<CanonicalTerminalRow>, Self::Error>> + Send {
        self.requested.fetch_add(1, Ordering::SeqCst);
        poll_fn(|_| {
            // only the fixture's explicit release settles this inert terminal read
            if self.ready.load(Ordering::SeqCst) {
                Poll::Ready(Err("private-store-error-canary"))
            } else {
                Poll::Pending
            }
        })
    }
}

/// Expiration covers terminal admission and cannot be replaced by its late 503.
#[test]
fn deadline_can_win_while_canonical_admission_is_waiting() {
    let sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let mut store = GatedTerminals {
        requested: Arc::new(AtomicUsize::new(0)),
        ready: Arc::new(AtomicBool::new(false)),
    };
    let reads = Arc::clone(&store.requested);
    let release = Arc::clone(&store.ready);
    let control = ManualRuntime::default();
    let mut wait = pin!(dispatch_browser_document(
        &control,
        &control,
        input("/clinton", "?token=private-request-canary", true),
        &mut store,
        &runtime,
    ));
    assert!(poll(wait.as_mut()).is_pending());
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm"]);
    assert!(control.poll_work().is_pending());
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert!(control.fire());
    let settled = completed(poll(wait.as_mut()));
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get(), &settled, &markers)
    else {
        panic!("deadline must send a marker");
    };
    assert_marker(response, 200, "failure", None);
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm", "clear"]);
    release.store(true, Ordering::SeqCst);
    assert!(control.poll_work().is_ready());
    assert!(sources.trace.lock().unwrap().is_empty());
    assert_eq!(cache.sizes().in_flight, 0);
}

/// Timeout releases HTTP while an actual cold cache owner still completes and commits.
#[test]
fn active_render_finishes_and_warms_cache_after_timeout() {
    let (started, in_render) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let mut sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    sources.render_gate = Some(RenderGate {
        started,
        release: Mutex::new(blocked),
    });
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let mut store = Store::default();
    let control = ManualRuntime::default();
    let mut wait = pin!(dispatch_browser_document(
        &control,
        &control,
        input("/about", "", true),
        &mut store,
        &runtime,
    ));
    assert!(poll(wait.as_mut()).is_pending());
    let (settled, in_flight, rendered) = std::thread::scope(|scope| {
        // own the sender inside the scope so an unwind also unblocks the worker
        let release = release;
        let worker = scope.spawn(|| control.poll_work());
        in_render
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let in_flight = cache.sizes().in_flight;
        let deadline = control.fire();
        let settled = poll(wait.as_mut());
        release.send(()).unwrap();
        let worker = worker.join().unwrap();
        assert!(deadline);
        (completed(settled), in_flight, worker)
    });
    assert_eq!(in_flight, 1);
    assert!(rendered.is_ready());
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get(), &settled, &markers)
    else {
        panic!("deadline must send the independently prepared marker");
    };
    assert_marker(response, 200, "failure", None);
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm", "clear"]);
    assert_eq!(cache.sizes().static_entries, 1);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/about", true) else {
        panic!("fixture must admit the warmed route");
    };
    let next = runtime.load(DocumentLoad::Public(&plan));
    assert_eq!(cached(&next).1.cache_outcome, CacheOutcome::Hit);
    assert_eq!(
        *sources.trace.lock().unwrap(),
        ["correlation", "load", "render"]
    );
}

/// Disconnect clears the timer but leaves the independently retained real task runnable.
#[test]
fn dropping_waiter_clears_only_timer_not_document_work() {
    let sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let mut store = Store::default();
    let control = ManualRuntime::default();
    {
        let mut wait = pin!(dispatch_browser_document(
            &control,
            &control,
            input("/about", "", true),
            &mut store,
            &runtime,
        ));
        assert!(poll(wait.as_mut()).is_pending());
    }
    assert!(control.deadline.lock().unwrap().is_none());
    assert!(control.poll_work().is_ready());
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm", "clear"]);
    assert_eq!(cache.sizes().static_entries, 1);
}

/// A completed canonical redirect wins even if the response has not yet been polled.
#[test]
fn completed_redirect_beats_late_timer_without_starting_render() {
    let sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let mut store = Store::default();
    let control = ManualRuntime::default();
    let mut wait = pin!(dispatch_browser_document(
        &control,
        &control,
        input(
            "/forecasting-explained",
            "?token=private-request-canary",
            false
        ),
        &mut store,
        &runtime,
    ));
    assert!(poll(wait.as_mut()).is_pending());
    assert!(control.poll_work().is_ready());
    assert!(!control.fire());
    let settled = completed(poll(wait.as_mut()));
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get(), &settled, &markers)
    else {
        panic!("canonical redirect should be delivered");
    };
    assert_eq!(response.status, 301);
    assert_eq!(response.location.as_deref(), Some("/forecasting"));
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm", "clear"]);
    assert!(sources.trace.lock().unwrap().is_empty());
}

/// Never start canonical reads or use warm HTML for an incompatible transport origin.
#[test]
fn different_scheme_port_or_host_cannot_reach_admission() {
    let sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let mut store = Store::default();
    let first = settle(run_browser_document(
        input("/about", "", true),
        &mut store,
        &runtime,
    ));
    assert_eq!(cache.sizes().static_entries, 1);
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let settled = NavigationResult::Ready(first);
    let BrowserSsrOutcome::Send(warmup) = plan_browser_navigation(get(), &settled, &markers) else {
        panic!("warmup should render");
    };
    assert_eq!(warmup.body.as_deref(), Some(RENDERED_HTML.as_bytes()));
    sources.trace.lock().unwrap().clear();
    // check warmed static data and routes that ordinarily perform a terminal read
    for (host, origin) in [
        ("ferry.fyi", "http://ferry.fyi"),
        ("ferry.fyi", "https://ferry.fyi:4040"),
        ("ferry.fyi", "https://ferry.fyi/path"),
        ("dev.ferry.fyi", "https://dev.ferry.fyi"),
        ("dev.ferry.fyi", "https://ferry.fyi"),
    ] {
        // exercise both the ready cache and the pre-admission integrity boundary
        for path in ["/about", "/clinton"] {
            let settled = NavigationResult::Ready(settle(run_browser_document(
                BrowserNavigationInput {
                    url: url(host, path, "?token=private-request-canary"),
                    effective_origin: origin,
                    ssr_enabled: true,
                },
                &mut store,
                &runtime,
            )));
            let BrowserSsrOutcome::Send(response) =
                plan_browser_navigation(get(), &settled, &markers)
            else {
                panic!("origin mismatch must be unavailable");
            };
            assert_marker(response, 503, "failure", Some(30));
        }
    }
    let unknown = NavigationResult::Ready(settle(run_browser_document(
        BrowserNavigationInput {
            url: url("fixture.invalid", "/clinton", ""),
            effective_origin: "https://fixture.invalid",
            ssr_enabled: true,
        },
        &mut store,
        &runtime,
    )));
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get(), &unknown, &markers)
    else {
        panic!("unsupported host must retain its input-neutral marker");
    };
    assert_marker(response, 404, "private", None);
    assert_eq!(store.admissions, 0);
    assert!(sources.trace.lock().unwrap().is_empty());
}

/// Scheduler, timer-arm and document rejection all forward without leaking error text.
#[test]
fn infrastructure_rejections_forward_and_clear_only_owned_timer() {
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    // distinguish which phase owns work and which owns an armed timer
    for (reject_start, reject_timer, trace) in [
        (true, false, &["submit"][..]),
        (false, true, &["submit", "arm"][..]),
        (false, false, &["submit", "arm", "clear"][..]),
    ] {
        let control = ManualRuntime {
            reject_start,
            reject_timer,
            ..Default::default()
        };
        let mut wait = pin!(wait_for_browser_document(
            &control,
            &control,
            ready(Err(BrowserNavigationError))
        ));
        let first = poll(wait.as_mut());
        // a normal asynchronous task can reject only after the timer was armed
        let settled = if first.is_pending() {
            assert!(control.poll_work().is_ready());
            completed(poll(wait.as_mut()))
        } else {
            completed(first)
        };
        assert!(matches!(settled, NavigationResult::Rejected));
        let BrowserSsrOutcome::Forward { failure, headers } =
            plan_browser_navigation(get(), &settled, &markers)
        else {
            panic!("rejection belongs to the outer error handler");
        };
        assert_eq!(failure, BrowserSsrFailure::RuntimeRejected);
        assert_eq!(headers.cache.cache_control, Some("no-store"));
        assert_eq!(*control.trace.lock().unwrap(), trace);
        // a timer failure is not authority to cancel accepted work
        if reject_timer {
            assert!(control.poll_work().is_ready());
        }
    }
}

/// A lost task publishes rejection promptly rather than returning a timeout marker.
#[test]
fn discarded_accepted_task_rejects_and_clears_timer() {
    let control = ManualRuntime::default();
    let mut wait = pin!(wait_for_browser_document(
        &control,
        &control,
        std::future::pending()
    ));
    assert!(poll(wait.as_mut()).is_pending());
    let discarded = control.work.lock().unwrap().take().unwrap();
    drop(discarded);
    assert!(matches!(
        completed(poll(wait.as_mut())),
        NavigationResult::Rejected
    ));
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm", "clear"]);
}

/// A ready document wins a timer arm race and never falls through to rejection.
#[test]
fn ready_document_precedes_timer_arm_failure() {
    let sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let mut store = Store::default();
    let control = ManualRuntime {
        ready_during_submission: true,
        reject_timer: true,
        ..Default::default()
    };
    let settled = settle(dispatch_browser_document(
        &control,
        &control,
        input("/about", "", true),
        &mut store,
        &runtime,
    ));
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get(), &settled, &markers)
    else {
        panic!("completed document must win");
    };
    assert_eq!(response.status, 200);
    assert_eq!(response.body.as_deref(), Some(RENDERED_HTML.as_bytes()));
    assert!(response.etag.is_some());
    assert_eq!(*control.trace.lock().unwrap(), ["submit", "arm"]);
}
