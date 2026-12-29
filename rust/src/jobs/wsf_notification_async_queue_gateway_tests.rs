use std::{
    cell::RefCell,
    collections::VecDeque,
    future::{Future, ready},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::jobs::push_queue_submit::{
    AccountDevice, PushNotificationFinishedStatus, PushNotificationPolicy, PushProviderFailure,
};
use crate::jobs::{
    alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue, normalize_app_metadata,
    },
    alert_subscription_rules::{
        AlertRuleCurrentTime, AlertRulePacificClock, AlertRuleSourceTime, AlertSubscriptionChannel,
    },
    wsf_notification_dispatch::{
        WsfNotificationChannel, WsfNotificationData, WsfNotificationDispatchPort,
        WsfNotificationRecipientQuery,
    },
    wsf_notification_recipients::{
        NotificationRecipientData, NotificationRecipientPushMessage, NotificationRecipientQuery,
        WsfNotificationRecipients, WsfNotificationRecipientsPort, WsfNotificationUserSettings,
        WsfRecipientPushMessage,
    },
    wsf_notification_sql_recipients_port::{
        WsfNotificationQueueGateway, WsfNotificationQueueMessage,
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Message {
    label: &'static str,
}

struct Gate<T> {
    state: Rc<RefCell<GateState<T>>>,
}

struct GateState<T> {
    retained_waker: Option<Waker>,
    value: Option<T>,
    wake_on_ready: bool,
    waker: Option<Waker>,
}

impl<T> Clone for Gate<T> {
    /// Clone only the synthetic settlement cell.
    fn clone(&self) -> Self {
        Self {
            state: Rc::clone(&self.state),
        }
    }
}

impl<T> Gate<T> {
    /// Construct one externally settled fixture future.
    fn pending() -> Self {
        Self {
            state: Rc::new(RefCell::new(GateState {
                retained_waker: None,
                value: None,
                wake_on_ready: false,
                waker: None,
            })),
        }
    }

    /// Construct one immediately settled fixture future.
    fn ready(value: T) -> Self {
        Self {
            state: Rc::new(RefCell::new(GateState {
                retained_waker: None,
                value: Some(value),
                wake_on_ready: false,
                waker: None,
            })),
        }
    }

    /// Resolve one gate and wake only after releasing its cell borrow.
    fn resolve(&self, value: T) {
        let waker = {
            let mut state = self.state.borrow_mut();
            assert!(state.value.is_none(), "fixture gate settles once");
            state.value = Some(value);
            state.waker.take()
        };
        // wake only an actually polled task
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Invoke the last task waker again after its future reached Ready.
    fn wake_again(&self) {
        let waker = self
            .state
            .borrow()
            .retained_waker
            .clone()
            .expect("fixture gate was polled before late wake");
        waker.wake();
    }

    /// Make the fixture future wake its task synchronously while returning Ready.
    fn arm_wake_on_ready(&self) {
        self.state.borrow_mut().wake_on_ready = true;
    }
}

impl<T> Future for Gate<T> {
    type Output = T;

    /// Poll without retaining the fixture cell borrow across Pending.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        // consume the one settled value exactly once
        if let Some(value) = state.value.take() {
            // exercise conforming futures that wake synchronously before Ready
            if state.wake_on_ready {
                context.waker().wake_by_ref();
            }
            return Poll::Ready(value);
        }
        state.waker = Some(context.waker().clone());
        state.retained_waker = Some(context.waker().clone());
        Poll::Pending
    }
}

type Trace = Rc<RefCell<Vec<String>>>;

struct Effects {
    finished: Gate<Result<(), &'static str>>,
    label: &'static str,
    provider: Gate<Result<(), PushProviderFailure>>,
    queued: Gate<Result<(), &'static str>>,
    trace: Trace,
}

impl AsyncPushQueueEffects for Effects {
    type Error = &'static str;
    type Message = Message;

    /// Start the independently controlled queued-status gate.
    fn notification_queued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.trace
            .borrow_mut()
            .push(format!("queued:{}", self.label));
        self.queued.clone()
    }

    /// Record the exact serial dequeue point.
    fn notification_dequeued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.trace
            .borrow_mut()
            .push(format!("dequeued:{}", self.label));
        ready(Ok(()))
    }

    /// Hold caller resolution behind the finished-status gate.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.trace
            .borrow_mut()
            .push(format!("finished:{}:{status:?}", self.label));
        self.finished.clone()
    }

    /// Preserve one final-policy read per provider attempt.
    fn read_notification_policy(
        &mut self,
    ) -> impl Future<Output = Result<PushNotificationPolicy, Self::Error>> + 'static {
        self.trace
            .borrow_mut()
            .push(format!("policy:{}", self.label));
        ready(Ok(PushNotificationPolicy::Unpaused))
    }

    /// Record provider order without storing recipient contents.
    fn send_provider(
        &mut self,
        message: &Self::Message,
    ) -> impl Future<Output = Result<(), PushProviderFailure>> + 'static {
        assert_eq!(message.label, self.label);
        self.trace
            .borrow_mut()
            .push(format!("provider:{}", self.label));
        self.provider.clone()
    }

    /// Synthetic messages have no token-cleanup subject.
    fn message_user_id(&mut self, _message: &Self::Message) -> Option<String> {
        None
    }

    /// Accepted fixtures never invoke rejected-token cleanup.
    fn clear_rejected_token(
        &mut self,
        _user_id: String,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Err("unexpected token cleanup"))
    }

    /// Accepted fixtures never invoke a retry timer.
    fn delay_milliseconds(&mut self, _delay_ms: u64) -> impl Future<Output = ()> + 'static {
        ready(())
    }

    /// Accepted fixtures never log a retry.
    fn log_temporary_retry(&mut self, _delay_ms: u64) {
        panic!("accepted fixture unexpectedly retried")
    }

    /// Accepted fixtures never exhaust retries.
    fn log_retry_exhausted(&mut self) {
        panic!("accepted fixture unexpectedly exhausted retries")
    }
}

