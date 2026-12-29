use std::{
    cell::RefCell,
    future::{Future, ready},
    pin::Pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use super::*;
use crate::jobs::{
    alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue, normalize_app_metadata,
    },
    alert_subscription_rules::{AlertRulePacificClock, AlertRuleSourceTime},
    push_queue_submit::{
        AccountDevice, PushNotificationFinishedStatus, PushNotificationPolicy, PushProviderFailure,
        PushSendResult,
    },
    push_queue_submit_async::AsyncPushQueueEffects,
    wsf_bulletin_notifications::{
        WsfBulletinDateError, WsfBulletinDetachedPushCustody, WsfBulletinLevel,
        WsfBulletinNotificationSkip,
    },
    wsf_bulletin_terminal_adapter::{
        WsfBulletinNotificationTaskAuthority, WsfBulletinNotificationTaskStartError,
    },
    wsf_notification_async_queue_gateway::{
        WsfNotificationAsyncQueueEffectPair, WsfNotificationAsyncQueueEffectsFactory,
        WsfNotificationAsyncQueueGateway, WsfNotificationAsyncQueueRuntime,
    },
    wsf_notification_recipients::{
        NotificationRecipientPushMessage, WsfNotificationRecipientsError,
        WsfNotificationRecipientsPort, WsfNotificationUserSettings, WsfRecipientPushMessage,
    },
    wsf_notification_sql_recipients_port::{
        WsfNotificationQueueGateway, WsfNotificationQueueMessage,
    },
};

struct Gate<T> {
    state: Rc<RefCell<GateState<T>>>,
}

struct GateState<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

#[derive(Default)]
struct WakeCounter {
    count: AtomicUsize,
}

impl Wake for WakeCounter {
    /// Record one owned runtime wake without running an executor.
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    /// Record one borrowed runtime wake for an explicit scheduling assertion.
    fn wake_by_ref(self: &Arc<Self>) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }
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
                value: None,
                waker: None,
            })),
        }
    }

    /// Settle one fixture future and wake after releasing its cell borrow.
    fn resolve(&self, value: T) {
        let waker = {
            let mut state = self.state.borrow_mut();
            assert!(state.value.is_none(), "fixture gate settles once");
            state.value = Some(value);
            state.waker.take()
        };
        // wake only a task that has already reached the gated effect
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Future for Gate<T> {
    type Output = T;

    /// Poll without retaining the fixture RefCell borrow across Pending.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        // consume the one settlement exactly once
        if let Some(value) = state.value.take() {
            return Poll::Ready(value);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

type Trace = Rc<RefCell<Vec<&'static str>>>;

struct QueueEffects {
    trace: Trace,
}

impl AsyncPushQueueEffects for QueueEffects {
    type Error = &'static str;
    type Message = WsfNotificationQueueMessage;

    /// Settle queued observability without delaying the queue runtime fixture.
    fn notification_queued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Ok(()))
    }

    /// Settle dequeued observability without delaying the queue runtime fixture.
    fn notification_dequeued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Ok(()))
    }

    /// Preserve the accepted finished status before receipt resolution.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        assert_eq!(status, PushNotificationFinishedStatus::Accepted);
        ready(Ok(()))
    }

    /// Return the unpaused final policy immediately before provider submission.
    fn read_notification_policy(
        &mut self,
    ) -> impl Future<Output = Result<PushNotificationPolicy, Self::Error>> + 'static {
        ready(Ok(PushNotificationPolicy::Unpaused))
    }

    /// Observe the actual bulletin message only at the final provider boundary.
    fn send_provider(
        &mut self,
        message: &Self::Message,
    ) -> impl Future<Output = Result<(), PushProviderFailure>> + 'static {
        let WsfNotificationQueueMessage::Bulletin(message) = message else {
            panic!("bulletin task unexpectedly queued a WSF category message");
        };
        assert_eq!(message.destination().installation_id, "synthetic-token");
        self.trace.borrow_mut().push("provider-bulletin");
        ready(Ok(()))
    }

    /// Accepted provider fixtures never need rejected-token cleanup.
    fn message_user_id(&mut self, _message: &Self::Message) -> Option<String> {
        None
    }

    /// Accepted provider fixtures never clear a rejected token.
    fn clear_rejected_token(
        &mut self,
        _user_id: String,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        ready(Err("unexpected token cleanup"))
    }

    /// Accepted provider fixtures never delay for retry.
    fn delay_milliseconds(&mut self, _delay_ms: u64) -> impl Future<Output = ()> + 'static {
        ready(())
    }

    /// Accepted provider fixtures never log a retry.
    fn log_temporary_retry(&mut self, _delay_ms: u64) {
        panic!("accepted bulletin fixture unexpectedly retried")
    }

    /// Accepted provider fixtures never exhaust retries.
    fn log_retry_exhausted(&mut self) {
        panic!("accepted bulletin fixture unexpectedly exhausted retries")
    }
}

