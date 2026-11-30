//! Database-neutral owner content reads, validation, and state transitions.

extern crate alloc;

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::{future::Future, task::Poll};

use super::admin_content_policy::{
    AdminAnnouncement, AdminContent, AdminContentObject, CrawlerAccess, CrawlerPolicy,
    LeaderboardDiscovery, MaintenanceBanner, SiteSettings,
};
use super::public_content_read::{
    PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicAnnouncementOrder, PublicAnnouncementOrderColumn,
    PublicAnnouncementOrderDirection, PublicContent, PublicCrawlerAccess,
    PublicSiteControlReadOrCreate, StartedPublicContentRead, StoredCrawlerPolicy,
};
use crate::discovery::robots::{
    CrawlerAccess as GeneratedCrawlerAccess, PolicyFields, parse_crawler_policy,
};
use crate::http::{admin_typed_confirmation::AdminConfirmationJsonValue, js_safe_integer::trim_js};

const MAX_ANNOUNCEMENT_BODY_UTF16: usize = 4_000;
const MAX_ANNOUNCEMENT_TITLE_UTF16: usize = 180;
const MAX_MAINTENANCE_MESSAGE_UTF16: usize = 500;

const ADMIN_ANNOUNCEMENT_ORDER: &[PublicAnnouncementOrder] = &[
    PublicAnnouncementOrder {
        column: PublicAnnouncementOrderColumn::UpdatedAt,
        direction: PublicAnnouncementOrderDirection::Descending,
    },
    PublicAnnouncementOrder {
        column: PublicAnnouncementOrderColumn::Id,
        direction: PublicAnnouncementOrderDirection::Ascending,
    },
];

/// Exact owner announcement selection and ordering request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminAnnouncementRead {
    pub order: &'static [PublicAnnouncementOrder],
}

/// Preserve the unfiltered owner announcement source order.
pub const ADMIN_ANNOUNCEMENT_READ: AdminAnnouncementRead = AdminAnnouncementRead {
    order: ADMIN_ANNOUNCEMENT_ORDER,
};

/// Exact defaults and primary-key selector for one announcement find-or-create.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAnnouncementFindOrCreate {
    pub defaults: AdminAnnouncement,
    pub id: String,
}

/// Exact fields passed to the announcement instance update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAnnouncementUpdate {
    pub body: String,
    pub published: bool,
    pub title: String,
}

/// Persistence projection returned from a site-control instance update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminSiteControlRow {
    pub crawler_policy: StoredCrawlerPolicy,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance_enabled: bool,
    pub maintenance_message: String,
}

/// Exact focused update issued against the singleton model instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminSiteControlUpdate {
    CrawlerPolicy(CrawlerPolicy),
    LeaderboardDiscovery(LeaderboardDiscovery),
    Maintenance(MaintenanceBanner),
    SiteSettings(SiteSettings),
}

/// Intentional validation failures and opaque persistence failures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminContentServiceError<EffectError> {
    Validation(&'static str),
    Effect(EffectError),
}

impl<EffectError> AdminContentServiceError<EffectError> {
    /// Return only source-defined validation messages.
    pub const fn validation_message(&self) -> Option<&'static str> {
        match self {
            Self::Validation(message) => Some(message),
            Self::Effect(_) => None,
        }
    }
}

/// Detached reads, instance handles, UUID generation, and persistence effects.
pub trait AdminContentServiceEffects {
    type Error: Send;
    type PublicContentRead: StartedPublicContentRead<Output = PublicContent, Error = Self::Error>;
    type AdminAnnouncementRead: StartedPublicContentRead<Output = Vec<AdminAnnouncement>, Error = Self::Error>;
    type AnnouncementHandle: Send;
    type SiteControlHandle: Send;

    /// Start the actual public-content service under adapter-owned custody.
    fn start_public_content_read(&mut self) -> Self::PublicContentRead;

    /// Start the unfiltered owner announcement query under adapter-owned custody.
    fn start_admin_announcements(
        &mut self,
        request: AdminAnnouncementRead,
    ) -> Self::AdminAnnouncementRead;

    /// Generate one UUID before create validation, matching randomUUID call order.
    fn random_uuid(&mut self) -> String;

    /// Find or create one announcement and retain its instance identity.
    fn find_or_create_announcement(
        &mut self,
        request: AdminAnnouncementFindOrCreate,
    ) -> impl Future<Output = Result<Self::AnnouncementHandle, Self::Error>> + Send;

    /// Update the retained announcement instance and return its actual fields.
    fn update_announcement(
        &mut self,
        handle: Self::AnnouncementHandle,
        update: AdminAnnouncementUpdate,
    ) -> impl Future<Output = Result<AdminAnnouncement, Self::Error>> + Send;

