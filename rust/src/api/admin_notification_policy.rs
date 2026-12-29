//! owner-only notification dashboard, global policy, and inert preview routes

extern crate alloc;

use alloc::string::{String, ToString};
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

const NOTIFICATION_POLICY_TARGET: &str = "notification-policy:global";
const MAX_NOTIFICATION_TITLE_UTF16: usize = 120;
const MAX_NOTIFICATION_BODY_UTF16: usize = 500;
const MAX_NOTIFICATION_SUBJECT_UTF16: usize = 300;

/// exact persisted notification request result vocabulary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationRequestResult {
    Accepted,
    Unknown,
    Failed,
    Paused,
    Unavailable,
}

impl NotificationRequestResult {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Unknown => "unknown",
            Self::Failed => "failed",
            Self::Paused => "paused",
            Self::Unavailable => "unavailable",
        }
    }
}

/// exact bounded notification queue state
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationQueueState {
    Active,
    NotQueued,
}

impl NotificationQueueState {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::NotQueued => "not-queued",
        }
    }
}

/// global cross-process notification policy
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationPolicy {
    pub paused: bool,
}

/// bounded aggregate state for the sole current push channel
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationChannelDashboard {
    pub in_flight: f64,
    pub queue_state: NotificationQueueState,
    pub queued: f64,
    pub request_result: Option<NotificationRequestResult>,
}

/// exact current channel record
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationChannels {
    pub push: NotificationChannelDashboard,
}

/// current dashboard without messages, recipients, or delivery history
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationDashboard {
    pub channels: NotificationChannels,
    pub in_flight: f64,
    pub policy: NotificationPolicy,
    pub queue_state: NotificationQueueState,
    pub queued: f64,
    pub request_result: Option<NotificationRequestResult>,
}

/// exact policy mutation response
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationPolicyResponse {
    pub policy: NotificationPolicy,
}

/// allowed count-only notification preview modes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminNotificationPreviewMode {
    Broadcast,
    Targeted,
    Test,
}

impl AdminNotificationPreviewMode {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Broadcast => "broadcast",
            Self::Targeted => "targeted",
            Self::Test => "test",
        }
    }
}

/// trusted mode and subject passed to the count-only preview service
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationPreviewInput {
    pub mode: AdminNotificationPreviewMode,
    pub subject: Option<String>,
}

/// aggregate recipient count without recipient identities
#[derive(Clone, Debug, PartialEq)]
pub struct AdminNotificationPreview {
    pub recipient_count: f64,
}

/// owner identity plus dashboard, policy, and count-only preview ports
pub trait AdminNotificationPolicyEffects:
    OwnerIdentityEffects + AdminConfirmationComparison
{
    type ServiceError: Send;

    /// read only bounded aggregate notification state
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send;

    /// persist only the fixed route-owned pause state
    fn set_notifications_paused(
        &self,
        paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send;

    /// count eligible recipients without sending or queueing anything
    fn preview_notification(
        &self,
        input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send;
}

/// fixed owner, validation, confirmation, and shared-handler errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminNotificationPolicyErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidNotificationContent,
    InvalidTypedConfirmation,
}

impl AdminNotificationPolicyErrorBody {
    /// return the exact public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidNotificationContent => "Invalid notification content",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
        }
    }
}

/// dashboard, policy, preview, or one public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminNotificationPolicyResponseBody {
    Dashboard(NotificationDashboard),
    Error(AdminNotificationPolicyErrorBody),
    Policy(NotificationPolicyResponse),
    Preview(AdminNotificationPreview),
}

