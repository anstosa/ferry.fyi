//! Runtime-owned detached execution of constructor-started bulletin notifications.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use super::{
    wsf_bulletin_notifications::{
        WsfBulletinNotification, WsfBulletinNotificationError, WsfBulletinNotificationPort,
        WsfBulletinNotificationReport, send_wsf_bulletin_pushes,
    },
    wsf_bulletin_terminal_adapter::{
        WsfBulletinNotificationTaskAuthority, WsfBulletinNotificationTaskStartError,
    },
    wsf_notification_recipients::{WsfNotificationRecipients, WsfNotificationRecipientsPort},
};

/// Create one owned recipient port whose queue path shares the accepted runtime gateway.
pub trait WsfBulletinNotificationRecipientFactory {
    type Error;
    type RuntimeError;
    type Port: WsfBulletinNotificationPort
        + WsfNotificationRecipientsPort<RuntimeError = Self::RuntimeError>
        + 'static;

    /// Build an independently owned recipient scanner for one retained task.
    fn create_recipient_port(&mut self) -> Result<Self::Port, Self::Error>;
}

/// Identify one task without exposing its notification or recipients.
#[must_use = "retain custody until the runtime observes a terminal report"]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct WsfBulletinNotificationTaskCustody {
    owner_id: u64,
    sequence: u64,
}

/// Preserve the actual source report or exact source terminal error.
pub enum WsfBulletinNotificationTaskTerminal<E> {
    Completed(WsfBulletinNotificationReport),
    Failed(WsfBulletinNotificationError<E>),
}

/// Reject foreign, concurrent, stale, or premature task operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinNotificationTaskStateError {
    WrongOwner,
    UnknownTask,
    PollerAlreadyActive,
    StalePoller,
    TaskPending,
    RuntimeAlreadyActive,
    StaleRuntime,
}

type WsfBulletinNotificationFuture<E> =
    Pin<Box<dyn Future<Output = WsfBulletinNotificationTaskTerminal<E>> + 'static>>;
type SharedWsfBulletinNotificationFuture<E> = Rc<RefCell<WsfBulletinNotificationFuture<E>>>;

enum WsfBulletinNotificationTaskState<E> {
    Running(SharedWsfBulletinNotificationFuture<E>),
    Completed(WsfBulletinNotificationTaskTerminal<E>),
}

struct WsfBulletinNotificationTaskEntry<E> {
    active_poller: Option<u64>,
    next_poller: u64,
    state: WsfBulletinNotificationTaskState<E>,
    wake: Arc<WsfBulletinNotificationTaskWake>,
}

struct WsfBulletinNotificationTaskWake {
    outer_waker: Mutex<Option<Waker>>,
    ready: AtomicBool,
    runtime_waker: Arc<Mutex<Option<Waker>>>,
}

impl WsfBulletinNotificationTaskWake {
    /// Construct one initially runnable retained task authority.
    fn new(runtime_waker: Arc<Mutex<Option<Waker>>>) -> Self {
        Self {
            outer_waker: Mutex::new(None),
            ready: AtomicBool::new(true),
            runtime_waker,
        }
    }

    /// Register the current poller and consume one runnable transition.
    fn begin_poll(&self, outer_waker: Option<&Waker>) -> bool {
        *self
            .outer_waker
            .lock()
            .expect("bulletin task waker poisoned") = outer_waker.cloned();
        self.ready.swap(false, Ordering::AcqRel)
    }

    /// Prevent a dropped poller from retaining a stale executor reference.
    fn clear_outer_waker(&self) {
        *self
            .outer_waker
            .lock()
            .expect("bulletin task waker poisoned") = None;
    }

    /// Report whether a source effect made the retained task runnable.
    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }
}

impl Wake for WsfBulletinNotificationTaskWake {
    /// Mark the retained task runnable before waking every current scheduling authority.
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    /// Preserve readiness and notify the retained runtime even without a task poller.
    fn wake_by_ref(self: &Arc<Self>) {
        self.ready.store(true, Ordering::Release);
        let outer_waker = self
            .outer_waker
            .lock()
            .expect("bulletin task waker poisoned")
            .clone();
        let runtime_waker = self
            .runtime_waker
            .lock()
            .expect("bulletin runtime waker poisoned")
            .clone();
        // wake only after releasing the task's short waker lock
        if let Some(outer_waker) = outer_waker {
            outer_waker.wake();
        }
        // detached tasks notify the owner runtime even after their poller was dropped
        if let Some(runtime_waker) = runtime_waker {
            runtime_waker.wake();
        }
    }
}

