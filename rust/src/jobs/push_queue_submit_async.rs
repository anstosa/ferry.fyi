//! Cooperative async custody for the process-local serial push queue.

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    task::{Context, Poll},
};

use super::push_queue_submit::{
    PUSH_INITIAL_RETRY_TIME_MS, PUSH_MAX_RETRY_TIME_MS, PushNotSubmittedReason,
    PushNotificationFinishedStatus, PushNotificationPolicy, PushProviderFailure, PushSendResult,
};

/// Create owned effect futures so no queue or port borrow survives an await.
pub trait AsyncPushQueueEffects {
    type Error;
    type Message;

    /// Start the best-effort queued-status write.
    fn notification_queued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static;

    /// Start the best-effort dequeued-status write.
    fn notification_dequeued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static;

    /// Start the best-effort finished-status write.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static;

    /// Start one final-policy read immediately before a provider attempt.
    fn read_notification_policy(
        &mut self,
    ) -> impl Future<Output = Result<PushNotificationPolicy, Self::Error>> + 'static;

    /// Start one provider attempt without retaining the message borrow.
    fn send_provider(
        &mut self,
        message: &Self::Message,
    ) -> impl Future<Output = Result<(), PushProviderFailure>> + 'static;

    /// Copy only the internal subject eligible for permanent-token cleanup.
    fn message_user_id(&mut self, message: &Self::Message) -> Option<String>;

    /// Start the best-effort rejected-token cleanup.
    fn clear_rejected_token(
        &mut self,
        user_id: String,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static;

    /// Start one exact doubled retry delay.
    fn delay_milliseconds(&mut self, delay_ms: u64) -> impl Future<Output = ()> + 'static;

    /// Log a retry without provider, token, or message contents.
    fn log_temporary_retry(&mut self, delay_ms: u64);

    /// Log terminal exhaustion without provider, token, or message contents.
    fn log_retry_exhausted(&mut self);
}

/// Hold a message only after its independent queued-status attempt settles.
pub struct PreparedAsyncPush<Message> {
    message: Message,
}

/// Await queued observability inside controller-owned task custody.
async fn prepare_async_push<E>(message: E::Message, mut effects: E) -> PreparedAsyncPush<E::Message>
where
    E: AsyncPushQueueEffects,
{
    let _queued_status = effects.notification_queued().await;
    PreparedAsyncPush { message }
}

struct ControlledAsyncPushTask<Output> {
    active_poller: Option<u64>,
    next_poller: u64,
    state: ControlledAsyncPushTaskState<Output>,
}

enum ControlledAsyncPushTaskState<Output> {
    Running(Rc<RefCell<Pin<Box<dyn Future<Output = Output>>>>>),
    Completed(Output),
}

struct AsyncPushTaskControllerInner<Message> {
    controller_id: u64,
    next_task: u64,
    preparations: BTreeMap<u64, ControlledAsyncPushTask<PreparedAsyncPush<Message>>>,
    processings: BTreeMap<u64, ControlledAsyncPushTask<ProcessedAsyncPush>>,
}

/// Identify one controller-owned queued-status task.
#[must_use = "retain this preparation task until queue admission"]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AsyncPushPreparationTask {
    controller_id: u64,
    sequence: u64,
}

/// Identify one controller-owned provider/status task.
#[must_use = "retain this processing task until caller resolution"]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AsyncPushProcessingTask {
    controller_id: u64,
    sequence: u64,
}

/// Reject cross-controller, stale, or concurrently polled task handles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AsyncPushTaskStateError {
    WrongController,
    UnknownTask,
    PollerAlreadyActive,
    StalePoller,
    TaskPending,
}

/// Preserve task custody when queue validation rejects a completed handoff.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AsyncPushControlledResolveError {
    Task(AsyncPushTaskStateError),
    Queue(AsyncPushQueueStateError),
}

static NEXT_ASYNC_PUSH_TASK_CONTROLLER_ID: AtomicU64 = AtomicU64::new(1);

