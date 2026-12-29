//! direct admin notification service tests with the real queue result vocabulary

#![forbid(unsafe_code)]

pub mod admin_notification_send {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum AdminNotificationSendMode {
        Broadcast,
        Targeted,
        Test,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct AdminNotificationSendInput {
        pub body: String,
        pub mode: AdminNotificationSendMode,
        pub subject: Option<String>,
        pub title: String,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum AdminNotificationDelivery {
        NotConfirmed,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct AdminNotificationSendResult {
        pub accepted_count: f64,
        pub delivery: AdminNotificationDelivery,
        pub not_submitted_count: f64,
        pub unknown_count: f64,
        pub recipient_count: f64,
    }
}

#[path = "../jobs/push_queue_submit.rs"]
pub mod push_queue_submit;

pub mod jobs {
    pub use crate::push_queue_submit;
    pub use crate::push_queue_submit::PushSendResult;
}

pub mod admin_notification_service;

use admin_notification_send::{
    AdminNotificationDelivery, AdminNotificationSendInput, AdminNotificationSendMode,
    AdminNotificationSendResult,
};
use admin_notification_service::{
    AdminNotificationAlertRule, AdminNotificationAndroidPriority, AdminNotificationAppMetadata,
    AdminNotificationDisplay, AdminNotificationPreviewRequest, AdminNotificationPushData,
    AdminNotificationPushMessage, AdminNotificationRecipientQuery, AdminNotificationServiceEffects,
    AdminNotificationUserSettings, preview_admin_notification, send_admin_notification,
};
use push_queue_submit::{AccountDevice, PushNotSubmittedReason, PushSendResult};
use std::collections::VecDeque;
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

/// pair synthetic consent with an independently selected test device
fn metadata(
    device: Option<&str>,
    rules: Vec<AdminNotificationAlertRule>,
    subscriptions: Vec<Vec<String>>,
    terminals: Vec<String>,
) -> (Option<&str>, AdminNotificationAppMetadata) {
    let metadata = AdminNotificationAppMetadata {
        alert_rules: Some(rules),
        alert_subscriptions: Some(subscriptions),
        subscribed_terminals: Some(terminals),
    };
    (device.filter(|id| !id.is_empty()), metadata)
}

/// build one recipient row from the fixture's ready-device join
fn user(
    subject: &str,
    ready: Option<(Option<&str>, AdminNotificationAppMetadata)>,
) -> AdminNotificationUserSettings {
    let (id, consent) = ready
        .and_then(|(id, metadata)| id.map(|id| (id, metadata)))
        .map_or(("no-device", None), |(id, metadata)| (id, Some(metadata)));
    AdminNotificationUserSettings {
        app_metadata: consent,
        destination: AccountDevice {
            installation_id: id.into(),
            token_revision: 1,
            binding_revision: 1,
        },
        subject: subject.into(),
    }
}

/// build one enabled alert-rule consent fixture
fn enabled_rule() -> AdminNotificationAlertRule {
    AdminNotificationAlertRule {
        channels: vec!["delays".into()],
        enabled: None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Load(AdminNotificationRecipientQuery),
    Queue(String),
}

struct FixtureEffects {
    users: Result<Vec<AdminNotificationUserSettings>, &'static str>,
    queue_results: VecDeque<Result<PushSendResult, &'static str>>,
    base_url: Option<String>,
    calls: Vec<Call>,
    messages: Vec<AdminNotificationPushMessage>,
}

impl FixtureEffects {
    /// build one successful inert recipient and queue fixture
    fn new(users: Vec<AdminNotificationUserSettings>) -> Self {
        Self {
            users: Ok(users),
            queue_results: VecDeque::new(),
            base_url: Some("https://ferry.fyi".into()),
            calls: Vec::new(),
            messages: Vec::new(),
        }
    }
}

impl AdminNotificationServiceEffects for FixtureEffects {
    type Error = &'static str;

    /// return selected fixture rows without a database
    fn load_user_settings(
        &mut self,
        query: AdminNotificationRecipientQuery,
    ) -> impl Future<Output = Result<Vec<AdminNotificationUserSettings>, Self::Error>> + Send {
        self.calls.push(Call::Load(query));
        ready(self.users.clone())
    }

    /// return the selected fixture base URL
    fn base_url(&self) -> Option<String> {
        self.base_url.clone()
    }

    /// return one deterministic URL-constructor result
    fn resolve_web_link(&self, url: &str, base_url: Option<&str>) -> Option<String> {
        if url == "https://ferry.fyi" && base_url == Some("https://ferry.fyi") {
            Some("https://ferry.fyi/".into())
        } else {
            None
        }
    }

    /// record a queue message and return one existing-boundary outcome
    fn submit_push_queue(
        &mut self,
        message: AdminNotificationPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + Send {
        self.calls.push(Call::Queue(message.data.user_id.clone()));
        self.messages.push(message);
        ready(
            self.queue_results
                .pop_front()
                .unwrap_or(Ok(PushSendResult::AcceptedByProvider)),
        )
    }
}

#[test]
fn preview_filters_verified_devices_and_all_three_consent_sources_in_row_order() {
    let users = vec![
        user(
            "rule",
            Some(metadata(
                Some("rule-token"),
                vec![enabled_rule()],
                vec![],
                vec![],
            )),
        ),
        user(
            "disabled-rule",
            Some(metadata(
                Some("disabled-token"),
                vec![AdminNotificationAlertRule {
                    channels: vec!["delays".into()],
                    enabled: Some(false),
                }],
                vec![],
                vec![],
            )),
        ),
        user(
            "subscription",
            Some(metadata(
                Some("subscription-token"),
                vec![],
                vec![vec!["departures".into()]],
                vec![],
            )),
        ),
        user(
            "terminal",
            Some(metadata(
                Some("terminal-token"),
                vec![],
                vec![],
                vec!["7".into()],
            )),
        ),
        user(
            "empty-token",
            Some(metadata(Some(""), vec![enabled_rule()], vec![], vec![])),
        ),
        user("missing-metadata", None),
    ];
    let mut effects = FixtureEffects::new(users);
    let preview = settle(preview_admin_notification(
        AdminNotificationPreviewRequest {
            mode: AdminNotificationSendMode::Broadcast,
            subject: None,
        },
        &mut effects,
    ))
    .expect("preview fixture");
    assert_eq!(preview.recipient_count, 3.0);
    assert_eq!(
        effects.calls,
        [Call::Load(AdminNotificationRecipientQuery::All)]
    );
}

#[test]
fn subject_scoped_preview_returns_before_storage_when_subject_is_missing() {
    // targeted and test modes share the same missing-or-empty short circuit
    for mode in [
        AdminNotificationSendMode::Targeted,
        AdminNotificationSendMode::Test,
    ] {
        let mut effects = FixtureEffects::new(Vec::new());
        let preview = settle(preview_admin_notification(
            AdminNotificationPreviewRequest {
                mode,
                subject: Some(String::new()),
            },
            &mut effects,
        ))
        .expect("empty preview fixture");
        assert_eq!(preview.recipient_count, 0.0);
        assert!(effects.calls.is_empty());
    }
}

#[test]
fn targeted_preview_uses_the_exact_subject_query() {
    let mut effects = FixtureEffects::new(Vec::new());
    let preview = settle(preview_admin_notification(
        AdminNotificationPreviewRequest {
            mode: AdminNotificationSendMode::Targeted,
            subject: Some("auth0|target".into()),
        },
        &mut effects,
    ))
    .expect("targeted preview fixture");
    assert_eq!(preview.recipient_count, 0.0);
    assert_eq!(
        effects.calls,
        [Call::Load(AdminNotificationRecipientQuery::Subject(
            "auth0|target".into()
        ))]
    );
}

#[test]
fn send_composes_messages_serially_and_aggregates_queue_outcomes() {
    let users = ["first", "second", "third"]
        .into_iter()
        .map(|subject| {
            user(
                subject,
                Some(metadata(
                    Some(&format!("{subject}-token")),
                    vec![enabled_rule()],
                    vec![],
                    vec![],
                )),
            )
        })
        .collect();
    let mut effects = FixtureEffects::new(users);
    effects.queue_results = VecDeque::from([
        Ok(PushSendResult::AcceptedByProvider),
        Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused)),
        Ok(PushSendResult::Unknown),
    ]);
    let result = settle(send_admin_notification(
        AdminNotificationSendInput {
            body: "This is a push test.".into(),
            mode: AdminNotificationSendMode::Broadcast,
            subject: None,
            title: "Ferry FYI test".into(),
        },
        &mut effects,
    ))
    .expect("send fixture");
    assert_eq!(
        result,
        AdminNotificationSendResult {
            accepted_count: 1.0,
            delivery: AdminNotificationDelivery::NotConfirmed,
            not_submitted_count: 1.0,
            unknown_count: 1.0,
            recipient_count: 3.0,
        }
    );
    assert_eq!(
        effects
            .messages
            .iter()
            .map(|message| message.data.user_id.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    assert_eq!(
        effects.messages[0],
        AdminNotificationPushMessage {
            android_priority: Some(AdminNotificationAndroidPriority::High),
            data: AdminNotificationPushData {
                body: "This is a push test.".into(),
                title: "Ferry FYI test".into(),
                notification_type: "admin-notice",
                url: "https://ferry.fyi".into(),
                user_id: "first".into(),
            },
            notification: Some(AdminNotificationDisplay {
                body: "This is a push test.".into(),
                title: "Ferry FYI test".into(),
            }),
            destination: AccountDevice {
                installation_id: "first-token".into(),
                token_revision: 1,
                binding_revision: 1
            },
            webpush_link: Some("https://ferry.fyi/".into()),
        }
    );
    assert_eq!(
        effects
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Queue(subject) => Some(subject.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
}

#[test]
fn absent_base_url_keeps_data_and_display_but_omits_web_link() {
    let mut effects = FixtureEffects::new(vec![user(
        "owner",
        Some(metadata(
            Some("token"),
            vec![enabled_rule()],
            vec![],
            vec![],
        )),
    )]);
    effects.base_url = None;
    let result = settle(send_admin_notification(
        AdminNotificationSendInput {
            body: "Body".into(),
            mode: AdminNotificationSendMode::Test,
            subject: Some("owner".into()),
            title: "Title".into(),
        },
        &mut effects,
    ))
    .expect("relative URL fixture");
    assert_eq!(result.accepted_count, 1.0);
    assert_eq!(effects.messages[0].data.url, "/");
    assert!(effects.messages[0].notification.is_some());
    assert_eq!(effects.messages[0].webpush_link, None);
}

#[test]
fn empty_content_preserves_create_push_message_data_only_shape() {
    let mut effects = FixtureEffects::new(vec![user(
        "owner",
        Some(metadata(
            Some("token"),
            vec![enabled_rule()],
            vec![],
            vec![],
        )),
    )]);
    let result = settle(send_admin_notification(
        AdminNotificationSendInput {
            body: String::new(),
            mode: AdminNotificationSendMode::Test,
            subject: Some("owner".into()),
            title: "Title".into(),
        },
        &mut effects,
    ))
    .expect("data-only fixture");
    assert_eq!(result.recipient_count, 1.0);
    assert_eq!(effects.messages[0].android_priority, None);
    assert_eq!(effects.messages[0].notification, None);
    assert_eq!(effects.messages[0].webpush_link, None);
}

#[test]
fn recipient_and_queue_failures_propagate_without_inventing_aggregates() {
    let mut read_failure = FixtureEffects::new(Vec::new());
    read_failure.users = Err("private database failure");
    assert_eq!(
        settle(preview_admin_notification(
            AdminNotificationPreviewRequest {
                mode: AdminNotificationSendMode::Broadcast,
                subject: None,
            },
            &mut read_failure,
        )),
        Err("private database failure")
    );

    let mut queue_failure = FixtureEffects::new(vec![user(
        "owner",
        Some(metadata(
            Some("token"),
            vec![enabled_rule()],
            vec![],
            vec![],
        )),
    )]);
    queue_failure.queue_results = VecDeque::from([Err("private queue failure")]);
    assert_eq!(
        settle(send_admin_notification(
            AdminNotificationSendInput {
                body: "Body".into(),
                mode: AdminNotificationSendMode::Broadcast,
                subject: None,
                title: "Title".into(),
            },
            &mut queue_failure,
        )),
        Err("private queue failure")
    );
}
