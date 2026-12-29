//! authenticated current-user settings mutation boundary

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{cmp::Ordering, future::Future};
use std::collections::HashSet;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;

#[path = "user_update_generated.rs"]
mod generated;

pub use generated::{
    AlertRule, AlertSubscriptionChannel, AlertSubscriptions, AppMetadata, CurrentUser, JsonObject,
    JsonValue, SupporterLifecycleState, SupporterSummary, USER_UPDATE_SCHEMA_SHA256,
    USER_UPDATE_SOURCE_SHA256, UserUpdatePayload,
};

/// ordered JSON projection before request sanitization
#[derive(Clone, Debug, PartialEq)]
pub enum UserUpdateJson {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<UserUpdateJson>),
    Object(Vec<(String, UserUpdateJson)>),
}

/// one coherent normalized metadata projection with exact ordered source fields.
#[derive(Clone, Debug, PartialEq)]
pub struct UserUpdateNormalizedMetadata {
    known: AppMetadata,
    raw: UserUpdateJson,
}

impl UserUpdateNormalizedMetadata {
    /// build one adapter-proven pair after ordered normalization and coherence checks.
    pub(crate) fn from_parts(known: AppMetadata, raw: UserUpdateJson) -> Self {
        Self { known, raw }
    }

    /// borrow the canonical generated projection.
    pub const fn known(&self) -> &AppMetadata {
        &self.known
    }

    /// borrow the ordered lossless persistence and response carrier.
    pub const fn raw(&self) -> &UserUpdateJson {
        &self.raw
    }

    /// split the coherent pair after persistence and cleanup settle.
    fn into_parts(self) -> (AppMetadata, UserUpdateJson) {
        (self.known, self.raw)
    }
}

/// exact find-or-create defaults scoped to the verified subject
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserUpdateSettingsDefaults {
    pub app_metadata: AppMetadata,
    pub favorite_route_ids: Vec<String>,
}

/// settings lookup request whose subject cannot come from input JSON
#[derive(Clone, Debug, PartialEq)]
pub struct UserUpdateSettingsRequest<'subject> {
    pub defaults: UserUpdateSettingsDefaults,
    pub subject: &'subject str,
}

/// current persisted settings returned by the storage adapter
#[derive(Clone, Debug, PartialEq)]
pub struct UserUpdateSettingsState {
    pub app_metadata: UserUpdateNormalizedMetadata,
    pub favorite_route_ids: Vec<String>,
    pub subject: String,
}

/// runtime-owned persistence, canonical helper, and supporter effects
pub trait UserUpdateEffects {
    type Error: Send;

    /// find or create settings for only the verified subject
    fn find_or_create_settings<'effect>(
        &'effect self,
        request: UserUpdateSettingsRequest<'effect>,
    ) -> impl Future<Output = Result<UserUpdateSettingsState, Self::Error>> + Send + 'effect;

    /// preserve the current JavaScript collation policy for route IDs
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering;

    /// normalize one raw metadata object through the sole ordered source-policy owner.
    fn normalize_app_metadata(
        &self,
        input: &UserUpdateJson,
    ) -> Option<UserUpdateNormalizedMetadata>;

    /// project one stored ticket through the canonical lookup helper
    fn saved_ticket_lookup_id(&self, saved_ticket: &str) -> String;

    /// persist one coherent normalized metadata pair and an optional favorite replacement
    fn update_settings<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// preserve ticket intent at the physical settings write boundary
    fn update_settings_with_ticket_intent<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
        _legacy_ticket_write: bool,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.update_settings(subject, app_metadata, favorite_route_ids)
    }

    /// identify a protected wallet conflict without exposing storage details
    fn is_ticket_wallet_conflict(&self, _error: &Self::Error) -> bool {
        false
    }

    /// remove cached ticket rows absent from the submitted ticket list
    fn delete_unsaved_user_tickets<'effect>(
        &'effect self,
        subject: &'effect str,
        saved_ticket_lookup_ids: &'effect [String],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// resolve the compact supporter projection after settings effects
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect;
}

/// fixed shared error after private settings failures
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserUpdateErrorBody {
    InternalError,
    TicketWalletChanged,
}

impl UserUpdateErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::TicketWalletChanged => "ticket_wallet_changed",
        }
    }
}