struct Plan {
    fail: bool,
    finished: Gate<Result<(), &'static str>>,
    label: &'static str,
    provider: Gate<Result<(), PushProviderFailure>>,
    queued: Gate<Result<(), &'static str>>,
}

struct Factory {
    plans: VecDeque<Plan>,
    trace: Trace,
}

impl WsfNotificationAsyncQueueEffectsFactory for Factory {
    type Effects = Effects;
    type Error = &'static str;
    type Message = Message;

    /// Consume the exact source-order fixture plan for this message.
    fn create_effect_pair(
        &mut self,
        message: &Self::Message,
    ) -> Result<WsfNotificationAsyncQueueEffectPair<Self::Effects>, Self::Error> {
        let plan = self.plans.pop_front().expect("fixture effect plan");
        assert_eq!(plan.label, message.label);
        // a failed start creates neither preparation nor provider effects
        if plan.fail {
            return Err("effect factory unavailable");
        }
        Ok(WsfNotificationAsyncQueueEffectPair::new(
            Effects {
                finished: Gate::ready(Ok(())),
                label: plan.label,
                provider: Gate::ready(Ok(())),
                queued: plan.queued,
                trace: Rc::clone(&self.trace),
            },
            Effects {
                finished: plan.finished,
                label: plan.label,
                provider: plan.provider,
                queued: Gate::ready(Ok(())),
                trace: Rc::clone(&self.trace),
            },
        ))
    }
}

/// Poll one future once with a no-op outer executor waker.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// Complete one fixture future whose effects are already ready.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match poll_once(future.as_mut()) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Drive the runtime until it has no currently runnable task.
fn drive<F>(runtime: &mut Pin<Box<WsfNotificationAsyncQueueRuntime<F>>>)
where
    F: WsfNotificationAsyncQueueEffectsFactory + 'static,
{
    match poll_once(runtime.as_mut()) {
        Poll::Pending => {}
        Poll::Ready(Ok(())) => panic!("queue runtime unexpectedly completed"),
        Poll::Ready(Err(error)) => panic!("queue runtime failed: {}", error_label(&error)),
    }
}