/// Retain cooperative preparation and processing futures independently of poll handles.
pub struct AsyncPushTaskController<Message> {
    inner: Rc<RefCell<AsyncPushTaskControllerInner<Message>>>,
}

impl<Message> Clone for AsyncPushTaskController<Message> {
    /// Clone only the process-local controller ownership cell.
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<Message> AsyncPushTaskController<Message> {
    /// Construct one process-local non-durable task owner.
    pub fn new() -> Self {
        let controller_id = NEXT_ASYNC_PUSH_TASK_CONTROLLER_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |identity| {
                identity.checked_add(1)
            })
            .expect("async push task controller identity space exhausted");
        Self {
            inner: Rc::new(RefCell::new(AsyncPushTaskControllerInner {
                controller_id,
                next_task: 1,
                preparations: BTreeMap::new(),
                processings: BTreeMap::new(),
            })),
        }
    }

    /// Start queued observability while retaining the message if a poller is dropped.
    pub fn start_preparation<E>(&self, message: Message, effects: E) -> AsyncPushPreparationTask
    where
        E: AsyncPushQueueEffects<Message = Message> + 'static,
        Message: 'static,
    {
        let mut inner = self.inner.borrow_mut();
        let sequence = inner.next_task;
        inner.next_task = inner
            .next_task
            .checked_add(1)
            .expect("async push task sequence space exhausted");
        inner.preparations.insert(
            sequence,
            ControlledAsyncPushTask {
                active_poller: None,
                next_poller: 1,
                state: ControlledAsyncPushTaskState::Running(Rc::new(RefCell::new(Box::pin(
                    prepare_async_push(message, effects),
                )))),
            },
        );
        AsyncPushPreparationTask {
            controller_id: inner.controller_id,
            sequence,
        }
    }

    /// Start provider/status processing while retaining in-flight custody if a poller is dropped.
    pub fn start_processing<E>(
        &self,
        in_flight: InFlightAsyncPush<Message>,
        effects: E,
    ) -> AsyncPushProcessingTask
    where
        E: AsyncPushQueueEffects<Message = Message> + 'static,
        Message: 'static,
    {
        let mut inner = self.inner.borrow_mut();
        let sequence = inner.next_task;
        inner.next_task = inner
            .next_task
            .checked_add(1)
            .expect("async push task sequence space exhausted");
        inner.processings.insert(
            sequence,
            ControlledAsyncPushTask {
                active_poller: None,
                next_poller: 1,
                state: ControlledAsyncPushTaskState::Running(Rc::new(RefCell::new(Box::pin(
                    process_async_push(in_flight, effects),
                )))),
            },
        );
        AsyncPushProcessingTask {
            controller_id: inner.controller_id,
            sequence,
        }
    }

    /// Claim one exclusive preparation poller without moving its underlying future.
    pub fn poll_preparation(
        &self,
        task: AsyncPushPreparationTask,
    ) -> Result<AsyncPushPreparationPoller<Message>, AsyncPushTaskStateError> {
        let mut inner = self.inner.borrow_mut();
        // a task identifier never crosses controller ownership
        if task.controller_id != inner.controller_id {
            return Err(AsyncPushTaskStateError::WrongController);
        }
        let Some(entry) = inner.preparations.get_mut(&task.sequence) else {
            return Err(AsyncPushTaskStateError::UnknownTask);
        };
        // only one runtime poller may own a task's waker at a time
        if entry.active_poller.is_some() {
            return Err(AsyncPushTaskStateError::PollerAlreadyActive);
        }
        let generation = entry.next_poller;
        entry.next_poller = entry
            .next_poller
            .checked_add(1)
            .expect("async push preparation poller space exhausted");
        entry.active_poller = Some(generation);
        Ok(AsyncPushPreparationPoller {
            completed: false,
            controller: self.clone(),
            generation,
            task,
        })
    }

