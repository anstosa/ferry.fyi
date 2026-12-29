use std::{
    cell::RefCell,
    collections::VecDeque,
    future::{Future, Ready, ready},
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    jobs::{
        alert_metadata_normalization::{
            AlertMetadataJsonValue, normalize_app_metadata, stringify_app_metadata,
        },
        push_queue_submit::{
            AccountDevice, PushNotificationFinishedStatus, PushNotificationPolicy,
            PushProviderFailure,
        },
        push_queue_submit_async::{
            AsyncPushControlledResolveError, AsyncPushPreparationTask, AsyncPushQueue,
            AsyncPushQueueEffects, AsyncPushQueueStateError, AsyncPushResolution,
            AsyncPushTaskController, AsyncPushTaskStateError,
        },
        wsf_bulletin_notifications::{
            WsfBulletinLevel, WsfBulletinNotification, WsfBulletinNotificationReport,
            send_wsf_bulletin_pushes,
        },
        wsf_notification_dispatch::{
            WsfNotificationData, WsfNotificationDispatchRequest, WsfNotificationRoute,
            dispatch_wsf_notification,
        },
        wsf_notification_recipients::WsfNotificationRecipients,
    },
    persistence::notification_user_settings_sql::{
        NOTIFICATION_USER_SETTINGS_SCAN_SQL, NOTIFICATION_USER_SETTINGS_UPDATE_SQL,
        NotificationUserSettingsSqlBind, NotificationUserSettingsSqlRow,
        NotificationUserSettingsTimestamp, NotificationUserSettingsUpdateStatement,
    },
};

type Trace = Rc<RefCell<Vec<&'static str>>>;

/// Drive one fixture future whose controller-owned effects are immediately ready.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // fixture effects must settle without an external executor
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Build one JavaScript-ordered JSON object.
fn object(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Build one complete driver-decoded settings row.
fn row(subject: &str, app_metadata: AlertMetadataJsonObject) -> NotificationUserSettingsSqlRow {
    NotificationUserSettingsSqlRow {
        app_metadata: AlertMetadataJsonValue::Object(app_metadata),
        favorite_route_ids: AlertMetadataJsonValue::Null,
        subject: subject.to_owned(),
        created_at: NotificationUserSettingsTimestamp { unix_micros: 10 },
        updated_at: NotificationUserSettingsTimestamp { unix_micros: 20 },
    }
}

/// Retain one update's non-secret positional evidence outside its borrowed statement.
struct ObservedUpdate {
    json: String,
    sql: &'static str,
    subject: String,
}

/// Return source-ordered scans and capture actual adapter statements.
struct SqlTransport {
    loads: VecDeque<Vec<NotificationUserSettingsSqlRow>>,
    trace: Trace,
    updates: Vec<ObservedUpdate>,
}

impl NotificationUserSettingsSqlTransport for SqlTransport {
    type Error = &'static str;
    type LoadFuture<'a> = Ready<Result<Vec<NotificationUserSettingsSqlRow>, Self::Error>>;
    type UpdateFuture<'a> = Ready<Result<(), Self::Error>>;
    type FindFuture<'a> = Ready<Result<Option<NotificationUserSettingsSqlRow>, Self::Error>>;

    /// Return the next actual scan result without adding store order.
    fn load_user_settings<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        assert_eq!(sql, NOTIFICATION_USER_SETTINGS_SCAN_SQL);
        self.trace.borrow_mut().push("sql-load");
        ready(Ok(self.loads.pop_front().expect("queued SQL scan")))
    }

    /// The accepted provider path does not perform permanent-token lookup.
    fn find_user_settings_by_subject<'a>(
        &'a mut self,
        _sql: &'static str,
        _subject: &'a str,
    ) -> Self::FindFuture<'a> {
        panic!("accepted fixture unexpectedly cleared a rejected token")
    }

    /// Sample the managed timestamp immediately before each normalization update.
    fn updated_at_now(&mut self) -> NotificationUserSettingsTimestamp {
        self.trace.borrow_mut().push("sql-clock");
        NotificationUserSettingsTimestamp { unix_micros: 30 }
    }

    /// Copy only the bound update evidence needed by the fixture.
    fn update_app_metadata<'a>(
        &'a mut self,
        statement: &'a NotificationUserSettingsUpdateStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        let [
            NotificationUserSettingsSqlBind::Jsonb(json),
            NotificationUserSettingsSqlBind::Timestamp(_),
            NotificationUserSettingsSqlBind::Text(subject),
        ] = &statement.binds
        else {
            panic!("normalization update bind order changed");
        };
        self.trace.borrow_mut().push("sql-update");
        self.updates.push(ObservedUpdate {
            json: (*json).to_owned(),
            sql: statement.sql,
            subject: (*subject).to_owned(),
        });
        ready(Ok(()))
    }
}

