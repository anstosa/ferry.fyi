//! Runtime-owned composition of WSF notification callers and the serial push queue.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use super::{
    push_queue_submit::PushSendResult,
    push_queue_submit_async::{
        AsyncPushControlledResolveError, AsyncPushPreparationTask, AsyncPushProcessingTask,
        AsyncPushQueue, AsyncPushQueueEffects, AsyncPushQueueStateError, AsyncPushResolution,
        AsyncPushTaskController, AsyncPushTaskStateError, AwaitedPushReceipt, DetachedPushCustody,
        RunningAsyncPushQueueDrain,
    },
    wsf_bulletin_notifications::WsfBulletinDetachedPushCustody,
    wsf_notification_sql_recipients_port::{
        WsfNotificationQueueGateway, WsfNotificationQueueMessage,
    },
};

/// Supply distinct owned effects for queued status and later serial processing.
pub struct WsfNotificationAsyncQueueEffectPair<E> {
    preparation: E,
    processing: E,
}

impl<E> WsfNotificationAsyncQueueEffectPair<E> {
    /// Bind the two source phases before either can lose message custody.
    pub const fn new(preparation: E, processing: E) -> Self {
        Self {
            preparation,
            processing,
        }
    }
}

/// Create one fully owned effect pair before starting controller custody.
pub trait WsfNotificationAsyncQueueEffectsFactory {
    type Message: 'static;
    type Effects: AsyncPushQueueEffects<Message = Self::Message> + 'static;
    type Error;

    /// Build both phases without retaining the borrowed message.
    fn create_effect_pair(
        &mut self,
        message: &Self::Message,
    ) -> Result<WsfNotificationAsyncQueueEffectPair<Self::Effects>, Self::Error>;
}

/// Preserve a failed start message or one exact runtime ownership failure.
pub enum WsfNotificationAsyncQueueError<E, Message = WsfNotificationQueueMessage> {
    Effects { source: E, message: Message },
    Task(AsyncPushTaskStateError),
    Queue(AsyncPushQueueStateError),
    Resolve(AsyncPushControlledResolveError),
    MissingPreparation,
    MissingAdmittedMessage,
    MissingProcessing,
    MissingDrain,
    MissingAwaitedReceipt,
    MissingAwaitedResult,
    ResolutionMismatch,
    StaleRuntime,
}

/// Reject a second cooperative runtime owner without affecting queued work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfNotificationAsyncQueueRuntimeClaimError {
    AlreadyClaimed,
    GenerationExhausted,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum RuntimeTaskKey {
    Preparation(u64),
    Processing(u64),
    Drain,
}

#[derive(Default)]
struct RuntimeWakeState {
    members: BTreeSet<RuntimeTaskKey>,
    ready: VecDeque<RuntimeTaskKey>,
    runtime_waker: Option<Waker>,
}

#[derive(Default)]
struct RuntimeWakeQueue {
    state: Mutex<RuntimeWakeState>,
}

