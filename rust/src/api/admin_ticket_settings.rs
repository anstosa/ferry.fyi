//! owner-only ticket lookup settings with confirmed phrase-free persistence

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{convert::Infallible, future::Future};

use crate::contract::WsfStatus;
use crate::http::admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
    AdminTypedConfirmationBody, AdminTypedConfirmationDecision, AdminTypedConfirmationEffects,
    AdminTypedConfirmationErrorBody, require_admin_typed_confirmation,
};
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

pub use crate::contract::generated_tickets::{
    TICKET_LOOKUP_USER_AGENT_PROFILES, TicketLookupAdminSettings as AdminTicketLookupSettings,
    TicketLookupUserAgentProfile, TicketLookupUserAgentProfileId,
};

const CONFIRMATION_TARGET: &str = "ticket-lookup:settings";

/// caught save/reset outcomes distinguish Error.message from non-Error values
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminTicketSettingsMutationFailure {
    ErrorMessage(String),
    NonError,
}

/// owner identity plus settings persistence and process-local reset effects
pub trait AdminTicketSettingsEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type ReadError: Send;

    /// read the current public settings projection
    fn read_settings(
        &self,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, Self::ReadError>> + Send;

    /// persist the confirmed ordered body after the phrase has been removed
    fn save_settings(
        &self,
        safe_body: Vec<(String, AdminConfirmationJsonValue)>,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, AdminTicketSettingsMutationFailure>> + Send;

    /// reset process-local lookup state only after persistence succeeds
    fn reset_lookup_runtime(&self) -> Result<(), AdminTicketSettingsMutationFailure>;
}

/// fixed and caught ticket-settings errors
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminTicketSettingsErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
    Mutation(String),
}

impl AdminTicketSettingsErrorBody {
    /// return the exact public error field
    pub fn value(&self) -> &str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
            Self::Mutation(message) => message,
        }
    }
}

/// canonical settings or one public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminTicketSettingsResponseBody {
    Error(AdminTicketSettingsErrorBody),
    Settings(AdminTicketLookupSettings),
}

/// preserve route errors separately from shared-handler failures
#[derive(Clone, Debug, PartialEq)]
pub enum AdminTicketSettingsApiEnvelope {
    Route {
        body: AdminTicketSettingsResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminTicketSettingsResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminTicketSettingsResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral admin ticket settings response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminTicketSettingsResponse {
    pub envelope: AdminTicketSettingsApiEnvelope,
    pub metadata: AdminTicketSettingsResponseMetadata,
}

/// authorize then return the current settings projection
pub async fn handle_get_admin_ticket_settings<E: AdminTicketSettingsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminTicketSettingsResponse {
    handle_get_admin_ticket_settings_with_status(authorizer, user, || wsf_status, effects).await
}

/// authorize, read, then sample ferry status only for the final response
pub async fn handle_get_admin_ticket_settings_with_status<E: AdminTicketSettingsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminTicketSettingsResponse {
    let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await
    else {
        return match effects.read_settings().await {
            Ok(settings) => success_response(settings, status()),
            Err(_) => failure_response(status()),
        };
    };
    owner_error_response(error.status, status())
}

/// confirm once, persist the phrase-free body, then reset the runtime
pub async fn handle_put_admin_ticket_settings<E: AdminTicketSettingsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminTicketSettingsResponse {
    handle_put_admin_ticket_settings_with_status(authorizer, user, body, || wsf_status, effects)
        .await
}

/// confirm and persist before sampling ferry status for the final response
pub async fn handle_put_admin_ticket_settings_with_status<E: AdminTicketSettingsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminTicketSettingsResponse {
    let confirmation_effects = TicketSettingsConfirmationEffects { effects };
    // the shared confirmation boundary performs the only owner check
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::SaveTicketLookupSettings,
        body,
        &confirmation_effects,
    )
    .await
    {
        AdminTypedConfirmationDecision::Continue(verified) => verified,
        AdminTypedConfirmationDecision::Respond(error) => {
            return confirmation_error_response(error.status, error.body, status());
        }
    };
    // defend the adapter edge with only trusted middleware metadata
    if verified.confirmation.action() != AdminConfirmationAction::SaveTicketLookupSettings
        || verified.confirmation.target() != CONFIRMATION_TARGET
    {
        return failure_response(status());
    }
    let settings = match effects.save_settings(verified.body).await {
        Ok(settings) => settings,
        Err(error) => return mutation_error_response(error, status()),
    };
    // reset only after a successful persistent save
    if let Err(error) = effects.reset_lookup_runtime() {
        return mutation_error_response(error, status());
    }
    success_response(settings, status())
}

/// delegate owner identity while fixing the route-owned confirmation target
struct TicketSettingsConfirmationEffects<'effects, E> {
    effects: &'effects E,
}

impl<E: AdminTicketSettingsEffects> OwnerIdentityEffects
    for TicketSettingsConfirmationEffects<'_, E>
{
    type Error = E::Error;

    /// delegate the owner-cache clock unchanged
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// delegate token-bound owner lookup unchanged
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(access_token)
    }

    /// delegate the owner compatibility lookup unchanged
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<E: AdminTicketSettingsEffects> AdminConfirmationComparison
    for TicketSettingsConfirmationEffects<'_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminTicketSettingsEffects> AdminTypedConfirmationEffects
    for TicketSettingsConfirmationEffects<'_, E>
{
    type TargetError = Infallible;

    /// return the static route-owned target without consulting request data
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some(CONFIRMATION_TARGET.into()))
    }
}

/// translate the shared owner response
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminTicketSettingsResponse {
    let body = match status {
        403 => AdminTicketSettingsErrorBody::AdministratorAccessRequired,
        503 => AdminTicketSettingsErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// translate shared confirmation errors without weakening their status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminTicketSettingsResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminTicketSettingsErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminTicketSettingsErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminTicketSettingsErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// map JavaScript Error.message and non-Error throws to the caught 400 response
fn mutation_error_response(
    error: AdminTicketSettingsMutationFailure,
    wsf_status: WsfStatus,
) -> AdminTicketSettingsResponse {
    let message = match error {
        AdminTicketSettingsMutationFailure::ErrorMessage(message) => message,
        AdminTicketSettingsMutationFailure::NonError => "Invalid ticket lookup settings".into(),
    };
    route_error_response(
        400,
        AdminTicketSettingsErrorBody::Mutation(message),
        wsf_status,
    )
}

/// build one successful settings response
fn success_response(
    settings: AdminTicketLookupSettings,
    wsf_status: WsfStatus,
) -> AdminTicketSettingsResponse {
    AdminTicketSettingsResponse {
        envelope: AdminTicketSettingsApiEnvelope::Route {
            body: AdminTicketSettingsResponseBody::Settings(settings),
            wsf_status,
        },
        metadata: metadata(200, None),
    }
}

/// build one expected route rejection
fn route_error_response(
    status: u16,
    body: AdminTicketSettingsErrorBody,
    wsf_status: WsfStatus,
) -> AdminTicketSettingsResponse {
    AdminTicketSettingsResponse {
        envelope: AdminTicketSettingsApiEnvelope::Route {
            body: AdminTicketSettingsResponseBody::Error(body),
            wsf_status,
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide uncaught read and boundary failures behind the shared handler
fn failure_response(wsf_status: WsfStatus) -> AdminTicketSettingsResponse {
    AdminTicketSettingsResponse {
        envelope: AdminTicketSettingsApiEnvelope::ErrorHandler {
            body: AdminTicketSettingsResponseBody::Error(
                AdminTicketSettingsErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminTicketSettingsResponseMetadata {
    AdminTicketSettingsResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
