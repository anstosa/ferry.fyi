//! authenticated current-user read orchestration and private response boundary

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{cmp::Ordering, future::Future};
use std::collections::HashSet;

use crate::contract::{HttpMethod, WsfStatus};
use crate::http::application_auth::AuthorizedUser;

#[path = "user_read_generated.rs"]
mod generated;

pub use generated::{
    AlertRule, AlertSubscriptionChannel, AlertSubscriptions, AppMetadata, CurrentUser, JsonObject,
    JsonValue, SupporterLifecycleState, SupporterSummary, USER_READ_SCHEMA_SHA256,
    USER_READ_SOURCE_SHA256,
};

/// ordered lossless JSON retained beside the canonical generated response contract.
#[derive(Clone, Debug, PartialEq)]
pub enum UserReadJson {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<UserReadJson>),
    Object(Vec<(String, UserReadJson)>),
}

/// one coherent normalized metadata projection with exact ordered source bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct UserReadNormalizedMetadata {
    known: AppMetadata,
    raw: UserReadJson,
}

impl UserReadNormalizedMetadata {
    /// build one adapter-proven pair after ordered normalization and coherence checks.
    pub(crate) fn from_parts(known: AppMetadata, raw: UserReadJson) -> Self {
        Self { known, raw }
    }

    /// borrow the canonical generated projection.
    pub const fn known(&self) -> &AppMetadata {
        &self.known
    }

    /// borrow the ordered lossless persistence and response carrier.
    pub const fn raw(&self) -> &UserReadJson {
        &self.raw
    }

    /// split the coherent pair only after every effect has settled.
    fn into_parts(self) -> (AppMetadata, UserReadJson) {
        (self.known, self.raw)
    }
}

/// exact find-or-create input scoped to the verified subject
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserSettingsReadDefaults {
    pub app_metadata: AppMetadata,
    pub favorite_route_ids: Vec<String>,
}

/// settings lookup request whose subject cannot come from request input
#[derive(Clone, Debug, PartialEq)]
pub struct UserSettingsReadRequest<'subject> {
    pub defaults: UserSettingsReadDefaults,
    pub subject: &'subject str,
}

/// normalized settings projection returned by the persistence adapter
#[derive(Clone, Debug, PartialEq)]
pub struct UserSettingsProjection {
    pub app_metadata_changed: bool,
    pub favorite_route_ids: Vec<String>,
    pub normalized_app_metadata: UserReadNormalizedMetadata,
    pub subject: String,
}

/// runtime-owned settings, migration, and supporter reads
pub trait UserReadEffects {
    type Error: Send;

    /// find or create settings and normalize stored metadata through the current policy
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect;

    /// preserve the current JavaScript locale collation policy for route IDs
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering;

    /// persist typed metadata and its lossless raw extension carrier only after normalization changed it
    fn update_app_metadata<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserReadNormalizedMetadata,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// resolve the compact supporter projection for the same verified subject
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect;
}

/// fixed shared error after private account-read failures
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserReadErrorBody {
    InternalError,
}

impl UserReadErrorBody {
    /// return the public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
        }
    }
}

/// preserve route and shared-error envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum UserReadApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: Box<CurrentUser>,
    },
    ErrorHandler {
        body: UserReadErrorBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserReadResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral current-user response
#[derive(Clone, Debug, PartialEq)]
pub struct UserReadResponse {
    pub app_metadata_raw: Option<UserReadJson>,
    pub envelope: UserReadApiEnvelope,
    pub metadata: UserReadResponseMetadata,
}

impl UserReadResponse {
    /// preserve implicit head while retaining semantic response metadata
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// execute the authenticated account-scoped read in current effect order
pub async fn handle_get_current_user<E: UserReadEffects>(
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> UserReadResponse {
    handle_get_current_user_with_status(user, effects, || wsf_status).await
}

/// execute the account read and sample status only after every effect settles
pub async fn handle_get_current_user_with_status<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> UserReadResponse
where
    E: UserReadEffects,
    S: FnOnce() -> WsfStatus,
{
    let subject = user.subject();
    let settings = match effects
        .read_settings(UserSettingsReadRequest {
            defaults: UserSettingsReadDefaults::default(),
            subject,
        })
        .await
    {
        Ok(settings) => settings,
        Err(_) => return failure_response(status()),
    };
    // fail closed if a persistence adapter crosses the account scope
    if settings.subject != subject {
        return failure_response(status());
    }
    // persist normalization before reading the supporter projection
    if settings.app_metadata_changed
        && effects
            .update_app_metadata(subject, &settings.normalized_app_metadata)
            .await
            .is_err()
    {
        return failure_response(status());
    }
    let supporter = match effects.supporter_summary(subject).await {
        Ok(supporter) => supporter,
        Err(_) => return failure_response(status()),
    };
    let (app_metadata, app_metadata_raw) = settings.normalized_app_metadata.into_parts();
    let body = CurrentUser {
        app_metadata: Some(app_metadata),
        favorite_route_ids: Some(normalize_favorite_route_ids(
            settings.favorite_route_ids,
            effects,
        )),
        supporter: Some(supporter),
        user_id: Some(subject.into()),
        user_metadata: None,
    };
    UserReadResponse {
        app_metadata_raw: Some(app_metadata_raw),
        envelope: UserReadApiEnvelope::Route {
            wsf_status: status(),
            body: Box::new(body),
        },
        metadata: metadata(200, None),
    }
}

/// deduplicate and sort DB-backed route favorites
fn normalize_favorite_route_ids<E: UserReadEffects>(
    route_ids: Vec<String>,
    effects: &E,
) -> Vec<String> {
    let mut unique = Vec::with_capacity(route_ids.len());
    let mut seen = HashSet::with_capacity(route_ids.len());
    // preserve the first exact occurrence before stable locale collation
    for route_id in route_ids {
        // set identity remains exact even when the collator considers strings equal
        if seen.insert(route_id.clone()) {
            unique.push(route_id);
        }
    }
    unique.sort_by(|left, right| effects.compare_favorite_route_ids(left, right));
    unique
}

/// hide private provider and persistence failures
fn failure_response(wsf_status: WsfStatus) -> UserReadResponse {
    UserReadResponse {
        app_metadata_raw: None,
        envelope: UserReadApiEnvelope::ErrorHandler {
            body: UserReadErrorBody::InternalError,
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// bind private no-store metadata
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> UserReadResponseMetadata {
    UserReadResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