impl RuntimeWakeQueue {
    /// Schedule one task at most once until the runtime pops it.
    fn schedule(&self, task: RuntimeTaskKey) {
        let waker = {
            let mut state = self.state.lock().expect("runtime wake queue poisoned");
            // duplicate wakes do not create concurrent poll generations
            if !state.members.insert(task) {
                return;
            }
            state.ready.push_back(task);
            state.runtime_waker.clone()
        };
        // wake only after releasing the short scheduling lock
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Schedule only while the task's terminal handoff has not retired its waker.
    fn schedule_if_live(&self, task: RuntimeTaskKey, live: &AtomicBool) {
        let waker = {
            let mut state = self.state.lock().expect("runtime wake queue poisoned");
            // checking liveness under the same queue lock closes the retire race
            if !live.load(Ordering::Acquire) || !state.members.insert(task) {
                return;
            }
            state.ready.push_back(task);
            state.runtime_waker.clone()
        };
        // wake only after releasing the short scheduling lock
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Purge every queued wake for one terminal task identity.
    fn retire(&self, task: RuntimeTaskKey) {
        let mut state = self.state.lock().expect("runtime wake queue poisoned");
        state.members.remove(&task);
        state.ready.retain(|ready| *ready != task);
    }

    /// Pop one task and permit a later wake to schedule it again.
    fn pop(&self) -> Option<RuntimeTaskKey> {
        let mut state = self.state.lock().expect("runtime wake queue poisoned");
        let task = state.ready.pop_front()?;
        state.members.remove(&task);
        Some(task)
    }

    /// Retain only the current cooperative runtime executor waker.
    fn register_runtime(&self, waker: &Waker) {
        self.state
            .lock()
            .expect("runtime wake queue poisoned")
            .runtime_waker = Some(waker.clone());
    }

    /// Remove the released runtime executor without affecting scheduled task keys.
    fn clear_runtime(&self) {
        self.state
            .lock()
            .expect("runtime wake queue poisoned")
            .runtime_waker = None;
    }
}

struct RuntimeTaskWake {
    key: RuntimeTaskKey,
    live: AtomicBool,
    queue: Arc<RuntimeWakeQueue>,
}

impl RuntimeTaskWake {
    /// Construct one live wake authority for an exact monotonic task key.
    fn new(key: RuntimeTaskKey, queue: Arc<RuntimeWakeQueue>) -> Self {
        Self {
            key,
            live: AtomicBool::new(true),
            queue,
        }
    }

    /// Schedule only while this task still owns runtime custody.
    fn schedule(&self) {
        self.queue.schedule_if_live(self.key, &self.live);
    }

    /// Invalidate retained external wakers and purge wake-before-Ready duplicates.
    fn retire(&self) {
        self.live.store(false, Ordering::Release);
        self.queue.retire(self.key);
    }
}

impl Wake for RuntimeTaskWake {
    /// Reschedule the exact preparation or processing task that became runnable.
    fn wake(self: Arc<Self>) {
        self.schedule();
    }

    /// Reschedule without consuming the task-specific waker authority.
    fn wake_by_ref(self: &Arc<Self>) {
        self.schedule();
    }
}

#[derive(Clone, Copy)]
enum PreparationMode {
    Awaited(u64),
    Detached,
}

struct PreparationRecord<E> {
    mode: PreparationMode,
    processing_effects: E,
    task: AsyncPushPreparationTask,
    wake: Arc<RuntimeTaskWake>,
}

#[derive(Clone, Copy)]
enum AdmittedMode {
    Awaited {
        submission_id: u64,
        receipt: AwaitedPushReceipt,
    },
    Detached {
        custody: DetachedPushCustody,
    },
}

struct AdmittedRecord<E> {
    mode: AdmittedMode,
    processing_effects: E,
}

struct ProcessingRecord {
    mode: AdmittedMode,
    task: AsyncPushProcessingTask,
    wake: Arc<RuntimeTaskWake>,
}

struct AwaitedCallerState {
    abandoned: bool,
    result: Option<PushSendResult>,
    terminal_error: Option<AwaitedCallerTerminalError>,
    waker: Option<Waker>,
}

#[derive(Clone, Copy)]
enum AwaitedCallerTerminalError {
    MissingResult,
    ResolutionMismatch,
}

struct WsfNotificationAsyncQueueState<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    active_runtime: Option<u64>,
    admitted: VecDeque<AdmittedRecord<F::Effects>>,
    awaited: BTreeMap<u64, AwaitedCallerState>,
    controller: AsyncPushTaskController<F::Message>,
    drain: Option<RunningAsyncPushQueueDrain>,
    factory: F,
    next_runtime: u64,
    next_processing: u64,
    next_submission: u64,
    preparations: BTreeMap<u64, PreparationRecord<F::Effects>>,
    processings: BTreeMap<u64, ProcessingRecord>,
    queue: AsyncPushQueue<F::Message>,
    wakes: Arc<RuntimeWakeQueue>,
}

/// Own one process-local notification FIFO independently of individual callers.
pub struct WsfNotificationAsyncQueueGateway<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    state: Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
}