struct QueueEffectsFactory {
    trace: Trace,
}

impl WsfNotificationAsyncQueueEffectsFactory for QueueEffectsFactory {
    type Effects = QueueEffects;
    type Error = &'static str;
    type Message = WsfNotificationQueueMessage;

    /// Bind independent queued and processing effects to the one shared queue.
    fn create_effect_pair(
        &mut self,
        _message: &Self::Message,
    ) -> Result<WsfNotificationAsyncQueueEffectPair<Self::Effects>, Self::Error> {
        Ok(WsfNotificationAsyncQueueEffectPair::new(
            QueueEffects {
                trace: Rc::clone(&self.trace),
            },
            QueueEffects {
                trace: Rc::clone(&self.trace),
            },
        ))
    }
}

struct RecipientPort {
    gateway: Rc<RefCell<WsfNotificationAsyncQueueGateway<QueueEffectsFactory>>>,
    load: Gate<Result<Vec<WsfNotificationUserSettings>, &'static str>>,
    route_groups: Rc<Vec<Vec<String>>>,
    trace: Trace,
}

impl Clone for RecipientPort {
    /// Clone only handles to the shared store gate, route groups, and sole queue gateway.
    fn clone(&self) -> Self {
        Self {
            gateway: Rc::clone(&self.gateway),
            load: self.load.clone(),
            route_groups: Rc::clone(&self.route_groups),
            trace: Rc::clone(&self.trace),
        }
    }
}

impl AlertRulePacificClock for RecipientPort {
    type Error = &'static str;

    /// Bulletin tasks never project explicit departure instants.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        panic!("bulletin fixture unexpectedly projected a departure")
    }

    /// Return one valid runtime-local civil instant for bulletin matching.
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

impl WsfNotificationRecipientsPort for RecipientPort {
    type RuntimeError = &'static str;

    /// Await the externally controlled recipient query result.
    fn load_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>> + '_
    {
        self.trace.borrow_mut().push("recipient-query");
        self.load.clone()
    }

    /// Normalized fixture metadata never needs a write.
    fn write_app_metadata(
        &mut self,
        _subject: &str,
        _app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        ready(Ok(()))
    }

    /// Borrow one canonical synthetic route group.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        self.route_groups.as_slice()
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

    /// The normalized fixture always has a token.
    fn warn_missing_fcm_token(&mut self, _subject: &str) {
        panic!("bulletin fixture unexpectedly lost its token")
    }

    /// Bulletin tasks never use the WSF awaited submit path.
    fn submit_recipient_push(
        &mut self,
        _message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_ {
        ready(Err("unexpected WSF submit"))
    }
}

impl WsfBulletinNotificationPort for RecipientPort {
    /// Transfer the actual projected message to the one accepted queue gateway.
    fn enqueue_bulletin_push(
        &mut self,
        message: NotificationRecipientPushMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::RuntimeError> {
        self.gateway
            .borrow_mut()
            .start_detached(WsfNotificationQueueMessage::Bulletin(message))
            .map_err(|_| "queue start failed")
    }
}

struct RecipientFactory {
    port: RecipientPort,
}

struct RejectingRecipientFactory;

impl WsfBulletinNotificationRecipientFactory for RejectingRecipientFactory {
    type Error = &'static str;
    type RuntimeError = &'static str;
    type Port = RecipientPort;

