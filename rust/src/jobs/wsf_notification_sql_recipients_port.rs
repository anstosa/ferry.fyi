//! Concrete notification recipient runtime over typed settings SQL and one push queue.

use std::future::Future;

use crate::persistence::notification_user_settings_sql::{
    NotificationUserSettingsSqlError, NotificationUserSettingsSqlTransport,
    load_notification_user_settings, update_notification_user_settings_metadata,
};

use super::{
    alert_metadata_normalization::AlertMetadataJsonObject,
    alert_subscription_rules::{AlertRulePacificClock, AlertRuleSourceTime},
    push_queue_submit::{AccountDevice, PushSendResult},
    wsf_bulletin_notifications::{WsfBulletinDetachedPushCustody, WsfBulletinNotificationPort},
    wsf_notification_recipients::{
        NotificationRecipientPushMessage, SubscriptionScope, WsfNotificationRecipientsPort,
        WsfNotificationUserSettings, WsfRecipientPushMessage,
    },
};

/// Own either accepted final-policy message without exposing its token through debug output.
pub enum WsfNotificationQueueMessage {
    Wsf(WsfRecipientPushMessage),
    Bulletin(NotificationRecipientPushMessage),
}

impl WsfNotificationQueueMessage {
    /// borrow the account scope required by final device custody
    pub fn user_id(&self) -> &str {
        match self {
            Self::Wsf(message) => &message.data().user_id,
            Self::Bulletin(message) => &message.data().user_id,
        }
    }

    /// borrow an installation without exposing a provider destination
    pub fn destination(&self) -> &AccountDevice {
        match self {
            Self::Wsf(message) => message.destination(),
            Self::Bulletin(message) => message.destination(),
        }
    }
    /// borrow the current account rule requirements
    pub fn scope(&self) -> &SubscriptionScope {
        match self {
            Self::Wsf(message) => message.scope(),
            Self::Bulletin(message) => message.scope(),
        }
    }
}

/// Submit awaited and detached messages through one runtime-owned queue controller.
pub trait WsfNotificationQueueGateway {
    type Error;