    /// Claim one exclusive processing poller without moving its underlying future.
    pub fn poll_processing(
        &self,
        task: AsyncPushProcessingTask,
    ) -> Result<AsyncPushProcessingPoller<Message>, AsyncPushTaskStateError> {
        let mut inner = self.inner.borrow_mut();
        // a task identifier never crosses controller ownership
        if task.controller_id != inner.controller_id {
            return Err(AsyncPushTaskStateError::WrongController);
        }
        let Some(entry) = inner.processings.get_mut(&task.sequence) else {
            return Err(AsyncPushTaskStateError::UnknownTask);
        };
        // only one runtime poller may own a task's waker at a time
        if entry.active_poller.is_some() {
            return Err(AsyncPushTaskStateError::PollerAlreadyActive);
        }
        let generation = entry.next_poller;
        entry.next_poller = entry
            .next_poller
            .checked_add(1)
            .expect("async push processing poller space exhausted");
        entry.active_poller = Some(generation);
        Ok(AsyncPushProcessingPoller {
            completed: false,
            controller: self.clone(),
            generation,
            task,
        })
    }

    /// Atomically move one completed preparation into awaited queue custody.
    pub fn admit_awaited(
        &self,
        task: AsyncPushPreparationTask,
        queue: &mut AsyncPushQueue<Message>,
    ) -> Result<AwaitedPushSubmission, AsyncPushTaskStateError> {
        let prepared = self.take_completed_preparation(task)?;
        Ok(prepared.admit_awaited(queue))
    }

    /// Atomically move one completed preparation into detached queue custody.
    pub fn admit_detached(
        &self,
        task: AsyncPushPreparationTask,
        queue: &mut AsyncPushQueue<Message>,
    ) -> Result<DetachedPushSubmission, AsyncPushTaskStateError> {
        let prepared = self.take_completed_preparation(task)?;
        Ok(prepared.admit_detached(queue))
    }

    /// Resolve one completed processing task without removing it on queue validation failure.
    pub fn resolve_processing(
        &self,
        task: AsyncPushProcessingTask,
        drain: &RunningAsyncPushQueueDrain,
        queue: &mut AsyncPushQueue<Message>,
    ) -> Result<AsyncPushResolution, AsyncPushControlledResolveError> {
        let mut inner = self.inner.borrow_mut();
        // a task identifier never crosses controller ownership
        if task.controller_id != inner.controller_id {
            return Err(AsyncPushControlledResolveError::Task(
                AsyncPushTaskStateError::WrongController,
            ));
        }
        let Some(entry) = inner.processings.get_mut(&task.sequence) else {
            return Err(AsyncPushControlledResolveError::Task(
                AsyncPushTaskStateError::UnknownTask,
            ));
        };
        // handoff waits until no poll generation owns the task's waker
        if entry.active_poller.is_some() {
            return Err(AsyncPushControlledResolveError::Task(
                AsyncPushTaskStateError::PollerAlreadyActive,
            ));
        }
        let ControlledAsyncPushTaskState::Completed(processed) = &mut entry.state else {
            return Err(AsyncPushControlledResolveError::Task(
                AsyncPushTaskStateError::TaskPending,
            ));
        };
        let resolution = drain
            .resolve(queue, processed)
            .map_err(AsyncPushControlledResolveError::Queue)?;
        inner.processings.remove(&task.sequence);
        Ok(resolution)
    }

    /// Remove a completed preparation only inside its synchronous queue handoff.
    fn take_completed_preparation(
        &self,
        task: AsyncPushPreparationTask,
    ) -> Result<PreparedAsyncPush<Message>, AsyncPushTaskStateError> {
        let mut inner = self.inner.borrow_mut();
        // a task identifier never crosses controller ownership
        if task.controller_id != inner.controller_id {
            return Err(AsyncPushTaskStateError::WrongController);
        }
        let Some(entry) = inner.preparations.get(&task.sequence) else {
            return Err(AsyncPushTaskStateError::UnknownTask);
        };
        // handoff waits until no poll generation owns the task's waker
        if entry.active_poller.is_some() {
            return Err(AsyncPushTaskStateError::PollerAlreadyActive);
        }
        // incomplete preparations remain controller-owned
        if matches!(entry.state, ControlledAsyncPushTaskState::Running(_)) {
            return Err(AsyncPushTaskStateError::TaskPending);
        }
        let entry = inner
            .preparations
            .remove(&task.sequence)
            .expect("validated preparation task remains present");
        match entry.state {
            ControlledAsyncPushTaskState::Completed(prepared) => Ok(prepared),
            ControlledAsyncPushTaskState::Running(_) => {
                unreachable!("validated preparation task is complete")
            }
        }
    }
}