impl<F> WsfNotificationAsyncQueueGateway<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    /// Construct the sole queue plus its initially claimed cooperative runtime.
    pub fn new(factory: F) -> (Self, WsfNotificationAsyncQueueRuntime<F>) {
        let gateway = Self {
            state: Rc::new(RefCell::new(WsfNotificationAsyncQueueState {
                active_runtime: Some(1),
                admitted: VecDeque::new(),
                awaited: BTreeMap::new(),
                controller: AsyncPushTaskController::new(),
                drain: None,
                factory,
                next_runtime: 2,
                next_processing: 1,
                next_submission: 1,
                preparations: BTreeMap::new(),
                processings: BTreeMap::new(),
                queue: AsyncPushQueue::new(),
                wakes: Arc::new(RuntimeWakeQueue::default()),
            })),
        };
        let runtime = WsfNotificationAsyncQueueRuntime {
            completed: false,
            generation: 1,
            state: Rc::clone(&gateway.state),
        };
        (gateway, runtime)
    }

    /// Reclaim cooperative polling after the prior runtime handle was dropped.
    pub fn claim_runtime(
        &self,
    ) -> Result<WsfNotificationAsyncQueueRuntime<F>, WsfNotificationAsyncQueueRuntimeClaimError>
    {
        let mut state = self.state.borrow_mut();
        // one executor owns all controller poll generations at a time
        if state.active_runtime.is_some() {
            return Err(WsfNotificationAsyncQueueRuntimeClaimError::AlreadyClaimed);
        }
        let generation = state.next_runtime;
        state.next_runtime = state
            .next_runtime
            .checked_add(1)
            .ok_or(WsfNotificationAsyncQueueRuntimeClaimError::GenerationExhausted)?;
        state.active_runtime = Some(generation);
        Ok(WsfNotificationAsyncQueueRuntime {
            completed: false,
            generation,
            state: Rc::clone(&self.state),
        })
    }

    /// Start effect and controller custody before exposing any caller future.
    fn start_submission(
        &self,
        message: F::Message,
        awaited: bool,
    ) -> Result<u64, WsfNotificationAsyncQueueError<F::Error, F::Message>> {
        let (submission_id, wake) = {
            let mut state = self.state.borrow_mut();
            let effects = match state.factory.create_effect_pair(&message) {
                Ok(effects) => effects,
                Err(source) => {
                    return Err(WsfNotificationAsyncQueueError::Effects { source, message });
                }
            };
            let submission_id = state.next_submission;
            state.next_submission = state
                .next_submission
                .checked_add(1)
                .expect("notification submission identity space exhausted");
            let task = state
                .controller
                .start_preparation(message, effects.preparation);
            let wake = Arc::new(RuntimeTaskWake::new(
                RuntimeTaskKey::Preparation(submission_id),
                Arc::clone(&state.wakes),
            ));
            let mode = if awaited {
                state.awaited.insert(
                    submission_id,
                    AwaitedCallerState {
                        abandoned: false,
                        result: None,
                        terminal_error: None,
                        waker: None,
                    },
                );
                PreparationMode::Awaited(submission_id)
            } else {
                PreparationMode::Detached
            };
            state.preparations.insert(
                submission_id,
                PreparationRecord {
                    mode,
                    processing_effects: effects.processing,
                    task,
                    wake: Arc::clone(&wake),
                },
            );
            (submission_id, wake)
        };
        wake.schedule();
        Ok(submission_id)
    }

    /// Start an awaited message and expose only its independently retained result view.
    fn start_awaited(&self, message: F::Message) -> WsfNotificationAwaitedPush<F> {
        match self.start_submission(message, true) {
            Ok(submission_id) => WsfNotificationAwaitedPush {
                completed: false,
                start_error: None,
                state: Some(Rc::clone(&self.state)),
                submission_id: Some(submission_id),
            },
            Err(error) => WsfNotificationAwaitedPush {
                completed: false,
                start_error: Some(error),
                state: None,
                submission_id: None,
            },
        }
    }

    /// Start detached work without creating any caller result retention.
    fn start_detached_submission(
        &self,
        message: F::Message,
    ) -> Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>> {
        self.start_submission(message, false)?;
        Ok(())
    }
}

/// Await one caller result without owning preparation, provider, or drain custody.
pub struct WsfNotificationAwaitedPush<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    completed: bool,
    start_error: Option<WsfNotificationAsyncQueueError<F::Error, F::Message>>,
    state: Option<Rc<RefCell<WsfNotificationAsyncQueueState<F>>>>,
    submission_id: Option<u64>,
}

impl<F> Unpin for WsfNotificationAwaitedPush<F> where F: WsfNotificationAsyncQueueEffectsFactory {}