/// preserve ordinary route versus shared error-handler response ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdminNotificationPolicyApiEnvelope {
    Route {
        body: AdminNotificationPolicyResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminNotificationPolicyResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminNotificationPolicyResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral notification owner response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminNotificationPolicyHttpResponse {
    pub envelope: AdminNotificationPolicyApiEnvelope,
    pub metadata: AdminNotificationPolicyResponseMetadata,
}

/// retain one status sampler until the final policy response is known.
struct DeferredStatus<S> {
    source: Option<S>,
}

impl<S: FnOnce() -> WsfStatus> DeferredStatus<S> {
    /// create one unsampled final-status source.
    const fn new(source: S) -> Self {
        Self {
            source: Some(source),
        }
    }

    /// consume the status source exactly at response construction.
    fn take(&mut self) -> WsfStatus {
        self.source
            .take()
            .expect("notification status sampled twice")()
    }
}

/// authorize before reading the bounded dashboard
pub async fn handle_get_admin_notification_dashboard<E: AdminNotificationPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse {
    handle_get_admin_notification_dashboard_with_status(authorizer, user, effects, || wsf_status)
        .await
}

/// authorize, read the dashboard, then sample final status.
pub async fn handle_get_admin_notification_dashboard_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    // stop every private dashboard read before owner authorization succeeds
    if let Some(response) =
        authorize_notification_owner(authorizer, user, &mut status, effects).await
    {
        return response;
    }
    // private persistence failures remain behind the shared API error handler
    match effects.notification_dashboard().await {
        Ok(dashboard) => route_response(
            200,
            AdminNotificationPolicyResponseBody::Dashboard(dashboard),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// confirm the fixed global target then pause notifications once
pub async fn handle_post_admin_notifications_pause<E: AdminNotificationPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse {
    handle_post_admin_notifications_pause_with_status(authorizer, user, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, pause, then sample final status.
pub async fn handle_post_admin_notifications_pause_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    mutate_notification_policy(
        authorizer,
        user,
        AdminConfirmationAction::PauseNotifications,
        true,
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// confirm the fixed global target then resume notifications once
pub async fn handle_post_admin_notifications_resume<E: AdminNotificationPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse {
    handle_post_admin_notifications_resume_with_status(authorizer, user, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, resume, then sample final status.
pub async fn handle_post_admin_notifications_resume_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    mutate_notification_policy(
        authorizer,
        user,
        AdminConfirmationAction::ResumeNotifications,
        false,
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// authorize and preview a broadcast recipient count without a send path
pub async fn handle_post_admin_notification_broadcast_preview<E: AdminNotificationPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse {
    handle_post_admin_notification_broadcast_preview_with_status(
        authorizer,
        user,
        body,
        effects,
        || wsf_status,
    )
    .await
}

/// authorize, preview broadcast recipients, then sample final status.
pub async fn handle_post_admin_notification_broadcast_preview_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    preview_notification(
        authorizer,
        user,
        body,
        AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Broadcast,
            subject: None,
        },
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// authorize and preview a route-targeted recipient count without a send path
pub async fn handle_post_admin_notification_targeted_preview<E: AdminNotificationPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route_subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse {
    handle_post_admin_notification_targeted_preview_with_status(
        authorizer,
        user,
        route_subject,
        body,
        effects,
        || wsf_status,
    )
    .await
}

/// authorize, preview targeted recipients, then sample final status.
pub async fn handle_post_admin_notification_targeted_preview_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route_subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    // JavaScript supplies undefined rather than rejecting an overlong route subject
    let subject = (route_subject
        .encode_utf16()
        .take(MAX_NOTIFICATION_SUBJECT_UTF16 + 1)
        .count()
        <= MAX_NOTIFICATION_SUBJECT_UTF16)
        .then(|| route_subject.to_string());
    preview_notification(
        authorizer,
        user,
        body,
        AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Targeted,
            subject,
        },
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// authorize and preview the authenticated user's count without trusting body subject fields
pub async fn handle_post_admin_notification_test_preview<E: AdminNotificationPolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse {
    handle_post_admin_notification_test_preview_with_status(authorizer, user, body, effects, || {
        wsf_status
    })
    .await
}

/// authorize, preview the authenticated subject, then sample final status.
pub async fn handle_post_admin_notification_test_preview_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    preview_notification(
        authorizer,
        user,
        body,
        AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Test,
            subject: Some(user.subject().to_string()),
        },
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// verify one policy action and pass only its fixed boolean to persistence
async fn mutate_notification_policy<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    action: AdminConfirmationAction,
    paused: bool,
    body: AdminTypedConfirmationBody,
    mut status: DeferredStatus<S>,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let confirmation_effects = NotificationPolicyConfirmationEffects { effects };
    // the shared confirmation guard performs the route's only owner check
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        action,
        body,
        &confirmation_effects,
    )
    .await
    {
        AdminTypedConfirmationDecision::Continue(verified) => verified,
        AdminTypedConfirmationDecision::Respond(error) => {
            return confirmation_error_response(error.status, error.body, status.take());
        }
    };
    // retain only trusted fixed metadata and never forward request fields
    if verified.confirmation.action() != action
        || verified.confirmation.target() != NOTIFICATION_POLICY_TARGET
    {
        return failure_response(status.take());
    }
    // dropping the safe body prevents action, target, and arbitrary fields from reaching storage
    drop(verified);
    // preserve the service-returned policy rather than inventing a local state
    match effects.set_notifications_paused(paused).await {
        Ok(policy) => route_response(
            200,
            AdminNotificationPolicyResponseBody::Policy(NotificationPolicyResponse { policy }),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// authorize, validate content shape, and call only the count-only preview port
async fn preview_notification<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    input: AdminNotificationPreviewInput,
    mut status: DeferredStatus<S>,
    effects: &E,
) -> AdminNotificationPolicyHttpResponse
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    // preserve the parent owner middleware before request validation
    if let Some(response) =
        authorize_notification_owner(authorizer, user, &mut status, effects).await
    {
        return response;
    }
    // validate title and body even though content never crosses the preview boundary
    if !is_notification_content(body) {
        return route_error_response(
            400,
            AdminNotificationPolicyErrorBody::InvalidNotificationContent,
            status.take(),
        );
    }
    // preview failures expose no recipient or persistence detail
    match effects.preview_notification(input).await {
        Ok(preview) => route_response(
            200,
            AdminNotificationPolicyResponseBody::Preview(preview),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// validate the exact title/body field scope used by every Node preview route
fn is_notification_content(body: AdminTypedConfirmationBody) -> bool {
    let AdminTypedConfirmationBody::Object(entries) = body else {
        return false;
    };
    let mut title = None;
    let mut content = None;
    // ignore unrelated object fields while rejecting impossible adapter duplicates
    for (key, value) in &entries {
        let field = match key.as_str() {
            "title" => &mut title,
            "body" => &mut content,
            _ => continue,
        };
        let AdminConfirmationJsonValue::String(value) = value else {
            return false;
        };
        // parsed JavaScript objects expose one effective value for each key
        if field.replace(value.as_str()).is_some() {
            return false;
        }
    }
    let (Some(title), Some(content)) = (title, content) else {
        return false;
    };
    !javascript_trim(title).is_empty()
        && title
            .encode_utf16()
            .take(MAX_NOTIFICATION_TITLE_UTF16 + 1)
            .count()
            <= MAX_NOTIFICATION_TITLE_UTF16
        && !javascript_trim(content).is_empty()
        && content
            .encode_utf16()
            .take(MAX_NOTIFICATION_BODY_UTF16 + 1)
            .count()
            <= MAX_NOTIFICATION_BODY_UTF16
}

/// trim with the exact ECMAScript whitespace set used by JavaScript
fn javascript_trim(value: &str) -> &str {
    value.trim_matches(is_javascript_space)
}

/// match the fixed ECMAScript whitespace and line-terminator set
fn is_javascript_space(value: char) -> bool {
    matches!(
        value,
        '\u{9}'..='\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// delegate owner identity while binding the sole global policy target
struct NotificationPolicyConfirmationEffects<'effects, E> {
    effects: &'effects E,
}

impl<E: AdminNotificationPolicyEffects> OwnerIdentityEffects
    for NotificationPolicyConfirmationEffects<'_, E>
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

impl<E: AdminNotificationPolicyEffects> AdminConfirmationComparison
    for NotificationPolicyConfirmationEffects<'_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminNotificationPolicyEffects> AdminTypedConfirmationEffects
    for NotificationPolicyConfirmationEffects<'_, E>
{
    type TargetError = Infallible;

    /// return the fixed route-owned global notification policy target
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some(NOTIFICATION_POLICY_TARGET.to_string()))
    }
}

/// authorize one dashboard or preview route
async fn authorize_notification_owner<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: &mut DeferredStatus<S>,
    effects: &E,
) -> Option<AdminNotificationPolicyHttpResponse>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await
    else {
        return None;
    };
    let body = match error.status {
        403 => AdminNotificationPolicyErrorBody::AdministratorAccessRequired,
        503 => AdminNotificationPolicyErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return Some(failure_response(status.take())),
    };
    Some(route_error_response(error.status, body, status.take()))
}

/// translate shared confirmation errors without weakening their status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminNotificationPolicyHttpResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminNotificationPolicyErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminNotificationPolicyErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminNotificationPolicyErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// build one expected route or owner rejection
fn route_error_response(
    status: u16,
    body: AdminNotificationPolicyErrorBody,
    wsf_status: WsfStatus,
) -> AdminNotificationPolicyHttpResponse {
    route_response(
        status,
        AdminNotificationPolicyResponseBody::Error(body),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// hide dashboard, policy, and preview failures behind the shared API handler
fn failure_response(wsf_status: WsfStatus) -> AdminNotificationPolicyHttpResponse {
    AdminNotificationPolicyHttpResponse {
        envelope: AdminNotificationPolicyApiEnvelope::ErrorHandler {
            body: AdminNotificationPolicyResponseBody::Error(
                AdminNotificationPolicyErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// build one ordinary owner notification response
fn route_response(
    status: u16,
    body: AdminNotificationPolicyResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> AdminNotificationPolicyHttpResponse {
    AdminNotificationPolicyHttpResponse {
        envelope: AdminNotificationPolicyApiEnvelope::Route { body, wsf_status },
        metadata: metadata(status, x_robots_tag),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminNotificationPolicyResponseMetadata {
    AdminNotificationPolicyResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
