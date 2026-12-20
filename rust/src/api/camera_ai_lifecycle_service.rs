//! Own the source service's manual camera-AI start, reset, and close lifecycle.
//!
//! Configuration, durable storage, task execution, and cancellation remain behind
//! typed ports. The owner holds no synchronization guard across an asynchronous effect.

extern crate alloc;

use alloc::{boxed::Box, string::String, sync::Arc};
use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};
use std::sync::{Mutex, OnceLock};

use super::camera_ai_status_service::{CameraAiRuntimeConfiguration, CameraAiStatusInitialization};

/// A runtime-owned diagnostic task that remains tracked after its HTTP waiter leaves.
pub type CameraAiLifecycleTaskFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// Transfer the drain cancellation token to exactly one accepted task factory.
pub type CameraAiLifecycleTask<Drain> =
    Box<dyn FnOnce(Drain) -> CameraAiLifecycleTaskFuture + Send + 'static>;

/// Preserve only the public service failures selected by the TypeScript composition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CameraAiLifecycleFailure {
    Expected { status: u16, message: String },
    Unexpected,
}

impl CameraAiLifecycleFailure {
    /// Build one fixed diagnostic-store-compatible failure owned by the service.
    fn expected(status: u16, message: &'static str) -> Self {
        Self::Expected {
            status,
            message: message.into(),
        }
    }
}

/// Carry a durable run identifier beside the store-private handle used by execution.
#[derive(Debug)]
pub struct CameraAiDiagnosticRunClaim<Handle> {
    pub run_id: String,
    pub handle: Handle,
}

/// Expose cooperative cancellation without granting authority to replace its source.
pub trait CameraAiLifecycleCancellation: Clone + Send + Sync + 'static {
    /// Request cancellation idempotently.
    fn cancel(&self);

    /// Observe whether the owning source has requested cancellation.
    fn cancellation_requested(&self) -> bool;
}

/// Combine the local reset/close fence with application-drain cancellation.
#[derive(Clone, Debug)]
pub struct CameraAiRunCancellation<Manual, Drain> {
    manual: Manual,
    drain: Drain,
}

impl<Manual, Drain> CameraAiRunCancellation<Manual, Drain>
where
    Manual: CameraAiLifecycleCancellation,
    Drain: CameraAiLifecycleCancellation,
{
    /// Report either cancellation source without conflating their ownership.
    pub fn cancellation_requested(&self) -> bool {
        self.manual.cancellation_requested() || self.drain.cancellation_requested()
    }
}