/// preserve route and shared-error envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum UserUpdateApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: Box<CurrentUser>,
    },
    ErrorHandler {
        body: UserUpdateErrorBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserUpdateResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral current-user mutation response
#[derive(Clone, Debug, PartialEq)]
pub struct UserUpdateResponse {
    pub app_metadata_raw: Option<UserUpdateJson>,
    pub envelope: UserUpdateApiEnvelope,
    pub metadata: UserUpdateResponseMetadata,
}

/// sanitize, migrate, persist, clean tickets, and serialize in source order
pub async fn handle_post_current_user<E: UserUpdateEffects>(
    user: &AuthorizedUser<'_>,
    input: &UserUpdateJson,
    wsf_status: WsfStatus,
    effects: &E,
) -> UserUpdateResponse {
    handle_post_current_user_with_status(user, input, effects, || wsf_status).await
}

/// execute the settings mutation and sample status after every effect settles
pub async fn handle_post_current_user_with_status<E, S>(
    user: &AuthorizedUser<'_>,
    input: &UserUpdateJson,
    effects: &E,
    status: S,
) -> UserUpdateResponse
where
    E: UserUpdateEffects,
    S: FnOnce() -> WsfStatus,
{
    let subject = user.subject();
    let settings = match effects
        .find_or_create_settings(UserUpdateSettingsRequest {
            defaults: UserUpdateSettingsDefaults::default(),
            subject,
        })
        .await
    {
        Ok(settings) => settings,
        Err(_) => return failure_response(status()),
    };
    // fail closed if a storage adapter crosses the account scope
    if settings.subject != subject {
        return failure_response(status());
    }
    let update = sanitize_user_update_state(input, effects);
    let Some(app_metadata) =
        merge_normalized_metadata(settings.app_metadata, update.app_metadata.as_ref(), effects)
    else {
        return failure_response(status());
    };
    let submitted_tickets = update
        .app_metadata
        .as_ref()
        .and_then(|metadata| metadata.known().tickets.as_ref());
    // persist with explicit legacy ticket intent or preserve the current wallet
    if let Err(error) = effects
        .update_settings_with_ticket_intent(
            subject,
            &app_metadata,
            update.favorite_route_ids.as_deref(),
            submitted_tickets.is_some(),
        )
        .await
    {
        // report only the typed legacy wallet conflict
        return if effects.is_ticket_wallet_conflict(&error) {
            error_response(status(), UserUpdateErrorBody::TicketWalletChanged, 409)
        } else {
            failure_response(status())
        };
    }
    // clean caches for legacy accounts only
    if let Some(tickets) = submitted_tickets {
        let lookup_ids = tickets
            .iter()
            .map(|ticket| effects.saved_ticket_lookup_id(ticket))
            .collect::<Vec<_>>();
        // stop before supporter projection when cleanup fails
        if effects
            .delete_unsaved_user_tickets(subject, &lookup_ids)
            .await
            .is_err()
        {
            return failure_response(status());
        }
    }
    let supporter = match effects.supporter_summary(subject).await {
        Ok(supporter) => supporter,
        Err(_) => return failure_response(status()),
    };
    let favorite_route_ids = update
        .favorite_route_ids
        .unwrap_or(settings.favorite_route_ids);
    let (app_metadata, app_metadata_raw) = app_metadata.into_parts();
    let body = CurrentUser {
        app_metadata: Some(app_metadata),
        favorite_route_ids: Some(normalize_favorite_route_ids(favorite_route_ids, effects)),
        supporter: Some(supporter),
        user_id: Some(subject.into()),
        user_metadata: None,
    };
    UserUpdateResponse {
        app_metadata_raw: Some(app_metadata_raw),
        envelope: UserUpdateApiEnvelope::Route {
            wsf_status: status(),
            body: Box::new(body),
        },
        metadata: metadata(200, None),
    }
}

/// project untrusted JSON through the current user-update allow-list
pub fn sanitize_user_update<E: UserUpdateEffects>(
    input: &UserUpdateJson,
    effects: &E,
) -> UserUpdatePayload {
    let sanitized = sanitize_user_update_state(input, effects);
    UserUpdatePayload {
        app_metadata: sanitized
            .app_metadata
            .map(|metadata| metadata.known().clone()),
        favorite_route_ids: sanitized.favorite_route_ids,
    }
}

struct SanitizedUserUpdate {
    app_metadata: Option<UserUpdateNormalizedMetadata>,
    favorite_route_ids: Option<Vec<String>>,
}

/// retain only canonical root properties while delegating metadata policy to one owner.
fn sanitize_user_update_state<E: UserUpdateEffects>(
    input: &UserUpdateJson,
    effects: &E,
) -> SanitizedUserUpdate {
    let Some(object) = object_fields(input) else {
        return SanitizedUserUpdate {
            app_metadata: None,
            favorite_route_ids: None,
        };
    };
    let app_metadata = field(object, "app_metadata")
        .and_then(object_fields)
        // reject writes to server-owned receipt and notification metadata
        .map(|fields| {
            UserUpdateJson::Object(
                fields
                    .iter()
                    .filter(|(key, _)| key != "emailImportedTickets" && key != "fcmToken")
                    .cloned()
                    .collect(),
            )
        })
        .and_then(|value| effects.normalize_app_metadata(&value))
        .filter(|metadata| !metadata_is_empty(metadata.known()));
    let favorite_route_ids = field(object, "favoriteRouteIds")
        .and_then(string_list)
        .map(|route_ids| normalize_favorite_route_ids(route_ids, effects));
    SanitizedUserUpdate {
        app_metadata,
        favorite_route_ids,
    }
}

/// overlay normalized root properties with JavaScript object-spread ordering.
fn merge_normalized_metadata<E: UserUpdateEffects>(
    stored: UserUpdateNormalizedMetadata,
    update: Option<&UserUpdateNormalizedMetadata>,
    effects: &E,
) -> Option<UserUpdateNormalizedMetadata> {
    let Some(update) = update else {
        return Some(stored);
    };
    let merged = object_spread(stored.raw(), update.raw())?;
    effects.normalize_app_metadata(&merged)
}

/// apply right-hand assignments without moving established property positions.
fn object_spread(left: &UserUpdateJson, right: &UserUpdateJson) -> Option<UserUpdateJson> {
    let mut merged = object_fields(left)?.to_vec();
    // reproduce ordered JavaScript property assignment for the update object
    for (name, value) in object_fields(right)? {
        // overwrite an established property without changing its insertion slot
        if let Some((_, current)) = merged.iter_mut().find(|(current, _)| current == name) {
            *current = value.clone();
        } else {
            merged.push((name.clone(), value.clone()));
        }
    }
    Some(UserUpdateJson::Object(merged))
}

/// return named JSON object fields while preserving source order
fn object_fields(input: &UserUpdateJson) -> Option<&[(String, UserUpdateJson)]> {
    match input {
        UserUpdateJson::Object(fields) => Some(fields),
        _ => None,
    }
}

/// return the last parsed value for one unique JSON field name
fn field<'input>(
    object: &'input [(String, UserUpdateJson)],
    name: &str,
) -> Option<&'input UserUpdateJson> {
    object
        .iter()
        .rev()
        .find_map(|(key, value)| (key == name).then_some(value))
}

