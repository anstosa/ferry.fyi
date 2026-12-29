//! Focused source-order fixtures for WSF notification recipient scanning.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::jobs::{
    alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue, stringify_app_metadata,
    },
    alert_subscription_rules::{
        AlertRuleCurrentTime, AlertRulePacificClock, AlertRulePacificTime, AlertSubscriptionChannel,
    },
    push_queue_submit::{AccountDevice, PushSendResult},
    wsf_notification_dispatch::{
        WsfArrivedOneTimeCleanup, WsfCompletedOneTimeSailing, WsfNotificationChannel,
        WsfNotificationData, WsfNotificationDispatchError, WsfNotificationDispatchPort,
        WsfNotificationDispatchRequest, WsfNotificationRecipientQuery, WsfNotificationRoute,
        dispatch_wsf_notification,
    },
    wsf_notification_recipients::{
        NotificationRecipientData, NotificationRecipientQuery, WsfNotificationRecipients,
        WsfNotificationRecipientsError, WsfNotificationRecipientsPort, WsfNotificationUserSettings,
        WsfRecipientPushMessage,
    },
};

const FIXED_SECONDS: f64 = 1_795_550_400.0;
const SAILING_SECONDS: f64 = FIXED_SECONDS + 3_600.0;

/// Keep synthetic settings and effect evidence entirely in memory.
struct Port {
    effects: Vec<String>,
    fail_submit: bool,
    fail_write_subject: Option<String>,
    local_clock_calls: usize,
    rows: Vec<(String, Option<AlertMetadataJsonObject>)>,
    devices: Vec<(String, AccountDevice)>,
    route_groups: Vec<Vec<String>>,
    submissions: Vec<String>,
}

impl AlertRulePacificClock for Port {
    type Error = &'static str;

    /// Project only the two synthetic Pacific instants used by the fixture.
    fn project_pacific_time(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        match epoch_seconds {
            FIXED_SECONDS => Ok(AlertRulePacificTime::new(
                "2026-11-24".to_owned(),
                2,
                12,
                0,
                0,
            )),
            SAILING_SECONDS => Ok(AlertRulePacificTime::new(
                "2026-11-24".to_owned(),
                2,
                13,
                0,
                0,
            )),
            _ => Err("unexpected fixture time"),
        }
    }

    /// Return the frozen process-local source time through its separate seam.
    fn current_local_time(&mut self) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        self.local_clock_calls += 1;
        Ok(AlertRulePacificTime::new(
            "2026-11-24".to_owned(),
            2,
            12,
            0,
            0,
        ))
    }
}

impl WsfNotificationRecipientsPort for Port {
    type RuntimeError = &'static str;

    /// Clone one fresh source-ordered scan.
    fn load_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>> + '_
    {
        self.effects.push("scan".to_owned());
        ready(Ok(self
            .rows
            .iter()
            .map(|(subject, metadata)| WsfNotificationUserSettings {
                subject: subject.clone(),
                app_metadata: metadata.clone(),
            })
            .collect()))
    }

    /// Persist the exact normalized object before resolving the ready future.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        self.effects.push(format!("write:{subject}"));
        // a rejected write leaves its row and all later rows untouched
        if self.fail_write_subject.as_deref() == Some(subject) {
            return ready(Err("write rejected"));
        }
        let row = self
            .rows
            .iter_mut()
            .find(|(row_subject, _)| row_subject == subject)
            .expect("synthetic settings row");
        row.1 = Some(app_metadata.clone());
        ready(Ok(()))
    }

    /// Borrow the one synthetic route group.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_groups
    }

    /// Apply the frozen safe base URL projection used by the Node oracle.
    fn project_web_link(&mut self, url: &str) -> Option<String> {
        url.strip_prefix('/')
            .map(|path| format!("https://fixture.invalid/{path}"))
    }

    /// resolve the test-owned device identities for this fixture
    fn load_ready_devices<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<AccountDevice>, Self::RuntimeError>> + 'a
    {
        let devices = self
            .devices
            .iter()
            .filter(|(owner, _)| owner == subject)
            .map(|(_, device)| device.clone())
            .collect();
        std::future::ready(Ok(devices))
    }

    /// Record only the synthetic subject, never a token or metadata body.
    fn warn_missing_fcm_token(&mut self, subject: &str) {
        self.effects.push(format!("warn:{subject}"));
    }

    /// Record only the non-secret user ID at the final policy boundary.
    fn submit_recipient_push(
        &mut self,
        message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_ {
        let user_id = message.data().user_id.clone();
        self.effects.push(format!("submit:{user_id}"));
        // retain the exact final-boundary transport rejection
        if self.fail_submit {
            return ready(Err("submit rejected"));
        }
        self.submissions.push(user_id);
        ready(Ok(PushSendResult::AcceptedByProvider))
    }
}

