//! Owner-authorized, typed-confirmed user-data deletion with retained Auth0 identity.

use core::{convert::Infallible, future::Future};
use std::string::String;

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationAction, AdminConfirmationComparison, AdminTypedConfirmationBody,
            AdminTypedConfirmationDecision, AdminTypedConfirmationEffects,
            AdminTypedConfirmationErrorBody, require_admin_typed_confirmation,
        },
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
    },
    persistence::account_deletion_service::AccountIdentityDeletion,
};

use super::account_deletion_effects::{AccountDeletionApplication, AccountDeletionTaskOwner};

/// Exact successful owner data-deletion body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminUserDataDeleteComplete;

impl AdminUserDataDeleteComplete {
    /// Return the source Auth0 identity disposition.
    pub const fn auth0_identity(self) -> &'static str {
        "retained"
    }

    /// Return the source deletion status.
    pub const fn status(self) -> &'static str {
        "complete"
    }
}

/// Fixed public route and shared-handler failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminUserDataDeleteErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
}

impl AdminUserDataDeleteErrorBody {
    /// Return the exact public error field.
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
        }
    }
}

/// Exact success or fixed public failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminUserDataDeleteResponseBody {
    Complete(AdminUserDataDeleteComplete),
    Error(AdminUserDataDeleteErrorBody),
}

/// Preserve ordinary route and shared-error-handler envelope order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminUserDataDeleteApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: AdminUserDataDeleteResponseBody,
    },
    ErrorHandler {
        body: AdminUserDataDeleteResponseBody,
        wsf_status: WsfStatus,
    },
}

/// Exact private admin cache, content, and indexing metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminUserDataDeleteResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// One transport-neutral owner user-data deletion response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminUserDataDeleteResponse {
    pub envelope: AdminUserDataDeleteApiEnvelope,
    pub metadata: AdminUserDataDeleteResponseMetadata,
}

/// Bounded result exposed by the retained account-deletion application adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminUserDataDeleteEffectOutcome {
    Complete(AccountIdentityDeletion),
    Failed,
}

/// One subject-only owner data-deletion effect.
pub trait AdminUserDataDeleteEffects {
    /// Start retained data-only deletion for the route subject.
    fn delete_owner_user_data(
        &self,
        subject: String,
    ) -> impl Future<Output = AdminUserDataDeleteEffectOutcome> + Send;
}

impl<O: AccountDeletionTaskOwner> AdminUserDataDeleteEffects for AccountDeletionApplication<O> {
    /// Delegate directly to the data-only mode, which never calls Auth0 deletion.
    fn delete_owner_user_data(
        &self,
        subject: String,
    ) -> impl Future<Output = AdminUserDataDeleteEffectOutcome> + Send {
        let receipt = self.start_owner_data_delete(subject);
        async move {
            match receipt.await {
                Ok(complete) => AdminUserDataDeleteEffectOutcome::Complete(complete.identity),
                Err(_) => AdminUserDataDeleteEffectOutcome::Failed,
            }
        }
    }
}

/// Confirm the route-owned target and delete only that route subject's application data.
pub async fn handle_delete_admin_user_data<C, D>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    confirmation_effects: &C,
    deletion_effects: &D,
) -> AdminUserDataDeleteResponse
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
{
    handle_delete_admin_user_data_with_status(
        authorizer,
        user,
        subject,
        body,
        || wsf_status,
        confirmation_effects,
        deletion_effects,
    )
    .await
}

/// Sample final status only after the retained data-only operation settles.
pub async fn handle_delete_admin_user_data_with_status<C, D>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: impl FnOnce() -> WsfStatus,
    confirmation_effects: &C,
    deletion_effects: &D,
) -> AdminUserDataDeleteResponse
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
{
    let trusted_target = format!("user:{subject}");
    let effects = RouteConfirmationEffects {
        effects: confirmation_effects,
        trusted_target: &trusted_target,
    };
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::DeleteUserData,
        body,
        &effects,
    )
    .await
    {
        AdminTypedConfirmationDecision::Continue(verified) => verified,
        AdminTypedConfirmationDecision::Respond(error) => {
            return confirmation_error_response(error.status, error.body, wsf_status());
        }
    };
    // fail closed if a future middleware change violates the route-owned binding
    if verified.confirmation.action() != AdminConfirmationAction::DeleteUserData
        || verified.confirmation.target() != trusted_target
    {
        return failure_response(wsf_status());
    }
    match deletion_effects
        .delete_owner_user_data(subject.to_owned())
        .await
    {
        AdminUserDataDeleteEffectOutcome::Complete(AccountIdentityDeletion::NotAttempted) => {
            success_response(wsf_status())
        }
        AdminUserDataDeleteEffectOutcome::Complete(
            AccountIdentityDeletion::AttemptedUnconfirmed | AccountIdentityDeletion::Complete,
        )
        | AdminUserDataDeleteEffectOutcome::Failed => failure_response(wsf_status()),
    }
}

/// Delegate owner identity and comparison while fixing the trusted route target.
struct RouteConfirmationEffects<'effects, C> {
    effects: &'effects C,
    trusted_target: &'effects str,
}

impl<C: OwnerIdentityEffects> OwnerIdentityEffects for RouteConfirmationEffects<'_, C> {
    type Error = C::Error;

    /// Delegate the owner-cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// Delegate token-bound owner identity lookup unchanged.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(access_token)
    }

    /// Delegate the owner compatibility lookup unchanged.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<C: AdminConfirmationComparison> AdminConfirmationComparison
    for RouteConfirmationEffects<'_, C>
{
    /// Delegate only the timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<C> AdminTypedConfirmationEffects for RouteConfirmationEffects<'_, C>
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
{
    type TargetError = Infallible;

    /// Return only the target constructed from the route subject.
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some(self.trusted_target.into()))
    }
}

/// Translate shared owner and confirmation failures without weakening status.
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminUserDataDeleteResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminUserDataDeleteErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminUserDataDeleteErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminUserDataDeleteErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// Build the exact successful source response.
fn success_response(wsf_status: WsfStatus) -> AdminUserDataDeleteResponse {
    AdminUserDataDeleteResponse {
        envelope: AdminUserDataDeleteApiEnvelope::Route {
            wsf_status,
            body: AdminUserDataDeleteResponseBody::Complete(AdminUserDataDeleteComplete),
        },
        metadata: metadata(200, None),
    }
}

/// Build one expected route rejection.
fn route_error_response(
    status: u16,
    body: AdminUserDataDeleteErrorBody,
    wsf_status: WsfStatus,
) -> AdminUserDataDeleteResponse {
    AdminUserDataDeleteResponse {
        envelope: AdminUserDataDeleteApiEnvelope::Route {
            wsf_status,
            body: AdminUserDataDeleteResponseBody::Error(body),
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// Hide all deletion failures behind the shared API error handler.
fn failure_response(wsf_status: WsfStatus) -> AdminUserDataDeleteResponse {
    AdminUserDataDeleteResponse {
        envelope: AdminUserDataDeleteApiEnvelope::ErrorHandler {
            body: AdminUserDataDeleteResponseBody::Error(
                AdminUserDataDeleteErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// Preserve private no-store metadata on every outcome.
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminUserDataDeleteResponseMetadata {
    AdminUserDataDeleteResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}

#[cfg(test)]
#[path = "admin_user_data_delete_tests.rs"]
mod tests;