/// Supply distinct Pacific and runtime-local civil projections.
struct Authorities {
    trace: Trace,
}

impl WsfNotificationRecipientAuthorities for Authorities {
    type Error = &'static str;

    /// Project the WSF departure into the subscribed Sunday window.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        self.trace.borrow_mut().push("pacific-clock");
        Ok(AlertRuleSourceTime::new(
            "2026-07-05".to_owned(),
            7,
            12,
            0,
            0,
        ))
    }

    /// Project the omitted bulletin clock through its separate runtime-local path.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        self.trace.borrow_mut().push("local-clock");
        Ok(AlertRuleSourceTime::new(
            "2026-07-05".to_owned(),
            7,
            12,
            0,
            0,
        ))
    }

    /// Preserve the already reviewed absolute fixture URL.
    fn project_web_link(&mut self, url: &str) -> Option<String> {
        self.trace.borrow_mut().push("url");
        Some(url.to_owned())
    }

    /// resolve the test-owned device identities for this fixture
    fn load_ready_devices<'a>(
        &'a mut self,
        _subject: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<AccountDevice>, Self::Error>> + 'a {
        std::future::ready(Ok(vec![AccountDevice {
            installation_id: "synthetic-token".into(),
            token_revision: 1,
            binding_revision: 1,
        }]))
    }

    /// A valid fixture token never reaches the warning authority.
    fn warn_missing_fcm_token(&mut self, _subject: &str) {
        panic!("fixture recipient unexpectedly lost its token")
    }
}

/// Record the accepted async queue effects without retaining message content.
struct QueueEffects {
    trace: Trace,
}

impl AsyncPushQueueEffects for QueueEffects {
    type Error = &'static str;
    type Message = WsfNotificationQueueMessage;

    /// Record queued observability before admission.
    fn notification_queued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.trace.borrow_mut().push("queue-queued");
        ready(Ok(()))
    }

    /// Record dequeue observability before policy evaluation.
    fn notification_dequeued(&mut self) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.trace.borrow_mut().push("queue-dequeued");
        ready(Ok(()))
    }

    /// Record the accepted terminal result before receipt resolution.
    fn notification_finished(
        &mut self,
        status: PushNotificationFinishedStatus,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        assert_eq!(status, PushNotificationFinishedStatus::Accepted);
        self.trace.borrow_mut().push("queue-finished");
        ready(Ok(()))
    }

    /// Return the unpaused final policy for this synthetic attempt.
    fn read_notification_policy(
        &mut self,
    ) -> impl Future<Output = Result<PushNotificationPolicy, Self::Error>> + 'static {
        self.trace.borrow_mut().push("queue-policy");
        ready(Ok(PushNotificationPolicy::Unpaused))
    }

    /// Accept either typed message variant at the same provider boundary.
    fn send_provider(
        &mut self,
        message: &Self::Message,
    ) -> impl Future<Output = Result<(), PushProviderFailure>> + 'static {
        assert_eq!(message.destination().installation_id, "synthetic-token");
        self.trace.borrow_mut().push(match message {
            WsfNotificationQueueMessage::Wsf(_) => "provider-wsf",
            WsfNotificationQueueMessage::Bulletin(_) => "provider-bulletin",
        });
        ready(Ok(()))
    }

    /// Copy only the internal subject eligible for rejected-token cleanup.
    fn message_user_id(&mut self, message: &Self::Message) -> Option<String> {
        Some(message.user_id().to_owned())
    }

    /// The accepted fixture never clears a provider-rejected token.
    fn clear_rejected_token(
        &mut self,
        _user_id: String,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'static {
        self.trace.borrow_mut().push("unexpected-token-clear");
        ready(Err("unexpected token clear"))
    }

    /// The accepted fixture never delays a provider retry.
    fn delay_milliseconds(&mut self, _delay_ms: u64) -> impl Future<Output = ()> + 'static {
        self.trace.borrow_mut().push("unexpected-retry-delay");
        ready(())
    }

    /// The accepted fixture never logs a provider retry.
    fn log_temporary_retry(&mut self, _delay_ms: u64) {
        panic!("accepted fixture unexpectedly retried")
    }

    /// The accepted fixture never exhausts provider retries.
    fn log_retry_exhausted(&mut self) {
        panic!("accepted fixture unexpectedly exhausted retries")
    }
}

