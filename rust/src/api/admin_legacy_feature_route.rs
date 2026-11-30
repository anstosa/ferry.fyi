//! Preserve the existing compact owner feature read and legacy parent-only mutation.

use js_json_text::{Json, Kind};

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
        },
    },
};

use super::{
    admin_feature_policy::{
        AdminFeaturePolicyEffects, AdminFeaturePolicyResponseMetadata, AdminFeaturePolicyUpdate,
    },
    admin_feature_route_wire::AdminFeatureWireResponse,
    public_feature_read::{PublicFeatureReadEffects, respond_public_features},
    public_features::FeatureFlagName,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Read the existing global feature projection only after the owner boundary settles.
pub async fn read_admin_legacy_features<I, P>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    identity: &I,
    reads: &mut P,
    status: impl FnOnce() -> WsfStatus,
) -> Result<AdminFeatureWireResponse, ScheduleWireError>
where
    I: OwnerIdentityEffects,
    P: PublicFeatureReadEffects,
{
    match authorize_owner(authorizer, user, identity).await {
        OwnerRouteDecision::Continue => Ok(read_flags(reads, status).await),
        OwnerRouteDecision::Respond(error) => owner_error(error.status, status()),
    }
}

/// Update only the source parent flag, retaining its locked subjects and kill state.
pub async fn update_admin_legacy_features<E, P, J>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    reads: &mut P,
    json: &J,
    root: Option<J::Node>,
    status: impl FnOnce() -> WsfStatus,
) -> Result<AdminFeatureWireResponse, ScheduleWireError>
where
    E: AdminFeaturePolicyEffects,
    P: PublicFeatureReadEffects,
    J: Json,
{
    // preserve the owner-first route boundary before validation or storage work
    if let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await {
        return owner_error(error.status, status());
    }
    let Some(enabled) = legacy_enabled(json, root) else {
        return error_response(400, "Invalid feature settings", status(), false);
    };
    match effects
        .update_feature(
            FeatureFlagName::Leaderboards,
            AdminFeaturePolicyUpdate::EnabledOnly { enabled },
        )
        .await
    {
        // the TypeScript legacy setter completes before a separate actual global read
        Ok(state) if state.name == FeatureFlagName::Leaderboards => {
            Ok(read_flags(reads, status).await)
        }
        Ok(_) | Err(_) => error_response(500, "internal_error", status(), true),
    }
}

/// Project the only permitted legacy mutation and reject automatic enablement.
fn legacy_enabled<J: Json>(json: &J, root: Option<J::Node>) -> Option<bool> {
    let root = root.filter(|node| matches!(json.kind(*node), Kind::Object))?;
    let Kind::Bool(enabled) = json.kind(json.field(root, "leaderboardsEnabled")?) else {
        return None;
    };
    // the legacy automatic field is admitted only when explicitly false
    if json
        .field(root, "automaticLeaderboardCheckinsEnabled")
        .is_some_and(|node| !matches!(json.kind(node), Kind::Bool(false)))
    {
        return None;
    }
    Some(enabled)
}

/// Reuse the actual two-start public read and exact existing global response writer.
async fn read_flags<P: PublicFeatureReadEffects>(
    effects: &mut P,
    status: impl FnOnce() -> WsfStatus,
) -> AdminFeatureWireResponse {
    let response = respond_public_features(effects, status).await;
    AdminFeatureWireResponse::from_parts(
        AdminFeaturePolicyResponseMetadata {
            cache_control: response.cache_control,
            cdn_cache_control: response.cdn_cache_control,
            content_type: response.content_type,
            status: response.status,
            surrogate_control: response.surrogate_control,
            x_robots_tag: response.x_robots_tag,
        },
        response.body.as_bytes().to_vec(),
    )
}

/// Map only the existing owner error outcomes to the ordinary route envelope.
fn owner_error(
    code: u16,
    status: WsfStatus,
) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
    let message = match code {
        403 => "Administrator access required",
        503 => "Administrator identity verification unavailable",
        _ => "internal_error",
    };
    error_response(code, message, status, false)
}

/// Preserve status-first direct rejections and body-first shared-handler failures.
fn error_response(
    code: u16,
    message: &str,
    status: WsfStatus,
    shared: bool,
) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        // ordinary API shared errors arrive already wrapped at the sender
        if shared {
            object.field("body", |writer| {
                writer.object(|object| object.string("error", message))
            })?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        } else {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", |writer| {
                writer.object(|object| object.string("error", message))
            })
        }
    })?;
    Ok(AdminFeatureWireResponse::from_parts(
        AdminFeaturePolicyResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status: code,
            surrogate_control: "no-store",
            x_robots_tag: Some("noindex, noarchive"),
        },
        writer.finish(),
    ))
}

#[cfg(test)]
#[path = "admin_legacy_feature_route_tests.rs"]
mod tests;
