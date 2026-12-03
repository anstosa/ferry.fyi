//! owner-only feature policy reads and narrowly typed updates

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{convert::Infallible, future::Future};

use super::public_features::FeatureFlagName;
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

const MAX_SUBJECT_UTF16: usize = 300;

/// exact private state returned by the current feature service
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminFeaturePolicyState {
    pub enabled: bool,
    pub kill_switch: bool,
    pub name: FeatureFlagName,
    pub subjects: Vec<String>,
}

/// only the two update shapes admitted by the route layer
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminFeaturePolicyUpdate {
    EnabledOnly {
        enabled: bool,
    },
    EnabledSubjects {
        enabled: bool,
        subjects: Vec<String>,
    },
    KillSwitch {
        enabled: bool,
    },
}

/// owner identity plus exact feature read and update effects
pub trait AdminFeaturePolicyEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type FeatureError: Send;

    /// read one supported feature state
    fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send;

    /// apply one already validated narrow update
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send;
}

/// fixed route and shared-handler errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminFeaturePolicyErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidFeatureSettings,
    InvalidKillSwitchState,
    InvalidTypedConfirmation,
}

impl AdminFeaturePolicyErrorBody {
    /// return the exact public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidFeatureSettings => "Invalid feature settings",
            Self::InvalidKillSwitchState => "Invalid kill switch state",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
        }
    }
}

/// canonical state or one fixed public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminFeaturePolicyResponseBody {
    Error(AdminFeaturePolicyErrorBody),
    State(AdminFeaturePolicyState),
}

/// preserve route errors separately from shared-handler failures
#[derive(Clone, Debug, PartialEq)]
pub enum AdminFeaturePolicyApiEnvelope {
    Route {
        body: AdminFeaturePolicyResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminFeaturePolicyResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminFeaturePolicyResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral feature policy response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminFeaturePolicyResponse {
    pub envelope: AdminFeaturePolicyApiEnvelope,
    pub metadata: AdminFeaturePolicyResponseMetadata,
}

/// authorize then read one supported feature state
pub async fn handle_get_admin_feature<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    handle_get_admin_feature_with_status(authorizer, user, feature, || wsf_status, effects).await
}

/// Sample WSF status only when the final feature-policy response is ready.
pub async fn handle_get_admin_feature_with_status<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    // block all private feature reads before the domain effect
    if let Some(response) = authorize_feature_owner(authorizer, user, &mut status, effects).await {
        return response;
    }
    let state = match effects.read_feature(feature).await {
        Ok(state) if state.name == feature => state,
        Ok(_) | Err(_) => return failure_response(status()),
    };
    success_response(state, status())
}

/// authorize, validate enabled/subjects, then apply the exact update
pub async fn handle_put_admin_feature<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    handle_put_admin_feature_with_status(authorizer, user, feature, body, || wsf_status, effects)
        .await
}

/// Sample WSF status only when the final feature-policy response is ready.
pub async fn handle_put_admin_feature_with_status<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    // block validation and mutation before owner authorization succeeds
    if let Some(response) = authorize_feature_owner(authorizer, user, &mut status, effects).await {
        return response;
    }
    let Some(update) = settings_update(body) else {
        return route_error_response(
            400,
            AdminFeaturePolicyErrorBody::InvalidFeatureSettings,
            status(),
        );
    };
    update_feature(feature, update, &mut status, effects).await
}

/// confirm the exact route-owned target then update only the kill switch
pub async fn handle_put_admin_feature_kill_switch<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    handle_put_admin_feature_kill_switch_with_status(
        authorizer,
        user,
        feature,
        body,
        || wsf_status,
        effects,
    )
    .await
}

/// Sample WSF status only when the final feature-policy response is ready.
pub async fn handle_put_admin_feature_kill_switch_with_status<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    let confirmation_effects = FeatureConfirmationEffects { effects, feature };
    // the confirmation boundary performs the only owner check on this route
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::SetFeatureKillSwitch,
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
    let expected_target = kill_switch_target(feature);
    // retain only confirmation metadata derived from this exact route target
    if verified.confirmation.action() != AdminConfirmationAction::SetFeatureKillSwitch
        || verified.confirmation.target() != expected_target
    {
        return failure_response(status());
    }
    let Some(enabled) = kill_switch_enabled(verified.body) else {
        return route_error_response(
            400,
            AdminFeaturePolicyErrorBody::InvalidKillSwitchState,
            status(),
        );
    };
    update_feature(
        feature,
        AdminFeaturePolicyUpdate::KillSwitch { enabled },
        &mut status,
        effects,
    )
    .await
}

/// delegate owner identity while supplying one route-owned confirmation target
struct FeatureConfirmationEffects<'effects, E> {
    effects: &'effects E,
    feature: FeatureFlagName,
}

impl<E: AdminFeaturePolicyEffects> OwnerIdentityEffects for FeatureConfirmationEffects<'_, E> {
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

impl<E: AdminFeaturePolicyEffects> AdminConfirmationComparison
    for FeatureConfirmationEffects<'_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminFeaturePolicyEffects> AdminTypedConfirmationEffects
    for FeatureConfirmationEffects<'_, E>
{
    type TargetError = Infallible;

    /// derive the target solely from the typed route feature
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some(kill_switch_target(self.feature)))
    }
}

