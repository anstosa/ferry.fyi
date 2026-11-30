//! Connect the owner-authorized directory and support reads to ordinary HTTP response bytes.

use crate::{
    contract::{HttpMethod, WsfStatus},
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    persistence::admin_user_support_sql::{
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport,
    },
};

use super::{
    admin_user_support::{
        AdminUserSupportApiEnvelope, AdminUserSupportIdentityEffects, AdminUserSupportProfile,
        AdminUserSupportPublicFailure, AdminUserSupportQuery, AdminUserSupportResponse,
        AdminUserSupportResponseBody, handle_get_admin_user_support_with_status,
    },
    admin_users_list::{
        AdminUserList, AdminUsersListApiEnvelope, AdminUsersListEffects, AdminUsersListQuery,
        AdminUsersListResponse, AdminUsersListResponseBody, handle_get_admin_users_with_status,
    },
    alert_metadata_wire::write_alert_metadata_json,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// The exact private read metadata and already-finalized ordinary API representation.
pub struct AdminUserReadWireResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
}

impl AdminUserReadWireResponse {
    /// Lend source bytes for either GET or HEAD representation planning.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply the common buffered sender, including strong validators and implicit HEAD.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: HttpMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.as_str(),
                status: self.status,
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

/// Execute the actual owner-authorized bounded directory and finalize its source response.
pub async fn read_admin_user_directory_route<E: AdminUsersListEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminUsersListQuery,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminUserReadWireResponse, ScheduleWireError> {
    encode_admin_user_directory(
        handle_get_admin_users_with_status(authorizer, user, query, status, effects).await,
    )
}

/// Execute the actual owner-authorized identity and persisted support projection.
pub async fn read_admin_user_support_route<I, O>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminUserSupportQuery,
    status: impl FnMut() -> WsfStatus,
    identity_effects: &I,
    sql_owner: &mut O,
) -> Result<AdminUserReadWireResponse, ScheduleWireError>
where
    I: AdminUserSupportIdentityEffects,
    O: AdminUserSupportSqlTaskOwner,
    <O::Transport as AdminUserSupportSqlTransport>::Error: AdminUserSupportPublicFailure,
{
    encode_admin_user_support(
        handle_get_admin_user_support_with_status(
            authorizer,
            user,
            query,
            status,
            identity_effects,
            sql_owner,
        )
        .await,
    )
}

/// Emit the ordinary status-first send or the body-first shared-handler envelope.
fn envelope(
    status: WsfStatus,
    shared_error: bool,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        // shared handler passes an already-wrapped body in the opposite property order
        if shared_error {
            object.field("body", body)?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        } else {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", body)
        }
    })?;
    Ok(writer.finish())
}

/// Preserve the exact directory constructor and optional email omission.
fn write_directory(
    writer: &mut ScheduleJsonWriter,
    directory: &AdminUserList,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("items", |writer| {
            writer.array(&directory.items, |writer, item| {
                writer.object(|object| {
                    // missing upstream email is omitted, not null
                    if let Some(email) = &item.email {
                        object.string("email", email)?;
                    }
                    object.string("subject", &item.subject)
                })
            })
        })?;
        object.number("page", directory.page)?;
        object.number("pageSize", directory.page_size)?;
        object.number("total", directory.total)
    })
}

/// Encode only the selected directory response, never repeat an identity read.
pub fn encode_admin_user_directory(
    response: AdminUsersListResponse,
) -> Result<AdminUserReadWireResponse, ScheduleWireError> {
    let (status, body, shared_error) = match response.envelope {
        AdminUsersListApiEnvelope::Route { wsf_status, body } => (wsf_status, body, false),
        AdminUsersListApiEnvelope::ErrorHandler { body, wsf_status } => (wsf_status, body, true),
    };
    let representation = envelope(status, shared_error, |writer| match body {
        AdminUsersListResponseBody::Directory(directory) => write_directory(writer, &directory),
        AdminUsersListResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    })?;
    let metadata = response.metadata;
    Ok(AdminUserReadWireResponse {
        cache_control: metadata.cache_control,
        cdn_cache_control: metadata.cdn_cache_control,
        content_type: metadata.content_type,
        status: metadata.status,
        surrogate_control: metadata.surrogate_control,
        x_robots_tag: metadata.x_robots_tag,
        representation,
    })
}