/// Poll one immediately-ready held future without an async runtime dependency.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Build one ordered object from compact fixture fields.
fn object(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Build one source rule with indexed, unknown, duplicate, and trimmed fields.
fn raw_rule(id: &str, disabled: bool) -> AlertMetadataJsonValue {
    let mut entries = vec![
        ("2", AlertMetadataJsonValue::String("second".to_owned())),
        (
            "extra",
            AlertMetadataJsonValue::Object(object(vec![
                ("z", AlertMetadataJsonValue::Number(1.0)),
                ("a", AlertMetadataJsonValue::Null),
            ])),
        ),
        (
            "nickname",
            AlertMetadataJsonValue::String("  fixture ride  ".to_owned()),
        ),
        (
            "channels",
            AlertMetadataJsonValue::Array(vec![
                AlertMetadataJsonValue::String("delays".to_owned()),
                AlertMetadataJsonValue::String("invalid".to_owned()),
                AlertMetadataJsonValue::String("delays".to_owned()),
            ]),
        ),
        ("id", AlertMetadataJsonValue::String(id.to_owned())),
        (
            "routeKey",
            AlertMetadataJsonValue::String("21:16".to_owned()),
        ),
        (
            "date",
            AlertMetadataJsonValue::String("2026-11-24".to_owned()),
        ),
        (
            "daysOfWeek",
            AlertMetadataJsonValue::Array(vec![
                AlertMetadataJsonValue::Number(2.0),
                AlertMetadataJsonValue::Number(2.0),
            ]),
        ),
        (
            "startTime",
            AlertMetadataJsonValue::String("13:00".to_owned()),
        ),
        (
            "endTime",
            AlertMetadataJsonValue::String("13:00".to_owned()),
        ),
        (
            "terminalIds",
            AlertMetadataJsonValue::Array(vec![
                AlertMetadataJsonValue::String("16".to_owned()),
                AlertMetadataJsonValue::String("16".to_owned()),
                AlertMetadataJsonValue::String("unrelated".to_owned()),
            ]),
        ),
        ("1", AlertMetadataJsonValue::String("first".to_owned())),
    ];
    // mirror the optional disabled property in the third oracle row
    if disabled {
        entries.push(("enabled", AlertMetadataJsonValue::Bool(false)));
    }
    AlertMetadataJsonValue::Object(object(entries))
}

/// Build the four synthetic rows used by the actual-source oracle.
fn fixture_port() -> Port {
    let first = object(vec![
        (
            "alertRules",
            AlertMetadataJsonValue::Array(vec![raw_rule("ride", false)]),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("fixture-token".to_owned()),
        ),
    ]);
    let second = object(vec![
        (
            "alertSubscriptions",
            AlertMetadataJsonValue::Object(object(vec![(
                "16:21",
                AlertMetadataJsonValue::Array(vec![
                    AlertMetadataJsonValue::String("delays".to_owned()),
                    AlertMetadataJsonValue::String("delays".to_owned()),
                ]),
            )])),
        ),
        (
            "subscribedTerminals",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("16".to_owned())]),
        ),
        (
            "tickets",
            AlertMetadataJsonValue::Array(vec![
                AlertMetadataJsonValue::String("ticket-fixture".to_owned()),
                AlertMetadataJsonValue::Number(2.0),
            ]),
        ),
    ]);
    let third = object(vec![
        (
            "alertRules",
            AlertMetadataJsonValue::Array(vec![raw_rule("disabled", true)]),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("fixture-disabled".to_owned()),
        ),
    ]);
    let fourth = object(vec![
        (
            "subscribedTerminals",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String(
                "unmapped".to_owned(),
            )]),
        ),
        ("fcmToken", AlertMetadataJsonValue::Null),
        ("unknown", AlertMetadataJsonValue::Number(7.0)),
    ]);
    Port {
        effects: Vec::new(),
        fail_submit: false,
        fail_write_subject: None,
        local_clock_calls: 0,
        rows: vec![
            ("fixture-1".to_owned(), Some(first)),
            ("fixture-2".to_owned(), Some(second)),
            ("fixture-3".to_owned(), Some(third)),
            ("fixture-4".to_owned(), Some(fourth)),
        ],
        devices: vec![("fixture-1".to_owned(), fixture_device("fixture-device"))],
        route_groups: vec![vec!["16".to_owned(), "21".to_owned()]],
        submissions: Vec::new(),
    }
}

