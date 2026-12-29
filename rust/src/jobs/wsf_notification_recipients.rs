//! Scan normalized user settings and build WSF push messages without provider access.

use std::future::Future;

use super::{
    alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataNormalizationError, NormalizedAppMetadata,
        has_app_metadata_changed, normalize_app_metadata,
    },
    alert_subscription_rules::{
        AlertRuleCurrentTime, AlertRuleMatchError, AlertRuleMatchInput, AlertRulePacificClock,
        AlertRuleSourceTime, AlertSubscriptionChannel, has_alert_rule_subscription,
        is_one_time_sailing_alert_rule_for_sailing,
    },
    push_queue_submit::{AccountDevice, PushSendResult},
    wsf_notification_dispatch::{
        WsfCompletedOneTimeSailing, WsfNotificationDispatchPort, WsfNotificationRecipientQuery,
    },
};

/// Own one settings row while preserving the store's returned order.
pub struct WsfNotificationUserSettings {
    pub subject: String,
    pub app_metadata: Option<AlertMetadataJsonObject>,
}

/// Carry every data field used by installed WSF and bulletin callers, not arbitrary record keys.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationRecipientData {
    pub body: String,
    pub date: String,
    pub terminal_id: String,
    pub title: String,
    pub url: Option<String>,
}

/// Borrow the complete general subscription query without inventing missing filters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotificationRecipientQuery<'a> {
    pub channel: Option<AlertSubscriptionChannel>,
    pub current_time: AlertRuleCurrentTime<'a>,
    pub data: &'a NotificationRecipientData,
    pub departure_terminal_id: Option<&'a str>,
    pub departure_times: Option<&'a [f64]>,
    pub one_time_only: bool,
    pub terminal_ids: &'a [String],
}

/// own the exact eligibility query for the sender's final recheck
#[derive(Clone)]
pub struct SubscriptionScope {
    pub channel: Option<AlertSubscriptionChannel>,
    pub current_time: Option<Result<AlertRuleSourceTime, ()>>,
    pub departure_terminal_id: Option<String>,
    pub departure_times: Option<Vec<f64>>,
    pub one_time_only: bool,
    pub terminal_ids: Vec<String>,
}

impl SubscriptionScope {
    /// keep the original eligibility time and category filters across queue delays
    fn new(query: NotificationRecipientQuery<'_>) -> Self {
        Self {
            channel: query.channel,
            current_time: own_current_time(query.current_time),
            departure_terminal_id: query.departure_terminal_id.map(str::to_owned),
            departure_times: query.departure_times.map(<[_]>::to_vec),
            one_time_only: query.one_time_only,
            terminal_ids: query.terminal_ids.to_vec(),
        }
    }

    /// borrow the same matching input immediately before transport
    pub fn input(&self) -> AlertRuleMatchInput<'_> {
        AlertRuleMatchInput {
            channel: self.channel,
            current_time: borrow_current_time(self.current_time.as_ref()),
            departure_terminal_id: self.departure_terminal_id.as_deref(),
            departure_times: self.departure_times.as_deref(),
            one_time_only: self.one_time_only,
            terminal_ids: &self.terminal_ids,
        }
    }
}

/// Preserve omitted bulletin URL data separately from an explicit empty string.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationRecipientPushData {
    pub body: String,
    pub date: String,
    pub terminal_id: String,
    pub title: String,
    pub url: Option<String>,
    pub user_id: String,
}

/// Own one general final-policy input without exposing its token to debug output.
pub struct NotificationRecipientPushMessage {
    data: NotificationRecipientPushData,
    destination: AccountDevice,
    scope: SubscriptionScope,
    notification: Option<WsfRecipientDisplayNotification>,
    android_high_priority: bool,
    webpush_link: Option<String>,
}

impl NotificationRecipientPushMessage {
    /// Borrow the non-secret data payload including URL presence.
    pub const fn data(&self) -> &NotificationRecipientPushData {
        &self.data
    }

    /// borrow the revision-fenced installation selected for this account
    pub fn destination(&self) -> &AccountDevice {
        &self.destination
    }

    /// borrow the active subscription requirements for this queued notice
    pub fn scope(&self) -> &SubscriptionScope {
        &self.scope
    }

    /// Borrow the optional display payload.
    pub const fn notification(&self) -> Option<&WsfRecipientDisplayNotification> {
        self.notification.as_ref()
    }

    /// Report whether the source requested Android high priority.
    pub const fn android_high_priority(&self) -> bool {
        self.android_high_priority
    }

    /// Borrow the safely projected web link when one was representable.
    pub fn webpush_link(&self) -> Option<&str> {
        self.webpush_link.as_deref()
    }
}