    /// Find or create the public singleton and retain its instance identity.
    fn find_or_create_site_control(
        &mut self,
        request: PublicSiteControlReadOrCreate,
    ) -> impl Future<Output = Result<Self::SiteControlHandle, Self::Error>> + Send;

    /// Update the retained singleton instance and return its actual fields.
    fn update_site_control(
        &mut self,
        handle: Self::SiteControlHandle,
        update: AdminSiteControlUpdate,
    ) -> impl Future<Output = Result<AdminSiteControlRow, Self::Error>> + Send;
}

/// Read public content and every owner announcement with source Promise-all starts.
pub async fn get_admin_content<E: AdminContentServiceEffects>(
    effects: &mut E,
) -> Result<AdminContent, E::Error> {
    let public_content = effects.start_public_content_read();
    let announcements = effects.start_admin_announcements(ADMIN_ANNOUNCEMENT_READ);
    let (content, announcements) =
        join_started_reads(public_content.settle(), announcements.settle()).await?;
    Ok(AdminContent {
        announcements,
        crawler_policy: crawler_policy_from_public(content.crawler_policy),
        leaderboard_indexing_enabled: content.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: content.leaderboard_sharing_enabled,
        maintenance: MaintenanceBanner {
            enabled: content.maintenance.enabled,
            message: content.maintenance.message,
        },
    })
}

/// Generate the identifier before applying the shared announcement mutation.
pub async fn create_admin_announcement<E: AdminContentServiceEffects>(
    body: AdminContentObject,
    effects: &mut E,
) -> Result<AdminAnnouncement, AdminContentServiceError<E::Error>> {
    let id = effects.random_uuid();
    save_admin_announcement(&id, body, effects).await
}

/// Validate, find or create, then update one announcement instance.
pub async fn save_admin_announcement<E: AdminContentServiceEffects>(
    id: &str,
    body: AdminContentObject,
    effects: &mut E,
) -> Result<AdminAnnouncement, AdminContentServiceError<E::Error>> {
    let announcement = parse_announcement(id, &body)
        .ok_or(AdminContentServiceError::Validation("Invalid announcement"))?;
    let handle = effects
        .find_or_create_announcement(AdminAnnouncementFindOrCreate {
            defaults: announcement.clone(),
            id: announcement.id.clone(),
        })
        .await
        .map_err(AdminContentServiceError::Effect)?;
    effects
        .update_announcement(
            handle,
            AdminAnnouncementUpdate {
                body: announcement.body,
                published: announcement.published,
                title: announcement.title,
            },
        )
        .await
        .map_err(AdminContentServiceError::Effect)
}

/// Validate and replace the maintenance banner on the singleton instance.
pub async fn set_admin_maintenance<E: AdminContentServiceEffects>(
    body: AdminContentObject,
    effects: &mut E,
) -> Result<MaintenanceBanner, AdminContentServiceError<E::Error>> {
    let maintenance = parse_maintenance(&body).ok_or(AdminContentServiceError::Validation(
        "Invalid maintenance banner",
    ))?;
    let row =
        update_site_control(AdminSiteControlUpdate::Maintenance(maintenance), effects).await?;
    Ok(MaintenanceBanner {
        enabled: row.maintenance_enabled,
        message: row.maintenance_message,
    })
}

/// Validate and replace the generated crawler policy on the singleton instance.
pub async fn set_admin_crawler_policy<E: AdminContentServiceEffects>(
    body: AdminContentObject,
    effects: &mut E,
) -> Result<CrawlerPolicy, AdminContentServiceError<E::Error>> {
    let crawler_policy = parse_crawler_policy_object(&body).ok_or(
        AdminContentServiceError::Validation("Invalid crawler policy"),
    )?;
    update_site_control(
        AdminSiteControlUpdate::CrawlerPolicy(crawler_policy.clone()),
        effects,
    )
    .await?;
    Ok(crawler_policy)
}

/// Validate and replace both leaderboard discovery controls.
pub async fn set_admin_leaderboard_discovery<E: AdminContentServiceEffects>(
    body: AdminContentObject,
    effects: &mut E,
) -> Result<LeaderboardDiscovery, AdminContentServiceError<E::Error>> {
    let discovery = parse_leaderboard_discovery(&body).ok_or(
        AdminContentServiceError::Validation("Invalid leaderboard discovery policy"),
    )?;
    let row = update_site_control(
        AdminSiteControlUpdate::LeaderboardDiscovery(discovery),
        effects,
    )
    .await?;
    Ok(LeaderboardDiscovery {
        indexing_enabled: row.leaderboard_indexing_enabled,
        sharing_enabled: row.leaderboard_sharing_enabled,
    })
}