impl<Message> Default for AsyncPushTaskController<Message> {
    /// Preserve one empty process-local task owner.
    fn default() -> Self {
        Self::new()
    }
}

/// Poll queued-status preparation while the controller retains cancellation custody.
#[must_use = "dropping the poller pauses rather than cancels its controller-owned task"]
pub struct AsyncPushPreparationPoller<Message> {
    completed: bool,
    controller: AsyncPushTaskController<Message>,
    generation: u64,
    task: AsyncPushPreparationTask,
}

impl<Message> Future for AsyncPushPreparationPoller<Message> {
    type Output = Result<(), AsyncPushTaskStateError>;

    /// Poll one stored task without retaining the controller cell borrow across Pending.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let future = {
            let mut inner = this.controller.inner.borrow_mut();
            // reject a stale or foreign poller without touching another task
            if this.task.controller_id != inner.controller_id {
                return Poll::Ready(Err(AsyncPushTaskStateError::WrongController));
            }
            let Some(entry) = inner.preparations.get_mut(&this.task.sequence) else {
                return Poll::Ready(Err(AsyncPushTaskStateError::UnknownTask));
            };
            // a replaced poller cannot consume this task's output
            if entry.active_poller != Some(this.generation) {
                return Poll::Ready(Err(AsyncPushTaskStateError::StalePoller));
            }
            match &entry.state {
                ControlledAsyncPushTaskState::Running(future) => Rc::clone(future),
                ControlledAsyncPushTaskState::Completed(_) => {
                    entry.active_poller = None;
                    this.completed = true;
                    return Poll::Ready(Ok(()));
                }
            }
        };
        let result = {
            let mut future = future.borrow_mut();
            future.as_mut().poll(context)
        };
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(prepared) => {
                let mut inner = this.controller.inner.borrow_mut();
                let Some(entry) = inner.preparations.get_mut(&this.task.sequence) else {
                    return Poll::Ready(Err(AsyncPushTaskStateError::UnknownTask));
                };
                // retain completed custody and release the exact successful poll generation
                if entry.active_poller != Some(this.generation) {
                    return Poll::Ready(Err(AsyncPushTaskStateError::StalePoller));
                }
                entry.state = ControlledAsyncPushTaskState::Completed(prepared);
                entry.active_poller = None;
                this.completed = true;
                Poll::Ready(Ok(()))
            }
        }
    }
}

impl<Message> Drop for AsyncPushPreparationPoller<Message> {
    /// Release only this poll generation while leaving the future stored for resumption.
    fn drop(&mut self) {
        // completed tasks already released their active poll generation
        if self.completed {
            return;
        }
        let mut inner = self.controller.inner.borrow_mut();
        // a foreign or already-completed task needs no release
        if self.task.controller_id != inner.controller_id {
            return;
        }
        let Some(entry) = inner.preparations.get_mut(&self.task.sequence) else {
            return;
        };
        // release only the exact active generation
        if entry.active_poller == Some(self.generation) {
            entry.active_poller = None;
        }
    }
}

/// Poll provider/status processing while the controller retains cancellation custody.
#[must_use = "dropping the poller pauses rather than cancels its controller-owned task"]
pub struct AsyncPushProcessingPoller<Message> {
    completed: bool,
    controller: AsyncPushTaskController<Message>,
    generation: u64,
    task: AsyncPushProcessingTask,
}

impl<Message> Future for AsyncPushProcessingPoller<Message> {
    type Output = Result<(), AsyncPushTaskStateError>;

