use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
};

use super::*;

const SOURCE: &str = include_str!("../../../server/lib/openaiCameraDiagnostics.ts");

/// Poll one fixture future without supplying an ambient executor.
fn poll<F: Future + ?Sized>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

/// Settle only deliberately ready fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match poll(future.as_mut()) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture future"),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FixtureError {
    message: &'static str,
    status: Option<u16>,
}

impl FixtureError {
    /// Construct one unclassified physical effect error.
    const fn generic(message: &'static str) -> Self {
        Self {
            message,
            status: None,
        }
    }

    /// Construct one retained diagnostic-store error.
    const fn store(status: u16, message: &'static str) -> Self {
        Self {
            message,
            status: Some(status),
        }
    }
}

#[derive(Clone)]
struct FixtureCancellation {
    cancelled: Arc<AtomicBool>,
    label: &'static str,
    trace: Arc<Mutex<Vec<String>>>,
}

impl FixtureCancellation {
    /// Construct one inert cooperative cancellation source.
    fn new(label: &'static str, trace: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            label,
            trace,
        }
    }
}

impl CameraAiLifecycleCancellation for FixtureCancellation {
    /// Record only the first idempotent cancellation request.
    fn cancel(&self) {
        // repeated reset or close calls do not replay cancellation effects
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            self.trace
                .lock()
                .expect("fixture trace poisoned")
                .push(format!("cancel:{}", self.label));
        }
    }

    /// Return the current cooperative cancellation observation.
    fn cancellation_requested(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

struct FixtureInitialization {
    result: Result<(), FixtureError>,
    trace: Arc<Mutex<Vec<String>>>,
}

impl CameraAiStatusInitialization for FixtureInitialization {
    type Error = FixtureError;

    /// Replay the memoized initialization result without another start.
    fn settle(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push("initialize:settle".into());
        ready(self.result.clone())
    }
}

struct FixtureRunFuture {
    pending: bool,
}

impl Future for FixtureRunFuture {
    type Output = Result<(), FixtureError>;

    /// Keep a claimed run active or settle it according to the fixture mode.
    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // a pending run is released only by dropping its runtime-owned task
        if self.pending {
            Poll::Pending
        } else {
            Poll::Ready(Ok(()))
        }
    }
}

struct FixtureShared {
    begin: Mutex<Result<CameraAiDiagnosticRunClaim<u64>, FixtureError>>,
    can_start: AtomicBool,
    configuration: Mutex<CameraAiRuntimeConfiguration>,
    drain: FixtureCancellation,
    execute_pending: AtomicBool,
    initialization: Mutex<Result<(), FixtureError>>,
    issue_fails: AtomicBool,
    manual_cancellations: Mutex<Vec<FixtureCancellation>>,
    plan: Mutex<Result<Option<String>, FixtureError>>,
    reset: Mutex<Result<String, FixtureError>>,
    tasks: Mutex<VecDeque<CameraAiLifecycleTaskFuture>>,
    trace: Arc<Mutex<Vec<String>>>,
}

impl FixtureShared {
    /// Construct one configured owner with successful inert held effects.
    fn available(execute_pending: bool) -> Arc<Self> {
        let trace = Arc::new(Mutex::new(Vec::new()));
        Arc::new(Self {
            begin: Mutex::new(Ok(CameraAiDiagnosticRunClaim {
                run_id: "run-a".into(),
                handle: 7,
            })),
            can_start: AtomicBool::new(true),
            configuration: Mutex::new(configuration(true)),
            drain: FixtureCancellation::new("drain", Arc::clone(&trace)),
            execute_pending: AtomicBool::new(execute_pending),
            initialization: Mutex::new(Ok(())),
            issue_fails: AtomicBool::new(false),
            manual_cancellations: Mutex::new(Vec::new()),
            plan: Mutex::new(Ok(Some("plan-a".into()))),
            reset: Mutex::new(Ok("generation-b".into())),
            tasks: Mutex::new(VecDeque::new()),
            trace,
        })
    }

    /// Remove the next accepted runtime-owned task for explicit polling.
    fn take_task(&self) -> CameraAiLifecycleTaskFuture {
        self.tasks
            .lock()
            .expect("fixture task queue poisoned")
            .pop_front()
            .expect("fixture task")
    }

    /// Return a stable snapshot of recorded effect ordering.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().expect("fixture trace poisoned").clone()
    }

    /// Return the most recently created manual cancellation source.
    fn latest_manual_cancellation(&self) -> FixtureCancellation {
        self.manual_cancellations
            .lock()
            .expect("fixture cancellations poisoned")
            .last()
            .expect("manual cancellation")
            .clone()
    }
}