/// Classify synthetic runtime failures without formatting retained messages.
fn error_label<E, M>(error: &WsfNotificationAsyncQueueError<E, M>) -> &'static str {
    match error {
        WsfNotificationAsyncQueueError::Effects { .. } => "effects",
        WsfNotificationAsyncQueueError::Task(_) => "task",
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::WrongDrain) => {
            "queue-wrong-drain"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::WrongReceiptQueue) => {
            "queue-wrong-receipt"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::UnknownReceipt) => {
            "queue-unknown-receipt"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::MessageInFlight) => {
            "queue-message-in-flight"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::NoMessageInFlight) => {
            "queue-no-message-in-flight"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::WrongMessage) => {
            "queue-wrong-message"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::AlreadyResolved) => {
            "queue-already-resolved"
        }
        WsfNotificationAsyncQueueError::Queue(AsyncPushQueueStateError::QueueNotEmpty) => {
            "queue-not-empty"
        }
        WsfNotificationAsyncQueueError::Resolve(_) => "resolve",
        WsfNotificationAsyncQueueError::MissingPreparation => "missing-preparation",
        WsfNotificationAsyncQueueError::MissingAdmittedMessage => "missing-admitted",
        WsfNotificationAsyncQueueError::MissingProcessing => "missing-processing",
        WsfNotificationAsyncQueueError::MissingDrain => "missing-drain",
        WsfNotificationAsyncQueueError::MissingAwaitedReceipt => "missing-receipt",
        WsfNotificationAsyncQueueError::MissingAwaitedResult => "missing-result",
        WsfNotificationAsyncQueueError::ResolutionMismatch => "resolution-mismatch",
        WsfNotificationAsyncQueueError::StaleRuntime => "stale-runtime",
    }
}

