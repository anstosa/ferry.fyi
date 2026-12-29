//! Cooperative custody tests for the async process-local push queue.

use std::{
    cell::RefCell,
    collections::VecDeque,
    future::Future,
    pin::{Pin, pin},
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;

/// Own one externally settled future without retaining a port borrow.
struct Gate<T> {
    state: Rc<RefCell<GateState<T>>>,
}

struct GateState<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

impl<T> Clone for Gate<T> {
    /// Clone only the synthetic shared settlement cell.
    fn clone(&self) -> Self {
        Self {
            state: Rc::clone(&self.state),
        }
    }
}

impl<T> Gate<T> {
    /// Construct one externally pending future.
    fn pending() -> Self {
        Self {
            state: Rc::new(RefCell::new(GateState {
                value: None,
                waker: None,
            })),
        }
    }

    /// Construct one immediately ready future.
    fn ready(value: T) -> Self {
        Self {
            state: Rc::new(RefCell::new(GateState {
                value: Some(value),
                waker: None,
            })),
        }
    }

    /// Settle one gate and wake its last cooperative poller.
    fn resolve(&self, value: T) {
        let waker = {
            let mut state = self.state.borrow_mut();
            assert!(state.value.is_none(), "gate can settle only once");
            state.value = Some(value);
            state.waker.take()
        };
        // wake only after releasing the synthetic cell borrow
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Future for Gate<T> {
    type Output = T;

    /// Poll without retaining the RefCell borrow across Pending.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        // consume the one settlement value exactly once
        if let Some(value) = state.value.take() {
            return Poll::Ready(value);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Message {
    id: u8,
    user_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Clear(String),
    Delay(u64),
    Dequeued,
    DequeuedError,
    Finished(PushNotificationFinishedStatus),
    FinishedError(PushNotificationFinishedStatus),
    Policy,
    Provider(u8),
    Queued(u8),
    QueuedError,
    Retry(u64),
    RetryExhausted,
    TokenFind(String),
}

type EffectResult = Result<(), &'static str>;

/// Supply one task's owned gates while sharing only synchronous call evidence.
struct Effects {
    calls: Rc<RefCell<Vec<Call>>>,
    clears: VecDeque<Gate<EffectResult>>,
    delays: VecDeque<Gate<()>>,
    dequeued: Gate<EffectResult>,
    dequeued_error: bool,
    finished: Gate<EffectResult>,
    finished_error: bool,
    policies: VecDeque<Gate<Result<PushNotificationPolicy, &'static str>>>,
    providers: VecDeque<Gate<Result<(), PushProviderFailure>>>,
    queued: Gate<EffectResult>,
    queued_error: bool,
    queued_label: u8,
}

impl Effects {
    /// Construct one accepted task with every effect immediately ready.
    fn accepted(calls: &Rc<RefCell<Vec<Call>>>) -> Self {
        Self {
            calls: Rc::clone(calls),
            clears: VecDeque::new(),
            delays: VecDeque::new(),
            dequeued: Gate::ready(Ok(())),
            dequeued_error: false,
            finished: Gate::ready(Ok(())),
            finished_error: false,
            policies: [Gate::ready(Ok(PushNotificationPolicy::Unpaused))].into(),
            providers: [Gate::ready(Ok(()))].into(),
            queued: Gate::ready(Ok(())),
            queued_error: false,
            queued_label: 0,
        }
    }

    /// Construct a queued-status-only task around one controlled gate.
    fn queued(calls: &Rc<RefCell<Vec<Call>>>, queued: Gate<EffectResult>) -> Self {
        let mut effects = Self::accepted(calls);
        effects.queued = queued;
        effects
    }
}

impl AsyncPushQueueEffects for Effects {
    type Error = &'static str;
    type Message = Message;

    /// Start one queued-status gate.
    fn notification_queued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        let call = if self.queued_error {
            Call::QueuedError
        } else {
            Call::Queued(self.queued_label)
        };
        self.calls.borrow_mut().push(call);
        self.queued.clone()
    }

    /// Start one dequeued-status gate.
    fn notification_dequeued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        let call = if self.dequeued_error {
            Call::DequeuedError
        } else {
            Call::Dequeued
        };
        self.calls.borrow_mut().push(call);
        self.dequeued.clone()
    }

    /// Start one finished-status gate after recording its exact result.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        let call = if self.finished_error {
            Call::FinishedError(status)
        } else {
            Call::Finished(status)
        };
        self.calls.borrow_mut().push(call);
        self.finished.clone()
    }

    /// Start the next policy gate in attempt order.
    fn read_notification_policy(
        &mut self,
    ) -> impl Future<Output = Result<PushNotificationPolicy, Self::Error>> + 'static {
        self.calls.borrow_mut().push(Call::Policy);
        self.policies.pop_front().expect("fixture policy gate")
    }

    /// Start the next provider gate after recording only the synthetic ID.
    fn send_provider(
        &mut self,
        message: &Self::Message,
    ) -> impl Future<Output = Result<(), PushProviderFailure>> + 'static {
        self.calls.borrow_mut().push(Call::Provider(message.id));
        self.providers.pop_front().expect("fixture provider gate")
    }

    /// Clone only the synthetic internal subject.
    fn message_user_id(&mut self, message: &Self::Message) -> Option<String> {
        let user_id = message.user_id.clone()?;
        self.calls
            .borrow_mut()
            .push(Call::TokenFind(user_id.clone()));
        Some(user_id)
    }

    /// Start the next cleanup gate without token data.
    fn clear_rejected_token(
        &mut self,
        user_id: String,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.calls.borrow_mut().push(Call::Clear(user_id));
        self.clears.pop_front().expect("fixture cleanup gate")
    }

    /// Start the next exact retry delay gate.
    fn delay_milliseconds(&mut self, delay_ms: u64) -> impl Future<Output = ()> + 'static {
        self.calls.borrow_mut().push(Call::Delay(delay_ms));
        self.delays.pop_front().expect("fixture delay gate")
    }

    /// Record one retry delay without message contents.
    fn log_temporary_retry(&mut self, delay_ms: u64) {
        self.calls.borrow_mut().push(Call::Retry(delay_ms));
    }

    /// Record terminal retry exhaustion.
    fn log_retry_exhausted(&mut self) {
        self.calls.borrow_mut().push(Call::RetryExhausted);
    }
}