/// create a verified destination independently from settings
fn fixture_device(id: &str) -> AccountDevice {
    AccountDevice {
        installation_id: id.to_owned(),
        token_revision: 2,
        binding_revision: 3,
    }
}

/// Build one lifecycle or delay query over the frozen sailing.
fn query<'a>(
    channel: WsfNotificationChannel,
    one_time_only: bool,
    data: &'a WsfNotificationData,
    departure_times: &'a [f64],
    terminal_ids: &'a [String],
) -> WsfNotificationRecipientQuery<'a> {
    WsfNotificationRecipientQuery {
        channel,
        current_time: AlertRuleCurrentTime::Omitted,
        data,
        departure_terminal_id: "16",
        departure_times,
        one_time_only,
        terminal_ids,
    }
}

/// Match the actual source trace through normalization, messages, warnings, and cleanup.
#[test]
fn source_recipient_trace() {
    let data = WsfNotificationData {
        body: "Fixture sailing update.".to_owned(),
        date: "1795550400".to_owned(),
        terminal_id: "16".to_owned(),
        title: "Fixture title".to_owned(),
        url: "/fixture/alerts".to_owned(),
    };
    let departure_times = [SAILING_SECONDS];
    let terminal_ids = ["16".to_owned(), "21".to_owned()];
    let mut recipients = WsfNotificationRecipients::new(fixture_port());

    let lifecycle = block_on(recipients.query_recipients(query(
        WsfNotificationChannel::SailingLifecycle,
        true,
        &data,
        &departure_times,
        &terminal_ids,
    )))
    .expect("lifecycle recipient scan");
    assert_eq!(lifecycle.len(), 1);
    let message = &lifecycle[0];
    assert_eq!(message.data().user_id, "fixture-1");
    assert_eq!(message.destination(), &fixture_device("fixture-device"));
    assert_eq!(
        message.notification().expect("display payload"),
        &crate::jobs::wsf_notification_recipients::WsfRecipientDisplayNotification {
            body: "Fixture sailing update.".to_owned(),
            title: "Fixture title".to_owned(),
        }
    );
    assert!(message.android_high_priority());
    assert_eq!(
        message.webpush_link(),
        Some("https://fixture.invalid/fixture/alerts")
    );
    assert!(stringify_app_metadata(
        recipients.port().rows[0].1.as_ref().expect("normalized row")
    )
    .expect("normalized JSON")
    .contains("\"routeKey\":\"16:21\""));

    let delays = block_on(recipients.query_recipients(query(
        WsfNotificationChannel::Delays,
        false,
        &data,
        &departure_times,
        &terminal_ids,
    )))
    .expect("delay recipient scan");
    assert_eq!(
        delays
            .iter()
            .map(|message| message.data().user_id.as_str())
            .collect::<Vec<_>>(),
        ["fixture-1"]
    );

    block_on(
        recipients.remove_completed_one_time_sailing(&WsfCompletedOneTimeSailing {
            route_key: "16:21".to_owned(),
            sailing_time: SAILING_SECONDS,
            terminal_id: "16".to_owned(),
        }),
    )
    .expect("completed sailing cleanup");
    let after = block_on(recipients.query_recipients(query(
        WsfNotificationChannel::SailingLifecycle,
        true,
        &data,
        &departure_times,
        &terminal_ids,
    )))
    .expect("post-cleanup recipient scan");
    assert!(after.is_empty());
    assert_eq!(
        recipients.port().effects,
        [
            "scan",
            "write:fixture-1",
            "write:fixture-2",
            "write:fixture-3",
            "write:fixture-4",
            "scan",
            "warn:fixture-2",
            "scan",
            "write:fixture-1",
            "write:fixture-3",
            "scan",
        ]
    );

    // exercise verified work, direction, and stale metadata on the current seam
    let mut port = fixture_port();
    port.rows[0].1 = Some(object(vec![(
        "alertRules",
        AlertMetadataJsonValue::Array(vec![raw_rule("ride", false)]),
    )]));
    port.devices = vec![
        ("fixture-1".to_owned(), fixture_device("fixture-device")),
        ("fixture-1".to_owned(), fixture_device("fixture-device-2")),
        ("fixture-3".to_owned(), fixture_device("disabled-device")),
    ];
    let mut current = WsfNotificationRecipients::new(port);
    let mut make_query = query(
        WsfNotificationChannel::SailingLifecycle,
        true,
        &data,
        &departure_times,
        &terminal_ids,
    );
    let work = block_on(current.query_recipients(make_query)).expect("verified work");
    assert_eq!(work.len(), 2);
    let rows = work.iter().map(current_recipient_row).collect::<Vec<_>>();
    make_query.departure_terminal_id = "21";
    let reverse = block_on(current.query_recipients(make_query)).expect("reverse scan");
    assert!(reverse.is_empty());
    let mut legacy = fixture_port();
    legacy.devices.clear();
    let no_devices = block_on(WsfNotificationRecipients::new(legacy).query_recipients(query(
        WsfNotificationChannel::SailingLifecycle,
        true,
        &data,
        &departure_times,
        &terminal_ids,
    )))
    .expect("legacy settings scan");
    assert!(no_devices.is_empty());
    println!("\nCURRENT [\"verified-recipients\",{rows:?}]");
    println!("CURRENT [\"reverse-direction\",{}]", reverse.len());
    println!("CURRENT [\"legacy-only-settings\",{}]", no_devices.len());
}