/// Classify actual controller and queue ownership failures in the synthetic gateway.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GatewayError {
    Task(AsyncPushTaskStateError),
    Queue(AsyncPushQueueStateError),
    Resolve(AsyncPushControlledResolveError),
    MissingDetachedTask,
    MissingDrain,
    MissingMessage,
    MissingResult,
    WrongResolution,
}

/// Drive both caller modes through one actual queue and runtime-owned task controller.
struct Gateway {
    controller: AsyncPushTaskController<WsfNotificationQueueMessage>,
    detached_tasks: VecDeque<AsyncPushPreparationTask>,
    queue: AsyncPushQueue<WsfNotificationQueueMessage>,
    trace: Trace,
}

impl Gateway {
    /// Construct one empty final queue boundary.
    fn new(trace: Trace) -> Self {
        Self {
            controller: AsyncPushTaskController::new(),
            detached_tasks: VecDeque::new(),
            queue: AsyncPushQueue::new(),
            trace,
        }
    }

    /// Build independent owned effects for one controller task.
    fn effects(&self) -> QueueEffects {
        QueueEffects {
            trace: Rc::clone(&self.trace),
        }
    }

    /// Complete one controller-owned preparation whose fixture effects are ready.
    fn prepare(
        &self,
        message: WsfNotificationQueueMessage,
    ) -> Result<AsyncPushPreparationTask, GatewayError> {
        let task = self.controller.start_preparation(message, self.effects());
        block_on_ready(
            self.controller
                .poll_preparation(task)
                .map_err(GatewayError::Task)?,
        )
        .map_err(GatewayError::Task)?;
        Ok(task)
    }

    /// Complete one actual drain and return its typed caller resolution.
    fn drain(
        &mut self,
        drain: crate::jobs::push_queue_submit_async::RunningAsyncPushQueueDrain,
    ) -> Result<AsyncPushResolution, GatewayError> {
        let in_flight = drain
            .start_next(&mut self.queue)
            .map_err(GatewayError::Queue)?
            .ok_or(GatewayError::MissingMessage)?;
        let task = self.controller.start_processing(in_flight, self.effects());
        block_on_ready(
            self.controller
                .poll_processing(task)
                .map_err(GatewayError::Task)?,
        )
        .map_err(GatewayError::Task)?;
        let resolution = self
            .controller
            .resolve_processing(task, &drain, &mut self.queue)
            .map_err(GatewayError::Resolve)?;
        drain.finish(&mut self.queue).map_err(GatewayError::Queue)?;
        Ok(resolution)
    }

    /// Resume one runtime-owned detached task through queue completion.
    fn finish_next_detached(&mut self) -> Result<(), GatewayError> {
        let task = self
            .detached_tasks
            .pop_front()
            .ok_or(GatewayError::MissingDetachedTask)?;
        block_on_ready(
            self.controller
                .poll_preparation(task)
                .map_err(GatewayError::Task)?,
        )
        .map_err(GatewayError::Task)?;
        let submission = self
            .controller
            .admit_detached(task, &mut self.queue)
            .map_err(GatewayError::Task)?;
        let drain = submission.drain.ok_or(GatewayError::MissingDrain)?;
        let resolution = self.drain(drain)?;
        // finish only the exact detached custody retained by this runtime task
        if !matches!(
            resolution,
            AsyncPushResolution::Detached { custody, .. } if custody == submission.custody
        ) {
            return Err(GatewayError::WrongResolution);
        }
        Ok(())
    }
}

impl WsfNotificationQueueGateway for Gateway {
    type Error = GatewayError;

    /// Complete awaited preparation, processing, resolution, and drain ownership.
    async fn submit_awaited(
        &mut self,
        message: WsfNotificationQueueMessage,
    ) -> Result<PushSendResult, Self::Error> {
        let prepared = self.prepare(message)?;
        let submission = self
            .controller
            .admit_awaited(prepared, &mut self.queue)
            .map_err(GatewayError::Task)?;
        let drain = submission.drain.ok_or(GatewayError::MissingDrain)?;
        let resolution = self.drain(drain)?;
        // retain the actual receipt result rather than trusting the resolution copy
        if !matches!(resolution, AsyncPushResolution::Awaited { .. }) {
            return Err(GatewayError::WrongResolution);
        }
        self.queue
            .take_awaited_result(submission.receipt)
            .ok_or(GatewayError::MissingResult)
    }

    /// Retain detached preparation custody without polling provider work for the caller.
    fn start_detached(
        &mut self,
        message: WsfNotificationQueueMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::Error> {
        let task = self.controller.start_preparation(message, self.effects());
        self.detached_tasks.push_back(task);
        Ok(WsfBulletinDetachedPushCustody::captured())
    }
}

/// Build legacy settings that normalize into every terminal notification channel.
fn legacy_metadata() -> AlertMetadataJsonObject {
    object(vec![
        (
            "subscribedTerminals",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("14".to_owned())]),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("synthetic-token".to_owned()),
        ),
    ])
}