/// Construct one synthetic message without any provider token.
fn message(id: u8, user_id: Option<&str>) -> Message {
    Message {
        id,
        user_id: user_id.map(str::to_owned),
    }
}

/// Poll one future exactly once with a no-op cooperative waker.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    future.poll(&mut context)
}

/// Complete one fixture future whose dependencies are already ready.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match poll_once(future.as_mut()) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Complete one controller-owned preparation whose effects are already ready.
fn complete_preparation(
    message: Message,
    effects: Effects,
) -> (AsyncPushTaskController<Message>, AsyncPushPreparationTask) {
    let controller = AsyncPushTaskController::new();
    let task = controller.start_preparation(message, effects);
    block_on_ready(
        controller
            .poll_preparation(task)
            .expect("claim preparation poller"),
    )
    .expect("complete preparation task");
    (controller, task)
}

/// Complete one controller-owned processing task whose effects are already ready.
fn complete_processing(
    in_flight: InFlightAsyncPush<Message>,
    effects: Effects,
) -> (AsyncPushTaskController<Message>, AsyncPushProcessingTask) {
    let controller = AsyncPushTaskController::new();
    let task = controller.start_processing(in_flight, effects);
    block_on_ready(
        controller
            .poll_processing(task)
            .expect("claim processing poller"),
    )
    .expect("complete processing task");
    (controller, task)
}

/// Extract the first admission's unique drain owner.
fn started(submission: AwaitedPushSubmission) -> (RunningAsyncPushQueueDrain, AwaitedPushReceipt) {
    (
        submission.drain.expect("first admission owns drain"),
        submission.receipt,
    )
}

/// Run one already-prepared message to an awaited final result.
fn run_awaited(message: Message, effects: Effects) -> (PushSendResult, Vec<Call>) {
    let calls = Rc::clone(&effects.calls);
    let mut queue = AsyncPushQueue::new();
    let (drain, receipt) = started(PreparedAsyncPush { message }.admit_awaited(&mut queue));
    let in_flight = drain
        .start_next(&mut queue)
        .expect("owning drain")
        .expect("one message");
    let (processing, processing_task) = complete_processing(in_flight, effects);
    processing
        .resolve_processing(processing_task, &drain, &mut queue)
        .expect("resolve awaited message");
    let result = queue.take_awaited_result(receipt).expect("awaited result");
    drain.finish(&mut queue).expect("empty drain");
    let observed = calls.borrow().clone();
    (result, observed)
}