    /// Reject before task creation so the original notification remains recoverable.
    fn create_recipient_port(&mut self) -> Result<Self::Port, Self::Error> {
        Err("recipient authority unavailable")
    }
}

impl WsfBulletinNotificationRecipientFactory for RecipientFactory {
    type Error = &'static str;
    type RuntimeError = &'static str;
    type Port = RecipientPort;

    /// Return one owned scanner handle sharing the same accepted queue gateway.
    fn create_recipient_port(&mut self) -> Result<Self::Port, Self::Error> {
        Ok(self.port.clone())
    }
}

/// Poll one future exactly once with a no-op outer executor waker.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// Poll one future with an observable executor wake authority.
fn poll_with_waker<F: Future>(future: Pin<&mut F>, waker: &Waker) -> Poll<F::Output> {
    let mut context = Context::from_waker(waker);
    future.poll(&mut context)
}

/// Drive the accepted queue runtime until no task is currently runnable.
fn drive_queue(runtime: &mut Pin<Box<WsfNotificationAsyncQueueRuntime<QueueEffectsFactory>>>) {
    assert!(poll_once(runtime.as_mut()).is_pending());
}

/// Build one normalized subscriber row for service-alert bulletin matching.
fn subscriber_row() -> WsfNotificationUserSettings {
    let route_groups = vec![vec!["14".to_owned(), "5".to_owned()]];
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
    let normalized = normalize_app_metadata(&legacy, &route_groups)
        .expect("normalize subscriber fixture")
        .raw()
        .clone();
    WsfNotificationUserSettings {
        subject: "synthetic-subject".to_owned(),
        app_metadata: Some(normalized),
    }
}

/// Build one constructor-prepared high-priority bulletin.
fn notification(date: f64) -> WsfBulletinNotification {
    WsfBulletinNotification {
        body_html: "<p>Service alert</p>".to_owned(),
        body_text: "Service alert".to_owned(),
        date,
        ignore_all: false,
        level: WsfBulletinLevel::High,
        route_prefix: "All".to_owned(),
        terminal_id: "14".to_owned(),
        title: "Terminal bulletin".to_owned(),
        url: Some("https://ferry.test/terminal/14".to_owned()),
    }
}

/// Constructor custody returns before recipient lookup and later queue provider completion.
#[test]
fn detached_constructor_task_survives_poller_drop_and_queues_later() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let load = Gate::pending();
    let (gateway, queue_runtime) = WsfNotificationAsyncQueueGateway::new(QueueEffectsFactory {
        trace: Rc::clone(&trace),
    });
    let gateway = Rc::new(RefCell::new(gateway));
    let port = RecipientPort {
        gateway: Rc::clone(&gateway),
        load: load.clone(),
        route_groups: Rc::new(vec![vec!["14".to_owned(), "5".to_owned()]]),
        trace: Rc::clone(&trace),
    };
    let owner = WsfBulletinNotificationTaskOwner::new(1_800_000_000.0, RecipientFactory { port });
    let mut constructor_authority = owner.clone();
    let custody = constructor_authority
        .start_owned_bulletin_notification_task(notification(1_800_000_001.0))
        .expect("constructor transfers task custody");
    assert_eq!(trace.borrow().as_slice(), ["recipient-query"]);
    trace.borrow_mut().push("persist-active");
    let mut first_runtime = Box::pin(owner.claim_runtime().expect("claim first retained runtime"));
    assert!(poll_once(first_runtime.as_mut()).is_pending());
    drop(first_runtime);