/// Prove actual SQL normalization, recipient matching, and both queue caller modes compose.
#[test]
fn sql_recipient_scanner_uses_one_owned_queue_for_wsf_and_bulletin() {
    let trace = Trace::default();
    let route_groups = vec![vec!["14".to_owned(), "5".to_owned()]];
    let legacy = legacy_metadata();
    let normalized = normalize_app_metadata(&legacy, &route_groups)
        .expect("fixture metadata normalization")
        .raw()
        .clone();
    let expected_json = stringify_app_metadata(&normalized).expect("normalized JSON");
    let mut transport = SqlTransport {
        loads: [
            vec![row("synthetic-subject", legacy)],
            vec![row("synthetic-subject", normalized)],
        ]
        .into(),
        trace: Rc::clone(&trace),
        updates: Vec::new(),
    };
    let mut authorities = Authorities {
        trace: Rc::clone(&trace),
    };
    let mut gateway = Gateway::new(Rc::clone(&trace));
    {
        let port = WsfNotificationSqlRecipientsPort::new(
            &mut transport,
            &mut authorities,
            &mut gateway,
            &route_groups,
        );
        let mut recipients = WsfNotificationRecipients::new(port);

        let wsf = WsfNotificationDispatchRequest::Cancellation {
            data: WsfNotificationData {
                body: "Cancelled".to_owned(),
                date: "1800000000000".to_owned(),
                terminal_id: "14".to_owned(),
                title: "Cancelled sailing".to_owned(),
                url: "https://ferry.test/schedule/14/5".to_owned(),
            },
            route: WsfNotificationRoute {
                departure_terminal_id: "14".to_owned(),
                departure_times: vec![1_800_000_000.0],
                terminal_ids: vec!["14".to_owned(), "5".to_owned()],
            },
        };
        let report = block_on_ready(dispatch_wsf_notification(&wsf, &mut recipients))
            .expect("awaited WSF notification");
        assert_eq!(report.messages_awaited, 1);

        let bulletin = WsfBulletinNotification {
            body_html: "<p>Service alert</p>".to_owned(),
            body_text: "Service alert".to_owned(),
            date: 1_800_000_001.0,
            ignore_all: false,
            level: WsfBulletinLevel::High,
            route_prefix: "All".to_owned(),
            terminal_id: "14".to_owned(),
            title: "Terminal bulletin".to_owned(),
            url: Some("https://ferry.test/terminal/14".to_owned()),
        };
        let bulletin_report = block_on_ready(send_wsf_bulletin_pushes(
            &bulletin,
            1_800_000_000.0,
            &mut recipients,
        ))
        .expect("detached bulletin notification");
        assert_eq!(
            bulletin_report,
            WsfBulletinNotificationReport::DetachedQueueCustody {
                messages_started: 1
            }
        );
        let _port = recipients.into_port();
    }
    assert_eq!(gateway.detached_tasks.len(), 1);
    assert_eq!(gateway.queue.unresolved_count(), 0);
    assert!(!trace.borrow().contains(&"provider-bulletin"));
    trace.borrow_mut().push("bulletin-return");
    gateway
        .finish_next_detached()
        .expect("runtime-owned bulletin task completion");
    assert_eq!(transport.loads.len(), 0);
    assert_eq!(transport.updates.len(), 1);
    assert_eq!(
        transport.updates[0].sql,
        NOTIFICATION_USER_SETTINGS_UPDATE_SQL
    );
    assert_eq!(transport.updates[0].subject, "synthetic-subject");
    assert_eq!(transport.updates[0].json, expected_json);
    assert_eq!(gateway.queue.unresolved_count(), 0);
    assert!(!gateway.queue.is_draining());
    assert_eq!(
        trace.borrow().as_slice(),
        [
            "sql-load",
            "sql-clock",
            "sql-update",
            "pacific-clock",
            "url",
            "queue-queued",
            "queue-dequeued",
            "queue-policy",
            "provider-wsf",
            "queue-finished",
            "sql-load",
            "local-clock",
            "url",
            "bulletin-return",
            "queue-queued",
            "queue-dequeued",
            "queue-policy",
            "provider-bulletin",
            "queue-finished",
        ]
    );
    println!(
        "TRACE [\"notification-sql-recipients\",[\"{}\"]]",
        trace.borrow().join("\",\"")
    );
}