/// Hold every physical or runtime-specific operation outside the lifecycle owner.
pub trait CameraAiLifecycleEffects: Send + Sync + 'static {
    type Error: Send + 'static;
    type Initialization: CameraAiStatusInitialization<Error = Self::Error> + Send + Sync + 'static;
    type ManualCancellation: CameraAiLifecycleCancellation;
    type DrainCancellation: CameraAiLifecycleCancellation;
    type Plan: Send + 'static;
    type Handle: Send + 'static;
    type TaskError;

    /// Read current credential-free readiness facts before claiming local singleflight.
    fn read_configuration(&self) -> CameraAiRuntimeConfiguration;

    /// Create one local reset/close cancellation source for an accepted start attempt.
    fn create_manual_cancellation(&self) -> Self::ManualCancellation;

    /// Report application background admission without starting any effect.
    fn can_start_background(&self) -> bool;

    /// Invoke the factory once and transfer its future before returning success.
    ///
    /// An error must not retain or execute the factory. After success the runtime must
    /// poll or drop the returned future so its settlement guard can release singleflight.
    fn issue_background_task(
        &self,
        task: CameraAiLifecycleTask<Self::DrainCancellation>,
    ) -> Result<(), Self::TaskError>;

    /// Start storage initialization once for this lifecycle owner.
    fn start_storage_initialization(&self) -> Self::Initialization;

    /// read and validate saved definitions before any durable run or paid operation.
    fn load_run_plan<'effect>(
        &'effect self,
        camera_id: Option<&'effect str>,
    ) -> impl Future<Output = Result<Option<Self::Plan>, Self::Error>> + Send + 'effect;

    /// Durably publish the active run before its identifier can reach the HTTP waiter.
    fn begin_run(
        &self,
    ) -> impl Future<Output = Result<CameraAiDiagnosticRunClaim<Self::Handle>, Self::Error>> + Send;

    /// Execute and terminalize one already-claimed run through held physical ports.
    fn execute_run(
        &self,
        claim: CameraAiDiagnosticRunClaim<Self::Handle>,
        plan: Self::Plan,
        cancellation: CameraAiRunCancellation<Self::ManualCancellation, Self::DrainCancellation>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Atomically publish a fresh diagnostic generation and remove fenced history.
    fn reset_storage(&self) -> impl Future<Output = Result<String, Self::Error>> + Send;

    /// Release initialized diagnostic storage after tracked work settles.
    fn close_storage(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Preserve only errors belonging to the retained diagnostic-store family.
    fn diagnostic_store_failure(error: &Self::Error) -> Option<(u16, String)>;
}

struct ActiveTask<Cancellation> {
    cancellation: Cancellation,
    completion: TaskCompletion,
    identity: Arc<()>,
}

struct LifecycleState<Cancellation> {
    active: Option<ActiveTask<Cancellation>>,
}

impl<Cancellation> Default for LifecycleState<Cancellation> {
    /// Construct one idle service without requiring a cancellation value.
    fn default() -> Self {
        Self { active: None }
    }
}

struct StartReceiptState {
    result: Option<Result<String, CameraAiLifecycleFailure>>,
    waiting: bool,
    waker: Option<Waker>,
}

/// Observe the durable start publication without owning or cancelling its task.
struct StartReceipt {
    shared: Arc<Mutex<StartReceiptState>>,
}

impl Future for StartReceipt {
    type Output = Result<String, CameraAiLifecycleFailure>;

    /// Return the sole publication or register one replacement waiter.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.shared.lock().expect("start receipt state poisoned");
        // consume the single result only after its background owner publishes it
        if let Some(result) = state.result.take() {
            state.waiting = false;
            state.waker = None;
            return Poll::Ready(result);
        }
        // replace stale executor identity without retaining duplicate wakeups
        if state
            .waker
            .as_ref()
            .is_none_or(|waker| !waker.will_wake(context.waker()))
        {
            state.waker = Some(context.waker().clone());
        }
        Poll::Pending
    }
}

impl Drop for StartReceipt {
    /// Release request memory without cancelling independently tracked work.
    fn drop(&mut self) {
        let released = {
            let mut state = self.shared.lock().expect("start receipt state poisoned");
            state.waiting = false;
            (state.result.take(), state.waker.take())
        };
        drop(released);
    }
}

#[derive(Clone)]
struct StartPublisher {
    shared: Arc<Mutex<StartReceiptState>>,
}