impl<F> Future for WsfNotificationAwaitedPush<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    type Output = Result<PushSendResult, WsfNotificationAsyncQueueError<F::Error, F::Message>>;

    /// Observe only caller result state while the independent runtime drives work.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // a synchronous factory failure retains the original message in its error
        if let Some(error) = this.start_error.take() {
            this.completed = true;
            return Poll::Ready(Err(error));
        }
        let state = this.state.as_ref().expect("started caller retains state");
        let submission_id = this.submission_id.expect("started caller retains identity");
        let mut state = state.borrow_mut();
        let Some(caller) = state.awaited.get_mut(&submission_id) else {
            this.completed = true;
            return Poll::Ready(Err(WsfNotificationAsyncQueueError::MissingAwaitedReceipt));
        };
        // terminal runtime failure never becomes a fabricated push outcome
        if let Some(error) = caller.terminal_error {
            state.awaited.remove(&submission_id);
            this.completed = true;
            return Poll::Ready(Err(match error {
                AwaitedCallerTerminalError::MissingResult => {
                    WsfNotificationAsyncQueueError::MissingAwaitedResult
                }
                AwaitedCallerTerminalError::ResolutionMismatch => {
                    WsfNotificationAsyncQueueError::ResolutionMismatch
                }
            }));
        }
        // finished results transfer only to the exact still-awaited caller
        if let Some(result) = caller.result.take() {
            state.awaited.remove(&submission_id);
            this.completed = true;
            return Poll::Ready(Ok(result));
        }
        caller.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

impl<F> Drop for WsfNotificationAwaitedPush<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    /// Abandon only result retention while leaving every runtime task owned.
    fn drop(&mut self) {
        // completed futures already transferred their result or start error
        if self.completed {
            return;
        }
        let (Some(state), Some(submission_id)) = (&self.state, self.submission_id) else {
            return;
        };
        let mut state = state.borrow_mut();
        let Some(caller) = state.awaited.get_mut(&submission_id) else {
            return;
        };
        caller.abandoned = true;
        caller.waker = None;
        // an already-terminal caller needs no retained result state
        if caller.result.is_some() || caller.terminal_error.is_some() {
            state.awaited.remove(&submission_id);
        }
    }
}

impl<F> WsfNotificationQueueGateway for WsfNotificationAsyncQueueGateway<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory<Message = WsfNotificationQueueMessage> + 'static,
{
    type Error = WsfNotificationAsyncQueueError<F::Error>;

    /// Start controller custody synchronously, then return a result-only caller future.
    fn submit_awaited(
        &mut self,
        message: WsfNotificationQueueMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
        self.start_awaited(message)
    }

    /// Start detached controller custody synchronously and return before queue admission.
    fn start_detached(
        &mut self,
        message: WsfNotificationQueueMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::Error> {
        self.start_detached_submission(message)?;
        Ok(WsfBulletinDetachedPushCustody::captured())
    }
}

/// Cooperatively drive the sole preparation, FIFO drain, and processing authority.
#[must_use = "dropping this handle pauses but does not cancel runtime-owned work"]
pub struct WsfNotificationAsyncQueueRuntime<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    completed: bool,
    generation: u64,
    state: Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
}

impl<F> Unpin for WsfNotificationAsyncQueueRuntime<F> where
    F: WsfNotificationAsyncQueueEffectsFactory
{
}

impl<F> Future for WsfNotificationAsyncQueueRuntime<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    type Output = Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>>;

    /// Drain every currently runnable task without holding gateway state across effect polls.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let wakes = {
            let state = this.state.borrow();
            // stale runtime handles never poll another generation's task ownership
            if state.active_runtime != Some(this.generation) {
                this.completed = true;
                return Poll::Ready(Err(WsfNotificationAsyncQueueError::StaleRuntime));
            }
            Arc::clone(&state.wakes)
        };
        wakes.register_runtime(context.waker());
        // run only explicitly scheduled tasks in wake/settlement order
        loop {
            let Some(task) = wakes.pop() else {
                return Poll::Pending;
            };
            let result = match task {
                RuntimeTaskKey::Preparation(submission_id) => {
                    poll_preparation(&this.state, submission_id, &wakes)
                }
                RuntimeTaskKey::Processing(submission_id) => {
                    poll_processing(&this.state, submission_id, &wakes)
                }
                RuntimeTaskKey::Drain => drive_drain(&this.state, &wakes),
            };
            // an error releases runtime polling but leaves controller/queue custody retained
            if let Err(error) = result {
                reschedule_retained_task(&this.state, task, &wakes);
                wakes.clear_runtime();
                this.state.borrow_mut().active_runtime = None;
                this.completed = true;
                return Poll::Ready(Err(error));
            }
        }
    }
}