/// emit actual selected work and common visible fields for source comparison
fn current_recipient_row(message: &WsfRecipientPushMessage) -> Vec<String> {
    let data = message.data();
    let device = message.destination();
    let display = message.notification().expect("display payload");
    vec![
        data.user_id.clone(),
        device.installation_id.clone(),
        device.token_revision.to_string(),
        device.binding_revision.to_string(),
        data.body.clone(),
        data.date.clone(),
        data.terminal_id.clone(),
        data.title.clone(),
        data.url.clone(),
        display.title.clone(),
        display.body.clone(),
        message.android_high_priority().to_string(),
        message.webpush_link().expect("absolute web link").to_owned(),
    ]
}

/// Omit every display field when one required source string is empty.
#[test]
fn incomplete_message_keeps_only_data_and_token() {
    let data = WsfNotificationData {
        body: "Fixture body".to_owned(),
        date: "1".to_owned(),
        terminal_id: "16".to_owned(),
        title: "Fixture".to_owned(),
        url: String::new(),
    };
    let departure_times = [SAILING_SECONDS];
    let terminal_ids = ["16".to_owned(), "21".to_owned()];
    let mut recipients = WsfNotificationRecipients::new(fixture_port());
    let messages = block_on(recipients.query_recipients(query(
        WsfNotificationChannel::SailingLifecycle,
        true,
        &data,
        &departure_times,
        &terminal_ids,
    )))
    .expect("incomplete message scan");
    let message = messages.first().expect("matching recipient");
    assert_eq!(message.data().url, "");
    assert!(message.notification().is_none());
    assert!(!message.android_high_priority());
    assert_eq!(message.webpush_link(), None);
}