struct WsfBulletinNotificationTaskOwnerInner<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    factory: F,
    active_runtime: Option<u64>,
    next_task: u64,
    next_runtime: u64,
    owner_id: u64,
    runtime_waker: Arc<Mutex<Option<Waker>>>,
    startup_time_seconds: f64,
    tasks: BTreeMap<u64, WsfBulletinNotificationTaskEntry<F::RuntimeError>>,
}

static NEXT_WSF_BULLETIN_TASK_OWNER_ID: AtomicU64 = AtomicU64::new(1);

/// Retain every detached source future independently of constructor and poll handles.
pub struct WsfBulletinNotificationTaskOwner<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    inner: Rc<RefCell<WsfBulletinNotificationTaskOwnerInner<F>>>,
}

impl<F> Clone for WsfBulletinNotificationTaskOwner<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    /// Clone only the process-local task supervisor handle.
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<F> WsfBulletinNotificationTaskOwner<F>
where
    F: WsfBulletinNotificationRecipientFactory + 'static,
{
    /// Bind the captured process startup clock to one task supervisor.
    pub fn new(startup_time_seconds: f64, factory: F) -> Self {
        let owner_id = NEXT_WSF_BULLETIN_TASK_OWNER_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |identity| {
                identity.checked_add(1)
            })
            .expect("WSF bulletin task owner identity space exhausted");
        let runtime_waker = Arc::new(Mutex::new(None));
        Self {
            inner: Rc::new(RefCell::new(WsfBulletinNotificationTaskOwnerInner {
                factory,
                active_runtime: None,
                next_task: 1,
                next_runtime: 1,
                owner_id,
                runtime_waker,
                startup_time_seconds,
                tasks: BTreeMap::new(),
            })),
        }
    }

    /// Claim the one retained scheduler that resumes source-woken detached tasks.
    pub fn claim_runtime(
        &self,
    ) -> Result<WsfBulletinNotificationTaskRuntime<F>, WsfBulletinNotificationTaskStateError> {
        let mut inner = self.inner.borrow_mut();
        // one scheduler owns the shared runtime wake registration
        if inner.active_runtime.is_some() {
            return Err(WsfBulletinNotificationTaskStateError::RuntimeAlreadyActive);
        }
        let generation = inner.next_runtime;
        inner.next_runtime = inner
            .next_runtime
            .checked_add(1)
            .expect("WSF bulletin task runtime identity space exhausted");
        inner.active_runtime = Some(generation);
        Ok(WsfBulletinNotificationTaskRuntime {
            completed: false,
            generation,
            owner: self.clone(),
        })
    }

    /// Claim one exclusive poll generation while leaving its future supervisor-owned.
    pub fn poll_task(
        &self,
        custody: WsfBulletinNotificationTaskCustody,
    ) -> Result<WsfBulletinNotificationTaskPoller<F>, WsfBulletinNotificationTaskStateError> {
        let mut inner = self.inner.borrow_mut();
        // custody never crosses task-owner identity
        if custody.owner_id != inner.owner_id {
            return Err(WsfBulletinNotificationTaskStateError::WrongOwner);
        }
        let Some(task) = inner.tasks.get_mut(&custody.sequence) else {
            return Err(WsfBulletinNotificationTaskStateError::UnknownTask);
        };
        // one runtime poller owns the retained future's current waker
        if task.active_poller.is_some() {
            return Err(WsfBulletinNotificationTaskStateError::PollerAlreadyActive);
        }
        let generation = task.next_poller;
        task.next_poller = task
            .next_poller
            .checked_add(1)
            .expect("WSF bulletin task poller identity space exhausted");
        task.active_poller = Some(generation);
        Ok(WsfBulletinNotificationTaskPoller {
            completed: false,
            custody,
            generation,
            owner: self.clone(),
        })
    }

    /// Claim the oldest runnable task without relying on constructor custody retention.
    pub fn poll_next_task(
        &self,
    ) -> Result<
        Option<(
            WsfBulletinNotificationTaskCustody,
            WsfBulletinNotificationTaskPoller<F>,
        )>,
        WsfBulletinNotificationTaskStateError,
    > {
        let custody = {
            let inner = self.inner.borrow();
            // source-order scan finds only a running task with no active poll generation
            inner.tasks.iter().find_map(|(sequence, task)| {
                (task.active_poller.is_none()
                    && task.wake.is_ready()
                    && matches!(task.state, WsfBulletinNotificationTaskState::Running(_)))
                .then_some(WsfBulletinNotificationTaskCustody {
                    owner_id: inner.owner_id,
                    sequence: *sequence,
                })
            })
        };
        let Some(custody) = custody else {
            return Ok(None);
        };
        let poller = self.poll_task(custody)?;
        Ok(Some((custody, poller)))
    }

    /// Report whether another source-woken task can be scheduled immediately.
    fn has_runnable_task(&self) -> bool {
        let inner = self.inner.borrow();
        inner.tasks.values().any(|task| {
            task.active_poller.is_none()
                && task.wake.is_ready()
                && matches!(task.state, WsfBulletinNotificationTaskState::Running(_))
        })
    }

    /// Poll a newly stored task through its retained wake authority before returning custody.
    fn start_task_execution(
        &self,
        custody: WsfBulletinNotificationTaskCustody,
    ) -> Result<(), WsfBulletinNotificationTaskStateError> {
        let (future, wake) = {
            let inner = self.inner.borrow();
            let task = inner
                .tasks
                .get(&custody.sequence)
                .ok_or(WsfBulletinNotificationTaskStateError::UnknownTask)?;
            let WsfBulletinNotificationTaskState::Running(future) = &task.state else {
                return Ok(());
            };
            (Rc::clone(future), Arc::clone(&task.wake))
        };
        if !wake.begin_poll(None) {
            return Ok(());
        }
        let retained_waker = Waker::from(Arc::clone(&wake));
        let mut context = Context::from_waker(&retained_waker);
        let result = {
            let mut future = future.borrow_mut();
            future.as_mut().poll(&mut context)
        };
        // a Pending query retains its exact future and internal source waker
        let Poll::Ready(terminal) = result else {
            return Ok(());
        };
        let mut inner = self.inner.borrow_mut();
        let task = inner
            .tasks
            .get_mut(&custody.sequence)
            .ok_or(WsfBulletinNotificationTaskStateError::UnknownTask)?;
        task.state = WsfBulletinNotificationTaskState::Completed(terminal);
        wake.clear_outer_waker();
        drop(inner);
        wake.wake_by_ref();
        Ok(())
    }

    /// Transfer one terminal source report only after its task future completed.
    pub fn take_terminal(
        &self,
        custody: WsfBulletinNotificationTaskCustody,
    ) -> Result<
        WsfBulletinNotificationTaskTerminal<F::RuntimeError>,
        WsfBulletinNotificationTaskStateError,
    > {
        let mut inner = self.inner.borrow_mut();
        // custody never crosses task-owner identity
        if custody.owner_id != inner.owner_id {
            return Err(WsfBulletinNotificationTaskStateError::WrongOwner);
        }
        let Some(task) = inner.tasks.get(&custody.sequence) else {
            return Err(WsfBulletinNotificationTaskStateError::UnknownTask);
        };
        // terminal transfer waits for the current poll generation to release
        if task.active_poller.is_some() {
            return Err(WsfBulletinNotificationTaskStateError::PollerAlreadyActive);
        }
        // running tasks retain their future and exact source progress
        if matches!(task.state, WsfBulletinNotificationTaskState::Running(_)) {
            return Err(WsfBulletinNotificationTaskStateError::TaskPending);
        }
        let task = inner
            .tasks
            .remove(&custody.sequence)
            .expect("validated bulletin task remains present");
        match task.state {
            WsfBulletinNotificationTaskState::Completed(terminal) => Ok(terminal),
            WsfBulletinNotificationTaskState::Running(_) => {
                unreachable!("validated bulletin task is terminal")
            }
        }
    }

    /// Transfer the oldest completed task even when constructor custody was dropped.
    pub fn take_next_terminal(
        &self,
    ) -> Option<(
        WsfBulletinNotificationTaskCustody,
        WsfBulletinNotificationTaskTerminal<F::RuntimeError>,
    )> {
        let mut inner = self.inner.borrow_mut();
        let sequence = inner.tasks.iter().find_map(|(sequence, task)| {
            (task.active_poller.is_none()
                && matches!(task.state, WsfBulletinNotificationTaskState::Completed(_)))
            .then_some(*sequence)
        })?;
        let task = inner
            .tasks
            .remove(&sequence)
            .expect("selected bulletin terminal remains present");
        let WsfBulletinNotificationTaskState::Completed(terminal) = task.state else {
            unreachable!("selected bulletin task is terminal")
        };
        Some((
            WsfBulletinNotificationTaskCustody {
                owner_id: inner.owner_id,
                sequence,
            },
            terminal,
        ))
    }
}

