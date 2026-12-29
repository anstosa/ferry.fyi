//! confirmed owner notification send requests ending at one typed final-service port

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
use crate::http::application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};

const MAX_NOTIFICATION_TITLE_UTF16: usize = 120;
const MAX_NOTIFICATION_BODY_UTF16: usize = 500;
const MAX_NOTIFICATION_SUBJECT_UTF16: usize = 300;

/// exact administrator notification send modes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminNotificationSendMode {
    Broadcast,
    Targeted,
    Test,
}

impl AdminNotificationSendMode {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Broadcast => "broadcast",
            Self::Targeted => "targeted",
            Self::Test => "test",
        }
    }
}

/// sanitized input accepted by the final notification service boundary
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminNotificationSendInput {
    pub body: String,
    pub mode: AdminNotificationSendMode,
    pub subject: Option<String>,
    pub title: String,
}

/// exact aggregate submission result without delivery claims
#[derive(Clone, Debug, PartialEq)]
pub struct AdminNotificationSendResult {
    pub accepted_count: f64,
    pub delivery: AdminNotificationDelivery,
    pub not_submitted_count: f64,
    pub unknown_count: f64,
    pub recipient_count: f64,
}

/// exact non-delivery result marker
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminNotificationDelivery {
    NotConfirmed,
}

impl AdminNotificationDelivery {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotConfirmed => "not-confirmed",
        }
    }
}

/// owner identity and the sole final notification service port
pub trait AdminNotificationSendEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type SendError: Send;

    /// submit sanitized input through the policy-aware notification service or queue
    fn send_admin_notification(
        &self,
        input: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send;
}

/// fixed owner, confirmation, validation, and shared-handler errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminNotificationSendErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidNotificationContent,
    InvalidTypedConfirmation,
}

impl AdminNotificationSendErrorBody {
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

/// exact aggregate result or public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminNotificationSendResponseBody {
    Error(AdminNotificationSendErrorBody),
    Result(AdminNotificationSendResult),
}

/// preserve ordinary route versus shared error-handler response ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdminNotificationSendApiEnvelope {
    Route {
        body: AdminNotificationSendResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminNotificationSendResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminNotificationSendResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral notification send response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminNotificationSendHttpResponse {
    pub envelope: AdminNotificationSendApiEnvelope,
    pub metadata: AdminNotificationSendResponseMetadata,
}

/// retain one status sampler until the final send response is known.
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
            .expect("notification send status sampled twice")()
    }
}

/// confirm and submit one broadcast notification
pub async fn handle_post_admin_notification_broadcast_send<E: AdminNotificationSendEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationSendHttpResponse {
    handle_post_admin_notification_broadcast_send_with_status(
        authorizer,
        user,
        body,
        effects,
        || wsf_status,
    )
    .await
}