/// Preserve queued-status settlement order across awaited and detached callers.
#[test]
fn queued_settlement_controls_one_mixed_fifo() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let queued_a = Gate::pending();
    let queued_b = Gate::pending();
    let provider_a = Gate::pending();
    let provider_b = Gate::pending();
    queued_b.arm_wake_on_ready();
    provider_b.arm_wake_on_ready();
    let factory = Factory {
        plans: [
            Plan {
                fail: false,
                finished: Gate::ready(Ok(())),
                label: "A",
                provider: provider_a.clone(),
                queued: queued_a.clone(),
            },
            Plan {
                fail: false,
                finished: Gate::ready(Ok(())),
                label: "B",
                provider: provider_b.clone(),
                queued: queued_b.clone(),
            },
        ]
        .into(),
        trace: Rc::clone(&trace),
    };
    let (gateway, runtime) = WsfNotificationAsyncQueueGateway::new(factory);
    let mut runtime = Box::pin(runtime);
    let mut awaited = Box::pin(gateway.start_awaited(Message { label: "A" }));
    assert!(
        gateway
            .start_detached_submission(Message { label: "B" })
            .is_ok(),
        "detached start captures runtime task custody"
    );
    assert!(poll_once(awaited.as_mut()).is_pending());
    drive(&mut runtime);

    queued_b.resolve(Ok(()));
    drive(&mut runtime);
    assert!(poll_once(awaited.as_mut()).is_pending());
    provider_b.resolve(Ok(()));
    drive(&mut runtime);
    queued_b.wake_again();
    provider_b.wake_again();
    drive(&mut runtime);
    queued_a.resolve(Ok(()));
    drive(&mut runtime);
    provider_a.resolve(Ok(()));
    drive(&mut runtime);
    assert!(matches!(
        poll_once(awaited.as_mut()),
        Poll::Ready(Ok(PushSendResult::AcceptedByProvider))
    ));
    queued_a.wake_again();
    provider_a.wake_again();
    drive(&mut runtime);

    let providers = trace
        .borrow()
        .iter()
        .filter(|call| call.starts_with("provider:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(providers, ["provider:B", "provider:A"]);
}

/// Dropped caller and runtime pollers retain exact tasks without provider replay.
#[test]
fn dropped_callers_and_runtime_handles_do_not_cancel_work() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let queued_a = Gate::pending();
    let provider_a = Gate::pending();
    let factory = Factory {
        plans: [
            Plan {
                fail: false,
                finished: Gate::ready(Ok(())),
                label: "A",
                provider: provider_a.clone(),
                queued: queued_a.clone(),
            },
            Plan {
                fail: false,
                finished: Gate::ready(Ok(())),
                label: "B",
                provider: Gate::ready(Ok(())),
                queued: Gate::ready(Ok(())),
            },
        ]
        .into(),
        trace: Rc::clone(&trace),
    };
    let (gateway, runtime) = WsfNotificationAsyncQueueGateway::new(factory);
    let mut runtime = Box::pin(runtime);
    let mut caller = Box::pin(gateway.start_awaited(Message { label: "A" }));
    assert!(poll_once(caller.as_mut()).is_pending());
    drive(&mut runtime);
    queued_a.resolve(Ok(()));
    drive(&mut runtime);
    drop(caller);
    drop(runtime);
    assert!(
        gateway
            .start_detached_submission(Message { label: "B" })
            .is_ok(),
        "detached work starts while runtime polling is paused"
    );
    let mut runtime = Box::pin(gateway.claim_runtime().expect("reclaim dropped runtime"));
    drive(&mut runtime);
    provider_a.resolve(Ok(()));
    drive(&mut runtime);

    let providers = trace
        .borrow()
        .iter()
        .filter(|call| call.starts_with("provider:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(providers, ["provider:A", "provider:B"]);
    assert_eq!(
        providers
            .iter()
            .filter(|provider| provider.as_str() == "provider:A")
            .count(),
        1
    );
}

/// Preserve the drain and avoid provider replay after a terminal post-handoff mismatch.
#[test]
fn terminal_post_handoff_error_advances_without_replay() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let provider_a = Gate::pending();
    let factory = Factory {
        plans: [
            Plan {
                fail: false,
                finished: Gate::ready(Ok(())),
                label: "A",
                provider: provider_a.clone(),
                queued: Gate::ready(Ok(())),
            },
            Plan {
                fail: false,
                finished: Gate::ready(Ok(())),
                label: "B",
                provider: Gate::ready(Ok(())),
                queued: Gate::ready(Ok(())),
            },
        ]
        .into(),
        trace: Rc::clone(&trace),
    };
    let (gateway, runtime) = WsfNotificationAsyncQueueGateway::new(factory);
    let mut runtime = Box::pin(runtime);
    let mut caller_a = Box::pin(gateway.start_awaited(Message { label: "A" }));
    let mut caller_b = Box::pin(gateway.start_awaited(Message { label: "B" }));
    assert!(poll_once(caller_a.as_mut()).is_pending());
    assert!(poll_once(caller_b.as_mut()).is_pending());
    drive(&mut runtime);

    {
        let mut state = gateway.state.borrow_mut();
        let wrong_receipt = match state
            .admitted
            .front()
            .expect("B remains admitted behind pending A")
            .mode
        {
            AdmittedMode::Awaited { receipt, .. } => receipt,
            AdmittedMode::Detached { .. } => panic!("B must retain awaited mode"),
        };
        let processing = state
            .processings
            .values_mut()
            .next()
            .expect("A processing remains pending");
        let AdmittedMode::Awaited { submission_id, .. } = processing.mode else {
            panic!("A must retain awaited mode");
        };
        processing.mode = AdmittedMode::Awaited {
            submission_id,
            receipt: wrong_receipt,
        };
    }

    provider_a.resolve(Ok(()));
    match poll_once(runtime.as_mut()) {
        Poll::Ready(Err(WsfNotificationAsyncQueueError::ResolutionMismatch)) => {}
        _ => panic!("injected post-handoff mismatch must surface once"),
    }
    assert!(matches!(
        poll_once(caller_a.as_mut()),
        Poll::Ready(Err(WsfNotificationAsyncQueueError::ResolutionMismatch))
    ));
    drop(runtime);
    let mut runtime = Box::pin(gateway.claim_runtime().expect("reclaim terminal runtime"));
    drive(&mut runtime);
    assert!(matches!(
        poll_once(caller_b.as_mut()),
        Poll::Ready(Ok(PushSendResult::AcceptedByProvider))
    ));
    assert!(gateway.state.borrow().awaited.is_empty());

    let providers = trace
        .borrow()
        .iter()
        .filter(|call| call.starts_with("provider:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(providers, ["provider:A", "provider:B"]);
}

struct ScannerPort {
    loads: VecDeque<Vec<WsfNotificationUserSettings>>,
    route_groups: Vec<Vec<String>>,
}

impl AlertRulePacificClock for ScannerPort {
    type Error = &'static str;

    /// Project every synthetic departure into one valid subscribed civil window.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        Ok(AlertRuleSourceTime::new(
            "2026-07-05".to_owned(),
            7,
            12,
            0,
            0,
        ))
    }

    /// Project omitted bulletin time through the distinct valid local-time path.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        Ok(AlertRuleSourceTime::new(
            "2026-07-05".to_owned(),
            7,
            12,
            0,
            0,
        ))
    }
}