/// accept an array only when every value is a string
fn string_list(input: &UserUpdateJson) -> Option<Vec<String>> {
    let UserUpdateJson::Array(values) = input else {
        return None;
    };
    values
        .iter()
        .map(|value| match value {
            UserUpdateJson::String(value) => Some(value.clone()),
            _ => None,
        })
        .collect()
}

/// normalize DB-backed favorites using the current runtime collation
fn normalize_favorite_route_ids<E: UserUpdateEffects>(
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

/// detect whether normalized metadata would have zero enumerable keys
fn metadata_is_empty(metadata: &AppMetadata) -> bool {
    metadata.alert_rules.is_none()
        && metadata.alert_subscriptions.is_none()
        && metadata.tickets.is_none()
        && metadata.subscribed_terminals.is_none()
        && metadata.fcm_token.is_none()
}

/// hide private persistence, cleanup, and provider failures
fn failure_response(wsf_status: WsfStatus) -> UserUpdateResponse {
    error_response(wsf_status, UserUpdateErrorBody::InternalError, 500)
}

/// encode one typed private account error
fn error_response(
    wsf_status: WsfStatus,
    body: UserUpdateErrorBody,
    status: u16,
) -> UserUpdateResponse {
    UserUpdateResponse {
        app_metadata_raw: None,
        envelope: UserUpdateApiEnvelope::ErrorHandler { body, wsf_status },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// bind private no-store response metadata
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> UserUpdateResponseMetadata {
    UserUpdateResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
