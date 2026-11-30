//! owner-only terminal location reads and confirmed atomic point replacement

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{convert::Infallible, future::Future};

pub use crate::contract::{
    AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints,
};
use crate::contract::{TerminalPoint, WsfStatus};
use crate::http::admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
    AdminTypedConfirmationBody, AdminTypedConfirmationDecision, AdminTypedConfirmationEffects,
    AdminTypedConfirmationErrorBody, require_admin_typed_confirmation,
};
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

/// bounded validation failures versus private service/storage failures
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminTerminalLocationSaveFailure {
    Validation(String),
    Private,
}

/// owner identity plus typed terminal location service ports
pub trait AdminTerminalLocationEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type ListError: Send;

    /// list every editable canonical terminal record
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send;

    /// atomically replace booth and dock for one exact route terminal
    fn save_locations<'effect>(
        &'effect self,
        terminal_id: &'effect str,
        points: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect;
}

/// fixed route and safe service errors
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminTerminalLocationsErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
    TerminalLocationsCouldNotBeSaved,
    TerminalLocationsUnavailable,
    Validation(String),
}

impl AdminTerminalLocationsErrorBody {
    /// return the exact public error field
    pub fn value(&self) -> &str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
            Self::TerminalLocationsCouldNotBeSaved => "Terminal locations could not be saved",
            Self::TerminalLocationsUnavailable => "Terminal locations unavailable",
            Self::Validation(message) => message,
        }
    }
}

/// canonical list, saved record, or one public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminTerminalLocationsResponseBody {
    Error(AdminTerminalLocationsErrorBody),
    List(AdminTerminalLocationsResponse),
    Saved(AdminTerminalLocation),
}

/// preserve ordinary route response ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdminTerminalLocationsApiEnvelope {
    Route {
        body: AdminTerminalLocationsResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminTerminalLocationsResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral terminal location response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminTerminalLocationsHttpResponse {
    pub envelope: AdminTerminalLocationsApiEnvelope,
    pub metadata: AdminTerminalLocationsResponseMetadata,
}

/// authorize then list owner-only terminal points
pub async fn handle_get_admin_terminal_locations<E: AdminTerminalLocationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminTerminalLocationsHttpResponse {
    handle_get_admin_terminal_locations_with_status(authorizer, user, || wsf_status, effects).await
}

/// authorize, list, then sample ferry status only for the final response
pub async fn handle_get_admin_terminal_locations_with_status<E: AdminTerminalLocationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminTerminalLocationsHttpResponse {
    let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await
    else {
        return match effects.list_locations().await {
            Ok(locations) => route_response(
                200,
                AdminTerminalLocationsResponseBody::List(locations),
                status(),
                None,
            ),
            Err(_) => route_error_response(
                503,
                AdminTerminalLocationsErrorBody::TerminalLocationsUnavailable,
                status(),
            ),
        };
    };
    owner_error_response(error.status, status())
}

/// confirm the route terminal, strip metadata, validate both points, and save once
pub async fn handle_put_admin_terminal_locations<E: AdminTerminalLocationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    terminal_id: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminTerminalLocationsHttpResponse {
    handle_put_admin_terminal_locations_with_status(
        authorizer,
        user,
        terminal_id,
        body,
        || wsf_status,
        effects,
    )
    .await
}

/// confirm and save before sampling ferry status for the final response
pub async fn handle_put_admin_terminal_locations_with_status<E: AdminTerminalLocationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    terminal_id: &str,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminTerminalLocationsHttpResponse {
    let confirmation_effects = TerminalLocationConfirmationEffects {
        effects,
        terminal_id,
    };
    // the shared confirmation boundary performs the only owner check
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::SaveTerminalLocations,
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
    let expected_target = terminal_target(terminal_id);
    // retain only metadata derived from the ASCII route parameter
    if verified.confirmation.action() != AdminConfirmationAction::SaveTerminalLocations
        || expected_target.as_deref() != Some(verified.confirmation.target())
    {
        return route_error_response(
            400,
            AdminTerminalLocationsErrorBody::InvalidTypedConfirmation,
            status(),
        );
    }
    let Some(points) = terminal_points(verified.body) else {
        return route_error_response(
            400,
            AdminTerminalLocationsErrorBody::Validation("Invalid terminal locations".into()),
            status(),
        );
    };
    match effects.save_locations(terminal_id, points).await {
        Ok(location) => route_response(
            200,
            AdminTerminalLocationsResponseBody::Saved(location),
            status(),
            None,
        ),
        Err(AdminTerminalLocationSaveFailure::Validation(message)) => route_error_response(
            400,
            AdminTerminalLocationsErrorBody::Validation(message),
            status(),
        ),
        Err(AdminTerminalLocationSaveFailure::Private) => route_error_response(
            503,
            AdminTerminalLocationsErrorBody::TerminalLocationsCouldNotBeSaved,
            status(),
        ),
    }
}

/// delegate owner identity while binding one route-owned terminal target
struct TerminalLocationConfirmationEffects<'effects, 'route, E> {
    effects: &'effects E,
    terminal_id: &'route str,
}

impl<E: AdminTerminalLocationEffects> OwnerIdentityEffects
    for TerminalLocationConfirmationEffects<'_, '_, E>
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

impl<E: AdminTerminalLocationEffects> AdminConfirmationComparison
    for TerminalLocationConfirmationEffects<'_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminTerminalLocationEffects> AdminTypedConfirmationEffects
    for TerminalLocationConfirmationEffects<'_, '_, E>
{
    type TargetError = Infallible;

    /// derive the confirmation target only from the route parameter
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(terminal_target(self.terminal_id))
    }
}