impl<F> WsfBulletinNotificationTaskAuthority for WsfBulletinNotificationTaskOwner<F>
where
    F: WsfBulletinNotificationRecipientFactory + 'static,
{
    type Custody = WsfBulletinNotificationTaskCustody;
    type Error = F::Error;

    /// Start retained source execution before returning detached constructor custody.
    fn start_owned_bulletin_notification_task(
        &mut self,
        notification: WsfBulletinNotification,
    ) -> Result<Self::Custody, WsfBulletinNotificationTaskStartError<Self::Error>> {
        let mut inner = self.inner.borrow_mut();
        let port = match inner.factory.create_recipient_port() {
            Ok(port) => port,
            Err(source) => {
                return Err(WsfBulletinNotificationTaskStartError {
                    notification: Box::new(notification),
                    source,
                });
            }
        };
        let startup_time_seconds = inner.startup_time_seconds;
        let sequence = inner.next_task;
        let runtime_waker = Arc::clone(&inner.runtime_waker);
        inner.next_task = inner
            .next_task
            .checked_add(1)
            .expect("WSF bulletin task identity space exhausted");
        let future = async move {
            let mut recipients = WsfNotificationRecipients::new(port);
            match send_wsf_bulletin_pushes(&notification, startup_time_seconds, &mut recipients)
                .await
            {
                Ok(report) => WsfBulletinNotificationTaskTerminal::Completed(report),
                Err(error) => WsfBulletinNotificationTaskTerminal::Failed(error),
            }
        };
        inner.tasks.insert(
            sequence,
            WsfBulletinNotificationTaskEntry {
                active_poller: None,
                next_poller: 1,
                state: WsfBulletinNotificationTaskState::Running(Rc::new(RefCell::new(Box::pin(
                    future,
                )))),
                wake: Arc::new(WsfBulletinNotificationTaskWake::new(runtime_waker)),
            },
        );
        let custody = WsfBulletinNotificationTaskCustody {
            owner_id: inner.owner_id,
            sequence,
        };
        drop(inner);
        self.start_task_execution(custody)
            .expect("newly retained bulletin task remains owned");
        Ok(custody)
    }
}