#[derive(Clone)]
struct FixtureEffects {
    shared: Arc<FixtureShared>,
}

impl CameraAiLifecycleEffects for FixtureEffects {
    type Error = FixtureError;
    type Initialization = FixtureInitialization;
    type ManualCancellation = FixtureCancellation;
    type DrainCancellation = FixtureCancellation;
    type Plan = String;
    type Handle = u64;
    type TaskError = ();

    /// Read the current credential-free readiness projection.
    fn read_configuration(&self) -> CameraAiRuntimeConfiguration {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("configuration".into());
        self.shared
            .configuration
            .lock()
            .expect("fixture configuration poisoned")
            .clone()
    }

    /// Create and retain one observable local cancellation source.
    fn create_manual_cancellation(&self) -> Self::ManualCancellation {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("cancellation:create".into());
        let cancellation = FixtureCancellation::new("manual", Arc::clone(&self.shared.trace));
        self.shared
            .manual_cancellations
            .lock()
            .expect("fixture cancellations poisoned")
            .push(cancellation.clone());
        cancellation
    }

    /// Return the configured application background admission state.
    fn can_start_background(&self) -> bool {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("background:check".into());
        self.shared.can_start.load(Ordering::SeqCst)
    }

    /// Transfer the task factory into the fixture's explicit runtime queue.
    fn issue_background_task(
        &self,
        task: CameraAiLifecycleTask<Self::DrainCancellation>,
    ) -> Result<(), Self::TaskError> {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("background:issue".into());
        // rejection consumes and drops the task factory without invoking effects
        if self.shared.issue_fails.load(Ordering::SeqCst) {
            return Err(());
        }
        let future = task(self.shared.drain.clone());
        self.shared
            .tasks
            .lock()
            .expect("fixture task queue poisoned")
            .push_back(future);
        Ok(())
    }

    /// Create the one memoized initialization receipt.
    fn start_storage_initialization(&self) -> Self::Initialization {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("initialize:start".into());
        FixtureInitialization {
            result: self
                .shared
                .initialization
                .lock()
                .expect("fixture initialization poisoned")
                .clone(),
            trace: Arc::clone(&self.shared.trace),
        }
    }

    /// return the configured selected or complete validated plan without physical reads.
    fn load_run_plan<'effect>(
        &'effect self,
        camera_id: Option<&'effect str>,
    ) -> impl Future<Output = Result<Option<Self::Plan>, Self::Error>> + Send + 'effect {
        let event = camera_id.map_or_else(|| "plan:load".into(), |id| format!("plan:load:{id}"));
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push(event);
        ready(
            self.shared
                .plan
                .lock()
                .expect("fixture plan poisoned")
                .clone(),
        )
    }

    /// Return one configured durable active-run publication.
    fn begin_run(
        &self,
    ) -> impl Future<Output = Result<CameraAiDiagnosticRunClaim<Self::Handle>, Self::Error>> + Send
    {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("run:begin".into());
        let result = self
            .shared
            .begin
            .lock()
            .expect("fixture begin result poisoned");
        ready(match &*result {
            Ok(claim) => Ok(CameraAiDiagnosticRunClaim {
                run_id: claim.run_id.clone(),
                handle: claim.handle,
            }),
            Err(error) => Err(error.clone()),
        })
    }

    /// Record execution after acknowledgement and optionally retain the active task.
    fn execute_run(
        &self,
        claim: CameraAiDiagnosticRunClaim<Self::Handle>,
        plan: Self::Plan,
        cancellation: CameraAiRunCancellation<Self::ManualCancellation, Self::DrainCancellation>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push(format!(
                "run:execute:{}:{}:{}",
                claim.run_id,
                plan,
                cancellation.cancellation_requested()
            ));
        FixtureRunFuture {
            pending: self.shared.execute_pending.load(Ordering::SeqCst),
        }
    }

    /// Return one inert fresh-generation reset publication.
    fn reset_storage(&self) -> impl Future<Output = Result<String, Self::Error>> + Send {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("storage:reset".into());
        ready(
            self.shared
                .reset
                .lock()
                .expect("fixture reset result poisoned")
                .clone(),
        )
    }

    /// Record one inert store close after active task settlement.
    fn close_storage(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.shared
            .trace
            .lock()
            .expect("fixture trace poisoned")
            .push("storage:close".into());
        ready(Ok(()))
    }

    /// Classify only explicitly tagged fixture store errors.
    fn diagnostic_store_failure(error: &Self::Error) -> Option<(u16, String)> {
        error.status.map(|status| (status, error.message.into()))
    }
}

