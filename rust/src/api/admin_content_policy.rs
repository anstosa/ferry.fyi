//! owner-only public content reads and confirmed content-control mutations

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{convert::Infallible, future::Future};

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

/// ordered post-confirmation JSON object passed to the current content service boundary
pub type AdminContentObject = Vec<(String, AdminConfirmationJsonValue)>;

/// exact crawler access mode
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CrawlerAccess {
    Allow,
    Disallow,
}

impl CrawlerAccess {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Disallow => "disallow",
        }
    }
}

/// exact normalized crawler policy
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrawlerPolicy {
    pub ai_crawlers: CrawlerAccess,
    pub disallow_paths: Vec<String>,
}

/// one owner-visible announcement including publication state
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAnnouncement {
    pub body: String,
    pub id: String,
    pub published: bool,
    pub title: String,
}

/// current maintenance banner state
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaintenanceBanner {
    pub enabled: bool,
    pub message: String,
}

/// combined public site settings returned by the save route
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SiteSettings {
    pub crawler_policy: CrawlerPolicy,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance: MaintenanceBanner,
}

/// independently mutable leaderboard discovery settings
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardDiscovery {
    pub indexing_enabled: bool,
    pub sharing_enabled: bool,
}

/// complete owner content response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminContent {
    pub announcements: Vec<AdminAnnouncement>,
    pub crawler_policy: CrawlerPolicy,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance: MaintenanceBanner,
}

/// bounded controller-caught mutation failures
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminContentMutationFailure {
    Validation(String),
    NonError,
}

/// owner identity plus inert typed content service ports
pub trait AdminContentPolicyEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type ReadError: Send;

    /// read the complete owner content projection
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send;

    /// create one server-identified announcement
    fn create_announcement(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send;

    /// update one route-identified announcement
    fn save_announcement<'effect>(
        &'effect self,
        id: &'effect str,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect;

    /// replace the maintenance banner
    fn set_maintenance(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send;

    /// replace the combined public settings
    fn save_site_settings(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send;

    /// replace the crawler policy
    fn set_crawler_policy(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send;

    /// replace leaderboard indexing and sharing discovery controls
    fn set_leaderboard_discovery(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send;
}

/// fixed owner, confirmation, shared-handler, or bounded mutation errors
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminContentPolicyErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
    Mutation(String),
}

impl AdminContentPolicyErrorBody {
    /// return the exact public error field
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

/// exact content route response bodies
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminContentPolicyResponseBody {
    Announcement(AdminAnnouncement),
    Content(AdminContent),
    CrawlerPolicy(CrawlerPolicy),
    Error(AdminContentPolicyErrorBody),
    LeaderboardDiscovery(LeaderboardDiscovery),
    Maintenance(MaintenanceBanner),
    SiteSettings(SiteSettings),
}

/// preserve ordinary route versus shared error-handler response ordering
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminContentPolicyApiEnvelope {
    Route {
        body: AdminContentPolicyResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminContentPolicyResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminContentPolicyResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral content owner response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminContentPolicyHttpResponse {
    pub envelope: AdminContentPolicyApiEnvelope,
    pub metadata: AdminContentPolicyResponseMetadata,
}

/// retain one status sampler until the final response branch is known.
struct DeferredStatus<S> {
    source: Option<S>,
}

impl<S> DeferredStatus<S>
where
    S: FnOnce() -> WsfStatus,
{
    /// create one unsampled final-status source.
    const fn new(source: S) -> Self {
        Self {
            source: Some(source),
        }
    }

    /// consume the status source exactly at response construction.
    fn take(&mut self) -> WsfStatus {
        self.source.take().expect("content status sampled twice")()
    }
}

/// authorize before reading the complete owner content projection
pub async fn handle_get_admin_content<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_get_admin_content_with_status(authorizer, user, effects, || wsf_status).await
}

/// authorize, read content, then sample status for the final response.
pub async fn handle_get_admin_content_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    // stop every private content read before owner authorization succeeds
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            return owner_error_response(error.status, status());
        }
    }
    // uncaught read failures flow through the shared API error handler
    match effects.get_admin_content().await {
        Ok(content) => route_response(
            200,
            AdminContentPolicyResponseBody::Content(content),
            status(),
            None,
        ),
        Err(_) => failure_response(status()),
    }
}

/// confirm and create one server-identified announcement
pub async fn handle_post_admin_announcement<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_post_admin_announcement_with_status(authorizer, user, body, effects, || wsf_status).await
}

/// confirm, create, then sample status for the final response.
pub async fn handle_post_admin_announcement_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    let confirmation = confirm_content_mutation_result(
        authorizer,
        user,
        ContentConfirmationSpec {
            action: AdminConfirmationAction::PublishAnnouncement,
            target: ContentTarget::Fixed("announcement:new"),
            strip_metadata: true,
        },
        body,
        &mut status,
        effects,
    )
    .await;
    let body = match confirmation {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_result(
        201,
        effects
            .create_announcement(body)
            .await
            .map(AdminContentPolicyResponseBody::Announcement),
        "Invalid announcement",
        status.take(),
    )
}

/// confirm and update one UUID-identified announcement
pub async fn handle_put_admin_announcement<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    id: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_put_admin_announcement_with_status(authorizer, user, id, body, effects, || wsf_status)
        .await
}