/// confirm, submit broadcast work, then sample final status.
pub async fn handle_post_admin_notification_broadcast_send_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationSendHttpResponse
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    send_notification(
        authorizer,
        user,
        SendRoute {
            action: AdminConfirmationAction::SendBroadcastNotification,
            mode: AdminNotificationSendMode::Broadcast,
            subject: SubjectSource::None,
            target_kind: "broadcast",
        },
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// confirm and submit one route-subject-targeted notification
pub async fn handle_post_admin_notification_targeted_send<E: AdminNotificationSendEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route_subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationSendHttpResponse {
    handle_post_admin_notification_targeted_send_with_status(
        authorizer,
        user,
        route_subject,
        body,
        effects,
        || wsf_status,
    )
    .await
}

/// confirm, submit targeted work, then sample final status.
pub async fn handle_post_admin_notification_targeted_send_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route_subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationSendHttpResponse
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    send_notification(
        authorizer,
        user,
        SendRoute {
            action: AdminConfirmationAction::SendTargetedNotification,
            mode: AdminNotificationSendMode::Targeted,
            subject: SubjectSource::Route(route_subject),
            target_kind: "targeted",
        },
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// confirm and submit one self-test notification for the authenticated subject
pub async fn handle_post_admin_notification_test_send<E: AdminNotificationSendEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminNotificationSendHttpResponse {
    handle_post_admin_notification_test_send_with_status(authorizer, user, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, submit self-test work, then sample final status.
pub async fn handle_post_admin_notification_test_send_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminNotificationSendHttpResponse
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    send_notification(
        authorizer,
        user,
        SendRoute {
            action: AdminConfirmationAction::SendTestNotification,
            mode: AdminNotificationSendMode::Test,
            subject: SubjectSource::Authenticated(user.subject()),
            target_kind: "test",
        },
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// trusted subject source owned by the selected route
#[derive(Clone, Copy)]
enum SubjectSource<'request> {
    None,
    Route(&'request str),
    Authenticated(&'request str),
}

impl SubjectSource<'_> {
    /// resolve the exact source semantics used by target and send input
    fn resolve(self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Route(subject) => {
                // the current route maps overlong subjects to undefined
                (subject
                    .encode_utf16()
                    .take(MAX_NOTIFICATION_SUBJECT_UTF16 + 1)
                    .count()
                    <= MAX_NOTIFICATION_SUBJECT_UTF16)
                    .then(|| subject.to_string())
            }
            Self::Authenticated(subject) => Some(subject.to_string()),
        }
    }
}

/// fixed action, mode, target kind, and trusted subject for one route
#[derive(Clone, Copy)]
struct SendRoute<'request> {
    action: AdminConfirmationAction,
    mode: AdminNotificationSendMode,
    subject: SubjectSource<'request>,
    target_kind: &'static str,
}

impl SendRoute<'_> {
    /// derive the trusted target and effective subject without reading the body
    fn target_and_subject(self) -> Option<(String, Option<String>)> {
        let subject = self.subject.resolve();
        // broadcast has no subject suffix and always uses its fixed target
        if self.mode == AdminNotificationSendMode::Broadcast {
            return Some(("notification:broadcast".into(), None));
        }
        let subject = subject.filter(|value| !value.is_empty())?;
        let mut target =
            String::with_capacity("notification::".len() + self.target_kind.len() + subject.len());
        target.push_str("notification:");
        target.push_str(self.target_kind);
        target.push(':');
        target.push_str(&subject);
        Some((target, Some(subject)))
    }
}

/// authorize, confirm, validate content, then call the final service once
async fn send_notification<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route: SendRoute<'_>,
    body: AdminTypedConfirmationBody,
    mut status: DeferredStatus<S>,
    effects: &E,
) -> AdminNotificationSendHttpResponse
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    let confirmation_effects = NotificationSendConfirmationEffects { effects, route };
    // the shared confirmation guard performs the route's only owner check
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        route.action,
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
    let Some((expected_target, subject)) = route.target_and_subject() else {
        return failure_response(status.take());
    };
    // fail closed if trusted metadata crossed route scope
    if verified.confirmation.action() != route.action
        || verified.confirmation.target() != expected_target
    {
        return failure_response(status.take());
    }
    // content validation occurs after confirmation exactly like the controller chain
    let Some((title, body)) = notification_content(verified.body) else {
        return route_error_response(
            400,
            AdminNotificationSendErrorBody::InvalidNotificationContent,
            status.take(),
        );
    };
    let input = AdminNotificationSendInput {
        body,
        mode: route.mode,
        subject,
        title,
    };
    // the final typed service port receives no phrase or caller metadata
    match effects.send_admin_notification(input).await {
        Ok(result) => route_response(
            200,
            AdminNotificationSendResponseBody::Result(result),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// parse and trim exactly the two content fields used by the send service
fn notification_content(
    body: alloc::vec::Vec<(String, AdminConfirmationJsonValue)>,
) -> Option<(String, String)> {
    let mut title = None;
    let mut content = None;
    // ignore action, target, and unrelated fields without forwarding them
    for (key, value) in body {
        let field = match key.as_str() {
            "title" => &mut title,
            "body" => &mut content,
            _ => continue,
        };
        let AdminConfirmationJsonValue::String(value) = value else {
            return None;
        };
        // parsed JavaScript objects expose one effective value for each key
        if field.replace(value).is_some() {
            return None;
        }
    }
    let (Some(title), Some(content)) = (title, content) else {
        return None;
    };
    // JavaScript validates raw UTF-16 lengths before trimming
    if title
        .encode_utf16()
        .take(MAX_NOTIFICATION_TITLE_UTF16 + 1)
        .count()
        > MAX_NOTIFICATION_TITLE_UTF16
        || content
            .encode_utf16()
            .take(MAX_NOTIFICATION_BODY_UTF16 + 1)
            .count()
            > MAX_NOTIFICATION_BODY_UTF16
    {
        return None;
    }
    let title = javascript_trim(&title);
    let content = javascript_trim(&content);
    // both trimmed fields must remain nonempty
    if title.is_empty() || content.is_empty() {
        return None;
    }
    Some((title.into(), content.into()))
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

/// delegate owner identity while binding one trusted notification target
struct NotificationSendConfirmationEffects<'effects, 'route, E> {
    effects: &'effects E,
    route: SendRoute<'route>,
}

impl<E: AdminNotificationSendEffects> OwnerIdentityEffects
    for NotificationSendConfirmationEffects<'_, '_, E>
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

impl<E: AdminNotificationSendEffects> AdminConfirmationComparison
    for NotificationSendConfirmationEffects<'_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminNotificationSendEffects> AdminTypedConfirmationEffects
    for NotificationSendConfirmationEffects<'_, '_, E>
{
    type TargetError = Infallible;

    /// derive the target only from route or authenticated subject state
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(self.route.target_and_subject().map(|(target, _)| target))
    }
}

/// translate shared confirmation errors without weakening their status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminNotificationSendHttpResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminNotificationSendErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminNotificationSendErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminNotificationSendErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// build one expected route or owner rejection
fn route_error_response(
    status: u16,
    body: AdminNotificationSendErrorBody,
    wsf_status: WsfStatus,
) -> AdminNotificationSendHttpResponse {
    route_response(
        status,
        AdminNotificationSendResponseBody::Error(body),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// hide final-service and internal confirmation failures behind the shared handler
fn failure_response(wsf_status: WsfStatus) -> AdminNotificationSendHttpResponse {
    AdminNotificationSendHttpResponse {
        envelope: AdminNotificationSendApiEnvelope::ErrorHandler {
            body: AdminNotificationSendResponseBody::Error(
                AdminNotificationSendErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// build one ordinary notification send response
fn route_response(
    status: u16,
    body: AdminNotificationSendResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> AdminNotificationSendHttpResponse {
    AdminNotificationSendHttpResponse {
        envelope: AdminNotificationSendApiEnvelope::Route { body, wsf_status },
        metadata: metadata(status, x_robots_tag),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminNotificationSendResponseMetadata {
    AdminNotificationSendResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