/// Admit another message while provider and status futures hold no queue borrow.
#[test]
fn concurrent_enqueue_and_resolution_precede_next_dequeue() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut queue = AsyncPushQueue::new();
    let (first_preparation, first_task) =
        complete_preparation(message(1, None), Effects::accepted(&calls));
    let (drain, first_receipt) = started(
        first_preparation
            .admit_awaited(first_task, &mut queue)
            .expect("admit first prepared message"),
    );
    let first_in_flight = drain
        .start_next(&mut queue)
        .expect("owning drain")
        .expect("first message");

    let provider = Gate::pending();
    let finished = Gate::pending();
    let mut first_effects = Effects::accepted(&calls);
    first_effects.providers = [provider.clone()].into();
    first_effects.finished = finished.clone();
    let processing = AsyncPushTaskController::new();
    let first_task = processing.start_processing(first_in_flight, first_effects);
    let mut first_process = pin!(
        processing
            .poll_processing(first_task)
            .expect("claim first processing poller")
    );
    assert!(poll_once(first_process.as_mut()).is_pending());

    let second_queued = Gate::pending();
    let preparations = AsyncPushTaskController::new();
    let second_task = preparations.start_preparation(
        message(2, None),
        Effects::queued(&calls, second_queued.clone()),
    );
    let mut second_prepare = pin!(
        preparations
            .poll_preparation(second_task)
            .expect("claim second preparation poller")
    );
    assert!(poll_once(second_prepare.as_mut()).is_pending());
    second_queued.resolve(Ok(()));
    match poll_once(second_prepare.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("second preparation failed: {error:?}"),
        Poll::Pending => panic!("second queued status must settle"),
    };
    let second = preparations
        .admit_detached(second_task, &mut queue)
        .expect("admit second prepared message");
    assert!(second.drain.is_none());
    assert_eq!(queue.unresolved_count(), 2);
    assert!(matches!(
        drain.start_next(&mut queue),
        Err(AsyncPushQueueStateError::MessageInFlight)
    ));

    provider.resolve(Ok(()));
    assert!(poll_once(first_process.as_mut()).is_pending());
    assert_eq!(queue.take_awaited_result(first_receipt), None);
    assert!(matches!(
        drain.start_next(&mut queue),
        Err(AsyncPushQueueStateError::MessageInFlight)
    ));
    finished.resolve(Err("finished status unavailable"));
    match poll_once(first_process.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("first processing failed: {error:?}"),
        Poll::Pending => panic!("finished status must settle"),
    }
    assert_eq!(queue.take_awaited_result(first_receipt), None);
    assert_eq!(
        processing.resolve_processing(first_task, &drain, &mut queue),
        Ok(AsyncPushResolution::Awaited {
            receipt: first_receipt,
            result: PushSendResult::AcceptedByProvider,
        })
    );
    assert_eq!(
        queue.take_awaited_result(first_receipt),
        Some(PushSendResult::AcceptedByProvider)
    );

    let second_in_flight = drain
        .start_next(&mut queue)
        .expect("resolved first receipt")
        .expect("second message");
    let (second_processing, second_task) =
        complete_processing(second_in_flight, Effects::accepted(&calls));
    assert_eq!(
        second_processing.resolve_processing(second_task, &drain, &mut queue),
        Ok(AsyncPushResolution::Detached {
            custody: second.custody,
            result: PushSendResult::AcceptedByProvider,
        })
    );
    drain.finish(&mut queue).expect("completed drain");
    assert_eq!(queue.unresolved_count(), 0);
    assert!(!queue.is_draining());
}

/// Drop poll handles without cancelling queued-status or provider task custody.
#[test]
fn dropped_pollers_resume_exact_tasks_without_replay() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let controller = AsyncPushTaskController::new();
    let queued = Gate::pending();
    let preparation_task =
        controller.start_preparation(message(1, None), Effects::queued(&calls, queued.clone()));
    let mut preparation = Box::pin(
        controller
            .poll_preparation(preparation_task)
            .expect("claim initial preparation poller"),
    );
    assert!(poll_once(preparation.as_mut()).is_pending());
    drop(preparation);
    queued.resolve(Ok(()));
    block_on_ready(
        controller
            .poll_preparation(preparation_task)
            .expect("resume preparation poller"),
    )
    .expect("resume exact preparation task");
    assert_eq!(
        calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, Call::Queued(_)))
            .count(),
        1
    );

    let mut queue = AsyncPushQueue::new();
    let (drain, first_receipt) = started(
        controller
            .admit_awaited(preparation_task, &mut queue)
            .expect("admit retained completed preparation"),
    );
    let first_in_flight = drain
        .start_next(&mut queue)
        .expect("owning resumed drain")
        .expect("resumed message");
    let provider = Gate::pending();
    let mut effects = Effects::accepted(&calls);
    effects.providers = [provider.clone()].into();
    let processing_task = controller.start_processing(first_in_flight, effects);
    let mut processing = Box::pin(
        controller
            .poll_processing(processing_task)
            .expect("claim initial processing poller"),
    );
    assert!(poll_once(processing.as_mut()).is_pending());
    assert!(matches!(
        controller.poll_processing(processing_task),
        Err(AsyncPushTaskStateError::PollerAlreadyActive)
    ));
    drop(processing);

    let (second_preparation, second_preparation_task) =
        complete_preparation(message(2, None), Effects::accepted(&calls));
    let second = second_preparation
        .admit_detached(second_preparation_task, &mut queue)
        .expect("admit second prepared message");
    assert!(second.drain.is_none());
    assert_eq!(queue.unresolved_count(), 2);
    let foreign = AsyncPushTaskController::<Message>::new();
    assert!(matches!(
        foreign.poll_processing(processing_task),
        Err(AsyncPushTaskStateError::WrongController)
    ));

    provider.resolve(Ok(()));
    block_on_ready(
        controller
            .poll_processing(processing_task)
            .expect("resume processing poller"),
    )
    .expect("resume exact processing task");
    assert_eq!(
        calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, Call::Provider(1)))
            .count(),
        1
    );
    controller
        .resolve_processing(processing_task, &drain, &mut queue)
        .expect("resolve resumed message");
    assert_eq!(
        queue.take_awaited_result(first_receipt),
        Some(PushSendResult::AcceptedByProvider)
    );

    let second_in_flight = drain
        .start_next(&mut queue)
        .expect("resumed drain")
        .expect("second queued message");
    let (second_processing, second_processing_task) =
        complete_processing(second_in_flight, Effects::accepted(&calls));
    assert_eq!(
        second_processing.resolve_processing(second_processing_task, &drain, &mut queue),
        Ok(AsyncPushResolution::Detached {
            custody: second.custody,
            result: PushSendResult::AcceptedByProvider,
        })
    );
    drain.finish(&mut queue).expect("resumed queue empty");
}