/// confirm, update, then sample status for the final response.
pub async fn handle_put_admin_announcement_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    id: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    let confirmation = confirm_content_mutation_result(
        authorizer,
        user,
        ContentConfirmationSpec {
            action: AdminConfirmationAction::PublishAnnouncement,
            target: ContentTarget::Announcement(id),
            strip_metadata: false,
        },
        body,
        &mut status,
        effects,
    )
    .await;
    let body = match confirmation {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_result(
        200,
        effects
            .save_announcement(id, body)
            .await
            .map(AdminContentPolicyResponseBody::Announcement),
        "Invalid announcement",
        status.take(),
    )
}

/// confirm and replace the maintenance banner
pub async fn handle_put_admin_maintenance<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_put_admin_maintenance_with_status(authorizer, user, body, effects, || wsf_status).await
}

/// confirm, replace maintenance, then sample final status.
pub async fn handle_put_admin_maintenance_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    let confirmation = confirm_content_mutation_result(
        authorizer,
        user,
        ContentConfirmationSpec {
            action: AdminConfirmationAction::SetMaintenanceBanner,
            target: ContentTarget::Fixed("site:maintenance"),
            strip_metadata: false,
        },
        body,
        &mut status,
        effects,
    )
    .await;
    let body = match confirmation {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_result(
        200,
        effects
            .set_maintenance(body)
            .await
            .map(AdminContentPolicyResponseBody::Maintenance),
        "Invalid maintenance banner",
        status.take(),
    )
}

/// confirm, strip metadata, and replace the combined site settings
pub async fn handle_put_admin_site_settings<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_put_admin_site_settings_with_status(authorizer, user, body, effects, || wsf_status).await
}

/// confirm, replace settings, then sample final status.
pub async fn handle_put_admin_site_settings_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    let confirmation = confirm_content_mutation_result(
        authorizer,
        user,
        ContentConfirmationSpec {
            action: AdminConfirmationAction::SaveSiteSettings,
            target: ContentTarget::Fixed("site:settings"),
            strip_metadata: true,
        },
        body,
        &mut status,
        effects,
    )
    .await;
    let body = match confirmation {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_result(
        200,
        effects
            .save_site_settings(body)
            .await
            .map(AdminContentPolicyResponseBody::SiteSettings),
        "Invalid site settings",
        status.take(),
    )
}

/// confirm and replace the crawler policy
pub async fn handle_put_admin_crawler_policy<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_put_admin_crawler_policy_with_status(authorizer, user, body, effects, || wsf_status)
        .await
}

/// confirm, replace crawler policy, then sample final status.
pub async fn handle_put_admin_crawler_policy_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    let confirmation = confirm_content_mutation_result(
        authorizer,
        user,
        ContentConfirmationSpec {
            action: AdminConfirmationAction::UpdateCrawlerPolicy,
            target: ContentTarget::Fixed("site:crawler-policy"),
            strip_metadata: false,
        },
        body,
        &mut status,
        effects,
    )
    .await;
    let body = match confirmation {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_result(
        200,
        effects
            .set_crawler_policy(body)
            .await
            .map(AdminContentPolicyResponseBody::CrawlerPolicy),
        "Invalid crawler policy",
        status.take(),
    )
}