    /// Poll one stored task without retaining the controller cell borrow across Pending.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let future = {
            let mut inner = this.controller.inner.borrow_mut();
            // reject a stale or foreign poller without touching another task
            if this.task.controller_id != inner.controller_id {
                return Poll::Ready(Err(AsyncPushTaskStateError::WrongController));
            }
            let Some(entry) = inner.processings.get_mut(&this.task.sequence) else {
                return Poll::Ready(Err(AsyncPushTaskStateError::UnknownTask));
            };
            // a replaced poller cannot consume this task's output
            if entry.active_poller != Some(this.generation) {
                return Poll::Ready(Err(AsyncPushTaskStateError::StalePoller));
            }
            match &entry.state {
                ControlledAsyncPushTaskState::Running(future) => Rc::clone(future),
                ControlledAsyncPushTaskState::Completed(_) => {
                    entry.active_poller = None;
                    this.completed = true;
                    return Poll::Ready(Ok(()));
                }
            }
        };
        let result = {
            let mut future = future.borrow_mut();
            future.as_mut().poll(context)
        };
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(processed) => {
                let mut inner = this.controller.inner.borrow_mut();
                let Some(entry) = inner.processings.get_mut(&this.task.sequence) else {
                    return Poll::Ready(Err(AsyncPushTaskStateError::UnknownTask));
                };
                // retain completed custody and release the exact successful poll generation
                if entry.active_poller != Some(this.generation) {
                    return Poll::Ready(Err(AsyncPushTaskStateError::StalePoller));
                }
                entry.state = ControlledAsyncPushTaskState::Completed(processed);
                entry.active_poller = None;
                this.completed = true;
                Poll::Ready(Ok(()))
            }
        }
    }
}

impl<Message> Drop for AsyncPushProcessingPoller<Message> {
    /// Release only this poll generation while leaving the future stored for resumption.
    fn drop(&mut self) {
        // completed tasks already released their active poll generation
        if self.completed {
            return;
        }
        let mut inner = self.controller.inner.borrow_mut();
        // a foreign or already-completed task needs no release
        if self.task.controller_id != inner.controller_id {
            return;
        }
        let Some(entry) = inner.processings.get_mut(&self.task.sequence) else {
            return;
        };
        // release only the exact active generation
        if entry.active_poller == Some(self.generation) {
            entry.active_poller = None;
        }
    }
}

/// Identify one awaited caller result without exposing message contents.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AwaitedPushReceipt {
    queue_id: u64,
    sequence: u64,
}

