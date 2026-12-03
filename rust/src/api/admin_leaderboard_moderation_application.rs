//! connect owner leaderboard routes to the existing SQL and operation services.

use core::future::Future;
use std::sync::Mutex;

use crate::http::{
    admin_typed_confirmation::AdminConfirmationComparison,
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::{
    admin_leaderboard_moderation::{
        AdminLeaderboardDeleteResult, AdminLeaderboardHiddenResult, AdminLeaderboardMetrics,
        AdminLeaderboardModerationEffects, AdminLeaderboardResetResult,
        AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
    },
    admin_leaderboard_moderation_service::{
        AdminLeaderboardModerationServiceEffects, delete_leaderboard_checkin,
        get_leaderboard_metrics, get_leaderboard_subject_state, reset_leaderboard_profile,
        set_leaderboard_profile_hidden,
    },
    admin_operations_route::{AdminOperationName, AdminOperationRunResult, AdminOperationsEffects},
};

/// retain private storage and operation failures without exposing them on the wire.
#[derive(Debug, PartialEq)]
pub enum AdminLeaderboardModerationApplicationError<ServiceError, OperationError> {
    Busy,
    Operation(OperationError),
    Service(ServiceError),
}

/// retain identity, SQL service, and existing operation owners.
pub struct AdminLeaderboardModerationApplication<I, S, O> {
    identity: I,
    service: Mutex<Option<S>>,
    operations: O,
}

impl<I, S, O> AdminLeaderboardModerationApplication<I, S, O> {
    /// create one owner moderation application composition.
    pub const fn new(identity: I, service: S, operations: O) -> Self {
        Self {
            identity,
            service: Mutex::new(Some(service)),
            operations,
        }
    }

    /// reserve the SQL service with cancellation-safe custody.
    fn service_lease(&self) -> Result<LeaderboardServiceLease<'_, S>, ()> {
        LeaderboardServiceLease::take(&self.service)
    }
}

/// restore one moved service on every future exit path.
struct LeaderboardServiceLease<'slot, T> {
    slot: &'slot Mutex<Option<T>>,
    value: Option<T>,
}

impl<'slot, T> LeaderboardServiceLease<'slot, T> {
    /// take one idle SQL service from its request-local slot.
    fn take(slot: &'slot Mutex<Option<T>>) -> Result<Self, ()> {
        let value = slot
            .lock()
            .expect("leaderboard moderation application slot poisoned")
            .take()
            .ok_or(())?;
        Ok(Self {
            slot,
            value: Some(value),
        })
    }

    /// borrow the retained service for one existing operation.
    fn value(&mut self) -> &mut T {
        self.value
            .as_mut()
            .expect("leaderboard moderation service lease empty")
    }
}

impl<T> Drop for LeaderboardServiceLease<'_, T> {
    /// restore service custody even when the request observer is cancelled.
    fn drop(&mut self) {
        let value = self
            .value
            .take()
            .expect("leaderboard moderation service lease empty");
        let previous = self
            .slot
            .lock()
            .expect("leaderboard moderation application slot poisoned")
            .replace(value);
        assert!(
            previous.is_none(),
            "leaderboard moderation service restored twice"
        );
    }
}

impl<I: OwnerIdentityEffects, S, O> OwnerIdentityEffects
    for AdminLeaderboardModerationApplication<I, S, O>
{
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

impl<I: AdminConfirmationComparison, S, O> AdminConfirmationComparison
    for AdminLeaderboardModerationApplication<I, S, O>
{
    /// delegate only the trusted timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.identity.timing_safe_equal(provided, expected)
    }
}

impl<I, S, O> AdminLeaderboardModerationEffects for AdminLeaderboardModerationApplication<I, S, O>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    S: AdminLeaderboardModerationServiceEffects + Send + Sync,
    O: AdminOperationsEffects,
{
    type ServiceError = AdminLeaderboardModerationApplicationError<S::Error, O::ServiceError>;

    /// execute the existing four-count metrics service.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminLeaderboardModerationApplicationError::Busy)?;
            get_leaderboard_metrics(lease.value())
                .await
                .map_err(AdminLeaderboardModerationApplicationError::Service)
        }
    }

    /// execute the existing exact-subject support read.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminLeaderboardModerationApplicationError::Busy)?;
            get_leaderboard_subject_state(request, lease.value())
                .await
                .map_err(AdminLeaderboardModerationApplicationError::Service)
        }
    }

    /// execute the existing repeat-safe check-in deletion service.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminLeaderboardModerationApplicationError::Busy)?;
            delete_leaderboard_checkin(id, lease.value())
                .await
                .map_err(AdminLeaderboardModerationApplicationError::Service)
        }
    }

    /// execute the existing transactional profile exclusion service.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        subject: &'effect str,
        hidden: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminLeaderboardModerationApplicationError::Busy)?;
            set_leaderboard_profile_hidden(subject, hidden, lease.value())
                .await
                .map_err(AdminLeaderboardModerationApplicationError::Service)
        }
    }

    /// execute the existing transactional subject reset service.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        let lease = self.service_lease();
        async move {
            let mut lease = lease.map_err(|()| AdminLeaderboardModerationApplicationError::Busy)?;
            reset_leaderboard_profile(subject, lease.value())
                .await
                .map_err(AdminLeaderboardModerationApplicationError::Service)
        }
    }

    /// preserve the existing administrator registry allowlist.
    fn is_admin_operation_name(&self, operation: AdminOperationName) -> bool {
        operation.admin_allowed()
    }

    /// execute the existing runtime-owned operation service.
    fn run_admin_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        let run = self.operations.run_operation(operation);
        async move {
            run.await
                .map_err(AdminLeaderboardModerationApplicationError::Operation)
        }
    }
}
