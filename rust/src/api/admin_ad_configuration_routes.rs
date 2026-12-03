//! owner-only ad configuration reads and confirmed replacements.

extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use core::{convert::Infallible, future::Future};
use std::sync::Mutex;

use crate::{
    contract::{WsfStatus, generated_ads::AdConfiguration},
    http::{
        admin_typed_confirmation::{
            AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
            AdminTypedConfirmationBody, AdminTypedConfirmationDecision,
            AdminTypedConfirmationEffects, AdminTypedConfirmationErrorBody,
            require_admin_typed_confirmation,
        },
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision,
            authorize_owner,
        },
    },
};

const MAX_PLACEMENT_KEY_UTF16: usize = 300;

/// preserve the ordered phrase-free body passed to the canonical service owner.
pub type AdminAdConfigurationObject = Vec<(String, AdminConfirmationJsonValue)>;

/// distinguish caught JavaScript Error messages from non-Error failures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdConfigurationMutationFailure {
    ErrorMessage(String),
    NonError,
}

/// owner identity plus canonical ad configuration service effects.
pub trait AdminAdConfigurationEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type ReadError: Send;

    /// validate one route key through the canonical placement parser.
    fn is_safe_placement_key(&self, placement_key: &str) -> bool;

    /// read the complete owner ad configuration.
    fn get_admin_ads(
        &self,
    ) -> impl Future<Output = Result<AdConfiguration, Self::ReadError>> + Send;

    /// persist the confirmed global setting from a phrase-free body.
    fn set_ads_enabled(
        &self,
        body: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>> + Send;

    /// persist one confirmed canonical placement replacement.
    fn save_ad_placement<'effect>(
        &'effect self,
        placement_key: &'effect str,
        body: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>>
    + Send
    + 'effect;
}

/// fixed owner, confirmation, shared-handler, or caught mutation errors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdConfigurationErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
    Mutation(String),
}

impl AdminAdConfigurationErrorBody {
    /// return the exact public error field.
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

/// canonical configuration or one public error.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminAdConfigurationResponseBody {
    Configuration(AdConfiguration),
    Error(AdminAdConfigurationErrorBody),
}

/// preserve ordinary route order separately from the shared handler order.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminAdConfigurationEnvelope {
    Route {
        body: AdminAdConfigurationResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminAdConfigurationResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner-admin response metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminAdConfigurationMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral ad configuration response.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminAdConfigurationResponse {
    pub envelope: AdminAdConfigurationEnvelope,
    pub metadata: AdminAdConfigurationMetadata,
}

/// authorize, read, then sample ferry status only for the final response.
pub async fn handle_get_admin_ad_configuration<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdConfigurationResponse {
    // stop before the configuration read until owner authorization succeeds.
    if let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await {
        return owner_error_response(error.status, status());
    }
    match effects.get_admin_ads().await {
        Ok(configuration) => success_response(configuration, status()),
        Err(_) => failure_response(status()),
    }
}

/// confirm the global target, persist, then sample final ferry status.
pub async fn handle_put_admin_ad_global<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdConfigurationResponse {
    let target = AdminAdConfigurationTarget::Global;
    let body = match confirm_mutation(authorizer, user, &target, body, &mut status, effects).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_response(
        effects.set_ads_enabled(body).await,
        "Invalid ad settings",
        status(),
    )
}

/// confirm the route placement, persist, then sample final ferry status.
pub async fn handle_put_admin_ad_placement<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    placement_key: &str,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdConfigurationResponse {
    let target = AdminAdConfigurationTarget::Placement(placement_key);
    let body = match confirm_mutation(authorizer, user, &target, body, &mut status, effects).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_response(
        effects.save_ad_placement(placement_key, body).await,
        "Invalid ad placement",
        status(),
    )
}

/// route-owned target resolved only inside the owner-first confirmation boundary.
enum AdminAdConfigurationTarget<'route> {
    Global,
    Placement(&'route str),
}

impl AdminAdConfigurationTarget<'_> {
    /// resolve one trusted target from route-owned data.
    fn resolve<E: AdminAdConfigurationEffects>(&self, effects: &E) -> Option<String> {
        match self {
            Self::Global => Some("ads:global".into()),
            Self::Placement(key)
                if key.encode_utf16().take(MAX_PLACEMENT_KEY_UTF16 + 1).count()
                    <= MAX_PLACEMENT_KEY_UTF16
                    && effects.is_safe_placement_key(key) =>
            {
                Some(format!("ad:{key}"))
            }
            Self::Placement(_) => None,
        }
    }
}

/// delegate owner effects while caching only the trusted target result.
struct AdminAdConfigurationConfirmationEffects<'effects, 'target, 'route, E> {
    effects: &'effects E,
    resolved_target: Mutex<Option<Option<String>>>,
    target: &'target AdminAdConfigurationTarget<'route>,
}