/// Write only the already-minimized support profile fields in source constructor order.
fn write_support(
    writer: &mut ScheduleJsonWriter,
    profile: &AdminUserSupportProfile,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // an undefined identity email is omitted exactly as in JSON.stringify
        if let Some(email) = &profile.email {
            object.string("email", email)?;
        }
        let leaderboard = &profile.leaderboard;
        object.field("leaderboard", |writer| {
            writer.object(|object| {
                object.field("checkins", |writer| {
                    writer.object(|object| {
                        object.number("terminal", leaderboard.checkins.terminal)?;
                        object.number("total", leaderboard.checkins.total)?;
                        object.number("vessel", leaderboard.checkins.vessel)
                    })
                })?;
                object.field("optedOut", |writer| match leaderboard.opted_out {
                    Some(value) => writer.boolean(value),
                    None => writer.null(),
                })?;
                object.field("profile", |writer| match &leaderboard.profile {
                    Some(profile) => writer.object(|object| {
                        object.boolean(
                            "automaticCheckinsEnabled",
                            profile.automatic_checkins_enabled,
                        )?;
                        object.string("displayName", &profile.display_name)?;
                        object.boolean("notificationsEnabled", profile.notifications_enabled)?;
                        object.boolean("optedOut", profile.opted_out)?;
                        object.boolean("useFullName", profile.use_full_name)?;
                        object.boolean(
                            "verboseNotificationsEnabled",
                            profile.verbose_notifications_enabled,
                        )
                    }),
                    None => writer.null(),
                })?;
                object.boolean("profileExists", leaderboard.profile_exists)?;
                object.number("terminalPresenceCount", leaderboard.terminal_presence_count)
            })
        })?;
        object.field("settings", |writer| match &profile.settings {
            Some(settings) => writer.object(|object| {
                object.field("alertRules", |writer| {
                    write_alert_metadata_json(writer, &settings.alert_rules)
                })?;
                object.field("alertSubscriptions", |writer| {
                    write_alert_metadata_json(writer, &settings.alert_subscriptions)
                })?;
                object.field("favoriteRouteIds", |writer| {
                    writer.array(&settings.favorite_route_ids, |writer, value| {
                        writer.string(value)
                    })
                })?;
                object.boolean("hasPushToken", settings.has_push_token)?;
                object.field("subscribedTerminalIds", |writer| {
                    write_alert_metadata_json(writer, &settings.subscribed_terminal_ids)
                })?;
                object.number("ticketCount", settings.ticket_count)
            }),
            None => writer.null(),
        })?;
        object.string("subject", &profile.subject)
    })
}

/// Encode the result of the actual support service without widening its private-data projection.
pub fn encode_admin_user_support(
    response: AdminUserSupportResponse,
) -> Result<AdminUserReadWireResponse, ScheduleWireError> {
    let AdminUserSupportApiEnvelope::Route { wsf_status, body } = response.envelope;
    let representation = envelope(wsf_status, false, |writer| match body {
        AdminUserSupportResponseBody::Profile(profile) => write_support(writer, &profile),
        AdminUserSupportResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    })?;
    let metadata = response.metadata;
    Ok(AdminUserReadWireResponse {
        cache_control: metadata.cache_control,
        cdn_cache_control: metadata.cdn_cache_control,
        content_type: metadata.content_type,
        status: metadata.status,
        surrogate_control: metadata.surrogate_control,
        x_robots_tag: metadata.x_robots_tag,
        representation,
    })
}

#[cfg(test)]
#[path = "admin_user_read_wire_tests.rs"]
mod tests;