/// Drive every detached source task and transfer one terminal at a time.
#[must_use = "the retained runtime must remain scheduled while bulletin tasks are pending"]
pub struct WsfBulletinNotificationTaskRuntime<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    completed: bool,
    generation: u64,
    owner: WsfBulletinNotificationTaskOwner<F>,
}

impl<F> WsfBulletinNotificationTaskRuntime<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    /// Release only this runtime generation and its executor waker.
    fn release(&mut self) {
        let mut inner = self.owner.inner.borrow_mut();
        // a stale runtime never clears a newer scheduler's wake registration
        if inner.active_runtime != Some(self.generation) {
            return;
        }
        inner.active_runtime = None;
        *inner
            .runtime_waker
            .lock()
            .expect("bulletin runtime waker poisoned") = None;
        self.completed = true;
    }
}

impl<F> Future for WsfBulletinNotificationTaskRuntime<F>
where
    F: WsfBulletinNotificationRecipientFactory + 'static,
{
    type Output = Result<
        (
            WsfBulletinNotificationTaskCustody,
            WsfBulletinNotificationTaskTerminal<F::RuntimeError>,
        ),
        WsfBulletinNotificationTaskStateError,
    >;

    /// Register one retained scheduler wake before scanning and polling source work.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let runtime_waker = {
            let inner = this.owner.inner.borrow();
            // only the currently claimed runtime may drive detached tasks
            if inner.active_runtime != Some(this.generation) {
                return Poll::Ready(Err(WsfBulletinNotificationTaskStateError::StaleRuntime));
            }
            Arc::clone(&inner.runtime_waker)
        };
        *runtime_waker
            .lock()
            .expect("bulletin runtime waker poisoned") = Some(context.waker().clone());

        // immediate source completion remains discoverable without constructor custody
        if let Some(terminal) = this.owner.take_next_terminal() {
            this.release();
            return Poll::Ready(Ok(terminal));
        }
        let next = match this.owner.poll_next_task() {
            Ok(next) => next,
            Err(error) => {
                this.release();
                return Poll::Ready(Err(error));
            }
        };
        let Some((_custody, mut poller)) = next else {
            return Poll::Pending;
        };
        let result = Pin::new(&mut poller).poll(context);
        match result {
            Poll::Pending => {
                // another already-ready task must not wait for an unrelated source wake
                if this.owner.has_runnable_task() {
                    context.waker().wake_by_ref();
                }
                Poll::Pending
            }
            Poll::Ready(Err(error)) => {
                this.release();
                Poll::Ready(Err(error))
            }
            Poll::Ready(Ok(())) => {
                let terminal = this
                    .owner
                    .take_next_terminal()
                    .expect("completed runtime task retains one terminal");
                this.release();
                Poll::Ready(Ok(terminal))
            }
        }
    }
}