impl StartPublisher {
    /// Publish the first result and wake outside the receipt lock.
    fn publish(&self, value: Result<String, CameraAiLifecycleFailure>) {
        let waker = {
            let mut state = self.shared.lock().expect("start receipt state poisoned");
            // a returned or abandoned waiter cannot accept another publication
            if !state.waiting || state.result.is_some() {
                return;
            }
            state.result = Some(value);
            state.waker.take()
        };
        // executor callbacks never run while lifecycle synchronization is held
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// Create one cancellation-independent start receipt and its sole publisher.
fn start_channel() -> (StartReceipt, StartPublisher) {
    let shared = Arc::new(Mutex::new(StartReceiptState {
        result: None,
        waiting: true,
        waker: None,
    }));
    (
        StartReceipt {
            shared: Arc::clone(&shared),
        },
        StartPublisher { shared },
    )
}

#[derive(Default)]
struct TaskCompletionState {
    completed: bool,
    wakers: Vec<Waker>,
}

#[derive(Clone, Default)]
struct TaskCompletion {
    shared: Arc<Mutex<TaskCompletionState>>,
}

impl TaskCompletion {
    /// Publish settlement once and wake every current close waiter outside the lock.
    fn finish(&self) {
        let wakers = {
            let mut state = self.shared.lock().expect("task completion state poisoned");
            // duplicate task cleanup must not replay executor wakeups
            if state.completed {
                return;
            }
            state.completed = true;
            core::mem::take(&mut state.wakers)
        };
        // all registered close waiters observe the same terminal task state
        for waker in wakers {
            waker.wake();
        }
    }

    /// Create one independently pollable observer of task settlement.
    fn wait(&self) -> TaskCompletionWait {
        TaskCompletionWait {
            shared: Arc::clone(&self.shared),
        }
    }
}

struct TaskCompletionWait {
    shared: Arc<Mutex<TaskCompletionState>>,
}

impl Future for TaskCompletionWait {
    type Output = ();

    /// Complete immediately or retain one equivalent executor waker.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.shared.lock().expect("task completion state poisoned");
        // settled tasks never register another waiter
        if state.completed {
            return Poll::Ready(());
        }
        // concurrent close calls must all wake when the active task retires
        if !state
            .wakers
            .iter()
            .any(|waker| waker.will_wake(context.waker()))
        {
            state.wakers.push(context.waker().clone());
        }
        Poll::Pending
    }
}

/// Retire one task on success, error, unwind, executor cancellation, or task rejection.
struct TaskSettlementGuard<Cancellation> {
    completion: TaskCompletion,
    identity: Arc<()>,
    publisher: StartPublisher,
    state: Arc<Mutex<LifecycleState<Cancellation>>>,
    settled: bool,
}

impl<Cancellation> TaskSettlementGuard<Cancellation> {
    /// Release local singleflight after all tracked run effects settle.
    fn finish(&mut self) {
        // duplicate guard paths cannot retire a newer task identity
        if self.settled {
            return;
        }
        self.publisher
            .publish(Err(CameraAiLifecycleFailure::expected(
                503,
                "Diagnostic camera run failed",
            )));
        clear_matching_active(&self.state, &self.identity);
        self.completion.finish();
        self.settled = true;
    }
}

impl<Cancellation> Drop for TaskSettlementGuard<Cancellation> {
    /// Treat discarded runtime custody as failure rather than leaving singleflight stuck.
    fn drop(&mut self) {
        self.finish();
    }
}

/// Clear only the task identity that installed the current singleflight claim.
fn clear_matching_active<Cancellation>(
    state: &Mutex<LifecycleState<Cancellation>>,
    identity: &Arc<()>,
) {
    let mut state = state.lock().expect("camera AI lifecycle state poisoned");
    // a stale cleanup cannot clear a subsequently installed task
    if state
        .active
        .as_ref()
        .is_some_and(|active| Arc::ptr_eq(&active.identity, identity))
    {
        state.active = None;
    }
}

/// Stateful manual lifecycle owner with lock-free asynchronous effect boundaries.
pub struct CameraAiLifecycleService<E: CameraAiLifecycleEffects> {
    effects: Arc<E>,
    initialization: Arc<OnceLock<E::Initialization>>,
    state: Arc<Mutex<LifecycleState<E::ManualCancellation>>>,
}

impl<E: CameraAiLifecycleEffects> CameraAiLifecycleService<E> {
    /// Bind held ports without initializing storage or creating a task.
    pub fn new(effects: E) -> Self {
        Self {
            effects: Arc::new(effects),
            initialization: Arc::new(OnceLock::new()),
            state: Arc::new(Mutex::new(LifecycleState::default())),
        }
    }

    /// Establish memoized storage ownership without performing a run operation.
    pub async fn initialize(&self) -> Result<(), CameraAiLifecycleFailure> {
        self.initialization()
            .settle()
            .await
            .map_err(effect_failure::<E>)
    }

