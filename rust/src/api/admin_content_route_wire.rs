//! serialize owner content policy decisions through the ordinary API sender.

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
    admin_content_policy::{
        AdminAnnouncement, AdminContent, AdminContentPolicyApiEnvelope, AdminContentPolicyEffects,
        AdminContentPolicyHttpResponse, AdminContentPolicyResponseBody,
        AdminContentPolicyResponseMetadata, CrawlerPolicy, LeaderboardDiscovery, MaintenanceBanner,
        SiteSettings, handle_get_admin_content_with_status,
        handle_post_admin_announcement_with_status, handle_put_admin_announcement_with_status,
        handle_put_admin_crawler_policy_with_status,
        handle_put_admin_leaderboard_discovery_with_status,
        handle_put_admin_maintenance_with_status, handle_put_admin_site_settings_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// retain exact private metadata and one complete response representation.
pub struct AdminContentWireResponse {
    pub metadata: AdminContentPolicyResponseMetadata,
    representation: Vec<u8>,
}

impl AdminContentWireResponse {
    /// lend the complete representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply the selected ordinary method through the shared buffered sender.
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

/// authorize and execute one owner content GET or implicit HEAD.
pub async fn read_admin_content_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_get_admin_content_with_status(authorizer, user, effects, status).await,
    )
}

/// confirm and create one server-identified announcement.
pub async fn create_admin_announcement_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_post_admin_announcement_with_status(authorizer, user, body, effects, status).await,
    )
}

/// confirm and replace one route-identified announcement.
pub async fn update_admin_announcement_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    id: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_put_admin_announcement_with_status(authorizer, user, id, body, effects, status)
            .await,
    )
}

/// confirm and replace the maintenance banner.
pub async fn update_admin_maintenance_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_put_admin_maintenance_with_status(authorizer, user, body, effects, status).await,
    )
}

/// confirm and replace all combined public site settings.
pub async fn update_admin_site_settings_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_put_admin_site_settings_with_status(authorizer, user, body, effects, status).await,
    )
}

/// confirm and replace the crawler policy.
pub async fn update_admin_crawler_policy_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_put_admin_crawler_policy_with_status(authorizer, user, body, effects, status).await,
    )
}

/// confirm and replace leaderboard discovery controls.
pub async fn update_admin_leaderboard_discovery_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminContentWireResponse, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_admin_content_response(
        handle_put_admin_leaderboard_discovery_with_status(authorizer, user, body, effects, status)
            .await,
    )
}

/// preserve route versus shared-error envelope insertion order.
pub fn encode_admin_content_response(
    response: AdminContentPolicyHttpResponse,
) -> Result<AdminContentWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match &response.envelope {
        AdminContentPolicyApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
            object.field("body", |writer| write_response_body(writer, body))
        }
        AdminContentPolicyApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_response_body(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
        }
    })?;
    Ok(AdminContentWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// serialize the exact selected controller body variant.
fn write_response_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminContentPolicyResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminContentPolicyResponseBody::Announcement(value) => write_announcement(writer, value),
        AdminContentPolicyResponseBody::Content(value) => write_content(writer, value),
        AdminContentPolicyResponseBody::CrawlerPolicy(value) => write_crawler_policy(writer, value),
        AdminContentPolicyResponseBody::Error(value) => {
            writer.object(|object| object.string("error", value.value()))
        }
        AdminContentPolicyResponseBody::LeaderboardDiscovery(value) => {
            write_leaderboard_discovery(writer, *value)
        }
        AdminContentPolicyResponseBody::Maintenance(value) => write_maintenance(writer, value),
        AdminContentPolicyResponseBody::SiteSettings(value) => write_site_settings(writer, value),
    }
}

/// preserve the complete admin-content constructor order.
fn write_content(
    writer: &mut ScheduleJsonWriter,
    content: &AdminContent,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("announcements", |writer| {
            writer.array(&content.announcements, write_announcement)
        })?;
        object.field("crawlerPolicy", |writer| {
            write_crawler_policy(writer, &content.crawler_policy)
        })?;
        object.boolean(
            "leaderboardIndexingEnabled",
            content.leaderboard_indexing_enabled,
        )?;
        object.boolean(
            "leaderboardSharingEnabled",
            content.leaderboard_sharing_enabled,
        )?;
        object.field("maintenance", |writer| {
            write_maintenance(writer, &content.maintenance)
        })
    })
}

/// preserve the announcement projection order from the source constructor.
fn write_announcement(
    writer: &mut ScheduleJsonWriter,
    announcement: &AdminAnnouncement,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("body", &announcement.body)?;
        object.string("id", &announcement.id)?;
        object.boolean("published", announcement.published)?;
        object.string("title", &announcement.title)
    })
}

/// preserve crawler policy field and path order.
fn write_crawler_policy(
    writer: &mut ScheduleJsonWriter,
    policy: &CrawlerPolicy,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("aiCrawlers", policy.ai_crawlers.as_str())?;
        object.field("disallowPaths", |writer| {
            writer.array(&policy.disallow_paths, |writer, path| writer.string(path))
        })
    })
}

/// preserve maintenance banner constructor order.
fn write_maintenance(
    writer: &mut ScheduleJsonWriter,
    maintenance: &MaintenanceBanner,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("enabled", maintenance.enabled)?;
        object.string("message", &maintenance.message)
    })
}

/// preserve combined settings constructor order.
fn write_site_settings(
    writer: &mut ScheduleJsonWriter,
    settings: &SiteSettings,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("crawlerPolicy", |writer| {
            write_crawler_policy(writer, &settings.crawler_policy)
        })?;
        object.boolean(
            "leaderboardIndexingEnabled",
            settings.leaderboard_indexing_enabled,
        )?;
        object.boolean(
            "leaderboardSharingEnabled",
            settings.leaderboard_sharing_enabled,
        )?;
        object.field("maintenance", |writer| {
            write_maintenance(writer, &settings.maintenance)
        })
    })
}

/// preserve leaderboard discovery constructor order.
fn write_leaderboard_discovery(
    writer: &mut ScheduleJsonWriter,
    discovery: LeaderboardDiscovery,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("indexingEnabled", discovery.indexing_enabled)?;
        object.boolean("sharingEnabled", discovery.sharing_enabled)
    })
}

#[cfg(test)]
#[path = "admin_content_route_wire_tests.rs"]
mod tests;