/// Prove that a detached caller transferred its promise custody to this queue.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DetachedPushCustody {
    queue_id: u64,
    sequence: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AsyncPushDrainToken {
    queue_id: u64,
    sequence: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AsyncPushReceipt {
    Awaited(AwaitedPushReceipt),
    Detached(DetachedPushCustody),
}

struct QueuedAsyncPush<Message> {
    message: Message,
    receipt: AsyncPushReceipt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AwaitedReceiptState {
    Pending,
    Resolved(PushSendResult),
    Abandoned,
}

static NEXT_ASYNC_PUSH_QUEUE_ID: AtomicU64 = AtomicU64::new(1);

/// Hold one process-local non-durable FIFO and its explicit in-flight fence.
pub struct AsyncPushQueue<Message> {
    active_drain: Option<AsyncPushDrainToken>,
    awaited_states: BTreeMap<AwaitedPushReceipt, AwaitedReceiptState>,
    in_flight: Option<AsyncPushReceipt>,
    messages: VecDeque<QueuedAsyncPush<Message>>,
    next_drain_token: u64,
    next_receipt: u64,
    queue_id: u64,
}

impl<Message> AsyncPushQueue<Message> {
    /// Construct the source-equivalent empty queue and false draining flag.
    pub fn new() -> Self {
        let queue_id = NEXT_ASYNC_PUSH_QUEUE_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |identity| {
                identity.checked_add(1)
            })
            .expect("async push queue identity space exhausted");
        Self {
            active_drain: None,
            awaited_states: BTreeMap::new(),
            in_flight: None,
            messages: VecDeque::new(),
            next_drain_token: 1,
            next_receipt: 1,
            queue_id,
        }
    }

    /// Count every admitted message whose caller result is not resolved yet.
    pub fn unresolved_count(&self) -> usize {
        self.messages.len() + usize::from(self.in_flight.is_some())
    }

    /// Report whether one source-coalesced invocation owns draining.
    pub const fn is_draining(&self) -> bool {
        self.active_drain.is_some()
    }

    /// Take one awaited caller result only after finished-status settlement.
    pub fn take_awaited_result(&mut self, receipt: AwaitedPushReceipt) -> Option<PushSendResult> {
        // a receipt from another process-local queue never aliases this map
        if receipt.queue_id != self.queue_id {
            return None;
        }
        match self.awaited_states.get(&receipt).copied() {
            Some(AwaitedReceiptState::Resolved(result)) => {
                self.awaited_states.remove(&receipt);
                Some(result)
            }
            _ => None,
        }
    }

    /// Abandon an awaited caller result while retaining admitted queue custody.
    pub fn abandon_awaited_receipt(
        &mut self,
        receipt: AwaitedPushReceipt,
    ) -> Result<(), AsyncPushQueueStateError> {
        // reject cross-queue abandonment without creating unbounded state
        if receipt.queue_id != self.queue_id {
            return Err(AsyncPushQueueStateError::WrongReceiptQueue);
        }
        let Some(state) = self.awaited_states.get_mut(&receipt) else {
            return Err(AsyncPushQueueStateError::UnknownReceipt);
        };
        // a resolved result can be dropped immediately; pending work stays marked only until resolve
        if matches!(state, AwaitedReceiptState::Resolved(_)) {
            self.awaited_states.remove(&receipt);
        } else {
            *state = AwaitedReceiptState::Abandoned;
        }
        Ok(())
    }

    /// Allocate one process-local receipt without token or message data.
    fn next_receipt(&mut self) -> u64 {
        let receipt = self.next_receipt;
        self.next_receipt = self
            .next_receipt
            .checked_add(1)
            .expect("async push receipt space exhausted");
        receipt
    }

    /// Start a drain only when no earlier admission already owns it.
    fn start_drain(&mut self) -> Option<RunningAsyncPushQueueDrain> {
        // later admissions join the current owner
        if self.active_drain.is_some() {
            return None;
        }
        let token = AsyncPushDrainToken {
            queue_id: self.queue_id,
            sequence: self.next_drain_token,
        };
        self.next_drain_token = self
            .next_drain_token
            .checked_add(1)
            .expect("async push drain token space exhausted");
        self.active_drain = Some(token);
        Some(RunningAsyncPushQueueDrain { token })
    }
}

impl<Message> Default for AsyncPushQueue<Message> {
    /// Preserve the module-level empty queue state.
    fn default() -> Self {
        Self::new()
    }
}

/// Return an awaited receipt and optional ownership of the coalesced drain.
#[must_use = "awaited submissions retain a caller receipt"]
pub struct AwaitedPushSubmission {
    pub drain: Option<RunningAsyncPushQueueDrain>,
    pub receipt: AwaitedPushReceipt,
}

/// Return detached custody and optional ownership of the coalesced drain.
#[must_use = "detached submissions retain runtime custody"]
pub struct DetachedPushSubmission {
    pub custody: DetachedPushCustody,
    pub drain: Option<RunningAsyncPushQueueDrain>,
}

impl<Message> PreparedAsyncPush<Message> {
    /// Admit one message whose WSF or admin caller awaits its final result.
    pub fn admit_awaited(self, queue: &mut AsyncPushQueue<Message>) -> AwaitedPushSubmission {
        let receipt = AwaitedPushReceipt {
            queue_id: queue.queue_id,
            sequence: queue.next_receipt(),
        };
        queue
            .awaited_states
            .insert(receipt, AwaitedReceiptState::Pending);
        queue.messages.push_back(QueuedAsyncPush {
            message: self.message,
            receipt: AsyncPushReceipt::Awaited(receipt),
        });
        AwaitedPushSubmission {
            drain: queue.start_drain(),
            receipt,
        }
    }

    /// Admit one bulletin message after its caller detached the returned promise.
    pub fn admit_detached(self, queue: &mut AsyncPushQueue<Message>) -> DetachedPushSubmission {
        let custody = DetachedPushCustody {
            queue_id: queue.queue_id,
            sequence: queue.next_receipt(),
        };
        queue.messages.push_back(QueuedAsyncPush {
            message: self.message,
            receipt: AsyncPushReceipt::Detached(custody),
        });
        DetachedPushSubmission {
            custody,
            drain: queue.start_drain(),
        }
    }
}

/// Reject queue/drain misuse without silently dropping admitted work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AsyncPushQueueStateError {
    WrongDrain,
    WrongReceiptQueue,
    UnknownReceipt,
    MessageInFlight,
    NoMessageInFlight,
    WrongMessage,
    AlreadyResolved,
    QueueNotEmpty,
}

