//! Synthetic Bulletin.sendPushes fixtures over the shared recipient scanner.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::jobs::{
    alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue, normalize_app_metadata,
    },
    alert_subscription_rules::{AlertRulePacificClock, AlertRulePacificTime},
    push_queue_submit::{AccountDevice, PushSendResult},
    wsf_bulletin_notifications::{
        WsfBulletinDetachedPushCustody, WsfBulletinLevel, WsfBulletinNotification,
        WsfBulletinNotificationError, WsfBulletinNotificationPort, WsfBulletinNotificationReport,
        WsfBulletinNotificationSkip, is_wait_time_bulletin, project_wsf_bulletin,
        send_wsf_bulletin_pushes,
    },
    wsf_notification_recipients::{
        NotificationRecipientPushMessage, WsfNotificationRecipients, WsfNotificationRecipientsPort,
        WsfNotificationUserSettings, WsfRecipientPushMessage,
    },
};

const STARTUP_SECONDS: f64 = 1_795_550_400.0;

/// Keep settings, detached custody, and runtime-local time in memory.
struct Port {
    effects: Vec<String>,
    enqueued: Vec<NotificationRecipientPushMessage>,
    fail_enqueue: bool,
    rows: Vec<(String, AlertMetadataJsonObject)>,
    route_groups: Vec<Vec<String>>,
}

impl AlertRulePacificClock for Port {
    type Error = &'static str;

    /// Reject unexpected departure projection in a bulletin query.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        Err("bulletin query projected a departure")
    }

    /// Return the frozen UTC runtime-local civil time with its Pacific date.
    fn current_local_time(&mut self) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        Ok(AlertRulePacificTime::new(
            "2026-11-24".to_owned(),
            2,
            20,
            0,
            0,
        ))
    }
}

impl WsfNotificationRecipientsPort for Port {
    type RuntimeError = &'static str;

    /// Clone one fresh settings scan in source order.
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
                app_metadata: Some(metadata.clone()),
            })
            .collect()))
    }

    /// Record an unexpected normalization write before applying it.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        self.effects.push(format!("write:{subject}"));
        let row = self
            .rows
            .iter_mut()
            .find(|(row_subject, _)| row_subject == subject)
            .expect("synthetic bulletin row");
        row.1 = app_metadata.clone();
        ready(Ok(()))
    }

    /// Borrow the one canonical synthetic route.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_groups
    }

    /// Apply the frozen safe base URL projection used by the source oracle.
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
        let stored = self
            .rows
            .iter()
            .find(|(owner, _)| owner == subject)
            .map(|(_, metadata)| metadata)
            .and_then(|metadata| metadata.get("fcmToken"));
        let devices = match stored {
            Some(AlertMetadataJsonValue::String(label)) if !label.is_empty() => {
                vec![AccountDevice {
                    installation_id: label.clone(),
                    token_revision: 1,
                    binding_revision: 1,
                }]
            }
            _ => Vec::new(),
        };
        std::future::ready(Ok(devices))
    }

    /// Reject an unexpected missing-token warning in this synthetic fixture.
    fn warn_missing_fcm_token(&mut self, subject: &str) {
        self.effects.push(format!("warn:{subject}"));
    }

    /// Reject use of the awaited WSF queue path by bulletin sends.
    fn submit_recipient_push(
        &mut self,
        _message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_ {
        ready(Err("bulletin used awaited WSF queue"))
    }
}

impl WsfBulletinNotificationPort for Port {
    /// Transfer the message into synthetic detached runtime custody.
    fn enqueue_bulletin_push(
        &mut self,
        message: NotificationRecipientPushMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::RuntimeError> {
        self.effects.push("enqueue".to_owned());
        // a rejected launch never claims runtime custody
        if self.fail_enqueue {
            return Err("detached enqueue rejected");
        }
        self.enqueued.push(message);
        Ok(WsfBulletinDetachedPushCustody::captured())
    }
}

/// Poll one immediately-ready held future without a runtime dependency.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("bulletin fixture future unexpectedly pending"),
    }
}

/// Build one ordered metadata object from compact fields.
fn object(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Normalize one legacy terminal subscription before the observed scan begins.
fn normalized_terminal_metadata() -> AlertMetadataJsonObject {
    let input = object(vec![
        (
            "subscribedTerminals",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("16".to_owned())]),
        ),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("fixture-token".to_owned()),
        ),
    ]);
    normalize_app_metadata(&input, &[vec!["16".to_owned(), "21".to_owned()]])
        .expect("synthetic metadata normalization")
        .into_raw()
}