/// Queue in queued-status settlement order rather than invocation order.
#[test]
fn independent_queued_status_settlement_controls_fifo_admission() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let first_gate = Gate::pending();
    let second_gate = Gate::pending();
    let controller = AsyncPushTaskController::new();
    let first_task = controller.start_preparation(
        message(1, None),
        Effects::queued(&calls, first_gate.clone()),
    );
    let second_task = controller.start_preparation(
        message(2, None),
        Effects::queued(&calls, second_gate.clone()),
    );
    let mut first = pin!(
        controller
            .poll_preparation(first_task)
            .expect("claim first preparation")
    );
    let mut second = pin!(
        controller
            .poll_preparation(second_task)
            .expect("claim second preparation")
    );
    assert!(poll_once(first.as_mut()).is_pending());
    assert!(poll_once(second.as_mut()).is_pending());

    second_gate.resolve(Err("queued status unavailable"));
    match poll_once(second.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("second preparation failed: {error:?}"),
        Poll::Pending => panic!("second prepare must settle first"),
    }
    let mut queue = AsyncPushQueue::new();
    let (drain, second_receipt) = started(
        controller
            .admit_awaited(second_task, &mut queue)
            .expect("admit second settled preparation"),
    );
    first_gate.resolve(Ok(()));
    match poll_once(first.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("first preparation failed: {error:?}"),
        Poll::Pending => panic!("first prepare must settle second"),
    }
    let first_receipt = controller
        .admit_awaited(first_task, &mut queue)
        .expect("admit first settled preparation")
        .receipt;

    // drain both messages only after each prior receipt is resolved
    for (receipt, id) in [(second_receipt, 2), (first_receipt, 1)] {
        let in_flight = drain
            .start_next(&mut queue)
            .expect("owning drain")
            .expect("queued message");
        let (processing, processing_task) =
            complete_processing(in_flight, Effects::accepted(&calls));
        processing
            .resolve_processing(processing_task, &drain, &mut queue)
            .expect("resolve message");
        assert_eq!(
            queue.take_awaited_result(receipt),
            Some(PushSendResult::AcceptedByProvider)
        );
        assert!(calls.borrow().contains(&Call::Provider(id)));
    }
    let providers = calls
        .borrow()
        .iter()
        .filter_map(|call| match call {
            Call::Provider(id) => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(providers, [2, 1]);
    drain.finish(&mut queue).expect("empty reordered drain");
}

/// Reject cross-queue custody without consuming a drain or processed message.
#[test]
fn queue_identity_and_premature_operations_preserve_custody() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut first_queue = AsyncPushQueue::new();
    let (first_preparation, first_preparation_task) =
        complete_preparation(message(1, None), Effects::accepted(&calls));
    let (first_drain, first_receipt) = started(
        first_preparation
            .admit_awaited(first_preparation_task, &mut first_queue)
            .expect("admit first queue message"),
    );
    let first_in_flight = first_drain
        .start_next(&mut first_queue)
        .expect("first queue drain")
        .expect("first queue message");
    let (processing, processing_task) =
        complete_processing(first_in_flight, Effects::accepted(&calls));

    let mut second_queue = AsyncPushQueue::new();
    let (second_preparation, second_preparation_task) =
        complete_preparation(message(2, None), Effects::accepted(&calls));
    let (second_drain, second_receipt) = started(
        second_preparation
            .admit_awaited(second_preparation_task, &mut second_queue)
            .expect("admit second queue message"),
    );
    assert_eq!(
        processing.resolve_processing(processing_task, &first_drain, &mut second_queue),
        Err(AsyncPushControlledResolveError::Queue(
            AsyncPushQueueStateError::WrongDrain
        ))
    );
    assert_eq!(
        first_drain.finish(&mut first_queue),
        Err(AsyncPushQueueStateError::QueueNotEmpty)
    );
    assert_eq!(
        processing.resolve_processing(processing_task, &first_drain, &mut first_queue),
        Ok(AsyncPushResolution::Awaited {
            receipt: first_receipt,
            result: PushSendResult::AcceptedByProvider,
        })
    );
    assert_eq!(
        processing.resolve_processing(processing_task, &first_drain, &mut first_queue),
        Err(AsyncPushControlledResolveError::Task(
            AsyncPushTaskStateError::UnknownTask
        ))
    );
    assert_eq!(
        first_queue.abandon_awaited_receipt(second_receipt),
        Err(AsyncPushQueueStateError::WrongReceiptQueue)
    );
    assert_eq!(
        first_queue.take_awaited_result(first_receipt),
        Some(PushSendResult::AcceptedByProvider)
    );
    first_drain
        .finish(&mut first_queue)
        .expect("first queue empty");

    let second_in_flight = second_drain
        .start_next(&mut second_queue)
        .expect("second queue drain")
        .expect("second queue message");
    let (second_processing, second_processing_task) =
        complete_processing(second_in_flight, Effects::accepted(&calls));
    second_processing
        .resolve_processing(second_processing_task, &second_drain, &mut second_queue)
        .expect("second queue resolve");
    assert_eq!(
        second_queue.take_awaited_result(second_receipt),
        Some(PushSendResult::AcceptedByProvider)
    );
    second_drain
        .finish(&mut second_queue)
        .expect("second queue empty");
}