impl<'effects, 'target, 'route, E>
    AdminAdConfigurationConfirmationEffects<'effects, 'target, 'route, E>
{
    /// construct one empty owner-first target cache.
    fn new(effects: &'effects E, target: &'target AdminAdConfigurationTarget<'route>) -> Self {
        Self {
            effects,
            resolved_target: Mutex::new(None),
            target,
        }
    }

    /// return the target resolved after owner authorization.
    fn resolved_target(&self) -> Option<String> {
        self.resolved_target.lock().ok()?.as_ref()?.clone()
    }
}

impl<E: AdminAdConfigurationEffects> OwnerIdentityEffects
    for AdminAdConfigurationConfirmationEffects<'_, '_, '_, E>
{
    type Error = E::Error;

    /// delegate the owner cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// delegate token-bound owner lookup unchanged.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(access_token)
    }

    /// delegate the compatibility lookup unchanged.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<E: AdminAdConfigurationEffects> AdminConfirmationComparison
    for AdminAdConfigurationConfirmationEffects<'_, '_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminAdConfigurationEffects> AdminTypedConfirmationEffects
    for AdminAdConfigurationConfirmationEffects<'_, '_, '_, E>
{
    type TargetError = Infallible;

    /// resolve and cache the trusted target after owner authorization.
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        let target = self.target.resolve(self.effects);
        // poisoning must refuse confirmation rather than reuse an unproved target
        let Ok(mut resolved) = self.resolved_target.lock() else {
            return Ok(None);
        };
        *resolved = Some(target.clone());
        Ok(target)
    }
}

/// verify the route target and return only the phrase-free ordered body.
async fn confirm_mutation<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    target: &AdminAdConfigurationTarget<'_>,
    body: AdminTypedConfirmationBody,
    status: &mut impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdConfigurationObject, AdminAdConfigurationResponse> {
    let confirmation_effects = AdminAdConfigurationConfirmationEffects::new(effects, target);
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::SaveAdSettings,
        body,
        &confirmation_effects,
    )
    .await
    {
        AdminTypedConfirmationDecision::Continue(verified) => verified,
        AdminTypedConfirmationDecision::Respond(error) => {
            return Err(confirmation_error_response(
                error.status,
                error.body,
                status(),
            ));
        }
    };
    let Some(expected_target) = confirmation_effects.resolved_target() else {
        return Err(failure_response(status()));
    };
    // fail closed if trusted metadata crosses its route scope.
    if verified.confirmation.action() != AdminConfirmationAction::SaveAdSettings
        || verified.confirmation.target() != expected_target
    {
        return Err(failure_response(status()));
    }
    Ok(verified.body)
}

/// map one controller-caught mutation to its exact public response.
fn mutation_response(
    result: Result<AdConfiguration, AdminAdConfigurationMutationFailure>,
    fallback: &'static str,
    wsf_status: WsfStatus,
) -> AdminAdConfigurationResponse {
    match result {
        Ok(configuration) => success_response(configuration, wsf_status),
        Err(AdminAdConfigurationMutationFailure::ErrorMessage(message)) => route_error_response(
            400,
            AdminAdConfigurationErrorBody::Mutation(message),
            wsf_status,
        ),
        Err(AdminAdConfigurationMutationFailure::NonError) => route_error_response(
            400,
            AdminAdConfigurationErrorBody::Mutation(fallback.into()),
            wsf_status,
        ),
    }
}

/// translate one owner response without identity disclosure.
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminAdConfigurationResponse {
    let body = match status {
        403 => AdminAdConfigurationErrorBody::AdministratorAccessRequired,
        503 => AdminAdConfigurationErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// translate shared confirmation errors without weakening their status.
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminAdConfigurationResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminAdConfigurationErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminAdConfigurationErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminAdConfigurationErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// build one successful configuration response.
fn success_response(
    configuration: AdConfiguration,
    wsf_status: WsfStatus,
) -> AdminAdConfigurationResponse {
    AdminAdConfigurationResponse {
        envelope: AdminAdConfigurationEnvelope::Route {
            body: AdminAdConfigurationResponseBody::Configuration(configuration),
            wsf_status,
        },
        metadata: metadata(200, None),
    }
}

/// build one expected route rejection.
fn route_error_response(
    status: u16,
    body: AdminAdConfigurationErrorBody,
    wsf_status: WsfStatus,
) -> AdminAdConfigurationResponse {
    AdminAdConfigurationResponse {
        envelope: AdminAdConfigurationEnvelope::Route {
            body: AdminAdConfigurationResponseBody::Error(body),
            wsf_status,
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide uncaught read failures behind the shared handler envelope.
fn failure_response(wsf_status: WsfStatus) -> AdminAdConfigurationResponse {
    AdminAdConfigurationResponse {
        envelope: AdminAdConfigurationEnvelope::ErrorHandler {
            body: AdminAdConfigurationResponseBody::Error(
                AdminAdConfigurationErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// retain owner-admin no-store metadata on every outcome.
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> AdminAdConfigurationMetadata {
    AdminAdConfigurationMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}

#[cfg(test)]
#[path = "admin_ad_configuration_routes_tests.rs"]
mod tests;
