//! serialize owner leaderboard moderation decisions through the ordinary sender.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_leaderboard_moderation::{
        AdminLeaderboardCheckin, AdminLeaderboardMetrics, AdminLeaderboardModerationApiEnvelope,
        AdminLeaderboardModerationEffects, AdminLeaderboardModerationResponse,
        AdminLeaderboardModerationResponseBody, AdminLeaderboardProfile,
        AdminLeaderboardSubjectQuery, AdminLeaderboardSubjectState,
        AdminLeaderboardTerminalPresence, handle_delete_admin_leaderboard_checkin_with_status,
        handle_get_admin_leaderboard_metrics_with_status,
        handle_get_admin_leaderboard_subject_with_status,
        handle_post_admin_leaderboard_hide_with_status,
        handle_post_admin_leaderboard_opt_out_with_status,
        handle_post_admin_leaderboard_rebuild_with_status,
        handle_post_admin_leaderboard_reset_with_status,
    },
    admin_operations_route::{AdminOperationRunResult, AdminOperationState},
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
};

/// unify the exact private response metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardModerationWireMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// retain exact metadata and one complete buffered representation.
pub struct AdminLeaderboardModerationWireResponse {
    pub metadata: AdminLeaderboardModerationWireMetadata,
    representation: Vec<u8>,
}

impl AdminLeaderboardModerationWireResponse {
    /// lend the complete representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply one ordinary method through the shared buffered sender.
    pub fn plan<'body, 'request>(
        &'body self,
        method: &'request str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// authorize and execute one metrics GET or implicit HEAD.
pub async fn read_admin_leaderboard_metrics_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_get_admin_leaderboard_metrics_with_status(authorizer, user, effects, status).await,
    )
}

/// authorize and execute one exact-subject GET or implicit HEAD.
pub async fn read_admin_leaderboard_subject_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    query: &AdminLeaderboardSubjectQuery,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_get_admin_leaderboard_subject_with_status(
            authorizer, user, subject, query, effects, status,
        )
        .await,
    )
}

/// confirm and delete one exact check-in through the existing service.
pub async fn delete_admin_leaderboard_checkin_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    id: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_delete_admin_leaderboard_checkin_with_status(
            authorizer, user, id, body, effects, status,
        )
        .await,
    )
}

/// confirm and hide one subject through the existing service.
pub async fn hide_admin_leaderboard_subject_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_post_admin_leaderboard_hide_with_status(
            authorizer, user, subject, body, effects, status,
        )
        .await,
    )
}

/// confirm and opt out one subject through the existing service.
pub async fn opt_out_admin_leaderboard_subject_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_post_admin_leaderboard_opt_out_with_status(
            authorizer, user, subject, body, effects, status,
        )
        .await,
    )
}

/// confirm and reset one subject through the existing service.
pub async fn reset_admin_leaderboard_subject_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_post_admin_leaderboard_reset_with_status(
            authorizer, user, subject, body, effects, status,
        )
        .await,
    )
}

/// confirm and request the existing leaderboard rebuild operation.
pub async fn rebuild_admin_leaderboard_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_response(
        handle_post_admin_leaderboard_rebuild_with_status(authorizer, user, body, effects, status)
            .await,
    )
}

/// preserve route versus shared-error envelope order.
pub fn encode_response(
    response: AdminLeaderboardModerationResponse,
) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError> {
    let metadata = AdminLeaderboardModerationWireMetadata {
        cache_control: response.metadata.cache_control,
        cdn_cache_control: response.metadata.cdn_cache_control,
        content_type: response.metadata.content_type,
        status: response.metadata.status,
        surrogate_control: response.metadata.surrogate_control,
        x_robots_tag: response.metadata.x_robots_tag,
    };
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match &response.envelope {
        AdminLeaderboardModerationApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
            object.field("body", |writer| write_body(writer, body))
        }
        AdminLeaderboardModerationApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_body(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
        }
    })?;
    Ok(AdminLeaderboardModerationWireResponse {
        metadata,
        representation: writer.finish(),
    })
}