/// Route matched messages through the final queue before arrived cleanup.
#[test]
fn dispatch_submits_then_cleans_up() {
    let request = WsfNotificationDispatchRequest::Lifecycle {
        arrived_cleanup: Some(WsfArrivedOneTimeCleanup {
            sailing_time: SAILING_SECONDS,
            terminal_id: "16".to_owned(),
        }),
        data: WsfNotificationData {
            body: "Fixture sailing update.".to_owned(),
            date: "1795550400".to_owned(),
            terminal_id: "16".to_owned(),
            title: "Fixture title".to_owned(),
            url: "/fixture/alerts".to_owned(),
        },
        route: WsfNotificationRoute {
            departure_terminal_id: "16".to_owned(),
            departure_times: vec![SAILING_SECONDS],
            terminal_ids: vec!["16".to_owned(), "21".to_owned()],
        },
    };
    let mut recipients = WsfNotificationRecipients::new(fixture_port());
    let report = block_on(dispatch_wsf_notification(&request, &mut recipients))
        .expect("complete held dispatch");
    assert_eq!(report.messages_awaited, 1);
    assert!(report.cleanup_completed);
    assert_eq!(recipients.port().submissions, ["fixture-1"]);
    assert_eq!(
        recipients.port().effects,
        [
            "scan",
            "write:fixture-1",
            "write:fixture-2",
            "write:fixture-3",
            "write:fixture-4",
            "submit:fixture-1",
            "scan",
            "write:fixture-1",
            "write:fixture-3",
        ]
    );
}

/// Stop the source scan at the first rejected normalization write.
#[test]
fn normalization_write_rejection_stops_before_later_rows() {
    let data = WsfNotificationData {
        body: "Fixture sailing update.".to_owned(),
        date: "1795550400".to_owned(),
        terminal_id: "16".to_owned(),
        title: "Fixture title".to_owned(),
        url: "/fixture/alerts".to_owned(),
    };
    let departure_times = [SAILING_SECONDS];
    let terminal_ids = ["16".to_owned(), "21".to_owned()];
    let mut port = fixture_port();
    port.fail_write_subject = Some("fixture-1".to_owned());
    let mut recipients = WsfNotificationRecipients::new(port);
    let result = block_on(recipients.query_recipients(query(
        WsfNotificationChannel::Delays,
        false,
        &data,
        &departure_times,
        &terminal_ids,
    )));
    assert!(matches!(
        result,
        Err(WsfNotificationRecipientsError::NormalizeWrite(
            "write rejected"
        ))
    ));
    assert_eq!(recipients.port().effects, ["scan", "write:fixture-1"]);
}

/// Preserve earlier cleanup writes and never retry after a later row rejects.
#[test]
fn cleanup_write_rejection_preserves_prior_effects_without_retry() {
    let data = WsfNotificationData {
        body: "Fixture sailing update.".to_owned(),
        date: "1795550400".to_owned(),
        terminal_id: "16".to_owned(),
        title: "Fixture title".to_owned(),
        url: "/fixture/alerts".to_owned(),
    };
    let departure_times = [SAILING_SECONDS];
    let terminal_ids = ["16".to_owned(), "21".to_owned()];
    let mut recipients = WsfNotificationRecipients::new(fixture_port());
    block_on(recipients.query_recipients(query(
        WsfNotificationChannel::Delays,
        false,
        &data,
        &departure_times,
        &terminal_ids,
    )))
    .expect("normalize fixture rows");
    recipients.port_mut().effects.clear();
    recipients.port_mut().fail_write_subject = Some("fixture-3".to_owned());
    let result = block_on(recipients.remove_completed_one_time_sailing(
        &WsfCompletedOneTimeSailing {
            route_key: "16:21".to_owned(),
            sailing_time: SAILING_SECONDS,
            terminal_id: "16".to_owned(),
        },
    ));
    assert_eq!(
        result,
        Err(WsfNotificationRecipientsError::CleanupWrite(
            "write rejected"
        ))
    );
    assert_eq!(
        recipients.port().effects,
        ["scan", "write:fixture-1", "write:fixture-3"]
    );
    let first = recipients.port().rows[0]
        .1
        .as_ref()
        .expect("first row remains persisted");
    assert_eq!(
        first.get("alertRules"),
        Some(&AlertMetadataJsonValue::Array(Vec::new()))
    );
}