/// Own one dequeued message while the queue remains independently mutable.
#[must_use = "an in-flight message must settle and resolve before the next dequeue"]
pub struct InFlightAsyncPush<Message> {
    drain: AsyncPushDrainToken,
    message: Message,
    receipt: AsyncPushReceipt,
}

/// Hold a completed provider result until its caller receipt is synchronously resolved.
#[must_use = "a processed message must resolve before the next dequeue"]
pub struct ProcessedAsyncPush {
    drain: AsyncPushDrainToken,
    receipt: AsyncPushReceipt,
    resolved: bool,
    result: PushSendResult,
}

/// Distinguish an awaited caller resolution from a detached internal completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AsyncPushResolution {
    Awaited {
        receipt: AwaitedPushReceipt,
        result: PushSendResult,
    },
    Detached {
        custody: DetachedPushCustody,
        result: PushSendResult,
    },
}

/// Fence the sole serial drain owner while allowing queue mutation between awaits.
#[derive(Debug, Eq, PartialEq)]
pub struct RunningAsyncPushQueueDrain {
    token: AsyncPushDrainToken,
}

impl RunningAsyncPushQueueDrain {
    /// Dequeue at most one message and release the queue borrow before effects begin.
    pub fn start_next<Message>(
        &self,
        queue: &mut AsyncPushQueue<Message>,
    ) -> Result<Option<InFlightAsyncPush<Message>>, AsyncPushQueueStateError> {
        // reject a drain handle from another ownership generation
        if queue.active_drain != Some(self.token) {
            return Err(AsyncPushQueueStateError::WrongDrain);
        }
        // caller resolution must precede the next source dequeue
        if queue.in_flight.is_some() {
            return Err(AsyncPushQueueStateError::MessageInFlight);
        }
        let Some(queued) = queue.messages.pop_front() else {
            return Ok(None);
        };
        queue.in_flight = Some(queued.receipt);
        Ok(Some(InFlightAsyncPush {
            drain: self.token,
            message: queued.message,
            receipt: queued.receipt,
        }))
    }