/// produce the canonical target without consulting the request body
fn kill_switch_target(feature: FeatureFlagName) -> String {
    let feature = feature.as_str();
    let mut target = String::with_capacity("feature::kill-switch".len() + feature.len());
    target.push_str("feature:");
    target.push_str(feature);
    target.push_str(":kill-switch");
    target
}

/// authorize one non-confirmation feature route
async fn authorize_feature_owner<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: &mut impl FnMut() -> WsfStatus,
    effects: &E,
) -> Option<AdminFeaturePolicyResponse> {
    let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await
    else {
        return None;
    };
    let body = match error.status {
        403 => AdminFeaturePolicyErrorBody::AdministratorAccessRequired,
        503 => AdminFeaturePolicyErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => AdminFeaturePolicyErrorBody::InternalError,
    };
    Some(route_error_response(error.status, body, status()))
}

/// parse only a boolean and UTF-16-bounded string subjects while rejecting killSwitch
fn settings_update(body: AdminTypedConfirmationBody) -> Option<AdminFeaturePolicyUpdate> {
    let AdminTypedConfirmationBody::Object(entries) = body else {
        return None;
    };
    let mut enabled = None;
    let mut subjects = None;
    // inspect every effective object field once and preserve subject strings unchanged
    for (key, value) in entries {
        match key.as_str() {
            "enabled" => {
                let AdminConfirmationJsonValue::Bool(value) = value else {
                    return None;
                };
                // adapter duplicates cannot occur in parsed JSON and fail closed
                if enabled.replace(value).is_some() {
                    return None;
                }
            }
            "subjects" => {
                let AdminConfirmationJsonValue::Array(values) = value else {
                    return None;
                };
                // adapter duplicates cannot replace the effective JSON field
                if subjects.is_some() {
                    return None;
                }
                let mut parsed = Vec::with_capacity(values.len());
                // reject nonstrings and cap each subject by JavaScript UTF-16 length
                for value in values {
                    let AdminConfirmationJsonValue::String(subject) = value else {
                        return None;
                    };
                    if subject.encode_utf16().take(MAX_SUBJECT_UTF16 + 1).count()
                        > MAX_SUBJECT_UTF16
                    {
                        return None;
                    }
                    parsed.push(subject);
                }
                subjects = Some(parsed);
            }
            "killSwitch" => return None,
            _ => {}
        }
    }
    Some(AdminFeaturePolicyUpdate::EnabledSubjects {
        enabled: enabled?,
        subjects: subjects?,
    })
}

/// extract the sole boolean state after typed confirmation removed its phrase
fn kill_switch_enabled(entries: Vec<(String, AdminConfirmationJsonValue)>) -> Option<bool> {
    let mut enabled = None;
    // ignore confirmation metadata and unrelated body fields exactly like the handler
    for (key, value) in entries {
        if key != "enabled" {
            continue;
        }
        let AdminConfirmationJsonValue::Bool(value) = value else {
            return None;
        };
        // adapter duplicates cannot replace the effective JSON field
        if enabled.replace(value).is_some() {
            return None;
        }
    }
    enabled
}

/// apply an exact update and fail closed on a crossed feature scope
async fn update_feature<E: AdminFeaturePolicyEffects>(
    feature: FeatureFlagName,
    update: AdminFeaturePolicyUpdate,
    status: &mut impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminFeaturePolicyResponse {
    let state = match effects.update_feature(feature, update).await {
        Ok(state) if state.name == feature => state,
        Ok(_) | Err(_) => return failure_response(status()),
    };
    success_response(state, status())
}

/// translate the shared confirmation response without weakening its status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminFeaturePolicyResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminFeaturePolicyErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminFeaturePolicyErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminFeaturePolicyErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => {
            return failure_response(wsf_status);
        }
    };
    route_error_response(status, body, wsf_status)
}

/// build one successful owner route response
fn success_response(
    state: AdminFeaturePolicyState,
    wsf_status: WsfStatus,
) -> AdminFeaturePolicyResponse {
    AdminFeaturePolicyResponse {
        envelope: AdminFeaturePolicyApiEnvelope::Route {
            body: AdminFeaturePolicyResponseBody::State(state),
            wsf_status,
        },
        metadata: metadata(200, None),
    }
}

/// build an expected route or owner rejection
fn route_error_response(
    status: u16,
    error: AdminFeaturePolicyErrorBody,
    wsf_status: WsfStatus,
) -> AdminFeaturePolicyResponse {
    AdminFeaturePolicyResponse {
        envelope: AdminFeaturePolicyApiEnvelope::Route {
            body: AdminFeaturePolicyResponseBody::Error(error),
            wsf_status,
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide persistence and policy failures behind the shared handler
fn failure_response(wsf_status: WsfStatus) -> AdminFeaturePolicyResponse {
    AdminFeaturePolicyResponse {
        envelope: AdminFeaturePolicyApiEnvelope::ErrorHandler {
            body: AdminFeaturePolicyResponseBody::Error(AdminFeaturePolicyErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminFeaturePolicyResponseMetadata {
    AdminFeaturePolicyResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