impl WsfNotificationRecipientsPort for ScannerPort {
    type RuntimeError = &'static str;

    /// Return one already-normalized row per actual projection call.
    fn load_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>> + '_
    {
        ready(Ok(self.loads.pop_front().expect("scanner fixture load")))
    }

    /// Already-normalized fixture metadata never needs a persistence write.
    fn write_app_metadata(
        &mut self,
        _subject: &str,
        _app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        ready(Ok(()))
    }

    /// Borrow the canonical synthetic route group.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_groups
    }

    /// Preserve the already absolute fixture link.
    fn project_web_link(&mut self, url: &str) -> Option<String> {
        Some(url.to_owned())
    }

    /// resolve the test-owned device identities for this fixture
    fn load_ready_devices<'a>(
        &'a mut self,
        _subject: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<AccountDevice>, Self::RuntimeError>> + 'a
    {
        std::future::ready(Ok(vec![AccountDevice {
            installation_id: "synthetic-token".into(),
            token_revision: 1,
            binding_revision: 1,
        }]))
    }

    /// The synthetic normalized row always carries a token.
    fn warn_missing_fcm_token(&mut self, _subject: &str) {
        panic!("scanner fixture unexpectedly lost its token")
    }

    /// Message projection tests never submit through the scanner port itself.
    fn submit_recipient_push(
        &mut self,
        _message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_ {
        ready(Ok(PushSendResult::AcceptedByProvider))
    }
}

/// Build normalized legacy terminal subscriptions for all five installed channels.
fn normalized_scanner_metadata(route_groups: &[Vec<String>]) -> AlertMetadataJsonObject {
    let legacy = AlertMetadataJsonObject::new(vec![
        (
            "subscribedTerminals".to_owned(),
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("14".to_owned())]),
        ),
        (
            "fcmToken".to_owned(),
            AlertMetadataJsonValue::String("synthetic-token".to_owned()),
        ),
    ]);
    normalize_app_metadata(&legacy, route_groups)
        .expect("normalize scanner fixture metadata")
        .raw()
        .clone()
}

