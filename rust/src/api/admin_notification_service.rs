//! recipient selection and message composition for owner notification sends

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use super::admin_notification_send::{
    AdminNotificationDelivery, AdminNotificationSendInput, AdminNotificationSendMode,
    AdminNotificationSendResult,
};
use crate::jobs::PushSendResult;

/// count-only preview input shared with owner preview routes
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationPreviewRequest {
    pub mode: AdminNotificationSendMode,
    pub subject: Option<String>,
}

/// aggregate preview result without recipient identities
#[derive(Clone, Debug, PartialEq)]
pub struct AdminNotificationServicePreview {
    pub recipient_count: f64,
}

/// one alert rule field subset used only for consent selection
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationAlertRule {
    pub channels: Vec<String>,
    pub enabled: Option<bool>,
}

/// persisted app metadata fields used by the current selection predicate
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationAppMetadata {
    pub alert_rules: Option<Vec<AdminNotificationAlertRule>>,
    pub alert_subscriptions: Option<Vec<Vec<String>>>,
    pub fcm_token: Option<String>,
    pub subscribed_terminals: Option<Vec<String>>,
}

/// one current user-settings row before eligibility filtering
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationUserSettings {
    pub app_metadata: Option<AdminNotificationAppMetadata>,
    pub subject: String,
}

/// exact query shape used for broadcast versus subject-scoped selection
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminNotificationRecipientQuery {
    All,
    Subject(String),
}

/// fixed foreground data payload passed to the shared push queue
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationPushData {
    pub body: String,
    pub title: String,
    pub notification_type: &'static str,
    pub url: String,
    pub user_id: String,
}

/// background display payload when body, title, and URL are nonempty
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationDisplay {
    pub body: String,
    pub title: String,
}

/// exact Android priority attached to complete messages
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminNotificationAndroidPriority {
    High,
}

impl AdminNotificationAndroidPriority {
    /// return the exact Firebase wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
        }
    }
}

/// cross-platform message submitted only through the existing push queue
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationPushMessage {
    pub android_priority: Option<AdminNotificationAndroidPriority>,
    pub data: AdminNotificationPushData,
    pub notification: Option<AdminNotificationDisplay>,
    pub token: String,
    pub webpush_link: Option<String>,
}

/// user-settings, URL, and final push-queue effects kept outside this service
pub trait AdminNotificationServiceEffects {
    type Error: Send;

    /// load all rows or the one exact subject-scoped row set
    fn load_user_settings(
        &mut self,
        query: AdminNotificationRecipientQuery,
    ) -> impl Future<Output = Result<Vec<AdminNotificationUserSettings>, Self::Error>> + Send;

    /// read the current public base URL used in notification data
    fn base_url(&self) -> Option<String>;

    /// apply the existing URL constructor semantics for an optional web link
    fn resolve_web_link(&self, url: &str, base_url: Option<&str>) -> Option<String>;