impl<F> Drop for WsfBulletinNotificationTaskRuntime<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    /// Release the executor registration without dropping retained task futures.
    fn drop(&mut self) {
        // terminal and error paths already released their runtime generation
        if self.completed {
            return;
        }
        self.release();
    }
}

/// Poll one retained task without receiving its source report by value.
#[must_use = "dropping the poller pauses rather than cancels the retained bulletin task"]
pub struct WsfBulletinNotificationTaskPoller<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    completed: bool,
    custody: WsfBulletinNotificationTaskCustody,
    generation: u64,
    owner: WsfBulletinNotificationTaskOwner<F>,
}

impl<F> Future for WsfBulletinNotificationTaskPoller<F>
where
    F: WsfBulletinNotificationRecipientFactory + 'static,
{
    type Output = Result<(), WsfBulletinNotificationTaskStateError>;

    /// Poll outside the owner RefCell so recipient and queue effects may cooperate safely.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let (future, wake) = {
            let mut inner = this.owner.inner.borrow_mut();
            // reject a poller from another owner generation
            if this.custody.owner_id != inner.owner_id {
                return Poll::Ready(Err(WsfBulletinNotificationTaskStateError::WrongOwner));
            }
            let Some(task) = inner.tasks.get_mut(&this.custody.sequence) else {
                return Poll::Ready(Err(WsfBulletinNotificationTaskStateError::UnknownTask));
            };
            // a replaced poller cannot observe or complete this task
            if task.active_poller != Some(this.generation) {
                return Poll::Ready(Err(WsfBulletinNotificationTaskStateError::StalePoller));
            }
            match &task.state {
                WsfBulletinNotificationTaskState::Running(future) => {
                    (Rc::clone(future), Arc::clone(&task.wake))
                }
                WsfBulletinNotificationTaskState::Completed(_) => {
                    task.active_poller = None;
                    this.completed = true;
                    return Poll::Ready(Ok(()));
                }
            }
        };
        // a retained source wake, not caller polling frequency, controls task progress
        if !wake.begin_poll(Some(context.waker())) {
            return Poll::Pending;
        }
        let retained_waker = Waker::from(Arc::clone(&wake));
        let mut retained_context = Context::from_waker(&retained_waker);
        let result = {
            let mut future = future.borrow_mut();
            future.as_mut().poll(&mut retained_context)
        };
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(terminal) => {
                let mut inner = this.owner.inner.borrow_mut();
                let Some(task) = inner.tasks.get_mut(&this.custody.sequence) else {
                    return Poll::Ready(Err(WsfBulletinNotificationTaskStateError::UnknownTask));
                };
                // retain terminal source evidence and release the successful poll generation
                if task.active_poller != Some(this.generation) {
                    return Poll::Ready(Err(WsfBulletinNotificationTaskStateError::StalePoller));
                }
                task.state = WsfBulletinNotificationTaskState::Completed(terminal);
                task.active_poller = None;
                wake.clear_outer_waker();
                drop(inner);
                wake.wake_by_ref();
                this.completed = true;
                Poll::Ready(Ok(()))
            }
        }
    }
}

impl<F> Drop for WsfBulletinNotificationTaskPoller<F>
where
    F: WsfBulletinNotificationRecipientFactory,
{
    /// Release only this poll generation while preserving the exact future state.
    fn drop(&mut self) {
        // completed tasks already released their successful poll generation
        if self.completed {
            return;
        }
        let mut inner = self.owner.inner.borrow_mut();
        // foreign or already-transferred tasks need no release
        if self.custody.owner_id != inner.owner_id {
            return;
        }
        let Some(task) = inner.tasks.get_mut(&self.custody.sequence) else {
            return;
        };
        // release only the exact currently active generation
        let mut ready_wake = None;
        if task.active_poller == Some(self.generation) {
            task.active_poller = None;
            task.wake.clear_outer_waker();
            // a ready task released without polling must reschedule its owner runtime
            if task.wake.is_ready() {
                ready_wake = Some(Arc::clone(&task.wake));
            }
        }
        drop(inner);
        if let Some(ready_wake) = ready_wake {
            ready_wake.wake_by_ref();
        }
    }
}

#[cfg(test)]
#[path = "wsf_bulletin_notification_task_tests.rs"]
mod tests;