    let wake_counter = Arc::new(WakeCounter::default());
    let runtime_waker = Waker::from(Arc::clone(&wake_counter));
    let mut resumed_runtime = Box::pin(owner.claim_runtime().expect("resume retained runtime"));
    assert!(poll_with_waker(resumed_runtime.as_mut(), &runtime_waker).is_pending());
    assert_eq!(wake_counter.count.load(Ordering::Relaxed), 0);
    load.resolve(Ok(vec![subscriber_row()]));
    assert_eq!(wake_counter.count.load(Ordering::Relaxed), 1);
    let Poll::Ready(Ok((claimed, terminal))) =
        poll_with_waker(resumed_runtime.as_mut(), &runtime_waker)
    else {
        panic!("source wake must resume and terminalize the detached task")
    };
    assert_eq!(claimed, custody);
    assert_eq!(
        trace.borrow().as_slice(),
        ["recipient-query", "persist-active"]
    );
    match terminal {
        WsfBulletinNotificationTaskTerminal::Completed(
            WsfBulletinNotificationReport::DetachedQueueCustody {
                messages_started: 1,
            },
        ) => {}
        _ => panic!("bulletin task must report one detached queue start"),
    }

    let mut queue_runtime = Box::pin(queue_runtime);
    drive_queue(&mut queue_runtime);
    assert_eq!(
        trace.borrow().as_slice(),
        ["recipient-query", "persist-active", "provider-bulletin"]
    );
}

/// Keep the runtime scheduled when a different ready task remains after Pending.
#[test]
fn runtime_reschedules_when_another_task_is_already_ready() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let load = Gate::pending();
    let (gateway, _queue_runtime) = WsfNotificationAsyncQueueGateway::new(QueueEffectsFactory {
        trace: Rc::clone(&trace),
    });
    let port = RecipientPort {
        gateway: Rc::new(RefCell::new(gateway)),
        load,
        route_groups: Rc::new(vec![vec!["14".to_owned(), "5".to_owned()]]),
        trace,
    };
    let owner = WsfBulletinNotificationTaskOwner::new(1_800_000_000.0, RecipientFactory { port });
    let mut authority = owner.clone();
    // retain two independently started source tasks behind the same pending fixture
    for date in [1_800_000_001.0, 1_800_000_002.0] {
        let _ = authority
            .start_owned_bulletin_notification_task(notification(date))
            .expect("start retained ready-order fixture");
    }
    let wake_counter = Arc::new(WakeCounter::default());
    let runtime_waker = Waker::from(Arc::clone(&wake_counter));
    let mut runtime = Box::pin(owner.claim_runtime().expect("claim ready-order runtime"));
    assert!(poll_with_waker(runtime.as_mut(), &runtime_waker).is_pending());
    let task_wakes = owner
        .inner
        .borrow()
        .tasks
        .values()
        .map(|task| Arc::clone(&task.wake))
        .collect::<Vec<_>>();
    // simulate two independent source settlements before the runtime is repolled
    for task_wake in task_wakes {
        task_wake.wake_by_ref();
    }
    let wakes_before_poll = wake_counter.count.load(Ordering::Relaxed);
    assert!(poll_with_waker(runtime.as_mut(), &runtime_waker).is_pending());
    assert_eq!(
        wake_counter.count.load(Ordering::Relaxed),
        wakes_before_poll + 1
    );
}