/// Preserve the exact string data payload constructed for one recipient.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfRecipientPushData {
    pub body: String,
    pub date: String,
    pub terminal_id: String,
    pub title: String,
    pub url: String,
    pub user_id: String,
}

/// Preserve the optional display notification paired with the data payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfRecipientDisplayNotification {
    pub body: String,
    pub title: String,
}

/// Own one final-policy input without exposing its recipient token to debug output.
pub struct WsfRecipientPushMessage {
    data: WsfRecipientPushData,
    destination: AccountDevice,
    scope: SubscriptionScope,
    notification: Option<WsfRecipientDisplayNotification>,
    android_high_priority: bool,
    webpush_link: Option<String>,
}

impl WsfRecipientPushMessage {
    /// Borrow the non-secret data payload.
    pub const fn data(&self) -> &WsfRecipientPushData {
        &self.data
    }

    /// borrow the revision-fenced installation selected for this account
    pub fn destination(&self) -> &AccountDevice {
        &self.destination
    }

    /// borrow the active subscription requirements for this queued notice
    pub fn scope(&self) -> &SubscriptionScope {
        &self.scope
    }

    /// Borrow the optional display payload.
    pub const fn notification(&self) -> Option<&WsfRecipientDisplayNotification> {
        self.notification.as_ref()
    }

    /// Report whether the source requested Android high priority.
    pub const fn android_high_priority(&self) -> bool {
        self.android_high_priority
    }

    /// Borrow the safely projected web link when one was representable.
    pub fn webpush_link(&self) -> Option<&str> {
        self.webpush_link.as_deref()
    }
}

/// Supply ordered settings storage, Pacific time, warnings, and the final push queue.
pub trait WsfNotificationRecipientsPort: AlertRulePacificClock<Error = Self::RuntimeError> {
    type RuntimeError;

    /// Load all settings rows in the store's source order.
    fn load_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>> + '_;

    /// Persist one normalized metadata object before continuing the serial scan.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_;

    /// Borrow canonical route terminal groups used by metadata migration.
    fn route_terminal_groups(&self) -> &[Vec<String>];

    /// Resolve an absolute web link with the runtime's reviewed base URL policy.
    fn project_web_link(&mut self, url: &str) -> Option<String>;

    /// resolve verified devices in installation order for the matched account
    fn load_ready_devices<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountDevice>, Self::RuntimeError>> + 'a;

    /// warn about a subscribed account with no ready destination
    fn warn_missing_fcm_token(&mut self, subject: &str);

    /// Submit one complete message through the mandatory shared push queue.
    fn submit_recipient_push(
        &mut self,
        message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_;
}

/// Compose the source recipient scanner over one inert runtime port.
pub struct WsfNotificationRecipients<P> {
    port: P,
}

impl<P> WsfNotificationRecipients<P> {
    /// Capture the only runtime authority used by the scanner.
    pub const fn new(port: P) -> Self {
        Self { port }
    }

    /// Borrow the runtime port for held composition and inspection.
    pub const fn port(&self) -> &P {
        &self.port
    }

    /// Mutably borrow the runtime port without exposing recipient state.
    pub const fn port_mut(&mut self) -> &mut P {
        &mut self.port
    }