/// Normalize one service rule that matches only the frozen UTC-local 20:00 fields.
fn normalized_local_time_metadata() -> AlertMetadataJsonObject {
    let rule = AlertMetadataJsonValue::Object(object(vec![
        (
            "channels",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String(
                "service-alerts".to_owned(),
            )]),
        ),
        ("id", AlertMetadataJsonValue::String("utc-local".to_owned())),
        ("routeKey", AlertMetadataJsonValue::String("16".to_owned())),
        (
            "daysOfWeek",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::Number(2.0)]),
        ),
        (
            "startTime",
            AlertMetadataJsonValue::String("20:00".to_owned()),
        ),
        (
            "endTime",
            AlertMetadataJsonValue::String("20:00".to_owned()),
        ),
        (
            "terminalIds",
            AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("16".to_owned())]),
        ),
    ]));
    let input = object(vec![
        ("alertRules", AlertMetadataJsonValue::Array(vec![rule])),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("fixture-token".to_owned()),
        ),
    ]);
    normalize_app_metadata(&input, &[vec!["16".to_owned(), "21".to_owned()]])
        .expect("local-time metadata normalization")
        .into_raw()
}

/// Construct one inert port with already-normalized metadata.
fn fixture_port(metadata: AlertMetadataJsonObject) -> Port {
    Port {
        effects: Vec::new(),
        enqueued: Vec::new(),
        fail_enqueue: false,
        rows: vec![("fixture-bulletin".to_owned(), metadata)],
        route_groups: vec![vec!["16".to_owned(), "21".to_owned()]],
    }
}

/// Construct one source bulletin with configurable guard and content fields.
fn bulletin(
    title: &str,
    body_text: &str,
    route_prefix: &str,
    url: Option<&str>,
) -> WsfBulletinNotification {
    WsfBulletinNotification {
        body_html: String::new(),
        body_text: body_text.to_owned(),
        date: STARTUP_SECONDS + 5.0,
        ignore_all: false,
        level: WsfBulletinLevel::High,
        route_prefix: route_prefix.to_owned(),
        terminal_id: "16".to_owned(),
        title: title.to_owned(),
        url: url.map(str::to_owned),
    }
}

/// Serialize one safe synthetic message vector in the actual-source field order.
fn trace_message(message: &NotificationRecipientPushMessage) -> String {
    let data = message.data();
    let url_present = data.url.is_some();
    let url = trace_optional(data.url.as_deref());
    let notification_title =
        trace_optional(message.notification().map(|value| value.title.as_str()));
    let notification_body = trace_optional(message.notification().map(|value| value.body.as_str()));
    let priority = if message.android_high_priority() {
        "\"high\""
    } else {
        "null"
    };
    let link = trace_optional(message.webpush_link());
    format!(
        "[\"{}\",\"{}\",\"{}\",\"{}\",\"{}\",\"{}\",{url_present},{url},{notification_title},{notification_body},{priority},{link}]",
        data.title,
        data.body,
        data.date,
        data.terminal_id,
        data.user_id,
        message.destination().installation_id,
    )
}

/// Serialize one optional safe fixture string without a general JSON implementation.
fn trace_optional(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""))
}