/// Requeue only a task whose controller-to-runtime ownership record still exists.
fn reschedule_retained_task<F>(
    state: &Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
    task: RuntimeTaskKey,
    wakes: &Arc<RuntimeWakeQueue>,
) where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    match task {
        RuntimeTaskKey::Preparation(submission_id) => {
            let wake = state
                .borrow()
                .preparations
                .get(&submission_id)
                .map(|record| Arc::clone(&record.wake));
            // only still-owned preparation custody may be retried after runtime recovery
            if let Some(wake) = wake {
                wake.schedule();
            }
        }
        RuntimeTaskKey::Processing(processing_id) => {
            let wake = state
                .borrow()
                .processings
                .get(&processing_id)
                .map(|record| Arc::clone(&record.wake));
            // only still-owned processing custody may be retried after runtime recovery
            if let Some(wake) = wake {
                wake.schedule();
            }
        }
        RuntimeTaskKey::Drain => {
            // only a still-retained coalesced drain can be retried
            if state.borrow().drain.is_some() {
                wakes.schedule(RuntimeTaskKey::Drain);
            }
        }
    }
}

impl<F> Drop for WsfNotificationAsyncQueueRuntime<F>
where
    F: WsfNotificationAsyncQueueEffectsFactory,
{
    /// Release only this runtime generation while retaining all queued work.
    fn drop(&mut self) {
        // completed error paths already released runtime ownership
        if self.completed {
            return;
        }
        let mut state = self.state.borrow_mut();
        // release only the exact active runtime generation
        if state.active_runtime == Some(self.generation) {
            state.wakes.clear_runtime();
            state.active_runtime = None;
        }
    }
}

/// Poll one queued-status task with a task-specific settlement-order waker.
fn poll_preparation<F>(
    state: &Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
    submission_id: u64,
    wakes: &Arc<RuntimeWakeQueue>,
) -> Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    let (controller, task, wake) = {
        let state = state.borrow();
        let record = state
            .preparations
            .get(&submission_id)
            .ok_or(WsfNotificationAsyncQueueError::MissingPreparation)?;
        (
            state.controller.clone(),
            record.task,
            Arc::clone(&record.wake),
        )
    };
    let task_waker = Waker::from(Arc::clone(&wake));
    let mut context = Context::from_waker(&task_waker);
    let mut poller = Box::pin(
        controller
            .poll_preparation(task)
            .map_err(WsfNotificationAsyncQueueError::Task)?,
    );
    // pending work remains in the controller and will reschedule by exact task waker
    match poller.as_mut().poll(&mut context) {
        Poll::Pending => return Ok(()),
        Poll::Ready(result) => result.map_err(WsfNotificationAsyncQueueError::Task)?,
    }
    admit_preparation(state, submission_id, wakes)
}

/// Atomically admit one completed preparation and retain its processing effects in FIFO order.
fn admit_preparation<F>(
    state: &Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
    submission_id: u64,
    wakes: &Arc<RuntimeWakeQueue>,
) -> Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    let mut state = state.borrow_mut();
    let record = state
        .preparations
        .get(&submission_id)
        .ok_or(WsfNotificationAsyncQueueError::MissingPreparation)?;
    let controller = state.controller.clone();
    let mode = record.mode;
    let task = record.task;
    let wake = Arc::clone(&record.wake);
    let (mode, drain) = match mode {
        PreparationMode::Awaited(awaited_id) => {
            let submission = controller
                .admit_awaited(task, &mut state.queue)
                .map_err(WsfNotificationAsyncQueueError::Task)?;
            state
                .awaited
                .get(&awaited_id)
                .ok_or(WsfNotificationAsyncQueueError::MissingAwaitedReceipt)?;
            (
                AdmittedMode::Awaited {
                    submission_id: awaited_id,
                    receipt: submission.receipt,
                },
                submission.drain,
            )
        }
        PreparationMode::Detached => {
            let submission = controller
                .admit_detached(task, &mut state.queue)
                .map_err(WsfNotificationAsyncQueueError::Task)?;
            (
                AdmittedMode::Detached {
                    custody: submission.custody,
                },
                submission.drain,
            )
        }
    };
    let record = state
        .preparations
        .remove(&submission_id)
        .expect("admitted preparation record remains present");
    wake.retire();
    state.admitted.push_back(AdmittedRecord {
        mode,
        processing_effects: record.processing_effects,
    });
    let starts_drain = drain.is_some();
    // two drain handles would violate the sole queue-owner invariant
    if starts_drain && state.drain.is_some() {
        return Err(WsfNotificationAsyncQueueError::ResolutionMismatch);
    }
    // only the first admitted message creates the coalesced drain owner
    if let Some(drain) = drain {
        state.drain = Some(drain);
    }
    drop(state);
    // later admissions are discovered by the already-owned processing continuation
    if starts_drain {
        wakes.schedule(RuntimeTaskKey::Drain);
    }
    Ok(())
}