    /// Await one WSF caller result after the queue controller finishes its receipt.
    fn submit_awaited(
        &mut self,
        message: WsfNotificationQueueMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_;

    /// Transfer one bulletin message into runtime-owned task and queue custody.
    fn start_detached(
        &mut self,
        message: WsfNotificationQueueMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::Error>;
}

/// Supply timezone projection, URL policy, and sanitized warning effects.
pub trait WsfNotificationRecipientAuthorities {
    type Error;

    /// Project one explicit departure instant in Pacific civil time.
    fn project_pacific_time(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error>;

    /// Sample runtime-local civil time while retaining its Pacific calendar date.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error>;

    /// Resolve one reviewed absolute URL into the browser push policy.
    fn project_web_link(&mut self, url: &str) -> Option<String>;

    /// Warn about one subscribed subject without receiving its token or metadata.
    fn warn_missing_fcm_token(&mut self, subject: &str);
    /// resolve the verified destinations of a matched account
    fn load_ready_devices<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<Vec<AccountDevice>, Self::Error>> + 'a;
}

/// Preserve the exact external boundary that failed without retaining message contents.
#[derive(Debug, PartialEq)]
pub enum WsfNotificationSqlRecipientsPortError<SqlError, ClockError, QueueError> {
    Persistence(NotificationUserSettingsSqlError<SqlError>),
    Clock(ClockError),
    Queue(QueueError),
}

/// Bind the shared recipient scanner to typed SQL and one final queue gateway.
pub struct WsfNotificationSqlRecipientsPort<'a, T, A, Q> {
    authorities: &'a mut A,
    queue: &'a mut Q,
    route_terminal_groups: &'a [Vec<String>],
    transport: &'a mut T,
}

impl<'a, T, A, Q> WsfNotificationSqlRecipientsPort<'a, T, A, Q> {
    /// Borrow only the concrete authorities owned by one held runtime composition.
    pub const fn new(
        transport: &'a mut T,
        authorities: &'a mut A,
        queue: &'a mut Q,
        route_terminal_groups: &'a [Vec<String>],
    ) -> Self {
        Self {
            authorities,
            queue,
            route_terminal_groups,
            transport,
        }
    }
}

impl<T, A, Q> AlertRulePacificClock for WsfNotificationSqlRecipientsPort<'_, T, A, Q>
where
    T: NotificationUserSettingsSqlTransport,
    A: WsfNotificationRecipientAuthorities,
    Q: WsfNotificationQueueGateway,
{
    type Error = WsfNotificationSqlRecipientsPortError<T::Error, A::Error, Q::Error>;

    /// Delegate explicit Pacific projection without changing its optional invalid result.
    fn project_pacific_time(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        self.authorities
            .project_pacific_time(epoch_seconds)
            .map_err(WsfNotificationSqlRecipientsPortError::Clock)
    }

    /// Delegate the distinct runtime-local clock path without Pacific coercion.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        self.authorities
            .current_local_time()
            .map_err(WsfNotificationSqlRecipientsPortError::Clock)
    }
}

impl<T, A, Q> WsfNotificationRecipientsPort for WsfNotificationSqlRecipientsPort<'_, T, A, Q>
where
    T: NotificationUserSettingsSqlTransport,
    A: WsfNotificationRecipientAuthorities,
    Q: WsfNotificationQueueGateway,
{
    type RuntimeError = WsfNotificationSqlRecipientsPortError<T::Error, A::Error, Q::Error>;

    /// Execute the accepted unordered settings scan and ordered JSON decoder.
    async fn load_user_settings(
        &mut self,
    ) -> Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError> {
        load_notification_user_settings(self.transport)
            .await
            .map_err(WsfNotificationSqlRecipientsPortError::Persistence)
    }

    /// Execute the accepted metadata serializer and positional instance update.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        let subject = subject.to_owned();
        let app_metadata = app_metadata.clone();
        async move {
            update_notification_user_settings_metadata(self.transport, &subject, &app_metadata)
                .await
                .map_err(WsfNotificationSqlRecipientsPortError::Persistence)
        }
    }

    /// Borrow the caller-owned canonical route groups without reordering them.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        self.route_terminal_groups
    }

    /// Delegate the reviewed absolute-link policy without a fallback URL.
    fn project_web_link(&mut self, url: &str) -> Option<String> {
        self.authorities.project_web_link(url)
    }

    /// delegate ready-device selection to the concrete authority
    async fn load_ready_devices(
        &mut self,
        subject: &str,
    ) -> Result<Vec<AccountDevice>, Self::RuntimeError> {
        self.authorities
            .load_ready_devices(subject)
            .await
            .map_err(WsfNotificationSqlRecipientsPortError::Clock)
    }

    /// Delegate the sanitized warning without token or metadata access.
    fn warn_missing_fcm_token(&mut self, subject: &str) {
        self.authorities.warn_missing_fcm_token(subject);
    }

    /// Submit WSF messages through the sole awaited queue entry point.
    async fn submit_recipient_push(
        &mut self,
        message: WsfRecipientPushMessage,
    ) -> Result<PushSendResult, Self::RuntimeError> {
        self.queue
            .submit_awaited(WsfNotificationQueueMessage::Wsf(message))
            .await
            .map_err(WsfNotificationSqlRecipientsPortError::Queue)
    }
}

impl<T, A, Q> WsfBulletinNotificationPort for WsfNotificationSqlRecipientsPort<'_, T, A, Q>
where
    T: NotificationUserSettingsSqlTransport,
    A: WsfNotificationRecipientAuthorities,
    Q: WsfNotificationQueueGateway,
{
    /// Transfer bulletin work to the same runtime queue without awaiting delivery.
    fn enqueue_bulletin_push(
        &mut self,
        message: NotificationRecipientPushMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::RuntimeError> {
        self.queue
            .start_detached(WsfNotificationQueueMessage::Bulletin(message))
            .map_err(WsfNotificationSqlRecipientsPortError::Queue)
    }
}

#[cfg(test)]
#[path = "wsf_notification_sql_recipients_port_tests.rs"]
mod tests;