/// Match the actual Bulletin.sendPushes guards, messages, and detached launches.
#[test]
fn source_bulletin_notification_trace() {
    let mut recipients =
        WsfNotificationRecipients::new(fixture_port(normalized_terminal_metadata()));

    let mut old = bulletin("Old", "Old body", "All", None);
    old.date = STARTUP_SECONDS - 1.0;
    assert_eq!(
        block_on(send_wsf_bulletin_pushes(
            &old,
            STARTUP_SECONDS,
            &mut recipients,
        )),
        Ok(WsfBulletinNotificationReport::Skipped(
            WsfBulletinNotificationSkip::Old,
        ))
    );
    let mut low = bulletin("Low", "Low body", "All", None);
    low.level = WsfBulletinLevel::Low;
    assert_eq!(
        block_on(send_wsf_bulletin_pushes(
            &low,
            STARTUP_SECONDS,
            &mut recipients,
        )),
        Ok(WsfBulletinNotificationReport::Skipped(
            WsfBulletinNotificationSkip::NonHighPriority,
        ))
    );
    let mut ignored = bulletin("Ignored", "Ignored body", "All", None);
    ignored.ignore_all = true;
    assert_eq!(
        block_on(send_wsf_bulletin_pushes(
            &ignored,
            STARTUP_SECONDS,
            &mut recipients,
        )),
        Ok(WsfBulletinNotificationReport::Skipped(
            WsfBulletinNotificationSkip::AppManaged,
        ))
    );
    assert!(recipients.port().effects.is_empty());

    let wait = bulletin("Three 1/2 Hour Wait", "Synthetic wait body.", "All", None);
    let service = bulletin(
        "Fixture route closure",
        "Synthetic closure body.",
        "SEA/BI",
        Some("/fixture/alerts"),
    );
    assert_eq!(
        block_on(send_wsf_bulletin_pushes(
            &wait,
            STARTUP_SECONDS,
            &mut recipients,
        )),
        Ok(WsfBulletinNotificationReport::DetachedQueueCustody {
            messages_started: 1,
        })
    );
    assert_eq!(
        block_on(send_wsf_bulletin_pushes(
            &service,
            STARTUP_SECONDS,
            &mut recipients,
        )),
        Ok(WsfBulletinNotificationReport::DetachedQueueCustody {
            messages_started: 1,
        })
    );
    assert_eq!(
        recipients.port().effects,
        ["scan", "enqueue", "scan", "enqueue"]
    );
    let messages = &recipients.port().enqueued;
    assert_eq!(messages.len(), 2);
    let effects = recipients
        .port()
        .effects
        .iter()
        .map(|effect| format!("\"{effect}\""))
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "\nTRACE [\"bulletin-notifications\",[[{effects}],[{},{}]]]",
        trace_message(&messages[0]),
        trace_message(&messages[1]),
    );
    let candidates = [&old, &low, &ignored, &wait, &service]
        .into_iter()
        .map(current_candidate_trace)
        .collect::<Vec<_>>()
        .join(",");
    println!("CURRENT [\"bulletin-candidates\",[{candidates}]]");
}

/// serialize actual bulletin source fields including omitted links
fn current_candidate_trace(bulletin: &WsfBulletinNotification) -> String {
    // skipped source rows carry no candidate fields
    let Ok((channel, data)) = project_wsf_bulletin(bulletin, STARTUP_SECONDS)
        .expect("fixture candidate date")
    else {
        return "null".to_owned();
    };
    let url = trace_optional(data.url.as_deref());
    format!(
        "[{:?},{:?},{:?},{:?},{:?},{url}]",
        channel.as_str(), data.title, data.body, data.date, data.terminal_id
    )
}

/// Use omitted currentTime through the runtime-local civil seam, not Pacific hour fields.
#[test]
fn bulletin_matching_uses_runtime_local_default_time() {
    let mut recipients =
        WsfNotificationRecipients::new(fixture_port(normalized_local_time_metadata()));
    let service = bulletin("Fixture route closure", "Body", "All", None);
    let report = block_on(send_wsf_bulletin_pushes(
        &service,
        STARTUP_SECONDS,
        &mut recipients,
    ))
    .expect("runtime-local bulletin match");
    assert_eq!(
        report,
        WsfBulletinNotificationReport::DetachedQueueCustody {
            messages_started: 1,
        }
    );
}