/// Validate and replace all owner-controlled public settings together.
pub async fn save_admin_site_settings<E: AdminContentServiceEffects>(
    body: AdminContentObject,
    effects: &mut E,
) -> Result<SiteSettings, AdminContentServiceError<E::Error>> {
    let settings = parse_site_settings(&body).ok_or(AdminContentServiceError::Validation(
        "Invalid site settings",
    ))?;
    let row = update_site_control(AdminSiteControlUpdate::SiteSettings(settings), effects).await?;
    Ok(site_settings_from_row(row))
}

/// Find the singleton before issuing one instance-scoped update.
async fn update_site_control<E: AdminContentServiceEffects>(
    update: AdminSiteControlUpdate,
    effects: &mut E,
) -> Result<AdminSiteControlRow, AdminContentServiceError<E::Error>> {
    let handle = effects
        .find_or_create_site_control(PUBLIC_SITE_CONTROL_READ_OR_CREATE)
        .await
        .map_err(AdminContentServiceError::Effect)?;
    effects
        .update_site_control(handle, update)
        .await
        .map_err(AdminContentServiceError::Effect)
}

/// Parse the exact announcement fields and JavaScript UTF-16 limits.
fn parse_announcement(id: &str, body: &AdminContentObject) -> Option<AdminAnnouncement> {
    let title = string_field(body, "title")?;
    let body_text = string_field(body, "body")?;
    let published = boolean_field(body, "published")?;
    let title = trim_js(title);
    let body_text = trim_js(body_text);
    // preserve the source's post-trim announcement length checks
    if title.is_empty()
        || exceeds_utf16(title, MAX_ANNOUNCEMENT_TITLE_UTF16)
        || exceeds_utf16(body_text, MAX_ANNOUNCEMENT_BODY_UTF16)
    {
        return None;
    }
    Some(AdminAnnouncement {
        body: body_text.into(),
        id: id.into(),
        published,
        title: title.into(),
    })
}

/// Parse a maintenance object and preserve its pre-trim UTF-16 guard.
fn parse_maintenance(body: &AdminContentObject) -> Option<MaintenanceBanner> {
    let enabled = boolean_field(body, "enabled")?;
    let message = string_field(body, "message")?;
    // the source checks the raw message before normalization
    if exceeds_utf16(message, MAX_MAINTENANCE_MESSAGE_UTF16) {
        return None;
    }
    Some(MaintenanceBanner {
        enabled,
        message: trim_js(message).into(),
    })
}

/// Parse the combined settings object before any persistence effect starts.
fn parse_site_settings(body: &AdminContentObject) -> Option<SiteSettings> {
    let leaderboard_indexing_enabled = boolean_field(body, "leaderboardIndexingEnabled")?;
    let leaderboard_sharing_enabled = boolean_field(body, "leaderboardSharingEnabled")?;
    let maintenance = object_field(body, "maintenance").and_then(parse_maintenance)?;
    let crawler_policy =
        object_field(body, "crawlerPolicy").and_then(parse_crawler_policy_object)?;
    Some(SiteSettings {
        crawler_policy,
        leaderboard_indexing_enabled,
        leaderboard_sharing_enabled,
        maintenance,
    })
}

/// Parse the two independent leaderboard booleans.
fn parse_leaderboard_discovery(body: &AdminContentObject) -> Option<LeaderboardDiscovery> {
    Some(LeaderboardDiscovery {
        indexing_enabled: boolean_field(body, "indexingEnabled")?,
        sharing_enabled: boolean_field(body, "sharingEnabled")?,
    })
}

/// Parse, sort, and deduplicate through the generated crawler path authority.
fn parse_crawler_policy_object(body: &AdminContentObject) -> Option<CrawlerPolicy> {
    let ai_crawlers = string_field(body, "aiCrawlers")?;
    let paths = array_field(body, "disallowPaths")?;
    let mut path_strings = Vec::with_capacity(paths.len());
    // reject one wrong path type before consulting the generated path set
    for path in paths {
        let AdminConfirmationJsonValue::String(path) = path else {
            return None;
        };
        path_strings.push(Some(path.as_str()));
    }
    let normalized = parse_crawler_policy(PolicyFields {
        ai_crawlers: Some(ai_crawlers),
        disallow_paths: Some(&path_strings),
    })?;
    let ai_crawlers = match normalized.ai_crawlers() {
        GeneratedCrawlerAccess::Allow => CrawlerAccess::Allow,
        GeneratedCrawlerAccess::Disallow => CrawlerAccess::Disallow,
    };
    Some(CrawlerPolicy {
        ai_crawlers,
        disallow_paths: normalized
            .disallow_paths()
            .map(ToString::to_string)
            .collect(),
    })
}