/// admit exactly one to twenty ASCII route digits
fn terminal_target(terminal_id: &str) -> Option<String> {
    let bytes = terminal_id.as_bytes();
    // match JavaScript /^\d{1,20}$/ without Unicode digit widening
    if bytes.is_empty() || bytes.len() > 20 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut target = String::with_capacity("terminal:".len() + terminal_id.len());
    target.push_str("terminal:");
    target.push_str(terminal_id);
    Some(target)
}

/// remove action and target then parse exactly booth and dock
fn terminal_points(
    mut entries: Vec<(String, AdminConfirmationJsonValue)>,
) -> Option<TerminalLocationPoints> {
    // match the controller's deletion of verified metadata before domain validation
    entries.retain(|(key, _)| key != "action" && key != "target");
    if entries.len() != 2 {
        return None;
    }
    let mut booth = None;
    let mut dock = None;
    // reject duplicate or unexpected fields and preserve explicit null
    for (key, value) in entries {
        let point = parse_nullable_point(value)?;
        match key.as_str() {
            "booth" if booth.is_none() => booth = Some(point),
            "dock" if dock.is_none() => dock = Some(point),
            _ => return None,
        }
    }
    Some(TerminalLocationPoints {
        booth: booth?,
        dock: dock?,
    })
}

/// validate one explicit null or exact finite regional point
fn parse_nullable_point(value: AdminConfirmationJsonValue) -> Option<Option<TerminalPoint>> {
    if value == AdminConfirmationJsonValue::Null {
        return Some(None);
    }
    let AdminConfirmationJsonValue::Object(entries) = value else {
        return None;
    };
    if entries.len() != 2 {
        return None;
    }
    let mut latitude = None;
    let mut longitude = None;
    // accept exactly latitude and longitude number fields
    for (key, value) in entries {
        let AdminConfirmationJsonValue::Number(value) = value else {
            return None;
        };
        match key.as_str() {
            "latitude" if latitude.is_none() => latitude = Some(value),
            "longitude" if longitude.is_none() => longitude = Some(value),
            _ => return None,
        }
    }
    let (latitude, longitude) = (latitude?, longitude?);
    // retain the current finite Washington-region bounds
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(45.0..=50.0).contains(&latitude)
        || !(-125.0..=-119.0).contains(&longitude)
    {
        return None;
    }
    Some(Some(TerminalPoint {
        latitude,
        longitude,
    }))
}

/// translate the parent owner response without exposing identity details
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminTerminalLocationsHttpResponse {
    let error = match status {
        403 => AdminTerminalLocationsErrorBody::AdministratorAccessRequired,
        503 => AdminTerminalLocationsErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => AdminTerminalLocationsErrorBody::InternalError,
    };
    route_error_response(status, error, wsf_status)
}

/// translate shared confirmation errors without weakening status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminTerminalLocationsHttpResponse {
    let error = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminTerminalLocationsErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminTerminalLocationsErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminTerminalLocationsErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => {
            AdminTerminalLocationsErrorBody::InternalError
        }
    };
    route_error_response(status, error, wsf_status)
}

/// build one expected route rejection
fn route_error_response(
    status: u16,
    error: AdminTerminalLocationsErrorBody,
    wsf_status: WsfStatus,
) -> AdminTerminalLocationsHttpResponse {
    route_response(
        status,
        AdminTerminalLocationsResponseBody::Error(error),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// build one ordinary owner response
fn route_response(
    status: u16,
    body: AdminTerminalLocationsResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> AdminTerminalLocationsHttpResponse {
    AdminTerminalLocationsHttpResponse {
        envelope: AdminTerminalLocationsApiEnvelope::Route { body, wsf_status },
        metadata: AdminTerminalLocationsResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag,
        },
    }
}