/// Start one FIFO processing task or finish the empty coalesced drain.
fn drive_drain<F>(
    state: &Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
    wakes: &Arc<RuntimeWakeQueue>,
) -> Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    let mut state = state.borrow_mut();
    let drain = state
        .drain
        .take()
        .ok_or(WsfNotificationAsyncQueueError::MissingDrain)?;
    // admitted metadata must exist before removing the corresponding queue message
    if state.admitted.is_empty() != (state.queue.unresolved_count() == 0) {
        state.drain = Some(drain);
        return Err(WsfNotificationAsyncQueueError::MissingAdmittedMessage);
    }
    let next = match drain.start_next(&mut state.queue) {
        Ok(next) => next,
        Err(error) => {
            state.drain = Some(drain);
            return Err(WsfNotificationAsyncQueueError::Queue(error));
        }
    };
    let Some(in_flight) = next else {
        // preserve drain custody if its final queue validation rejects
        if let Err(error) = drain.finish(&mut state.queue) {
            state.drain = Some(drain);
            return Err(WsfNotificationAsyncQueueError::Queue(error));
        }
        return Ok(());
    };
    let admitted = state
        .admitted
        .pop_front()
        .ok_or(WsfNotificationAsyncQueueError::MissingAdmittedMessage)?;
    let processing_id = state.next_processing;
    state.next_processing = state
        .next_processing
        .checked_add(1)
        .expect("notification processing identity space exhausted");
    let task = state
        .controller
        .start_processing(in_flight, admitted.processing_effects);
    let wake = Arc::new(RuntimeTaskWake::new(
        RuntimeTaskKey::Processing(processing_id),
        Arc::clone(wakes),
    ));
    state.processings.insert(
        processing_id,
        ProcessingRecord {
            mode: admitted.mode,
            task,
            wake: Arc::clone(&wake),
        },
    );
    state.drain = Some(drain);
    drop(state);
    wake.schedule();
    Ok(())
}

/// Poll one provider/status task and resolve its receipt before scheduling the next dequeue.
fn poll_processing<F>(
    state: &Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
    submission_id: u64,
    wakes: &Arc<RuntimeWakeQueue>,
) -> Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    let (controller, task, wake) = {
        let state = state.borrow();
        let record = state
            .processings
            .get(&submission_id)
            .ok_or(WsfNotificationAsyncQueueError::MissingProcessing)?;
        (
            state.controller.clone(),
            record.task,
            Arc::clone(&record.wake),
        )
    };
    let task_waker = Waker::from(Arc::clone(&wake));
    let mut context = Context::from_waker(&task_waker);
    let mut poller = Box::pin(
        controller
            .poll_processing(task)
            .map_err(WsfNotificationAsyncQueueError::Task)?,
    );
    // pending work remains in the controller and will reschedule by exact task waker
    match poller.as_mut().poll(&mut context) {
        Poll::Pending => return Ok(()),
        Poll::Ready(result) => result.map_err(WsfNotificationAsyncQueueError::Task)?,
    }
    resolve_processing(state, submission_id, wakes)
}