/// Preserve paused and unavailable terminal results without provider retries.
#[test]
fn policy_and_provider_terminal_results_are_typed() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut paused = Effects::accepted(&calls);
    paused.policies = [Gate::ready(Ok(PushNotificationPolicy::Paused))].into();
    paused.providers.clear();
    assert_eq!(
        run_awaited(message(1, None), paused).0,
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused)
    );

    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut policy_unavailable = Effects::accepted(&calls);
    policy_unavailable.policies = [Gate::ready(Err("policy unavailable"))].into();
    policy_unavailable.providers.clear();
    assert_eq!(
        run_awaited(message(2, None), policy_unavailable).0,
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable)
    );

    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut provider_unavailable = Effects::accepted(&calls);
    provider_unavailable.providers =
        [Gate::ready(Err(PushProviderFailure::ProviderUnavailable))].into();
    assert_eq!(
        run_awaited(message(3, None), provider_unavailable).0,
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable)
    );
}

/// Re-read policy before all fifteen attempts and preserve exact doubled delays.
#[test]
fn temporary_failures_double_until_source_exhaustion() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut effects = Effects::accepted(&calls);
    effects.policies = (0..15)
        .map(|_| Gate::ready(Ok(PushNotificationPolicy::Unpaused)))
        .collect();
    effects.providers = (0..15)
        .map(|_| Gate::ready(Err(PushProviderFailure::Temporary)))
        .collect();
    effects.delays = (0..14).map(|_| Gate::ready(())).collect();
    let (result, observed) = run_awaited(message(1, None), effects);
    assert_eq!(
        result,
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
    );
    assert_eq!(
        observed
            .iter()
            .filter(|call| matches!(call, Call::Policy))
            .count(),
        15
    );
    assert_eq!(
        observed
            .iter()
            .filter(|call| matches!(call, Call::Provider(1)))
            .count(),
        15
    );
    let delays = observed
        .iter()
        .filter_map(|call| match call {
            Call::Delay(delay) => Some(*delay),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        delays,
        [
            2, 4, 8, 16, 32, 64, 128, 256, 512, 1_024, 2_048, 4_096, 8_192, 16_384,
        ]
    );
    assert_eq!(
        observed
            .iter()
            .filter(|call| matches!(call, Call::Retry(_)))
            .count(),
        14
    );
    assert!(observed.contains(&Call::RetryExhausted));
}

/// Attempt permanent-token cleanup once and skip falsey empty subjects.
#[test]
fn permanent_token_cleanup_is_best_effort_and_terminal() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut effects = Effects::accepted(&calls);
    effects.providers = [Gate::ready(Err(
        PushProviderFailure::RegistrationTokenNotRegistered,
    ))]
    .into();
    effects.clears = [Gate::ready(Err("cleanup unavailable"))].into();
    let (result, observed) = run_awaited(message(1, Some("synthetic-user")), effects);
    assert_eq!(
        result,
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
    );
    assert!(observed.contains(&Call::Clear("synthetic-user".to_owned())));
    assert_eq!(
        observed
            .iter()
            .filter(|call| matches!(call, Call::Provider(1)))
            .count(),
        1
    );

    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut empty_subject = Effects::accepted(&calls);
    empty_subject.providers = [Gate::ready(Err(
        PushProviderFailure::InvalidRegistrationToken,
    ))]
    .into();
    let (result, observed) = run_awaited(message(2, Some("")), empty_subject);
    assert_eq!(
        result,
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed)
    );
    assert!(!observed.iter().any(|call| matches!(call, Call::Clear(_))));
}

