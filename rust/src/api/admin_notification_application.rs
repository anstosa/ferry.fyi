//! connect notification policy and send routes to their existing service owners.

use core::future::Future;
use std::sync::Mutex;

use crate::http::{
    admin_typed_confirmation::AdminConfirmationComparison,
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::{
    admin_notification_policy::{
        AdminNotificationPolicyEffects, AdminNotificationPreview, AdminNotificationPreviewInput,
        AdminNotificationPreviewMode, NotificationDashboard, NotificationPolicy,
    },
    admin_notification_send::{
        AdminNotificationSendEffects, AdminNotificationSendInput, AdminNotificationSendMode,
        AdminNotificationSendResult,
    },
    admin_notification_service::{
        AdminNotificationPreviewRequest, AdminNotificationServiceEffects,
        preview_admin_notification, send_admin_notification,
    },
    admin_notification_status::{
        AdminNotificationStatusEffects, AdminNotificationStatusError, get_notification_dashboard,
        set_notifications_paused,
    },
};

/// retain physical service classes without exposing them through HTTP responses.
#[derive(Debug, PartialEq)]
pub enum AdminNotificationApplicationError<PolicyError, ServiceError> {
    Busy,
    Policy(PolicyError),
    Service(ServiceError),
    Status(AdminNotificationStatusError<PolicyError>),
}

/// retain identity, aggregate-policy, and final notification service owners.
pub struct AdminNotificationApplication<I, P, S> {
    identity: I,
    policy: Mutex<Option<P>>,
    service: Mutex<Option<S>>,
}

impl<I, P, S> AdminNotificationApplication<I, P, S> {
    /// create one request-local notification route composition.
    pub const fn new(identity: I, policy: P, service: S) -> Self {
        Self {
            identity,
            policy: Mutex::new(Some(policy)),
            service: Mutex::new(Some(service)),
        }
    }

    /// reserve the aggregate-policy service with cancellation-safe custody.
    fn policy_lease(&self) -> Result<NotificationLease<'_, P>, ()> {
        NotificationLease::take(&self.policy)
    }

    /// reserve the recipient and final-send service with cancellation-safe custody.
    fn service_lease(&self) -> Result<NotificationLease<'_, S>, ()> {
        NotificationLease::take(&self.service)
    }
}

/// restore one moved request-local service on every future exit path.
struct NotificationLease<'slot, T> {
    slot: &'slot Mutex<Option<T>>,
    value: Option<T>,
}

impl<'slot, T> NotificationLease<'slot, T> {
    /// take one idle service from its request-local slot.
    fn take(slot: &'slot Mutex<Option<T>>) -> Result<Self, ()> {
        let value = slot
            .lock()
            .expect("notification application slot poisoned")
            .take()
            .ok_or(())?;
        Ok(Self {
            slot,
            value: Some(value),
        })
    }

    /// borrow the retained service for one existing operation.
    fn value(&mut self) -> &mut T {
        self.value.as_mut().expect("notification lease empty")
    }
}

impl<T> Drop for NotificationLease<'_, T> {
    /// restore service custody even when the request observer is cancelled.
    fn drop(&mut self) {
        let value = self.value.take().expect("notification lease empty");
        let previous = self
            .slot
            .lock()
            .expect("notification application slot poisoned")
            .replace(value);
        assert!(previous.is_none(), "notification service restored twice");
    }
}

impl<I: OwnerIdentityEffects, P, S> OwnerIdentityEffects for AdminNotificationApplication<I, P, S> {
    type Error = I::Error;

    /// delegate the owner cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.identity.now_ms()
    }

    /// delegate token-bound owner identity unchanged.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.identity.user_info(access_token)
    }

    /// delegate the owner compatibility lookup unchanged.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.identity.user_email(subject)
    }
}

impl<I: AdminConfirmationComparison, P, S> AdminConfirmationComparison
    for AdminNotificationApplication<I, P, S>
{
    /// delegate only the trusted timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.identity.timing_safe_equal(provided, expected)
    }
}

impl<I, P, S> AdminNotificationPolicyEffects for AdminNotificationApplication<I, P, S>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    P: AdminNotificationStatusEffects + Send,
    S: AdminNotificationServiceEffects + Send,
{
    type ServiceError = AdminNotificationApplicationError<P::Error, S::Error>;

    /// execute the existing bounded dashboard service.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        let lease = self.policy_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminNotificationApplicationError::Busy)?;
            get_notification_dashboard(lease.value())
                .await
                .map_err(AdminNotificationApplicationError::Status)
        }
    }

    /// execute the existing uncached global policy mutation.
    fn set_notifications_paused(
        &self,
        paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        let lease = self.policy_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminNotificationApplicationError::Busy)?;
            set_notifications_paused(paused, lease.value())
                .await
                .map_err(AdminNotificationApplicationError::Policy)
        }
    }

    /// execute the existing count-only recipient preview service.
    fn preview_notification(
        &self,
        input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminNotificationApplicationError::Busy)?;
            let mode = match input.mode {
                AdminNotificationPreviewMode::Broadcast => AdminNotificationSendMode::Broadcast,
                AdminNotificationPreviewMode::Targeted => AdminNotificationSendMode::Targeted,
                AdminNotificationPreviewMode::Test => AdminNotificationSendMode::Test,
            };
            preview_admin_notification(
                AdminNotificationPreviewRequest {
                    mode,
                    subject: input.subject,
                },
                lease.value(),
            )
            .await
            .map(|preview| AdminNotificationPreview {
                recipient_count: preview.recipient_count,
            })
            .map_err(AdminNotificationApplicationError::Service)
        }
    }
}

impl<I, P, S> AdminNotificationSendEffects for AdminNotificationApplication<I, P, S>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    P: Send,
    S: AdminNotificationServiceEffects + Send,
{
    type SendError = AdminNotificationApplicationError<core::convert::Infallible, S::Error>;

    /// execute the existing serial final-policy-aware send service.
    fn send_admin_notification(
        &self,
        input: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminNotificationApplicationError::Busy)?;
            send_admin_notification(input, lease.value())
                .await
                .map_err(AdminNotificationApplicationError::Service)
        }
    }
}