/// Map one final queue transport rejection without cleanup or replay.
#[test]
fn submit_rejection_maps_exact_index_and_skips_cleanup() {
    let request = WsfNotificationDispatchRequest::Lifecycle {
        arrived_cleanup: Some(WsfArrivedOneTimeCleanup {
            sailing_time: SAILING_SECONDS,
            terminal_id: "16".to_owned(),
        }),
        data: WsfNotificationData {
            body: "Fixture sailing update.".to_owned(),
            date: "1795550400".to_owned(),
            terminal_id: "16".to_owned(),
            title: "Fixture title".to_owned(),
            url: "/fixture/alerts".to_owned(),
        },
        route: WsfNotificationRoute {
            departure_terminal_id: "16".to_owned(),
            departure_times: vec![SAILING_SECONDS],
            terminal_ids: vec!["16".to_owned(), "21".to_owned()],
        },
    };
    let mut port = fixture_port();
    port.fail_submit = true;
    let mut recipients = WsfNotificationRecipients::new(port);
    let result = block_on(dispatch_wsf_notification(&request, &mut recipients));
    assert_eq!(
        result,
        Err(WsfNotificationDispatchError::Push {
            message_index: 0,
            source: WsfNotificationRecipientsError::Submit("submit rejected"),
        })
    );
    assert_eq!(
        recipients.port().effects,
        [
            "scan",
            "write:fixture-1",
            "write:fixture-2",
            "write:fixture-3",
            "write:fixture-4",
            "submit:fixture-1",
        ]
    );
}

/// Preserve all five channels and omitted general query fields on one shared scan path.
#[test]
fn general_query_supports_all_channels_and_omitted_url() {
    let metadata = object(vec![
        (
            "subscribedTerminals",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("16".to_owned())]),
        ),
    ]);
    let mut port = fixture_port();
    port.rows = vec![("general-user".to_owned(), Some(metadata))];
    port.devices = vec![("general-user".to_owned(), fixture_device("general-device"))];
    let mut recipients = WsfNotificationRecipients::new(port);
    let data = NotificationRecipientData {
        body: "Synthetic body.".to_owned(),
        date: "1795550405".to_owned(),
        terminal_id: "16".to_owned(),
        title: "Synthetic title".to_owned(),
        url: None,
    };
    let terminal_ids = ["16".to_owned()];
    let channels = [
        AlertSubscriptionChannel::Cancellations,
        AlertSubscriptionChannel::Delays,
        AlertSubscriptionChannel::SailingUpdates,
        AlertSubscriptionChannel::ServiceAlerts,
        AlertSubscriptionChannel::WaitTimes,
    ];
    // every canonical channel reuses the same normalization, match, and token path
    for channel in channels {
        let messages = block_on(recipients.query_notification_recipients(
            NotificationRecipientQuery {
                channel: Some(channel),
                current_time: AlertRuleCurrentTime::Omitted,
                data: &data,
                departure_terminal_id: None,
                departure_times: None,
                one_time_only: false,
                terminal_ids: &terminal_ids,
            },
        ))
        .expect("general recipient scan");
        assert_eq!(messages.len(), 1);
        let message = &messages[0];
        assert_eq!(message.data().url, None);
        assert_eq!(message.destination(), &fixture_device("general-device"));
        assert!(message.notification().is_none());
        assert!(!message.android_high_priority());
        assert_eq!(message.webpush_link(), None);
    }
    assert_eq!(recipients.port().local_clock_calls, 5);

    let messages = block_on(
        recipients.query_notification_recipients(NotificationRecipientQuery {
            channel: Some(AlertSubscriptionChannel::Delays),
            current_time: AlertRuleCurrentTime::SuppliedInvalid,
            data: &data,
            departure_terminal_id: None,
            departure_times: None,
            one_time_only: false,
            terminal_ids: &terminal_ids,
        }),
    )
    .expect("invalid supplied time remains a nonmatch");
    assert!(messages.is_empty());
    assert_eq!(recipients.port().local_clock_calls, 5);

    let messages = block_on(
        recipients.query_notification_recipients(NotificationRecipientQuery {
            channel: None,
            current_time: AlertRuleCurrentTime::Omitted,
            data: &data,
            departure_terminal_id: None,
            departure_times: None,
            one_time_only: false,
            terminal_ids: &terminal_ids,
        }),
    )
    .expect("omitted channel remains a scanned nonmatch");
    assert!(messages.is_empty());
    assert_eq!(recipients.port().local_clock_calls, 5);
}