/// Project one real WSF and one real bulletin queue message through the shared scanner.
fn actual_queue_messages() -> (WsfRecipientPushMessage, NotificationRecipientPushMessage) {
    let route_groups = vec![vec!["14".to_owned(), "5".to_owned()]];
    let metadata = normalized_scanner_metadata(&route_groups);
    let row = || WsfNotificationUserSettings {
        subject: "synthetic-subject".to_owned(),
        app_metadata: Some(metadata.clone()),
    };
    let port = ScannerPort {
        loads: [vec![row()], vec![row()]].into(),
        route_groups,
    };
    let mut recipients = WsfNotificationRecipients::new(port);
    let terminal_ids = vec!["14".to_owned(), "5".to_owned()];
    let departure_times = vec![1_800_000_000.0];
    let wsf_data = WsfNotificationData {
        body: "Cancelled".to_owned(),
        date: "1800000000000".to_owned(),
        terminal_id: "14".to_owned(),
        title: "Cancelled sailing".to_owned(),
        url: "https://ferry.test/schedule/14/5".to_owned(),
    };
    let wsf_messages = block_on_ready(WsfNotificationDispatchPort::query_recipients(
        &mut recipients,
        WsfNotificationRecipientQuery {
            channel: WsfNotificationChannel::Cancellations,
            current_time: AlertRuleCurrentTime::Omitted,
            data: &wsf_data,
            departure_terminal_id: "14",
            departure_times: &departure_times,
            one_time_only: false,
            terminal_ids: &terminal_ids,
        },
    ))
    .expect("project actual WSF recipient message");
    let bulletin_data = NotificationRecipientData {
        body: "Service alert".to_owned(),
        date: "1800000001".to_owned(),
        terminal_id: "14".to_owned(),
        title: "Terminal bulletin".to_owned(),
        url: Some("https://ferry.test/terminal/14".to_owned()),
    };
    let bulletin_messages = block_on_ready(recipients.query_notification_recipients(
        NotificationRecipientQuery {
            channel: Some(AlertSubscriptionChannel::ServiceAlerts),
            current_time: AlertRuleCurrentTime::Omitted,
            data: &bulletin_data,
            departure_terminal_id: Some("14"),
            departure_times: Some(&departure_times),
            one_time_only: false,
            terminal_ids: &terminal_ids,
        },
    ))
    .expect("project actual bulletin recipient message");
    (
        wsf_messages
            .into_iter()
            .next()
            .expect("one actual WSF message"),
        bulletin_messages
            .into_iter()
            .next()
            .expect("one actual bulletin message"),
    )
}

struct RealEffects {
    kind: &'static str,
    trace: Trace,
}

impl AsyncPushQueueEffects for RealEffects {
    type Error = &'static str;
    type Message = WsfNotificationQueueMessage;

    /// Settle queued status immediately for the concrete composition fixture.
    fn notification_queued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Ok(()))
    }

    /// Settle dequeued status immediately for the concrete composition fixture.
    fn notification_dequeued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Ok(()))
    }

    /// Settle finished status immediately after the accepted provider result.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        assert_eq!(status, PushNotificationFinishedStatus::Accepted);
        ready(Ok(()))
    }

    /// Return the unpaused final policy for the concrete fixture.
    fn read_notification_policy(
        &mut self,
    ) -> impl Future<Output = Result<PushNotificationPolicy, Self::Error>> + 'static {
        ready(Ok(PushNotificationPolicy::Unpaused))
    }

    /// Observe both real queue variants at the same final provider boundary.
    fn send_provider(
        &mut self,
        message: &Self::Message,
    ) -> impl Future<Output = Result<(), PushProviderFailure>> + 'static {
        let kind = match message {
            WsfNotificationQueueMessage::Wsf(message) => {
                assert_eq!(message.destination().installation_id, "synthetic-token");
                "wsf"
            }
            WsfNotificationQueueMessage::Bulletin(message) => {
                assert_eq!(message.destination().installation_id, "synthetic-token");
                "bulletin"
            }
        };
        assert_eq!(kind, self.kind);
        self.trace.borrow_mut().push(format!("provider:{kind}"));
        ready(Ok(()))
    }

    /// Accepted fixtures never need a rejected-token subject.
    fn message_user_id(&mut self, _message: &Self::Message) -> Option<String> {
        None
    }

    /// Accepted fixtures never clear a rejected token.
    fn clear_rejected_token(
        &mut self,
        _user_id: String,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Err("unexpected token cleanup"))
    }

    /// Accepted fixtures never wait for a provider retry.
    fn delay_milliseconds(&mut self, _delay_ms: u64) -> impl Future<Output = ()> + 'static {
        ready(())
    }

    /// Accepted fixtures never log a retry.
    fn log_temporary_retry(&mut self, _delay_ms: u64) {
        panic!("concrete fixture unexpectedly retried")
    }

    /// Accepted fixtures never exhaust retries.
    fn log_retry_exhausted(&mut self) {
        panic!("concrete fixture unexpectedly exhausted retries")
    }
}