/// Normalize a returned stored policy like the source asCrawlerPolicy helper.
fn crawler_policy_from_stored(stored: &StoredCrawlerPolicy) -> CrawlerPolicy {
    let paths = stored
        .disallow_paths
        .as_deref()
        .map(|paths| paths.iter().map(|path| path.as_deref()).collect::<Vec<_>>());
    let normalized = crate::discovery::robots::normalize_crawler_policy(PolicyFields {
        ai_crawlers: stored.ai_crawlers.as_deref(),
        disallow_paths: paths.as_deref(),
    });
    let ai_crawlers = match normalized.ai_crawlers() {
        GeneratedCrawlerAccess::Allow => CrawlerAccess::Allow,
        GeneratedCrawlerAccess::Disallow => CrawlerAccess::Disallow,
    };
    CrawlerPolicy {
        ai_crawlers,
        disallow_paths: normalized
            .disallow_paths()
            .map(ToString::to_string)
            .collect(),
    }
}

/// Convert the public read's already normalized crawler policy to owner types.
fn crawler_policy_from_public(
    policy: super::public_content_read::PublicCrawlerPolicy,
) -> CrawlerPolicy {
    let ai_crawlers = match policy.ai_crawlers {
        PublicCrawlerAccess::Allow => CrawlerAccess::Allow,
        PublicCrawlerAccess::Disallow => CrawlerAccess::Disallow,
    };
    CrawlerPolicy {
        ai_crawlers,
        disallow_paths: policy
            .disallow_paths
            .into_iter()
            .map(ToString::to_string)
            .collect(),
    }
}

/// Project actual singleton values after the combined update.
fn site_settings_from_row(row: AdminSiteControlRow) -> SiteSettings {
    SiteSettings {
        crawler_policy: crawler_policy_from_stored(&row.crawler_policy),
        leaderboard_indexing_enabled: row.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: row.leaderboard_sharing_enabled,
        maintenance: MaintenanceBanner {
            enabled: row.maintenance_enabled,
            message: row.maintenance_message,
        },
    }
}

/// Read one unique field from an adapter-preserved object.
fn unique_field<'body>(
    body: &'body AdminContentObject,
    name: &str,
) -> Option<&'body AdminConfirmationJsonValue> {
    let mut found = None;
    // parsed JavaScript objects have one effective key, so reject adapter duplicates
    for (key, value) in body {
        // admit only the requested field
        if key != name {
            continue;
        }
        // duplicate adapter fields cannot represent one parsed JavaScript property
        if found.replace(value).is_some() {
            return None;
        }
    }
    found
}

/// Read one unique string field.
fn string_field<'body>(body: &'body AdminContentObject, name: &str) -> Option<&'body str> {
    let AdminConfirmationJsonValue::String(value) = unique_field(body, name)? else {
        return None;
    };
    Some(value)
}

/// Read one unique boolean field.
fn boolean_field(body: &AdminContentObject, name: &str) -> Option<bool> {
    let AdminConfirmationJsonValue::Bool(value) = unique_field(body, name)? else {
        return None;
    };
    Some(*value)
}

/// Read one unique array field.
fn array_field<'body>(
    body: &'body AdminContentObject,
    name: &str,
) -> Option<&'body [AdminConfirmationJsonValue]> {
    let AdminConfirmationJsonValue::Array(value) = unique_field(body, name)? else {
        return None;
    };
    Some(value)
}

/// Read one unique object field.
fn object_field<'body>(
    body: &'body AdminContentObject,
    name: &str,
) -> Option<&'body AdminContentObject> {
    let AdminConfirmationJsonValue::Object(value) = unique_field(body, name)? else {
        return None;
    };
    Some(value)
}

/// Bound JavaScript string length without scanning past the rejection point.
fn exceeds_utf16(value: &str, maximum: usize) -> bool {
    value.encode_utf16().take(maximum + 1).count() > maximum
}

/// Settle both already-started operations and fail on the first observed error.
async fn join_started_reads<A, B, E>(
    first: impl Future<Output = Result<A, E>>,
    second: impl Future<Output = Result<B, E>>,
) -> Result<(A, B), E> {
    let mut first = core::pin::pin!(first);
    let mut second = core::pin::pin!(second);
    let mut first_output = None;
    let mut second_output = None;
    core::future::poll_fn(|context| {
        // do not poll a completed observer again
        if first_output.is_none() {
            match first.as_mut().poll(context) {
                Poll::Ready(Ok(output)) => first_output = Some(output),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => {}
            }
        }
        // observe the second branch while the first remains pending
        if second_output.is_none() {
            match second.as_mut().poll(context) {
                Poll::Ready(Ok(output)) => second_output = Some(output),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => {}
            }
        }
        // return only after both successful values are retained
        if first_output.is_some() && second_output.is_some() {
            return Poll::Ready(Ok((
                first_output.take().expect("checked first output"),
                second_output.take().expect("checked second output"),
            )));
        }
        Poll::Pending
    })
    .await
}