/// Preserve source skip and date error terminals without scanning recipients.
#[test]
fn task_terminal_preserves_skip_and_error_without_delivery_claim() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let load = Gate::pending();
    let (gateway, _queue_runtime) = WsfNotificationAsyncQueueGateway::new(QueueEffectsFactory {
        trace: Rc::clone(&trace),
    });
    let port = RecipientPort {
        gateway: Rc::new(RefCell::new(gateway)),
        load,
        route_groups: Rc::new(vec![vec!["14".to_owned(), "5".to_owned()]]),
        trace: Rc::clone(&trace),
    };
    let owner = WsfBulletinNotificationTaskOwner::new(1_800_000_000.0, RecipientFactory { port });
    let mut authority = owner.clone();
    let wake_counter = Arc::new(WakeCounter::default());
    let runtime_waker = Waker::from(Arc::clone(&wake_counter));
    let mut runtime = Box::pin(
        owner
            .claim_runtime()
            .expect("claim immediate terminal runtime"),
    );
    assert!(poll_with_waker(runtime.as_mut(), &runtime_waker).is_pending());
    let _ = authority
        .start_owned_bulletin_notification_task(notification(1_799_999_999.0))
        .expect("start and drop old bulletin custody");
    assert_eq!(wake_counter.count.load(Ordering::Relaxed), 1);
    let Poll::Ready(Ok((_, old_terminal))) = poll_with_waker(runtime.as_mut(), &runtime_waker)
    else {
        panic!("immediate source terminal must wake and complete the retained runtime")
    };
    match old_terminal {
        WsfBulletinNotificationTaskTerminal::Completed(WsfBulletinNotificationReport::Skipped(
            WsfBulletinNotificationSkip::Old,
        )) => {}
        _ => panic!("old bulletin must retain the source skip"),
    }

    let invalid = authority
        .start_owned_bulletin_notification_task(notification(f64::NAN))
        .expect("start invalid-date bulletin task");
    match owner.take_terminal(invalid).expect("take invalid terminal") {
        WsfBulletinNotificationTaskTerminal::Failed(WsfBulletinNotificationError::Date(
            WsfBulletinDateError::NonFiniteDate,
        )) => {}
        _ => panic!("invalid date must retain the typed source error"),
    }
    assert!(trace.borrow().is_empty());
}

/// Preserve the complete original notification when recipient task creation rejects.
#[test]
fn task_start_failure_returns_original_notification() {
    let original = notification(1_800_000_001.0);
    let owner = WsfBulletinNotificationTaskOwner::new(1_800_000_000.0, RejectingRecipientFactory);
    let mut authority = owner.clone();
    match authority.start_owned_bulletin_notification_task(original.clone()) {
        Err(WsfBulletinNotificationTaskStartError {
            notification,
            source,
        }) => {
            assert_eq!(source, "recipient authority unavailable");
            assert_eq!(*notification, original);
        }
        Ok(_) => panic!("rejected recipient authority must not start a task"),
    }
    assert!(owner.inner.borrow().tasks.is_empty());
}

/// Preserve asynchronous recipient-query rejection after constructor custody succeeded.
#[test]
fn recipient_query_failure_is_a_retained_task_terminal() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let load = Gate::pending();
    let (gateway, _queue_runtime) = WsfNotificationAsyncQueueGateway::new(QueueEffectsFactory {
        trace: Rc::clone(&trace),
    });
    let port = RecipientPort {
        gateway: Rc::new(RefCell::new(gateway)),
        load: load.clone(),
        route_groups: Rc::new(vec![vec!["14".to_owned(), "5".to_owned()]]),
        trace: Rc::clone(&trace),
    };
    let owner = WsfBulletinNotificationTaskOwner::new(1_800_000_000.0, RecipientFactory { port });
    let mut authority = owner.clone();
    let custody = authority
        .start_owned_bulletin_notification_task(notification(1_800_000_001.0))
        .expect("constructor retains query task before rejection");
    assert_eq!(trace.borrow().as_slice(), ["recipient-query"]);
    let wake_counter = Arc::new(WakeCounter::default());
    let runtime_waker = Waker::from(Arc::clone(&wake_counter));
    let mut runtime = Box::pin(owner.claim_runtime().expect("claim query failure runtime"));
    assert!(poll_with_waker(runtime.as_mut(), &runtime_waker).is_pending());
    load.resolve(Err("settings unavailable"));
    assert_eq!(wake_counter.count.load(Ordering::Relaxed), 1);
    let Poll::Ready(Ok((claimed, terminal))) = poll_with_waker(runtime.as_mut(), &runtime_waker)
    else {
        panic!("recipient rejection must wake and terminalize its retained task")
    };
    assert_eq!(claimed, custody);
    match terminal {
        WsfBulletinNotificationTaskTerminal::Failed(WsfBulletinNotificationError::Recipients(
            WsfNotificationRecipientsError::Load("settings unavailable"),
        )) => {}
        _ => panic!("recipient rejection must remain an in-task typed terminal"),
    }
    assert_eq!(trace.borrow().as_slice(), ["recipient-query"]);
}