/// confirm and replace leaderboard discovery controls
pub async fn handle_put_admin_leaderboard_discovery<E: AdminContentPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminContentPolicyHttpResponse {
    handle_put_admin_leaderboard_discovery_with_status(authorizer, user, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, replace discovery controls, then sample final status.
pub async fn handle_put_admin_leaderboard_discovery_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminContentPolicyHttpResponse
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    let confirmation = confirm_content_mutation_result(
        authorizer,
        user,
        ContentConfirmationSpec {
            action: AdminConfirmationAction::UpdateCrawlerPolicy,
            target: ContentTarget::Fixed("site:leaderboard-discovery"),
            strip_metadata: false,
        },
        body,
        &mut status,
        effects,
    )
    .await;
    let body = match confirmation {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_result(
        200,
        effects
            .set_leaderboard_discovery(body)
            .await
            .map(AdminContentPolicyResponseBody::LeaderboardDiscovery),
        "Invalid leaderboard discovery policy",
        status.take(),
    )
}

/// route-owned target source resolved by the shared guard after owner authorization
#[derive(Clone, Copy)]
enum ContentTarget<'route> {
    Fixed(&'static str),
    Announcement(&'route str),
}

impl ContentTarget<'_> {
    /// resolve one fixed target or exact versioned UUID target
    fn resolve(self) -> Option<String> {
        match self {
            Self::Fixed(target) => Some(target.into()),
            Self::Announcement(id) if is_uuid(id) => {
                let mut target = String::with_capacity("announcement:".len() + id.len());
                target.push_str("announcement:");
                target.push_str(id);
                Some(target)
            }
            Self::Announcement(_) => None,
        }
    }
}

/// fixed confirmation policy owned by one content route
#[derive(Clone, Copy)]
struct ContentConfirmationSpec<'route> {
    action: AdminConfirmationAction,
    target: ContentTarget<'route>,
    strip_metadata: bool,
}

/// authorize and verify one route-owned content target exactly once
async fn confirm_content_mutation_result<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    spec: ContentConfirmationSpec<'_>,
    body: AdminTypedConfirmationBody,
    status: &mut DeferredStatus<S>,
    effects: &E,
) -> Result<AdminContentObject, AdminContentPolicyHttpResponse>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let confirmation_effects = ContentConfirmationEffects {
        effects,
        target: spec.target,
    };
    // the shared confirmation guard performs the route's only owner check
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        spec.action,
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
                status.take(),
            ));
        }
    };
    let Some(expected_target) = spec.target.resolve() else {
        return Err(failure_response(status.take()));
    };
    // fail closed if trusted confirmation metadata crossed its route scope
    if verified.confirmation.action() != spec.action
        || verified.confirmation.target() != expected_target
    {
        return Err(failure_response(status.take()));
    }
    let mut body = verified.body;
    // only create-announcement and combined settings remove action and target
    if spec.strip_metadata {
        body.retain(|(key, _)| key != "action" && key != "target");
    }
    Ok(body)
}

/// admit the exact case-insensitive RFC 4122 version 1-5 and variant grammar
fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    // reject every noncanonical length and hyphen layout before byte classes
    if bytes.len() != 36 {
        return false;
    }
    // require the four fixed hyphen positions
    if !matches!(
        (bytes[8], bytes[13], bytes[18], bytes[23]),
        (b'-', b'-', b'-', b'-')
    ) {
        return false;
    }
    // validate every remaining byte as hexadecimal
    for (index, byte) in bytes.iter().copied().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            continue;
        }
        if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    matches!(bytes[14], b'1'..=b'5')
        && matches!(bytes[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
}

/// delegate owner identity while binding one route-owned content target
struct ContentConfirmationEffects<'effects, 'route, E> {
    effects: &'effects E,
    target: ContentTarget<'route>,
}

impl<E: AdminContentPolicyEffects> OwnerIdentityEffects for ContentConfirmationEffects<'_, '_, E> {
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

impl<E: AdminContentPolicyEffects> AdminConfirmationComparison
    for ContentConfirmationEffects<'_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminContentPolicyEffects> AdminTypedConfirmationEffects
    for ContentConfirmationEffects<'_, '_, E>
{
    type TargetError = Infallible;

    /// resolve the fixed or UUID target only after owner authorization
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(self.target.resolve())
    }
}

/// map one controller-caught mutation result to its exact status and fallback
fn mutation_result(
    success_status: u16,
    result: Result<AdminContentPolicyResponseBody, AdminContentMutationFailure>,
    fallback: &'static str,
    wsf_status: WsfStatus,
) -> AdminContentPolicyHttpResponse {
    match result {
        Ok(body) => route_response(success_status, body, wsf_status, None),
        Err(AdminContentMutationFailure::Validation(message)) => route_error_response(
            400,
            AdminContentPolicyErrorBody::Mutation(message),
            wsf_status,
        ),
        Err(AdminContentMutationFailure::NonError) => route_error_response(
            400,
            AdminContentPolicyErrorBody::Mutation(fallback.into()),
            wsf_status,
        ),
    }
}

/// translate the parent owner response without exposing identity details
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminContentPolicyHttpResponse {
    let body = match status {
        403 => AdminContentPolicyErrorBody::AdministratorAccessRequired,
        503 => AdminContentPolicyErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// translate shared confirmation errors without weakening their status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminContentPolicyHttpResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminContentPolicyErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminContentPolicyErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminContentPolicyErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// build one expected route or owner rejection
fn route_error_response(
    status: u16,
    body: AdminContentPolicyErrorBody,
    wsf_status: WsfStatus,
) -> AdminContentPolicyHttpResponse {
    route_response(
        status,
        AdminContentPolicyResponseBody::Error(body),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// hide uncaught read and confirmation failures behind the shared API handler
fn failure_response(wsf_status: WsfStatus) -> AdminContentPolicyHttpResponse {
    AdminContentPolicyHttpResponse {
        envelope: AdminContentPolicyApiEnvelope::ErrorHandler {
            body: AdminContentPolicyResponseBody::Error(AdminContentPolicyErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// build one ordinary owner content response
fn route_response(
    status: u16,
    body: AdminContentPolicyResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> AdminContentPolicyHttpResponse {
    AdminContentPolicyHttpResponse {
        envelope: AdminContentPolicyApiEnvelope::Route { body, wsf_status },
        metadata: metadata(status, x_robots_tag),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminContentPolicyResponseMetadata {
    AdminContentPolicyResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