    /// Recover the runtime port after held execution completes.
    pub fn into_port(self) -> P {
        self.port
    }
}

/// Identify the exact serial boundary that rejected.
#[derive(Debug, PartialEq)]
pub enum WsfNotificationRecipientsError<E> {
    WsfDataInvariant,
    Load(E),
    Normalize(AlertMetadataNormalizationError),
    NormalizeComparison(AlertMetadataNormalizationError),
    NormalizeWrite(E),
    Match(AlertRuleMatchError<E>),
    CleanupMatch(E),
    CleanupWrite(E),
    Submit(E),
}

type OwnedAlertRuleCurrentTime = Option<Result<AlertRuleSourceTime, ()>>;

/// Build the general source message while preserving an omitted URL data field.
fn create_notification_push_message<P>(
    data: &NotificationRecipientData,
    destination: AccountDevice,
    scope: SubscriptionScope,
    subject: String,
    port: &mut P,
) -> NotificationRecipientPushMessage
where
    P: WsfNotificationRecipientsPort,
{
    let push_data = NotificationRecipientPushData {
        body: data.body.clone(),
        date: data.date.clone(),
        terminal_id: data.terminal_id.clone(),
        title: data.title.clone(),
        url: data.url.clone(),
        user_id: subject,
    };
    let complete_url = data.url.as_deref().filter(|url| !url.is_empty());
    let Some(complete_url) = complete_url else {
        return NotificationRecipientPushMessage {
            data: push_data,
            destination,
            scope,
            notification: None,
            android_high_priority: false,
            webpush_link: None,
        };
    };
    // createPushMessage omits every display field unless body, title, and URL are truthy
    if data.body.is_empty() || data.title.is_empty() {
        return NotificationRecipientPushMessage {
            data: push_data,
            destination,
            scope,
            notification: None,
            android_high_priority: false,
            webpush_link: None,
        };
    }
    let notification = Some(WsfRecipientDisplayNotification {
        body: data.body.clone(),
        title: data.title.clone(),
    });
    NotificationRecipientPushMessage {
        data: push_data,
        destination,
        scope,
        notification,
        android_high_priority: true,
        webpush_link: port.project_web_link(complete_url),
    }
}

impl<P> WsfNotificationRecipients<P>
where
    P: WsfNotificationRecipientsPort,
{
    /// Run the one shared serial normalization, match, token, and message path.
    pub async fn query_notification_recipients(
        &mut self,
        query: NotificationRecipientQuery<'_>,
    ) -> Result<
        Vec<NotificationRecipientPushMessage>,
        WsfNotificationRecipientsError<P::RuntimeError>,
    > {
        let rows = self
            .port
            .load_user_settings()
            .await
            .map_err(WsfNotificationRecipientsError::Load)?;
        let mut messages = Vec::new();
        // preserve findAll row order and await normalization writes before matching
        for row in rows {
            let (subject, metadata) = normalize_user_settings(row, &mut self.port).await?;
            let input = AlertRuleMatchInput {
                channel: query.channel,
                current_time: query.current_time,
                departure_terminal_id: query.departure_terminal_id,
                departure_times: query.departure_times,
                one_time_only: query.one_time_only,
                terminal_ids: query.terminal_ids,
            };
            let subscribed =
                has_alert_rule_subscription(metadata.typed_alert_rules(), input, &mut self.port)
                    .map_err(WsfNotificationRecipientsError::Match)?;
            // only a subscribed row reaches the source token warning guard
            if !subscribed {
                continue;
            }
            let devices = self
                .port
                .load_ready_devices(&subject)
                .await
                .map_err(WsfNotificationRecipientsError::Load)?;
            // no legacy scalar token is delivery authority
            if devices.is_empty() {
                self.port.warn_missing_fcm_token(&subject);
            }
            // preserve account order and the ready-device resolver's order
            for destination in devices {
                messages.push(create_notification_push_message(
                    query.data,
                    destination,
                    SubscriptionScope::new(query),
                    subject.clone(),
                    &mut self.port,
                ));
            }
        }
        Ok(messages)
    }
}

impl<P> WsfNotificationDispatchPort for WsfNotificationRecipients<P>
where
    P: WsfNotificationRecipientsPort,
{
    type Error = WsfNotificationRecipientsError<P::RuntimeError>;
    type Message = WsfRecipientPushMessage;

    /// Scan normalized settings serially and build one message per matching token.
    fn query_recipients(
        &mut self,
        query: WsfNotificationRecipientQuery<'_>,
    ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
        let channel = query.channel;
        let current_time = own_current_time(query.current_time);
        let wsf_data = query.data.clone();
        let departure_terminal_id = query.departure_terminal_id.to_owned();
        let departure_times = query.departure_times.to_vec();
        let one_time_only = query.one_time_only;
        let terminal_ids = query.terminal_ids.to_vec();
        async move {
            let data = NotificationRecipientData {
                body: wsf_data.body,
                date: wsf_data.date,
                terminal_id: wsf_data.terminal_id,
                title: wsf_data.title,
                url: Some(wsf_data.url),
            };
            let messages = self
                .query_notification_recipients(NotificationRecipientQuery {
                    channel: Some(notification_channel(channel)),
                    current_time: borrow_current_time(current_time.as_ref()),
                    data: &data,
                    departure_terminal_id: Some(&departure_terminal_id),
                    departure_times: Some(&departure_times),
                    one_time_only,
                    terminal_ids: &terminal_ids,
                })
                .await?;
            messages
                .into_iter()
                .map(notification_message_into_wsf)
                .collect::<Option<Vec<_>>>()
                .ok_or(WsfNotificationRecipientsError::WsfDataInvariant)
        }
    }

    /// Submit one message through the mandatory final shared policy queue.
    async fn submit_push(&mut self, message: Self::Message) -> Result<PushSendResult, Self::Error> {
        self.port
            .submit_recipient_push(message)
            .await
            .map_err(WsfNotificationRecipientsError::Submit)
    }

    /// Rescan and serially persist every completed one-time sailing cleanup.
    fn remove_completed_one_time_sailing(
        &mut self,
        completed: &WsfCompletedOneTimeSailing,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        let completed = completed.clone();
        async move {
            let rows = self
                .port
                .load_user_settings()
                .await
                .map_err(WsfNotificationRecipientsError::Load)?;
            // preserve the fresh source scan order and both per-row writes
            for row in rows {
                let (subject, metadata) = normalize_user_settings(row, &mut self.port).await?;
                let Some(rules) = metadata.alert_rules().map(<[_]>::to_vec) else {
                    continue;
                };
                let original_count = rules.len();
                let mut remaining = Vec::with_capacity(original_count);
                // filter in source order while retaining normalized raw/typed pairs
                for rule in rules {
                    let remove = is_one_time_sailing_alert_rule_for_sailing(
                        rule.rule(),
                        &completed.route_key,
                        completed.sailing_time,
                        &completed.terminal_id,
                        &mut self.port,
                    )
                    .map_err(WsfNotificationRecipientsError::CleanupMatch)?;
                    // retain every rule not owned by the completed sailing
                    if !remove {
                        remaining.push(rule);
                    }
                }
                // unchanged rows do not receive the source's second update
                if remaining.len() == original_count {
                    continue;
                }
                let metadata = metadata.with_alert_rules(remaining);
                self.port
                    .write_app_metadata(&subject, metadata.raw())
                    .await
                    .map_err(WsfNotificationRecipientsError::CleanupWrite)?;
            }
            Ok(())
        }
    }
}

/// Restore the established WSF message view over one complete-URL general message.
fn notification_message_into_wsf(
    message: NotificationRecipientPushMessage,
) -> Option<WsfRecipientPushMessage> {
    let NotificationRecipientPushMessage {
        data,
        destination,
        scope,
        notification,
        android_high_priority,
        webpush_link,
    } = message;
    let url = data.url?;
    Some(WsfRecipientPushMessage {
        data: WsfRecipientPushData {
            body: data.body,
            date: data.date,
            terminal_id: data.terminal_id,
            title: data.title,
            url,
            user_id: data.user_id,
        },
        destination,
        scope,
        notification,
        android_high_priority,
        webpush_link,
    })
}

/// Own a borrowed supplied civil time across the returned async future.
fn own_current_time(current_time: AlertRuleCurrentTime<'_>) -> OwnedAlertRuleCurrentTime {
    match current_time {
        AlertRuleCurrentTime::Omitted => None,
        AlertRuleCurrentTime::SuppliedValid(time) => Some(Ok(time.clone())),
        AlertRuleCurrentTime::SuppliedInvalid => Some(Err(())),
    }
}

/// Reborrow one owned current-time tri-state for each serial rule scan.
fn borrow_current_time(
    current_time: Option<&Result<AlertRuleSourceTime, ()>>,
) -> AlertRuleCurrentTime<'_> {
    match current_time {
        None => AlertRuleCurrentTime::Omitted,
        Some(Ok(time)) => AlertRuleCurrentTime::SuppliedValid(time),
        Some(Err(())) => AlertRuleCurrentTime::SuppliedInvalid,
    }
}