/// Abandon pending and resolved awaited results without retaining them indefinitely.
#[test]
fn awaited_receipt_abandonment_releases_result_state() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut queue = AsyncPushQueue::new();
    let (preparation, preparation_task) =
        complete_preparation(message(1, None), Effects::accepted(&calls));
    let (drain, receipt) = started(
        preparation
            .admit_awaited(preparation_task, &mut queue)
            .expect("admit abandonment message"),
    );
    queue
        .abandon_awaited_receipt(receipt)
        .expect("abandon pending receipt");
    let in_flight = drain
        .start_next(&mut queue)
        .expect("owning drain")
        .expect("queued message");
    let (processing, processing_task) = complete_processing(in_flight, Effects::accepted(&calls));
    processing
        .resolve_processing(processing_task, &drain, &mut queue)
        .expect("resolve abandoned receipt");
    assert_eq!(queue.take_awaited_result(receipt), None);
    assert_eq!(
        queue.abandon_awaited_receipt(receipt),
        Err(AsyncPushQueueStateError::UnknownReceipt)
    );
    drain.finish(&mut queue).expect("empty abandoned drain");
}

/// Return the exact source result label without claiming delivery.
fn result_label(result: PushSendResult) -> &'static str {
    match result {
        PushSendResult::AcceptedByProvider => "accepted",
        PushSendResult::Unknown => "unknown",
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Expired) => "expired",
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Cancelled) => "cancelled",
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed) => "failed",
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused) => "paused",
        PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable) => "unavailable",
    }
}

/// Serialize safe synthetic trace strings without a general JSON dependency.
fn trace_strings(values: &[String]) -> String {
    values
        .iter()
        .map(|value| format!("\"{value}\""))
        .collect::<Vec<_>>()
        .join(",")
}