/// Build one source-shaped credential-free configuration projection.
fn configuration(configured: bool) -> CameraAiRuntimeConfiguration {
    // missing names exist only when the fixture is deliberately unconfigured
    let missing_configuration = if configured {
        Vec::new()
    } else {
        vec!["OPENAI_CAMERA_API_KEY".into()]
    };
    CameraAiRuntimeConfiguration {
        configured,
        automatic_enabled: false,
        model: Some("fixture-model".into()),
        detail: "auto".into(),
        missing_configuration,
    }
}

/// Bind one service to the shared held-effect fixture.
fn service(shared: &Arc<FixtureShared>) -> CameraAiLifecycleService<FixtureEffects> {
    CameraAiLifecycleService::new(FixtureEffects {
        shared: Arc::clone(shared),
    })
}

/// Prove task custody and durable claim precede acknowledgement while execution stays active.
#[test]
fn acknowledges_only_after_tracked_durable_start() {
    let shared = FixtureShared::available(true);
    let service = service(&shared);
    let mut start = pin!(service.start());

    assert!(poll(start.as_mut()).is_pending());
    assert_eq!(
        shared.trace(),
        [
            "configuration",
            "background:check",
            "cancellation:create",
            "background:issue",
        ]
    );
    let mut task = shared.take_task();
    assert!(poll(task.as_mut()).is_pending());
    assert_eq!(poll(start.as_mut()), Poll::Ready(Ok("run-a".into())));
    assert_eq!(
        shared.trace(),
        [
            "configuration",
            "background:check",
            "cancellation:create",
            "background:issue",
            "initialize:start",
            "initialize:settle",
            "plan:load",
            "run:begin",
            "run:execute:run-a:plan-a:false",
        ]
    );

    drop(task);
}

/// prove one saved camera selector reaches plan loading before the durable claim.
#[test]
fn selected_start_delegates_camera_to_the_same_tracked_lifecycle() {
    let shared = FixtureShared::available(true);
    let service = service(&shared);
    let mut start = pin!(service.start_camera("9048"));

    assert!(poll(start.as_mut()).is_pending());
    let mut task = shared.take_task();
    assert!(poll(task.as_mut()).is_pending());
    assert_eq!(poll(start.as_mut()), Poll::Ready(Ok("run-a".into())));
    assert_eq!(
        shared.trace(),
        [
            "configuration",
            "background:check",
            "cancellation:create",
            "background:issue",
            "initialize:start",
            "initialize:settle",
            "plan:load:9048",
            "run:begin",
            "run:execute:run-a:plan-a:false",
        ]
    );

    drop(task);
}

/// Serialize simultaneous accepted clicks before either can initialize storage.
#[test]
fn concurrent_starts_install_exactly_one_tracked_task() {
    let shared = FixtureShared::available(true);
    let service = Arc::new(service(&shared));
    let gate = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        let mut attempts = Vec::new();
        // release both configured callers against the same idle local state
        for _ in 0..2 {
            let gate = Arc::clone(&gate);
            let service = Arc::clone(&service);
            attempts.push(scope.spawn(move || {
                gate.wait();
                let mut start = pin!(service.start());
                match poll(start.as_mut()) {
                    Poll::Pending => "accepted",
                    Poll::Ready(Err(CameraAiLifecycleFailure::Expected {
                        status: 409,
                        message,
                    })) if message == "A diagnostic run is already active" => "conflict",
                    result => panic!("unexpected concurrent start result: {result:?}"),
                }
            }));
        }
        gate.wait();
        let mut results = attempts
            .drain(..)
            .map(|attempt| attempt.join().expect("start thread"))
            .collect::<Vec<_>>();
        results.sort_unstable();
        assert_eq!(results, ["accepted", "conflict"]);
    });
    assert_eq!(
        shared.tasks.lock().expect("fixture tasks poisoned").len(),
        1
    );

    drop(shared.take_task());
}

/// Reject missing runtime readiness before task or storage ownership exists.
#[test]
fn rejects_unconfigured_service_before_singleflight_or_background() {
    let shared = FixtureShared::available(false);
    *shared
        .configuration
        .lock()
        .expect("fixture configuration poisoned") = configuration(false);
    let service = service(&shared);

    assert_eq!(
        settle(service.start()),
        Err(CameraAiLifecycleFailure::expected(
            412,
            "Configure the dedicated camera key, model and preprocessor first",
        ))
    );
    assert_eq!(shared.trace(), ["configuration"]);
}