    /// submit one complete message through the existing serial final push queue
    fn submit_push_queue(
        &mut self,
        message: AdminNotificationPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + Send;
}

/// count current eligible recipients without composing or queueing messages
pub async fn preview_admin_notification<E: AdminNotificationServiceEffects>(
    request: AdminNotificationPreviewRequest,
    effects: &mut E,
) -> Result<AdminNotificationServicePreview, E::Error> {
    let recipients = recipients_for(request.mode, request.subject.as_deref(), effects).await?;
    Ok(AdminNotificationServicePreview {
        recipient_count: recipients.len() as f64,
    })
}

/// select, compose, queue serially, and aggregate provider-boundary outcomes
pub async fn send_admin_notification<E: AdminNotificationServiceEffects>(
    input: AdminNotificationSendInput,
    effects: &mut E,
) -> Result<AdminNotificationSendResult, E::Error> {
    let recipients = recipients_for(input.mode, input.subject.as_deref(), effects).await?;
    let recipient_count = recipients.len();
    let mut accepted_count = 0_usize;
    // preserve the database row order and await each final queue result before the next
    for recipient in recipients {
        let message = message_for(&recipient, &input, effects);
        let result = effects.submit_push_queue(message).await?;
        // only provider acceptance contributes to the accepted aggregate
        if result == PushSendResult::AcceptedByProvider {
            accepted_count += 1;
        }
    }
    Ok(AdminNotificationSendResult {
        accepted_count: accepted_count as f64,
        delivery: AdminNotificationDelivery::NotConfirmed,
        not_submitted_count: (recipient_count - accepted_count) as f64,
        recipient_count: recipient_count as f64,
    })
}

/// load and retain only current token-bearing users with explicit alert consent
async fn recipients_for<E: AdminNotificationServiceEffects>(
    mode: AdminNotificationSendMode,
    subject: Option<&str>,
    effects: &mut E,
) -> Result<Vec<AdminNotificationUserSettings>, E::Error> {
    // subject-scoped modes return before storage when the subject is missing or empty
    if mode != AdminNotificationSendMode::Broadcast && subject.is_none_or(str::is_empty) {
        return Ok(Vec::new());
    }
    let query = if mode == AdminNotificationSendMode::Broadcast {
        AdminNotificationRecipientQuery::All
    } else {
        AdminNotificationRecipientQuery::Subject(subject.unwrap_or_default().into())
    };
    let users = effects.load_user_settings(query).await?;
    Ok(users.into_iter().filter(is_eligible_recipient).collect())
}

/// require a nonempty string token and one current consent source
fn is_eligible_recipient(user: &AdminNotificationUserSettings) -> bool {
    let Some(metadata) = &user.app_metadata else {
        return false;
    };
    // JavaScript accepts whitespace tokens because it checks only string length
    if metadata.fcm_token.as_ref().is_none_or(String::is_empty) {
        return false;
    }
    has_consent(metadata)
}

/// preserve the ordered alert-rule, subscription, then terminal consent checks
fn has_consent(metadata: &AdminNotificationAppMetadata) -> bool {
    // an omitted enabled field remains enabled, while explicit false disables the rule
    if metadata.alert_rules.as_ref().is_some_and(|rules| {
        rules
            .iter()
            .any(|rule| rule.enabled != Some(false) && !rule.channels.is_empty())
    }) {
        return true;
    }
    // any nonempty legacy subscription channel list is sufficient
    if metadata
        .alert_subscriptions
        .as_ref()
        .is_some_and(|subscriptions| subscriptions.iter().any(|channels| !channels.is_empty()))
    {
        return true;
    }
    metadata
        .subscribed_terminals
        .as_ref()
        .is_some_and(|terminals| !terminals.is_empty())
}

/// compose the exact queue message without exposing a provider client
fn message_for<E: AdminNotificationServiceEffects>(
    recipient: &AdminNotificationUserSettings,
    input: &AdminNotificationSendInput,
    effects: &E,
) -> AdminNotificationPushMessage {
    let metadata = recipient
        .app_metadata
        .as_ref()
        .expect("eligible recipient metadata missing");
    let token = metadata
        .fcm_token
        .as_ref()
        .expect("eligible recipient token missing")
        .clone();
    let base_url = effects.base_url();
    let url = base_url.clone().unwrap_or_else(|| "/".into());
    let complete = !input.body.is_empty() && !input.title.is_empty() && !url.is_empty();
    let notification = complete.then(|| AdminNotificationDisplay {
        body: input.body.clone(),
        title: input.title.clone(),
    });
    let android_priority = complete.then_some(AdminNotificationAndroidPriority::High);
    // URL parsing is skipped when createPushMessage would return its data-only shape
    let webpush_link = complete
        .then(|| effects.resolve_web_link(&url, base_url.as_deref()))
        .flatten();
    AdminNotificationPushMessage {
        android_priority,
        data: AdminNotificationPushData {
            body: input.body.clone(),
            title: input.title.clone(),
            notification_type: "admin-notice",
            url,
            user_id: recipient.subject.clone(),
        },
        notification,
        token,
        webpush_link,
    }
}