/// Retain exact numeric, spelled, HTML, and non-wait source classifications.
#[test]
fn wait_time_helper_matches_installed_patterns() {
    assert!(is_wait_time_bulletin(&bulletin(
        "90 Min Wait",
        "Body",
        "All",
        None,
    )));
    assert!(is_wait_time_bulletin(&bulletin(
        "Title",
        "Five Hr Wait expected",
        "All",
        None,
    )));
    let mut html = bulletin("Title", "Body", "All", None);
    html.body_html = "<p>2 Hour Wait</p>".to_owned();
    assert!(!is_wait_time_bulletin(&html));
    html.body_text.clear();
    assert!(is_wait_time_bulletin(&html));
    assert!(!is_wait_time_bulletin(&bulletin(
        "Fixture route closure",
        "Body",
        "All",
        None,
    )));
    // a cleared or shuttle wait does not qualify alongside a separate closure
    for message in [
        "No longer a 20 Minute Wait for drivers",
        "20 Minute Wait to board the shuttle",
    ] {
        assert!(!is_wait_time_bulletin(&bulletin(
            "Route suspended",
            message,
            "All",
            None
        )));
    }
    // an active vehicle queue still qualifies after a cleared or shuttle wait
    for title in [
        "No longer a 20 Minute Wait; 60 Minute Wait for vehicles",
        "20 Minute Wait to board the shuttle; 60 Minute Wait for drivers",
        "No longer a 20 Minute Wait and now a 60 Minute Wait for vehicles",
        "20 Minute Wait to board the shuttle and a 60 Minute Wait for vehicles",
        "20 Minute Wait to board the shuttle and 60 minutes for vehicles",
        "60 minutes for vehicles and 20 Minute Wait to board the shuttle",
        "No longer a 20 Minute Wait for vehicles and now 60 minutes",
        "Now 60 minutes and no longer a 20 Minute Wait for vehicles",
    ] {
        assert!(is_wait_time_bulletin(&bulletin(title, "", "All", None)));
    }
    // a current wait in the body remains eligible without a wait in the title
    assert!(is_wait_time_bulletin(&bulletin(
        "Route suspended",
        "No longer a 20 Minute Wait for vehicles and now 60 minutes",
        "All",
        None,
    )));
}

/// Match the actual shared wait classifier differential over all reviewed boundaries.
#[test]
fn source_wait_time_classification_trace() {
    let cases = [
        ("45 Minute Wait", ""),
        ("WSF 3 Hr Wait", ""),
        ("45 Minutes Wait", ""),
        ("route 8 has 45 Min Wait", ""),
        ("someone Hour Wait", ""),
        ("Three 1/2 Hour Wait", ""),
        ("three  1/2 Hour Wait", ""),
        ("One 1/2 Hr Wait\rclosed", ""),
        ("Route\rOne Hour Wait", ""),
        ("Route\r45 Minute Wait", ""),
        ("", "<b>45</b> Minute Wait"),
        ("", "<b>45 Minute Wait</b>"),
        ("", "45<em>Minute Wait"),
        ("45 Minute Wait\u{2028}", ""),
        ("45 Minute Wait\u{2028}closed", ""),
        ("route\u{2029}45 Minute Wait", ""),
    ];
    let observed = cases
        .into_iter()
        .map(|(title, body_html)| {
            let mut input = bulletin(title, "", "All", None);
            input.body_html = body_html.to_owned();
            is_wait_time_bulletin(&input)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        [
            true, true, true, false, false, true, false, true, true, true, true, true, false, true,
            true, true,
        ]
    );
    println!(
        "\nTRACE [\"wait-time-classification\",[{}]]",
        observed
            .iter()
            .map(bool::to_string)
            .collect::<Vec<_>>()
            .join(",")
    );
}

/// Omit an empty bulletin URL before the shared message projection.
#[test]
fn empty_bulletin_url_is_absent_data() {
    let mut recipients =
        WsfNotificationRecipients::new(fixture_port(normalized_terminal_metadata()));
    let mut service = bulletin("Fixture route closure", "Body", "All", Some(""));
    service.date += 0.5;
    block_on(send_wsf_bulletin_pushes(
        &service,
        STARTUP_SECONDS,
        &mut recipients,
    ))
    .expect("empty-URL bulletin launch");
    let message = recipients
        .port()
        .enqueued
        .first()
        .expect("one detached message");
    assert_eq!(message.data().url, None);
    assert_eq!(message.data().date, "1795550405.5");
    assert!(message.notification().is_none());
    assert!(!message.android_high_priority());
}

/// Surface a detached enqueue rejection without claiming custody or delivery.
#[test]
fn detached_enqueue_rejection_is_typed() {
    let mut port = fixture_port(normalized_terminal_metadata());
    port.fail_enqueue = true;
    let mut recipients = WsfNotificationRecipients::new(port);
    let service = bulletin("Fixture route closure", "Body", "All", None);
    assert_eq!(
        block_on(send_wsf_bulletin_pushes(
            &service,
            STARTUP_SECONDS,
            &mut recipients,
        )),
        Err(WsfBulletinNotificationError::Enqueue {
            message_index: 0,
            source: "detached enqueue rejected",
        })
    );
    assert!(recipients.port().enqueued.is_empty());
}