    /// Resolve one processed receipt after its finished-status attempt settled.
    pub fn resolve<Message>(
        &self,
        queue: &mut AsyncPushQueue<Message>,
        processed: &mut ProcessedAsyncPush,
    ) -> Result<AsyncPushResolution, AsyncPushQueueStateError> {
        // one processed custody object resolves at most once
        if processed.resolved {
            return Err(AsyncPushQueueStateError::AlreadyResolved);
        }
        // preserve exact drain generation custody
        if queue.active_drain != Some(self.token) || processed.drain != self.token {
            return Err(AsyncPushQueueStateError::WrongDrain);
        }
        let Some(in_flight) = queue.in_flight else {
            return Err(AsyncPushQueueStateError::NoMessageInFlight);
        };
        // do not resolve another message's caller by receipt mismatch
        if in_flight != processed.receipt {
            return Err(AsyncPushQueueStateError::WrongMessage);
        }
        let resolution = match processed.receipt {
            AsyncPushReceipt::Awaited(receipt) => {
                let Some(state) = queue.awaited_states.get(&receipt).copied() else {
                    return Err(AsyncPushQueueStateError::UnknownReceipt);
                };
                // abandoned callers leave no completed-result retention
                if state == AwaitedReceiptState::Abandoned {
                    queue.awaited_states.remove(&receipt);
                } else {
                    queue
                        .awaited_states
                        .insert(receipt, AwaitedReceiptState::Resolved(processed.result));
                }
                AsyncPushResolution::Awaited {
                    receipt,
                    result: processed.result,
                }
            }
            AsyncPushReceipt::Detached(custody) => AsyncPushResolution::Detached {
                custody,
                result: processed.result,
            },
        };
        queue.in_flight = None;
        processed.resolved = true;
        Ok(resolution)
    }

    /// Release draining only after the source-equivalent queue becomes empty.
    pub fn finish<Message>(
        &self,
        queue: &mut AsyncPushQueue<Message>,
    ) -> Result<(), AsyncPushQueueStateError> {
        // reject a drain handle from another ownership generation
        if queue.active_drain != Some(self.token) {
            return Err(AsyncPushQueueStateError::WrongDrain);
        }
        // never strand queued or in-flight caller custody
        if queue.in_flight.is_some() || !queue.messages.is_empty() {
            return Err(AsyncPushQueueStateError::QueueNotEmpty);
        }
        queue.active_drain = None;
        Ok(())
    }
}

/// Await one dequeued message through finished status inside controller-owned custody.
async fn process_async_push<E>(
    in_flight: InFlightAsyncPush<E::Message>,
    mut effects: E,
) -> ProcessedAsyncPush
where
    E: AsyncPushQueueEffects,
{
    let _dequeued_status = effects.notification_dequeued().await;
    let result = submit_async_push_attempts(&in_flight.message, &mut effects).await;
    let _finished_status = effects
        .notification_finished(result.finished_status())
        .await;
    ProcessedAsyncPush {
        drain: in_flight.drain,
        receipt: in_flight.receipt,
        resolved: false,
        result,
    }
}

/// Recheck policy and submit until one terminal provider-boundary result wins.
async fn submit_async_push_attempts<E>(message: &E::Message, effects: &mut E) -> PushSendResult
where
    E: AsyncPushQueueEffects,
{
    let mut retry_time_ms = PUSH_INITIAL_RETRY_TIME_MS;
    // every iteration creates owned futures and retains no port borrow across await
    loop {
        let policy = match effects.read_notification_policy().await {
            Ok(policy) => policy,
            Err(_) => {
                return PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable);
            }
        };
        // paused policy fences the provider before this attempt
        if policy == PushNotificationPolicy::Paused {
            return PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused);
        }
        let failure = match effects.send_provider(message).await {
            Ok(()) => return PushSendResult::AcceptedByProvider,
            Err(failure) => failure,
        };
        // provider-unavailable is terminal and never delayed
        if failure == PushProviderFailure::ProviderUnavailable {
            return PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable);
        }
        // permanent token failures attempt cleanup once and never retry
        if failure.is_permanent_token() {
            if let Some(user_id) = effects
                .message_user_id(message)
                .filter(|user_id| !user_id.is_empty())
            {
                let _cleanup = effects.clear_rejected_token(user_id).await;
            }
            return PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed);
        }
        // source checks the pre-doubling marker after the failed provider attempt
        if retry_time_ms > PUSH_MAX_RETRY_TIME_MS {
            effects.log_retry_exhausted();
            return PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed);
        }
        retry_time_ms *= 2;
        effects.log_temporary_retry(retry_time_ms);
        effects.delay_milliseconds(retry_time_ms).await;
    }
}

#[cfg(test)]
#[path = "push_queue_submit_async_tests.rs"]
mod tests;
