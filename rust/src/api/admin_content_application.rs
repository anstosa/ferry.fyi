//! connect owner content policy ports to the existing validated content service.

use core::future::Future;
use std::sync::Mutex;

use crate::http::{
    admin_typed_confirmation::AdminConfirmationComparison,
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::{
    admin_content_policy::{
        AdminAnnouncement, AdminContent, AdminContentMutationFailure, AdminContentObject,
        AdminContentPolicyEffects, CrawlerPolicy, LeaderboardDiscovery, MaintenanceBanner,
        SiteSettings,
    },
    admin_content_service::{
        AdminContentServiceEffects, AdminContentServiceError, create_admin_announcement,
        get_admin_content, save_admin_announcement, save_admin_site_settings,
        set_admin_crawler_policy, set_admin_leaderboard_discovery, set_admin_maintenance,
    },
};

/// classify request-local service contention separately from physical effects.
#[derive(Debug, Eq, PartialEq)]
pub enum AdminContentApplicationReadError<E> {
    Busy,
    Effect(E),
}

/// retain owner identity ports and one request-local content service owner.
pub struct AdminContentApplication<I, S> {
    identity: I,
    service: Mutex<Option<S>>,
}

impl<I, S> AdminContentApplication<I, S> {
    /// construct one request-local policy and service composition.
    pub const fn new(identity: I, service: S) -> Self {
        Self {
            identity,
            service: Mutex::new(Some(service)),
        }
    }

    /// reserve the service while preserving it across future cancellation.
    fn lease(&self) -> Result<AdminContentServiceLease<'_, S>, ()> {
        let service = self
            .service
            .lock()
            .expect("admin content service slot poisoned")
            .take()
            .ok_or(())?;
        Ok(AdminContentServiceLease {
            service: Some(service),
            slot: &self.service,
        })
    }
}

/// return one moved service owner to its request slot on every exit path.
struct AdminContentServiceLease<'slot, S> {
    service: Option<S>,
    slot: &'slot Mutex<Option<S>>,
}

impl<S> AdminContentServiceLease<'_, S> {
    /// borrow the retained service for one existing service operation.
    fn service(&mut self) -> &mut S {
        self.service.as_mut().expect("content service lease empty")
    }
}

impl<S> Drop for AdminContentServiceLease<'_, S> {
    /// restore the request-local service even when its observer is cancelled.
    fn drop(&mut self) {
        let service = self.service.take().expect("content service lease empty");
        let previous = self
            .slot
            .lock()
            .expect("admin content service slot poisoned")
            .replace(service);
        assert!(previous.is_none(), "admin content service restored twice");
    }
}

impl<I: OwnerIdentityEffects, S> OwnerIdentityEffects for AdminContentApplication<I, S> {
    type Error = I::Error;

    /// delegate the owner cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.identity.now_ms()
    }

    /// delegate the token-bound owner lookup unchanged.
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

impl<I: AdminConfirmationComparison, S> AdminConfirmationComparison
    for AdminContentApplication<I, S>
{
    /// delegate only the trusted timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.identity.timing_safe_equal(provided, expected)
    }
}

impl<I, S> AdminContentPolicyEffects for AdminContentApplication<I, S>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    S: AdminContentServiceEffects + Send,
{
    type ReadError = AdminContentApplicationReadError<S::Error>;

    /// execute the existing complete content read with retained service custody.
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentApplicationReadError::Busy)?;
            get_admin_content(lease.service())
                .await
                .map_err(AdminContentApplicationReadError::Effect)
        }
    }

    /// execute the existing server-identified announcement service.
    fn create_announcement(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentMutationFailure::NonError)?;
            create_admin_announcement(body, lease.service())
                .await
                .map_err(content_mutation_failure)
        }
    }

    /// execute the existing route-identified announcement service.
    fn save_announcement<'effect>(
        &'effect self,
        id: &'effect str,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentMutationFailure::NonError)?;
            save_admin_announcement(id, body, lease.service())
                .await
                .map_err(content_mutation_failure)
        }
    }

    /// execute the existing maintenance service.
    fn set_maintenance(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentMutationFailure::NonError)?;
            set_admin_maintenance(body, lease.service())
                .await
                .map_err(content_mutation_failure)
        }
    }

    /// execute the existing combined settings service.
    fn save_site_settings(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentMutationFailure::NonError)?;
            save_admin_site_settings(body, lease.service())
                .await
                .map_err(content_mutation_failure)
        }
    }

    /// execute the existing crawler policy service.
    fn set_crawler_policy(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentMutationFailure::NonError)?;
            set_admin_crawler_policy(body, lease.service())
                .await
                .map_err(content_mutation_failure)
        }
    }

    /// execute the existing leaderboard discovery service.
    fn set_leaderboard_discovery(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        let lease = self.lease();
        async move {
            let mut lease = lease.map_err(|()| AdminContentMutationFailure::NonError)?;
            set_admin_leaderboard_discovery(body, lease.service())
                .await
                .map_err(content_mutation_failure)
        }
    }
}

/// retain source validation messages while hiding physical effect details.
fn content_mutation_failure<E>(error: AdminContentServiceError<E>) -> AdminContentMutationFailure {
    match error {
        AdminContentServiceError::Validation(message) => {
            AdminContentMutationFailure::Validation(message.into())
        }
        AdminContentServiceError::Effect(_) => AdminContentMutationFailure::NonError,
    }
}