/// Preserve pre-spend plan failure and release local singleflight after task settlement.
#[test]
fn empty_saved_plan_fails_before_durable_begin_and_allows_retry() {
    let shared = FixtureShared::available(false);
    *shared.plan.lock().expect("fixture plan poisoned") = Ok(None);
    let service = service(&shared);
    let mut first = pin!(service.start());
    assert!(poll(first.as_mut()).is_pending());
    settle(shared.take_task());
    assert_eq!(
        poll(first.as_mut()),
        Poll::Ready(Err(CameraAiLifecycleFailure::expected(
            422,
            "There are no enabled reviewed camera polygons",
        )))
    );
    assert!(!shared.trace().iter().any(|entry| entry == "run:begin"));

    *shared.plan.lock().expect("fixture plan poisoned") = Ok(Some("plan-b".into()));
    *shared.begin.lock().expect("fixture begin result poisoned") = Ok(CameraAiDiagnosticRunClaim {
        run_id: "run-b".into(),
        handle: 8,
    });
    let mut retry = pin!(service.start());
    assert!(poll(retry.as_mut()).is_pending());
    settle(shared.take_task());
    assert_eq!(poll(retry.as_mut()), Poll::Ready(Ok("run-b".into())));
    assert_eq!(
        shared
            .trace()
            .iter()
            .filter(|entry| entry.as_str() == "initialize:start")
            .count(),
        1
    );
}

/// Keep an acknowledged run singleflight-active until the tracked task actually settles.
#[test]
fn reset_cancels_then_fences_without_releasing_active_task_early() {
    let shared = FixtureShared::available(true);
    let service = service(&shared);
    let mut start = pin!(service.start());
    assert!(poll(start.as_mut()).is_pending());
    let mut task = shared.take_task();
    assert!(poll(task.as_mut()).is_pending());
    assert_eq!(poll(start.as_mut()), Poll::Ready(Ok("run-a".into())));

    assert_eq!(settle(service.reset()), Ok("generation-b".into()));
    assert!(shared.latest_manual_cancellation().cancellation_requested());
    assert_eq!(
        settle(service.start()),
        Err(CameraAiLifecycleFailure::expected(
            409,
            "A diagnostic run is already active",
        ))
    );
    let trace = shared.trace();
    let cancellation = trace
        .iter()
        .position(|entry| entry == "cancel:manual")
        .expect("reset cancellation");
    let reset = trace
        .iter()
        .position(|entry| entry == "storage:reset")
        .expect("storage reset");
    assert!(cancellation < reset);

    drop(task);
    *shared.begin.lock().expect("fixture begin result poisoned") = Ok(CameraAiDiagnosticRunClaim {
        run_id: "run-b".into(),
        handle: 8,
    });
    let mut next = pin!(service.start());
    assert!(poll(next.as_mut()).is_pending());
    drop(shared.take_task());
    assert_eq!(
        poll(next.as_mut()),
        Poll::Ready(Err(CameraAiLifecycleFailure::expected(
            503,
            "Diagnostic camera run failed",
        )))
    );
}

/// Preserve explicit drain refusal and close the later custody-transfer race safely.
#[test]
fn drain_and_task_rejection_never_leave_singleflight_claimed() {
    let shared = FixtureShared::available(false);
    shared.can_start.store(false, Ordering::SeqCst);
    let service = service(&shared);
    assert_eq!(
        settle(service.start()),
        Err(CameraAiLifecycleFailure::expected(
            503,
            "The development server is draining",
        ))
    );
    assert!(
        shared
            .tasks
            .lock()
            .expect("fixture tasks poisoned")
            .is_empty()
    );

    shared.can_start.store(true, Ordering::SeqCst);
    shared.issue_fails.store(true, Ordering::SeqCst);
    assert_eq!(
        settle(service.start()),
        Err(CameraAiLifecycleFailure::expected(
            503,
            "Diagnostic camera run failed",
        ))
    );
    shared.issue_fails.store(false, Ordering::SeqCst);
    let mut retry = pin!(service.start());
    assert!(poll(retry.as_mut()).is_pending());
    settle(shared.take_task());
    assert_eq!(poll(retry.as_mut()), Poll::Ready(Ok("run-a".into())));
}