struct RealFactory {
    trace: Trace,
}

impl WsfNotificationAsyncQueueEffectsFactory for RealFactory {
    type Effects = RealEffects;
    type Error = &'static str;
    type Message = WsfNotificationQueueMessage;

    /// Bind each actual variant to independent queued and processing effects.
    fn create_effect_pair(
        &mut self,
        message: &Self::Message,
    ) -> Result<WsfNotificationAsyncQueueEffectPair<Self::Effects>, Self::Error> {
        let kind = match message {
            WsfNotificationQueueMessage::Wsf(_) => "wsf",
            WsfNotificationQueueMessage::Bulletin(_) => "bulletin",
        };
        Ok(WsfNotificationAsyncQueueEffectPair::new(
            RealEffects {
                kind,
                trace: Rc::clone(&self.trace),
            },
            RealEffects {
                kind,
                trace: Rc::clone(&self.trace),
            },
        ))
    }
}

/// Exercise the installed queue gateway trait with both real projected message variants.
#[test]
fn concrete_gateway_accepts_actual_wsf_and_bulletin_messages() {
    let (wsf, bulletin) = actual_queue_messages();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (mut gateway, runtime) = WsfNotificationAsyncQueueGateway::new(RealFactory {
        trace: Rc::clone(&trace),
    });
    let mut runtime = Box::pin(runtime);
    {
        let mut caller = Box::pin(WsfNotificationQueueGateway::submit_awaited(
            &mut gateway,
            WsfNotificationQueueMessage::Wsf(wsf),
        ));
        drive(&mut runtime);
        assert!(matches!(
            poll_once(caller.as_mut()),
            Poll::Ready(Ok(PushSendResult::AcceptedByProvider))
        ));
    }
    assert!(
        WsfNotificationQueueGateway::start_detached(
            &mut gateway,
            WsfNotificationQueueMessage::Bulletin(bulletin),
        )
        .is_ok()
    );
    drive(&mut runtime);
    assert_eq!(
        trace.borrow().as_slice(),
        ["provider:wsf", "provider:bulletin"]
    );
}

/// Return factory failure with its unadmitted message still owned by the error.
#[test]
fn effect_factory_failure_retains_unstarted_message() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let factory = Factory {
        plans: [Plan {
            fail: true,
            finished: Gate::ready(Ok(())),
            label: "failed",
            provider: Gate::ready(Ok(())),
            queued: Gate::ready(Ok(())),
        }]
        .into(),
        trace,
    };
    let (gateway, _runtime) = WsfNotificationAsyncQueueGateway::new(factory);
    let mut caller = Box::pin(gateway.start_awaited(Message { label: "failed" }));
    match poll_once(caller.as_mut()) {
        Poll::Ready(Err(WsfNotificationAsyncQueueError::Effects { source, message })) => {
            assert_eq!(source, "effect factory unavailable");
            assert_eq!(message, Message { label: "failed" });
        }
        _ => panic!("factory failure must retain its unstarted message"),
    }
}