/// serialize one exact moderation response variant.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminLeaderboardModerationResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminLeaderboardModerationResponseBody::Delete(value) => writer.object(|object| {
            object.boolean("deleted", value.deleted)?;
            object.string("id", &value.id)
        }),
        AdminLeaderboardModerationResponseBody::Error(value) => {
            writer.object(|object| object.string("error", value.value()))
        }
        AdminLeaderboardModerationResponseBody::Hidden(value) => writer.object(|object| {
            object.boolean("hidden", value.hidden)?;
            object.string("subject", &value.subject)
        }),
        AdminLeaderboardModerationResponseBody::Metrics(value) => write_metrics(writer, value),
        AdminLeaderboardModerationResponseBody::Operation(value) => {
            write_operation_result(writer, value)
        }
        AdminLeaderboardModerationResponseBody::Reset(value) => writer.object(|object| {
            object.number("deletedCheckins", value.deleted_checkins)?;
            object.string("subject", &value.subject)
        }),
        AdminLeaderboardModerationResponseBody::Subject(value) => write_subject(writer, value),
    }
}

/// preserve the aggregate metrics constructor order.
fn write_metrics(
    writer: &mut ScheduleJsonWriter,
    metrics: &AdminLeaderboardMetrics,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("optedOutProfiles", metrics.opted_out_profiles)?;
        object.number("participants", metrics.participants)?;
        object.number("terminalCheckins", metrics.terminal_checkins)?;
        object.number("vesselCheckins", metrics.vessel_checkins)
    })
}

/// preserve the subject support response and nested constructor order.
fn write_subject(
    writer: &mut ScheduleJsonWriter,
    state: &AdminLeaderboardSubjectState,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("checkins", |writer| {
            writer.array(&state.checkins, write_checkin)
        })?;
        object.number("checkinsTotal", state.checkins_total)?;
        object.field("profile", |writer| match &state.profile {
            Some(profile) => write_profile(writer, profile),
            None => writer.null(),
        })?;
        object.field("terminalPresence", |writer| {
            writer.array(&state.terminal_presence, write_presence)
        })
    })
}

/// preserve one minimized check-in projection order.
fn write_checkin(
    writer: &mut ScheduleJsonWriter,
    checkin: &AdminLeaderboardCheckin,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("entityId", &checkin.entity_id)?;
        object.string("id", &checkin.id)?;
        object.string("kind", checkin.kind.as_str())?;
        object.string("occurredAt", &checkin.occurred_at)?;
        nullable_string(object, "sailingId", checkin.sailing_id.as_deref())
    })
}

/// preserve the owner-visible profile projection order.
fn write_profile(
    writer: &mut ScheduleJsonWriter,
    profile: &AdminLeaderboardProfile,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("displayName", &profile.display_name)?;
        object.boolean("notificationsEnabled", profile.notifications_enabled)?;
        object.boolean("optedOut", profile.opted_out)?;
        object.boolean("useFullName", profile.use_full_name)?;
        object.boolean(
            "verboseNotificationsEnabled",
            profile.verbose_notifications_enabled,
        )
    })
}

/// preserve one terminal-presence projection order and explicit nulls.
fn write_presence(
    writer: &mut ScheduleJsonWriter,
    presence: &AdminLeaderboardTerminalPresence,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        nullable_string(object, "exitedAt", presence.exited_at.as_deref())?;
        nullable_string(
            object,
            "lastCreditedAt",
            presence.last_credited_at.as_deref(),
        )?;
        object.string("terminalId", &presence.terminal_id)
    })
}

/// preserve operation then started order for rebuild results.
fn write_operation_result(
    writer: &mut ScheduleJsonWriter,
    result: &AdminOperationRunResult,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("operation", |writer| {
            write_operation_state(writer, &result.operation)
        })?;
        object.boolean("started", result.started)
    })
}

/// preserve the existing operation-state constructor order.
fn write_operation_state(
    writer: &mut ScheduleJsonWriter,
    state: &AdminOperationState,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("canRun", state.can_run)?;
        object.string("description", &state.description)?;
        nullable_string(object, "endedAt", state.ended_at.as_deref())?;
        nullable_string(object, "error", state.error.as_deref())?;
        nullable_string(object, "leaseExpiresAt", state.lease_expires_at.as_deref())?;
        nullable_string(object, "lastRunAt", state.last_run_at.as_deref())?;
        object.string("operation", state.operation.as_str())?;
        nullable_string(object, "result", state.result.as_deref())?;
        nullable_string(object, "startedAt", state.started_at.as_deref())?;
        object.string("status", state.status.as_str())?;
        object.string("trigger", &state.trigger)
    })
}

/// encode one explicit nullable string field.
fn nullable_string(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.string(key, value),
        None => object.null(key),
    }
}

#[cfg(test)]
#[path = "admin_leaderboard_moderation_route_wire_tests.rs"]
mod tests;