    /// start one tracked run and return only after its durable claim is published.
    pub async fn start(&self) -> Result<String, CameraAiLifecycleFailure> {
        self.start_selected(None).await
    }

    /// start one saved camera through the same tracked lifecycle and held physical ports.
    pub async fn start_camera(&self, camera_id: &str) -> Result<String, CameraAiLifecycleFailure> {
        self.start_selected(Some(camera_id.to_owned())).await
    }

    /// retain an optional saved selector through plan loading without changing lifecycle gates.
    async fn start_selected(
        &self,
        camera_id: Option<String>,
    ) -> Result<String, CameraAiLifecycleFailure> {
        let configuration = self.effects.read_configuration();
        // manual inference needs dedicated readiness but not automatic enablement
        if !configuration.configured {
            return Err(CameraAiLifecycleFailure::expected(
                412,
                "Configure the dedicated camera key, model and preprocessor first",
            ));
        }
        // preserve the source precedence before consulting application drain state
        if self.active() {
            return Err(CameraAiLifecycleFailure::expected(
                409,
                "A diagnostic run is already active",
            ));
        }
        // reject without constructing a task after application drain is visible
        if !self.effects.can_start_background() {
            return Err(CameraAiLifecycleFailure::expected(
                503,
                "The development server is draining",
            ));
        }

        let cancellation = self.effects.create_manual_cancellation();
        let completion = TaskCompletion::default();
        let identity = Arc::new(());
        // serialize competing accepted clicks before any asynchronous initialization
        {
            let mut state = self
                .state
                .lock()
                .expect("camera AI lifecycle state poisoned");
            // another caller may have installed its task after the first fast check
            if state.active.is_some() {
                return Err(CameraAiLifecycleFailure::expected(
                    409,
                    "A diagnostic run is already active",
                ));
            }
            state.active = Some(ActiveTask {
                cancellation: cancellation.clone(),
                completion: completion.clone(),
                identity: Arc::clone(&identity),
            });
        }

        let (receipt, publisher) = start_channel();
        let task_publisher = publisher.clone();
        let effects = Arc::clone(&self.effects);
        let initialization = Arc::clone(&self.initialization);
        let state = Arc::clone(&self.state);
        let task_identity = Arc::clone(&identity);
        let task_completion = completion.clone();
        let task: CameraAiLifecycleTask<E::DrainCancellation> = Box::new(move |drain| {
            let guard = TaskSettlementGuard {
                completion: task_completion,
                identity: task_identity,
                publisher: task_publisher,
                state,
                settled: false,
            };
            Box::pin(async move {
                let mut guard = guard;
                let cancellation = CameraAiRunCancellation {
                    manual: cancellation,
                    drain,
                };
                let initialized = initialization
                    .get_or_init(|| effects.start_storage_initialization())
                    .settle()
                    .await;
                // initialization failures are wrapped exactly like the source task body
                if let Err(error) = initialized {
                    guard
                        .publisher
                        .publish(Err(start_initialization_failure::<E>(error)));
                    guard.finish();
                    return;
                }
                // reset, close, and application drain all fence work before plan loading
                if cancellation.cancellation_requested() {
                    guard
                        .publisher
                        .publish(Err(CameraAiLifecycleFailure::expected(
                            503,
                            "Diagnostic initialization failed",
                        )));
                    guard.finish();
                    return;
                }
                let plan = match effects.load_run_plan(camera_id.as_deref()).await {
                    Ok(Some(plan)) => plan,
                    Ok(None) => {
                        guard
                            .publisher
                            .publish(Err(CameraAiLifecycleFailure::expected(
                                422,
                                "There are no enabled reviewed camera polygons",
                            )));
                        guard.finish();
                        return;
                    }
                    Err(error) => {
                        guard
                            .publisher
                            .publish(Err(start_initialization_failure::<E>(error)));
                        guard.finish();
                        return;
                    }
                };
                // no durable claim or physical execution may start after a readiness fence
                if cancellation.cancellation_requested() {
                    guard
                        .publisher
                        .publish(Err(CameraAiLifecycleFailure::expected(
                            503,
                            "Diagnostic initialization failed",
                        )));
                    guard.finish();
                    return;
                }
                let claim = match effects.begin_run().await {
                    Ok(claim) => claim,
                    Err(error) => {
                        guard
                            .publisher
                            .publish(Err(start_initialization_failure::<E>(error)));
                        guard.finish();
                        return;
                    }
                };
                // acknowledge only after task custody and the durable active claim both exist
                guard.publisher.publish(Ok(claim.run_id.clone()));
                let _run_result = effects.execute_run(claim, plan, cancellation).await;
                guard.finish();
            })
        });

        // task rejection closes the race between the earlier drain check and custody transfer
        if self.effects.issue_background_task(task).is_err() {
            publisher.publish(Err(CameraAiLifecycleFailure::expected(
                503,
                "Diagnostic camera run failed",
            )));
            clear_matching_active(&self.state, &identity);
            completion.finish();
        }
        receipt.await
    }