/// Await active task settlement before close and skip storage for an unused service.
#[test]
fn close_cancels_and_waits_without_initializing_an_unused_service() {
    let unused_shared = FixtureShared::available(false);
    let unused = service(&unused_shared);
    assert_eq!(settle(unused.close()), Ok(()));
    assert!(unused_shared.trace().is_empty());

    let shared = FixtureShared::available(true);
    let service = service(&shared);
    let mut start = pin!(service.start());
    assert!(poll(start.as_mut()).is_pending());
    let mut task = shared.take_task();
    assert!(poll(task.as_mut()).is_pending());
    assert_eq!(poll(start.as_mut()), Poll::Ready(Ok("run-a".into())));
    let mut close = pin!(service.close());
    assert!(poll(close.as_mut()).is_pending());
    assert!(shared.latest_manual_cancellation().cancellation_requested());
    assert!(!shared.trace().iter().any(|entry| entry == "storage:close"));

    drop(task);
    assert_eq!(poll(close.as_mut()), Poll::Ready(Ok(())));
    let trace = shared.trace();
    let cancellation = trace
        .iter()
        .position(|entry| entry == "cancel:manual")
        .expect("close cancellation");
    let close = trace
        .iter()
        .position(|entry| entry == "storage:close")
        .expect("storage close");
    assert!(cancellation < close);
}

/// Preserve classified store failures and wrap unknown pre-ack failures only.
#[test]
fn start_failure_policy_matches_diagnostic_initialization_boundary() {
    let known = FixtureShared::available(false);
    *known.begin.lock().expect("fixture begin result poisoned") =
        Err(FixtureError::store(409, "durable active run"));
    let known_service = service(&known);
    let mut known_start = pin!(known_service.start());
    assert!(poll(known_start.as_mut()).is_pending());
    settle(known.take_task());
    assert_eq!(
        poll(known_start.as_mut()),
        Poll::Ready(Err(CameraAiLifecycleFailure::Expected {
            status: 409,
            message: "durable active run".into(),
        }))
    );

    let unknown = FixtureShared::available(false);
    *unknown
        .initialization
        .lock()
        .expect("fixture initialization poisoned") =
        Err(FixtureError::generic("private initialization cause"));
    let unknown_service = service(&unknown);
    let mut unknown_start = pin!(unknown_service.start());
    assert!(poll(unknown_start.as_mut()).is_pending());
    settle(unknown.take_task());
    assert_eq!(
        poll(unknown_start.as_mut()),
        Poll::Ready(Err(CameraAiLifecycleFailure::expected(
            503,
            "Diagnostic initialization failed",
        )))
    );
}

/// Bind lifecycle ordering and fixed messages to the current TypeScript source.
#[test]
fn source_contract_retains_manual_lifecycle_ordering() {
    let configuration = SOURCE
        .find("if (!config.configured)")
        .expect("configuration guard");
    let singleflight = SOURCE
        .find("if (this.starting)")
        .expect("singleflight guard");
    let drain = SOURCE
        .find("if (!this.options.background.canStart())")
        .expect("drain guard");
    let starting = SOURCE.find("this.starting = true").expect("starting claim");
    let tracked = SOURCE
        .find("this.options.background.runAbortableTask")
        .expect("tracked task");
    let initialize = tracked
        + SOURCE[tracked..]
            .find("await this.initialize();")
            .expect("task initialization");
    let begin = SOURCE
        .find("await this.options.store.beginRun()")
        .expect("durable begin");
    let acknowledge = SOURCE
        .find("acknowledge({ runId: handle.runId })")
        .expect("durable acknowledgement");
    let execute = SOURCE
        .find("await this.execute(")
        .expect("tracked execution");
    assert!(configuration < singleflight);
    assert!(singleflight < drain);
    assert!(drain < starting);
    assert!(starting < tracked);
    assert!(tracked < initialize);
    assert!(initialize < begin);
    assert!(begin < acknowledge);
    assert!(acknowledge < execute);

    let reset = SOURCE
        .find("async reset(): Promise<{ generation: string }>")
        .expect("reset method");
    let reset_abort = SOURCE[reset..]
        .find("this.cancellation?.abort()")
        .expect("reset abort");
    let reset_initialize = SOURCE[reset..]
        .find("await this.initialize()")
        .expect("reset initialize");
    let reset_store = SOURCE[reset..]
        .find("this.options.store.reset()")
        .expect("reset store");
    assert!(reset_abort < reset_initialize);
    assert!(reset_initialize < reset_store);

    let close = SOURCE
        .find("async close(): Promise<void>")
        .expect("close method");
    let close_abort = SOURCE[close..]
        .find("this.cancellation?.abort()")
        .expect("close abort");
    let close_active = SOURCE[close..]
        .find("await this.active")
        .expect("close active");
    let close_store = SOURCE[close..]
        .find("this.options.store.close()")
        .expect("close store");
    assert!(close_abort < close_active);
    assert!(close_active < close_store);
    assert!(SOURCE.contains("There are no enabled reviewed camera polygons"));
    assert!(SOURCE.contains("The development server is draining"));
}
