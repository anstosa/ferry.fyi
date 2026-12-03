//! authenticated current-account deletion boundary

use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;

#[path = "user_delete_generated.rs"]
mod generated;

pub use generated::{
    ACCOUNT_DELETION_CONFIRMATION, AccountDeletionPayload, AccountDeletionResult,
    AccountDeletionStatus, USER_DELETE_SCHEMA_SHA256, USER_DELETE_SOURCE_SHA256,
};

/// raw confirmation field after JSON object projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserDeleteConfirmation<'input> {
    Missing,
    String(&'input str),
    Other,
}

/// raw billing acknowledgement field after JSON object projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserDeleteAcknowledgement {
    Missing,
    Boolean(bool),
    Other,
}

/// bounded untrusted request fields consumed by the controller
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserDeleteInput<'input> {
    pub confirmation: UserDeleteConfirmation<'input>,
    pub continuing_billing_acknowledged: UserDeleteAcknowledgement,
}

/// exact account deletion service outcome
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserDeleteEffectOutcome {
    Complete(AccountDeletionResult),
    ContinuingBillingAcknowledgementRequired,
    Failed,
}

/// runtime-owned destructive account deletion effect
pub trait UserDeleteEffects {
    /// delete only the verified subject with the normalized acknowledgement
    fn delete_account<'effect>(
        &'effect self,
        subject: &'effect str,
        continuing_billing_acknowledged: bool,
    ) -> impl Future<Output = UserDeleteEffectOutcome> + Send + 'effect;
}

/// fixed public deletion error fields
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserDeleteErrorBody {
    ConfirmationRequired,
    ContinuingBillingAcknowledgementRequired,
    InternalError,
}

impl UserDeleteErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::ConfirmationRequired => "confirmation_required",
            Self::ContinuingBillingAcknowledgementRequired => {
                "continuing_billing_acknowledgement_required"
            }
            Self::InternalError => "internal_error",
        }
    }
}

/// canonical success or one fixed public error
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserDeleteResponseBody {
    Complete(AccountDeletionResult),
    Error(UserDeleteErrorBody),
}

/// preserve controller and shared-error envelope ordering
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserDeleteApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: UserDeleteResponseBody,
    },
    ErrorHandler {
        body: UserDeleteResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store mutation metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserDeleteResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral account deletion response
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserDeleteResponse {
    pub envelope: UserDeleteApiEnvelope,
    pub metadata: UserDeleteResponseMetadata,
}

/// validate confirmation and execute deletion for only the verified subject
pub async fn handle_delete_current_user<E: UserDeleteEffects>(
    user: &AuthorizedUser<'_>,
    input: UserDeleteInput<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> UserDeleteResponse {
    handle_delete_current_user_with_status(user, input, effects, || wsf_status).await
}

/// validate deletion and sample status only after the destructive effect settles
pub async fn handle_delete_current_user_with_status<E, S>(
    user: &AuthorizedUser<'_>,
    input: UserDeleteInput<'_>,
    effects: &E,
    status: S,
) -> UserDeleteResponse
where
    E: UserDeleteEffects,
    S: FnOnce() -> WsfStatus,
{
    let Some(payload) = validated_payload(input) else {
        return route_error_response(400, UserDeleteErrorBody::ConfirmationRequired, status());
    };
    let acknowledged = payload.continuing_billing_acknowledged == Some(true);
    match effects.delete_account(user.subject(), acknowledged).await {
        UserDeleteEffectOutcome::Complete(result) => UserDeleteResponse {
            envelope: UserDeleteApiEnvelope::Route {
                wsf_status: status(),
                body: UserDeleteResponseBody::Complete(result),
            },
            metadata: metadata(200, None),
        },
        UserDeleteEffectOutcome::ContinuingBillingAcknowledgementRequired => route_error_response(
            409,
            UserDeleteErrorBody::ContinuingBillingAcknowledgementRequired,
            status(),
        ),
        UserDeleteEffectOutcome::Failed => failure_response(status()),
    }
}

/// project permissive runtime acknowledgement input into the canonical payload
fn validated_payload(input: UserDeleteInput<'_>) -> Option<AccountDeletionPayload> {
    let UserDeleteConfirmation::String(confirmation) = input.confirmation else {
        return None;
    };
    // require the exact destructive confirmation literal
    if confirmation != ACCOUNT_DELETION_CONFIRMATION {
        return None;
    }
    let continuing_billing_acknowledged = match input.continuing_billing_acknowledged {
        UserDeleteAcknowledgement::Boolean(value) => Some(value),
        UserDeleteAcknowledgement::Missing | UserDeleteAcknowledgement::Other => None,
    };
    Some(AccountDeletionPayload {
        confirmation: confirmation.into(),
        continuing_billing_acknowledged,
    })
}

/// build one controller-owned error response
fn route_error_response(
    status: u16,
    error: UserDeleteErrorBody,
    wsf_status: WsfStatus,
) -> UserDeleteResponse {
    UserDeleteResponse {
        envelope: UserDeleteApiEnvelope::Route {
            wsf_status,
            body: UserDeleteResponseBody::Error(error),
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide one unexpected service failure behind the shared API error handler
fn failure_response(wsf_status: WsfStatus) -> UserDeleteResponse {
    UserDeleteResponse {
        envelope: UserDeleteApiEnvelope::ErrorHandler {
            body: UserDeleteResponseBody::Error(UserDeleteErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// bind private no-store mutation metadata
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> UserDeleteResponseMetadata {
    UserDeleteResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