/// Normalize and conditionally persist one row before any subscription decision.
async fn normalize_user_settings<P: WsfNotificationRecipientsPort>(
    row: WsfNotificationUserSettings,
    port: &mut P,
) -> Result<(String, NormalizedAppMetadata), WsfNotificationRecipientsError<P::RuntimeError>> {
    let current = row.app_metadata.unwrap_or_default();
    let normalized = normalize_app_metadata(&current, port.route_terminal_groups())
        .map_err(WsfNotificationRecipientsError::Normalize)?;
    let changed = has_app_metadata_changed(&current, normalized.raw())
        .map_err(WsfNotificationRecipientsError::NormalizeComparison)?;
    // await normalization persistence before matching or filtering this row
    if changed {
        port.write_app_metadata(&row.subject, normalized.raw())
            .await
            .map_err(WsfNotificationRecipientsError::NormalizeWrite)?;
    }
    Ok((row.subject, normalized))
}

/// Map the closed WSF categories to the exact shared subscription channel.
const fn notification_channel(
    channel: super::wsf_notification_dispatch::WsfNotificationChannel,
) -> AlertSubscriptionChannel {
    use super::wsf_notification_dispatch::WsfNotificationChannel;

    match channel {
        WsfNotificationChannel::Cancellations => AlertSubscriptionChannel::Cancellations,
        WsfNotificationChannel::Delays => AlertSubscriptionChannel::Delays,
        WsfNotificationChannel::SailingLifecycle => AlertSubscriptionChannel::SailingUpdates,
    }
}

#[cfg(test)]
#[path = "wsf_notification_recipients_tests.rs"]
mod tests;