/// Emit the four exact observations produced by the actual push.ts source oracle.
#[test]
fn source_push_async_trace() {
    let concurrent_calls = Rc::new(RefCell::new(Vec::new()));
    let a_gate = Gate::pending();
    let b_gate = Gate::pending();
    let mut a_effects = Effects::queued(&concurrent_calls, a_gate.clone());
    a_effects.queued_label = 1;
    let mut b_effects = Effects::queued(&concurrent_calls, b_gate.clone());
    b_effects.queued_label = 2;
    let trace_tasks = AsyncPushTaskController::new();
    let a_task = trace_tasks.start_preparation(message(1, None), a_effects);
    let b_task = trace_tasks.start_preparation(message(2, None), b_effects);
    let mut a_prepare = pin!(
        trace_tasks
            .poll_preparation(a_task)
            .expect("claim A preparation")
    );
    let mut b_prepare = pin!(
        trace_tasks
            .poll_preparation(b_task)
            .expect("claim B preparation")
    );
    assert!(poll_once(a_prepare.as_mut()).is_pending());
    assert!(poll_once(b_prepare.as_mut()).is_pending());

    b_gate.resolve(Ok(()));
    match poll_once(b_prepare.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("B preparation failed: {error:?}"),
        Poll::Pending => panic!("B queued status must settle first"),
    }
    let mut queue = AsyncPushQueue::new();
    let (drain, b_receipt) = started(
        trace_tasks
            .admit_awaited(b_task, &mut queue)
            .expect("admit B preparation"),
    );
    let b_in_flight = drain
        .start_next(&mut queue)
        .expect("B drain")
        .expect("B message");
    let b_provider = Gate::pending();
    let mut b_process_effects = Effects::accepted(&concurrent_calls);
    b_process_effects.providers = [b_provider.clone()].into();
    let b_process_task = trace_tasks.start_processing(b_in_flight, b_process_effects);
    let mut b_process = pin!(
        trace_tasks
            .poll_processing(b_process_task)
            .expect("claim B processing")
    );
    assert!(poll_once(b_process.as_mut()).is_pending());

    a_gate.resolve(Ok(()));
    match poll_once(a_prepare.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("A preparation failed: {error:?}"),
        Poll::Pending => panic!("A queued status must settle"),
    }
    let a_receipt = trace_tasks
        .admit_awaited(a_task, &mut queue)
        .expect("admit A preparation")
        .receipt;
    let mut c_queued_effects = Effects::accepted(&concurrent_calls);
    c_queued_effects.queued_label = 3;
    let (c_preparation, c_task) = complete_preparation(message(3, None), c_queued_effects);
    let c_receipt = c_preparation
        .admit_awaited(c_task, &mut queue)
        .expect("admit C preparation")
        .receipt;

    let mut results = Vec::new();
    b_provider.resolve(Ok(()));
    match poll_once(b_process.as_mut()) {
        Poll::Ready(Ok(())) => {}
        Poll::Ready(Err(error)) => panic!("B processing failed: {error:?}"),
        Poll::Pending => panic!("B provider must settle"),
    }
    trace_tasks
        .resolve_processing(b_process_task, &drain, &mut queue)
        .expect("resolve B");
    let b_result = queue.take_awaited_result(b_receipt).expect("B result");
    results.push(format!("B:{}", result_label(b_result)));

    // source FIFO continues A then C only after B resolution
    for (label, receipt) in [("A", a_receipt), ("C", c_receipt)] {
        let in_flight = drain
            .start_next(&mut queue)
            .expect("owning trace drain")
            .expect("trace message");
        let (processing, processing_task) =
            complete_processing(in_flight, Effects::accepted(&concurrent_calls));
        processing
            .resolve_processing(processing_task, &drain, &mut queue)
            .expect("resolve trace message");
        let result = queue.take_awaited_result(receipt).expect("trace result");
        results.push(format!("{label}:{}", result_label(result)));
    }
    drain.finish(&mut queue).expect("trace queue empty");
    let concurrent = concurrent_calls
        .borrow()
        .iter()
        .map(|call| match call {
            Call::Queued(label) => format!("queued:{label}"),
            Call::Dequeued => "dequeued".to_owned(),
            Call::Policy => "policy:unpaused".to_owned(),
            Call::Provider(1) => "provider:A".to_owned(),
            Call::Provider(2) => "provider:B".to_owned(),
            Call::Provider(3) => "provider:C".to_owned(),
            Call::Finished(PushNotificationFinishedStatus::Accepted) => {
                "finished:accepted".to_owned()
            }
            unexpected => panic!("unexpected concurrent call: {unexpected:?}"),
        })
        .collect::<Vec<_>>();
    println!(
        "\nTRACE [\"push-concurrent\",[[{}],[{}]]]",
        trace_strings(&concurrent),
        trace_strings(&results),
    );

    let retry_calls = Rc::new(RefCell::new(Vec::new()));
    let mut retry_queue = AsyncPushQueue::new();
    let (retry_preparation, retry_preparation_task) =
        complete_preparation(message(1, None), Effects::accepted(&retry_calls));
    let (retry_drain, retry_receipt) = started(
        retry_preparation
            .admit_awaited(retry_preparation_task, &mut retry_queue)
            .expect("admit retry preparation"),
    );
    let retry_in_flight = retry_drain
        .start_next(&mut retry_queue)
        .expect("retry drain")
        .expect("retry message");
    let mut retry_effects = Effects::accepted(&retry_calls);
    retry_effects.policies = [
        Gate::ready(Ok(PushNotificationPolicy::Unpaused)),
        Gate::ready(Ok(PushNotificationPolicy::Paused)),
    ]
    .into();
    retry_effects.providers = [Gate::ready(Err(PushProviderFailure::Temporary))].into();
    retry_effects.delays = [Gate::ready(())].into();
    let (retry_processing, retry_processing_task) =
        complete_processing(retry_in_flight, retry_effects);
    retry_processing
        .resolve_processing(retry_processing_task, &retry_drain, &mut retry_queue)
        .expect("resolve retry");
    let retry_result = retry_queue
        .take_awaited_result(retry_receipt)
        .expect("retry result");
    retry_drain
        .finish(&mut retry_queue)
        .expect("retry queue empty");
    let mut policy_index = 0;
    let retry = retry_calls
        .borrow()
        .iter()
        .map(|call| match call {
            Call::Queued(_) => "queued".to_owned(),
            Call::Dequeued => "dequeued".to_owned(),
            Call::Policy => {
                policy_index += 1;
                if policy_index == 1 {
                    "policy:unpaused".to_owned()
                } else {
                    "policy:paused".to_owned()
                }
            }
            Call::Provider(_) => "provider:retry".to_owned(),
            Call::Retry(_) => "retry".to_owned(),
            Call::Delay(delay) => format!("delay:{delay}"),
            Call::Finished(PushNotificationFinishedStatus::Paused) => "finished:paused".to_owned(),
            unexpected => panic!("unexpected retry call: {unexpected:?}"),
        })
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"push-retry\",[[{}],\"{}\"]]",
        trace_strings(&retry),
        result_label(retry_result),
    );

    let permanent_calls = Rc::new(RefCell::new(Vec::new()));
    let mut permanent_queued = Effects::accepted(&permanent_calls);
    permanent_queued.queued = Gate::ready(Err("queued unavailable"));
    permanent_queued.queued_error = true;
    let mut permanent_queue = AsyncPushQueue::new();
    let (permanent_preparation, permanent_preparation_task) =
        complete_preparation(message(1, Some("permanent")), permanent_queued);
    let (permanent_drain, permanent_receipt) = started(
        permanent_preparation
            .admit_awaited(permanent_preparation_task, &mut permanent_queue)
            .expect("admit permanent preparation"),
    );
    let permanent_in_flight = permanent_drain
        .start_next(&mut permanent_queue)
        .expect("permanent drain")
        .expect("permanent message");
    let mut permanent_effects = Effects::accepted(&permanent_calls);
    permanent_effects.dequeued = Gate::ready(Err("dequeued unavailable"));
    permanent_effects.dequeued_error = true;
    permanent_effects.providers = [Gate::ready(Err(
        PushProviderFailure::RegistrationTokenNotRegistered,
    ))]
    .into();
    permanent_effects.clears = [Gate::ready(Ok(()))].into();
    permanent_effects.finished = Gate::ready(Err("finished unavailable"));
    permanent_effects.finished_error = true;
    let (permanent_processing, permanent_processing_task) =
        complete_processing(permanent_in_flight, permanent_effects);
    permanent_processing
        .resolve_processing(
            permanent_processing_task,
            &permanent_drain,
            &mut permanent_queue,
        )
        .expect("resolve permanent");
    let permanent_result = permanent_queue
        .take_awaited_result(permanent_receipt)
        .expect("permanent result");
    permanent_drain
        .finish(&mut permanent_queue)
        .expect("permanent queue empty");
    let permanent = permanent_calls
        .borrow()
        .iter()
        .map(|call| match call {
            Call::QueuedError => "queued-error".to_owned(),
            Call::DequeuedError => "dequeued-error".to_owned(),
            Call::Policy => "policy:unpaused".to_owned(),
            Call::Provider(_) => "provider:permanent".to_owned(),
            Call::TokenFind(_) => "token-find:permanent".to_owned(),
            Call::Clear(_) => "token-clear".to_owned(),
            Call::FinishedError(PushNotificationFinishedStatus::Failed) => {
                "finished-error:failed".to_owned()
            }
            unexpected => panic!("unexpected permanent call: {unexpected:?}"),
        })
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"push-permanent\",[[{}],\"{}\"]]",
        trace_strings(&permanent),
        result_label(permanent_result),
    );

    let exhaustion_calls = Rc::new(RefCell::new(Vec::new()));
    let mut exhaustion_queue = AsyncPushQueue::new();
    let (exhaustion_preparation, exhaustion_preparation_task) =
        complete_preparation(message(1, None), Effects::accepted(&exhaustion_calls));
    let (exhaustion_drain, exhaustion_receipt) = started(
        exhaustion_preparation
            .admit_awaited(exhaustion_preparation_task, &mut exhaustion_queue)
            .expect("admit exhaustion preparation"),
    );
    let exhaustion_in_flight = exhaustion_drain
        .start_next(&mut exhaustion_queue)
        .expect("exhaustion drain")
        .expect("exhaustion message");
    let mut exhaustion_effects = Effects::accepted(&exhaustion_calls);
    exhaustion_effects.policies = (0..15)
        .map(|_| Gate::ready(Ok(PushNotificationPolicy::Unpaused)))
        .collect();
    exhaustion_effects.providers = (0..15)
        .map(|_| Gate::ready(Err(PushProviderFailure::Temporary)))
        .collect();
    exhaustion_effects.delays = (0..14).map(|_| Gate::ready(())).collect();
    let (exhaustion_processing, exhaustion_processing_task) =
        complete_processing(exhaustion_in_flight, exhaustion_effects);
    exhaustion_processing
        .resolve_processing(
            exhaustion_processing_task,
            &exhaustion_drain,
            &mut exhaustion_queue,
        )
        .expect("resolve exhaustion");
    let exhaustion_result = exhaustion_queue
        .take_awaited_result(exhaustion_receipt)
        .expect("exhaustion result");
    exhaustion_drain
        .finish(&mut exhaustion_queue)
        .expect("exhaustion queue empty");
    let exhaustion = exhaustion_calls.borrow();
    let policy_count = exhaustion
        .iter()
        .filter(|call| matches!(call, Call::Policy))
        .count();
    let provider_count = exhaustion
        .iter()
        .filter(|call| matches!(call, Call::Provider(_)))
        .count();
    let delays = exhaustion
        .iter()
        .filter_map(|call| match call {
            Call::Delay(delay) => Some(delay.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(",");
    let tail = exhaustion
        .iter()
        .filter_map(|call| match call {
            Call::RetryExhausted => Some("exhausted".to_owned()),
            Call::Finished(PushNotificationFinishedStatus::Failed) => {
                Some("finished:failed".to_owned())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    println!(
        "TRACE [\"push-exhaustion\",[{policy_count},{provider_count},[{delays}],[{}],\"{}\"]]",
        trace_strings(&tail),
        result_label(exhaustion_result),
    );
}