    /// Abort current cooperative effects, then atomically fence their durable generation.
    pub async fn reset(&self) -> Result<String, CameraAiLifecycleFailure> {
        let cancellation = self.active_cancellation();
        // cancellation is synchronous and always precedes initialization or reset storage
        if let Some(cancellation) = cancellation {
            cancellation.cancel();
        }
        self.initialize().await?;
        self.effects
            .reset_storage()
            .await
            .map_err(effect_failure::<E>)
    }

    /// Cancel and await tracked work before releasing already-initialized storage.
    pub async fn close(&self) -> Result<(), CameraAiLifecycleFailure> {
        let active = {
            let state = self
                .state
                .lock()
                .expect("camera AI lifecycle state poisoned");
            state
                .active
                .as_ref()
                .map(|active| (active.cancellation.clone(), active.completion.clone()))
        };
        // snapshot task custody before awaiting so no synchronization guard spans the wait
        if let Some((cancellation, completion)) = active {
            cancellation.cancel();
            completion.wait().await;
        }
        // an unused service must not initialize storage merely to close it
        if self.initialization.get().is_some() {
            self.effects
                .close_storage()
                .await
                .map_err(effect_failure::<E>)?;
        }
        Ok(())
    }

    /// Return the memoized initialization receipt, creating it synchronously once.
    fn initialization(&self) -> &E::Initialization {
        self.initialization
            .get_or_init(|| self.effects.start_storage_initialization())
    }

    /// Observe process-local singleflight without retaining task authority.
    fn active(&self) -> bool {
        self.state
            .lock()
            .expect("camera AI lifecycle state poisoned")
            .active
            .is_some()
    }

    /// Clone only the current task's cooperative cancellation source.
    fn active_cancellation(&self) -> Option<E::ManualCancellation> {
        self.state
            .lock()
            .expect("camera AI lifecycle state poisoned")
            .active
            .as_ref()
            .map(|active| active.cancellation.clone())
    }
}

/// Preserve a known diagnostic-store failure and hide every unrelated effect error.
fn effect_failure<E: CameraAiLifecycleEffects>(error: E::Error) -> CameraAiLifecycleFailure {
    E::diagnostic_store_failure(&error)
        .map_or(CameraAiLifecycleFailure::Unexpected, |(status, message)| {
            CameraAiLifecycleFailure::Expected { status, message }
        })
}

/// Wrap unknown pre-ack task failures in the source's fixed initialization error.
fn start_initialization_failure<E: CameraAiLifecycleEffects>(
    error: E::Error,
) -> CameraAiLifecycleFailure {
    E::diagnostic_store_failure(&error).map_or_else(
        || CameraAiLifecycleFailure::expected(503, "Diagnostic initialization failed"),
        |(status, message)| CameraAiLifecycleFailure::Expected { status, message },
    )
}

#[cfg(test)]
#[path = "camera_ai_lifecycle_service_tests.rs"]
mod tests;