/// Transfer one completed result to its caller state and retain the drain for the next slot.
fn resolve_processing<F>(
    state: &Rc<RefCell<WsfNotificationAsyncQueueState<F>>>,
    submission_id: u64,
    wakes: &Arc<RuntimeWakeQueue>,
) -> Result<(), WsfNotificationAsyncQueueError<F::Error, F::Message>>
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    let (post_handoff, terminal_waker) = {
        let mut state = state.borrow_mut();
        let record = state
            .processings
            .get(&submission_id)
            .ok_or(WsfNotificationAsyncQueueError::MissingProcessing)?;
        let task = record.task;
        let mode = record.mode;
        let awaited_submission_id = match mode {
            AdmittedMode::Awaited { submission_id, .. } => Some(submission_id),
            AdmittedMode::Detached { .. } => None,
        };
        let wake = Arc::clone(&record.wake);
        let drain = state
            .drain
            .take()
            .ok_or(WsfNotificationAsyncQueueError::MissingDrain)?;
        // missing caller state is rejected before destructive controller resolution
        if let AdmittedMode::Awaited { submission_id, .. } = mode
            && !state.awaited.contains_key(&submission_id)
        {
            state.drain = Some(drain);
            return Err(WsfNotificationAsyncQueueError::MissingAwaitedReceipt);
        }
        let controller = state.controller.clone();
        let resolution = match controller.resolve_processing(task, &drain, &mut state.queue) {
            Ok(resolution) => resolution,
            Err(error) => {
                state.drain = Some(drain);
                return Err(WsfNotificationAsyncQueueError::Resolve(error));
            }
        };
        wake.retire();
        state.processings.remove(&submission_id);
        state.drain = Some(drain);
        let result = match (mode, resolution) {
            (
                AdmittedMode::Awaited {
                    submission_id,
                    receipt,
                },
                AsyncPushResolution::Awaited {
                    receipt: resolved_receipt,
                    result,
                },
            ) if receipt == resolved_receipt => {
                let queued_result = state.queue.take_awaited_result(receipt);
                let abandoned = state
                    .awaited
                    .get(&submission_id)
                    .expect("awaited caller was prevalidated")
                    .abandoned;
                match queued_result {
                    None => Err(WsfNotificationAsyncQueueError::MissingAwaitedResult),
                    // queue and controller copies must agree before either caller path continues
                    Some(queued_result) if queued_result != result => {
                        Err(WsfNotificationAsyncQueueError::ResolutionMismatch)
                    }
                    // abandoned callers discard the result without cancelling work
                    Some(_) if abandoned => {
                        state.awaited.remove(&submission_id);
                        Ok(None)
                    }
                    Some(queued_result) => {
                        let caller = state
                            .awaited
                            .get_mut(&submission_id)
                            .expect("awaited caller was prevalidated");
                        caller.result = Some(queued_result);
                        Ok(caller.waker.take())
                    }
                }
            }
            (
                AdmittedMode::Detached { custody },
                AsyncPushResolution::Detached {
                    custody: resolved_custody,
                    ..
                },
            ) if custody == resolved_custody => Ok(None),
            _ => Err(WsfNotificationAsyncQueueError::ResolutionMismatch),
        };
        // terminal mismatches still release any controller-produced awaited result storage
        if result.is_err()
            && let AsyncPushResolution::Awaited { receipt, .. } = resolution
        {
            let _discarded = state.queue.take_awaited_result(receipt);
        }
        let terminal_waker = match (&result, awaited_submission_id) {
            (Err(error), Some(submission_id)) => {
                let terminal_error = match error {
                    WsfNotificationAsyncQueueError::MissingAwaitedResult => {
                        AwaitedCallerTerminalError::MissingResult
                    }
                    _ => AwaitedCallerTerminalError::ResolutionMismatch,
                };
                let caller = state
                    .awaited
                    .get_mut(&submission_id)
                    .expect("awaited caller was prevalidated");
                // abandoned terminal callers retain no result or error state
                if caller.abandoned {
                    state.awaited.remove(&submission_id);
                    None
                } else {
                    caller.terminal_error = Some(terminal_error);
                    caller.waker.take()
                }
            }
            _ => None,
        };
        (result, terminal_waker)
    };
    // terminal caller error becomes observable even though the runtime also reports it
    if let Some(waker) = terminal_waker {
        waker.wake();
    }
    let waker = match post_handoff {
        Ok(waker) => waker,
        Err(error) => {
            // terminal post-handoff failure advances the drain without replaying the provider
            wakes.schedule(RuntimeTaskKey::Drain);
            return Err(error);
        }
    };
    // caller result becomes observable before the next dequeue is scheduled
    if let Some(waker) = waker {
        waker.wake();
    }
    wakes.schedule(RuntimeTaskKey::Drain);
    Ok(())
}

#[cfg(test)]
#[path = "wsf_notification_async_queue_gateway_tests.rs"]
mod tests;
