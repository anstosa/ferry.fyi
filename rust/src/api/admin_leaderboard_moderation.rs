//! owner-only leaderboard moderation route policy with inert typed effects

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{convert::Infallible, future::Future};

use super::admin_operations_route::{AdminOperationName, AdminOperationRunResult};
use crate::contract::WsfStatus;
use crate::http::admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminTypedConfirmationBody,
    AdminTypedConfirmationDecision, AdminTypedConfirmationEffects, AdminTypedConfirmationErrorBody,
    require_admin_typed_confirmation,
};
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

#[path = "../../spikes/js_string_number.rs"]
mod js_string_number;

/// raw Express query value admitted by the pagination parser
#[derive(Clone, Debug, PartialEq)]
pub enum AdminLeaderboardQueryValue {
    Missing,
    String(String),
    Strings(Vec<String>),
    Other,
}

/// raw limit and offset query values
#[derive(Clone, Debug, PartialEq)]
pub struct AdminLeaderboardSubjectQuery {
    pub limit: AdminLeaderboardQueryValue,
    pub offset: AdminLeaderboardQueryValue,
}

/// exact service pagination request after the controller parser
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdminLeaderboardSubjectRequest<'request> {
    pub limit: Option<f64>,
    pub offset: Option<f64>,
    pub subject: &'request str,
}

/// current leaderboard entity discriminator
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardEntityKind {
    Terminal,
    Vessel,
}

impl AdminLeaderboardEntityKind {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Vessel => "vessel",
        }
    }
}

/// minimized retained check-in projection
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardCheckin {
    pub entity_id: String,
    pub id: String,
    pub kind: AdminLeaderboardEntityKind,
    pub occurred_at: String,
    pub sailing_id: Option<String>,
}

/// minimized profile fields exposed to owner support
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardProfile {
    pub display_name: String,
    pub notifications_enabled: bool,
    pub opted_out: bool,
    pub use_full_name: bool,
    pub verbose_notifications_enabled: bool,
}

/// current terminal eligibility state without location evidence
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardTerminalPresence {
    pub exited_at: Option<String>,
    pub last_credited_at: Option<String>,
    pub terminal_id: String,
}

/// exact subject support response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminLeaderboardSubjectState {
    pub checkins: Vec<AdminLeaderboardCheckin>,
    pub checkins_total: f64,
    pub profile: Option<AdminLeaderboardProfile>,
    pub terminal_presence: Vec<AdminLeaderboardTerminalPresence>,
}

/// bounded leaderboard aggregate metrics
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdminLeaderboardMetrics {
    pub opted_out_profiles: f64,
    pub participants: f64,
    pub terminal_checkins: f64,
    pub vessel_checkins: f64,
}

/// repeat-safe check-in deletion result
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardDeleteResult {
    pub deleted: bool,
    pub id: String,
}

/// shared hide and opt-out result
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardHiddenResult {
    pub hidden: bool,
    pub subject: String,
}

/// derived input deletion result
#[derive(Clone, Debug, PartialEq)]
pub struct AdminLeaderboardResetResult {
    pub deleted_checkins: f64,
    pub subject: String,
}

/// owner identity plus typed moderation and operation ports
pub trait AdminLeaderboardModerationEffects:
    OwnerIdentityEffects + AdminConfirmationComparison
{
    type ServiceError: Send;

    /// read bounded current aggregate metrics
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send;

    /// read one exact subject's bounded support state
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect;

    /// delete one exact route-owned check-in identifier
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect;

    /// set the exact subject's public exclusion state
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        subject: &'effect str,
        hidden: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect;

    /// delete one exact subject's derived score inputs
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect;

    /// reproduce the source registry membership check for the fixed rebuild name
    fn is_admin_operation_name(&self, operation: AdminOperationName) -> bool;

    /// request the fixed rebuild through the existing operation boundary
    fn run_admin_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send;
}

/// fixed owner, validation, confirmation, and operation errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminLeaderboardModerationErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidPagination,
    InvalidSubject,
    InvalidTypedConfirmation,
    UnknownAdminOperation,
}

impl AdminLeaderboardModerationErrorBody {
    /// return the exact public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidPagination => "Invalid pagination",
            Self::InvalidSubject => "Invalid subject",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
            Self::UnknownAdminOperation => "Unknown admin operation",
        }
    }
}

/// exact moderation response bodies
#[derive(Clone, Debug, PartialEq)]
pub enum AdminLeaderboardModerationResponseBody {
    Delete(AdminLeaderboardDeleteResult),
    Error(AdminLeaderboardModerationErrorBody),
    Hidden(AdminLeaderboardHiddenResult),
    Metrics(AdminLeaderboardMetrics),
    Operation(Box<AdminOperationRunResult>),
    Reset(AdminLeaderboardResetResult),
    Subject(Box<AdminLeaderboardSubjectState>),
}

/// preserve ordinary route and shared error-handler ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdminLeaderboardModerationApiEnvelope {
    Route {
        body: AdminLeaderboardModerationResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminLeaderboardModerationResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminLeaderboardModerationResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral owner leaderboard response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminLeaderboardModerationResponse {
    pub envelope: AdminLeaderboardModerationApiEnvelope,
    pub metadata: AdminLeaderboardModerationResponseMetadata,
}

/// retain the final status source until one response is constructed.
struct DeferredStatus<S> {
    source: Option<S>,
}

impl<S: FnOnce() -> WsfStatus> DeferredStatus<S> {
    /// retain one final status source.
    const fn new(source: S) -> Self {
        Self {
            source: Some(source),
        }
    }

    /// consume the status source exactly at response construction.
    fn take(&mut self) -> WsfStatus {
        self.source
            .take()
            .expect("leaderboard moderation status sampled twice")()
    }
}

/// authorize before reading current leaderboard metrics
pub async fn handle_get_admin_leaderboard_metrics<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_get_admin_leaderboard_metrics_with_status(authorizer, user, effects, || wsf_status).await
}

/// authorize, read metrics, then sample final status.
pub async fn handle_get_admin_leaderboard_metrics_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    // stop every read before the owner boundary
    if let Some(response) = authorize_moderation_owner(authorizer, user, &mut status, effects).await
    {
        return response;
    }
    // hide private database failures behind the shared handler
    match effects.leaderboard_metrics().await {
        Ok(metrics) => route_response(
            200,
            AdminLeaderboardModerationResponseBody::Metrics(metrics),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// authorize, preserve pagination quirks, and read one exact subject
pub async fn handle_get_admin_leaderboard_subject<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    query: &AdminLeaderboardSubjectQuery,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_get_admin_leaderboard_subject_with_status(
        authorizer,
        user,
        subject,
        query,
        effects,
        || wsf_status,
    )
    .await
}

/// authorize, validate, read one subject, then sample final status.
pub async fn handle_get_admin_leaderboard_subject_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    query: &AdminLeaderboardSubjectQuery,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    // stop validation and storage before owner authorization succeeds
    if let Some(response) = authorize_moderation_owner(authorizer, user, &mut status, effects).await
    {
        return response;
    }
    // measure Express strings using JavaScript UTF-16 length
    if !valid_subject(subject) {
        return route_error_response(
            400,
            AdminLeaderboardModerationErrorBody::InvalidSubject,
            status.take(),
        );
    }
    let limit = parse_page(&query.limit);
    let offset = parse_page(&query.offset);
    // invalid limits are ignored except digit values outside the route range
    if limit.is_some_and(|limit| !(1.0..=100.0).contains(&limit))
        || (offset.is_none() && !matches!(query.offset, AdminLeaderboardQueryValue::Missing))
    {
        return route_error_response(
            400,
            AdminLeaderboardModerationErrorBody::InvalidPagination,
            status.take(),
        );
    }
    let request = AdminLeaderboardSubjectRequest {
        limit,
        offset,
        subject,
    };
    // forward only parsed route values to the support service
    match effects.leaderboard_subject_state(request).await {
        Ok(state) => route_response(
            200,
            AdminLeaderboardModerationResponseBody::Subject(Box::new(state)),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// confirm and delete one exact check-in identifier
pub async fn handle_delete_admin_leaderboard_checkin<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    id: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_delete_admin_leaderboard_checkin_with_status(authorizer, user, id, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, delete one check-in, then sample final status.
pub async fn handle_delete_admin_leaderboard_checkin_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    id: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    // bind the destructive action only to the route identifier
    if let Err(response) = confirm_moderation_mutation(
        authorizer,
        user,
        AdminConfirmationAction::DeleteCheckin,
        ModerationTarget::Checkin(id),
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    // never pass confirmation fields to the deletion service
    match effects.delete_leaderboard_checkin(id).await {
        Ok(result) => route_response(
            200,
            AdminLeaderboardModerationResponseBody::Delete(result),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// confirm and hide one exact leaderboard subject
pub async fn handle_post_admin_leaderboard_hide<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_post_admin_leaderboard_hide_with_status(authorizer, user, subject, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, hide one subject, then sample final status.
pub async fn handle_post_admin_leaderboard_hide_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    handle_hidden_mutation(
        authorizer,
        user,
        subject,
        AdminConfirmationAction::HideLeaderboardProfile,
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// confirm and opt out one exact leaderboard subject
pub async fn handle_post_admin_leaderboard_opt_out<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_post_admin_leaderboard_opt_out_with_status(
        authorizer,
        user,
        subject,
        body,
        effects,
        || wsf_status,
    )
    .await
}

/// confirm, opt out one subject, then sample final status.
pub async fn handle_post_admin_leaderboard_opt_out_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    handle_hidden_mutation(
        authorizer,
        user,
        subject,
        AdminConfirmationAction::OptOutUser,
        body,
        DeferredStatus::new(status),
        effects,
    )
    .await
}

/// confirm and reset one exact leaderboard subject
pub async fn handle_post_admin_leaderboard_reset<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_post_admin_leaderboard_reset_with_status(
        authorizer,
        user,
        subject,
        body,
        effects,
        || wsf_status,
    )
    .await
}

/// confirm, reset one subject, then sample final status.
pub async fn handle_post_admin_leaderboard_reset_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    // invalid subjects resolve to no trusted target inside the shared guard
    if let Err(response) = confirm_moderation_mutation(
        authorizer,
        user,
        AdminConfirmationAction::ResetLeaderboardProfile,
        ModerationTarget::User(subject),
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    // pass only the route subject to the reset service
    match effects.reset_leaderboard_profile(subject).await {
        Ok(result) => route_response(
            200,
            AdminLeaderboardModerationResponseBody::Reset(result),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// confirm and request the fixed leaderboard rebuild operation
pub async fn handle_post_admin_leaderboard_rebuild<E: AdminLeaderboardModerationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminLeaderboardModerationResponse {
    handle_post_admin_leaderboard_rebuild_with_status(authorizer, user, body, effects, || {
        wsf_status
    })
    .await
}

/// confirm, request the existing rebuild operation, then sample final status.
pub async fn handle_post_admin_leaderboard_rebuild_with_status<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    let mut status = DeferredStatus::new(status);
    // the route owns both the action and the fixed operation target
    if let Err(response) = confirm_moderation_mutation(
        authorizer,
        user,
        AdminConfirmationAction::RunOperation,
        ModerationTarget::Rebuild,
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    let operation = AdminOperationName::LeaderboardRebuild;
    // preserve the source's post-confirmation registry membership check
    if !effects.is_admin_operation_name(operation) {
        return route_error_response(
            404,
            AdminLeaderboardModerationErrorBody::UnknownAdminOperation,
            status.take(),
        );
    }
    // preserve the 200 started and 409 active-lease distinction
    match effects.run_admin_operation(operation).await {
        Ok(result) => {
            let response_status = if result.started { 200 } else { 409 };
            route_response(
                response_status,
                AdminLeaderboardModerationResponseBody::Operation(Box::new(result)),
                status.take(),
                (response_status != 200).then_some("noindex, noarchive"),
            )
        }
        Err(_) => failure_response(status.take()),
    }
}

/// share the identical hide and opt-out service call behind distinct actions
async fn handle_hidden_mutation<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    action: AdminConfirmationAction,
    body: AdminTypedConfirmationBody,
    mut status: DeferredStatus<S>,
    effects: &E,
) -> AdminLeaderboardModerationResponse
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    // reject any invalid subject through the confirmation target boundary
    if let Err(response) = confirm_moderation_mutation(
        authorizer,
        user,
        action,
        ModerationTarget::User(subject),
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    // both source routes persist the exact same true opt-out state
    match effects.set_leaderboard_profile_hidden(subject, true).await {
        Ok(result) => route_response(
            200,
            AdminLeaderboardModerationResponseBody::Hidden(result),
            status.take(),
            None,
        ),
        Err(_) => failure_response(status.take()),
    }
}

/// route-owned target source resolved only inside the shared guard
#[derive(Clone, Copy)]
enum ModerationTarget<'route> {
    Checkin(&'route str),
    Rebuild,
    User(&'route str),
}

impl ModerationTarget<'_> {
    /// resolve the exact current route target
    fn resolve(self) -> Option<String> {
        match self {
            Self::Checkin(id) => Some(prefixed_target("checkin:", id)),
            Self::Rebuild => Some("operation:leaderboard-rebuild".into()),
            Self::User(subject) if valid_subject(subject) => {
                Some(prefixed_target("user:", subject))
            }
            Self::User(_) => None,
        }
    }
}

/// build a route target without inspecting client confirmation metadata
fn prefixed_target(prefix: &str, value: &str) -> String {
    let mut target = String::with_capacity(prefix.len() + value.len());
    target.push_str(prefix);
    target.push_str(value);
    target
}

/// authorize and verify one route-owned target exactly once
async fn confirm_moderation_mutation<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    action: AdminConfirmationAction,
    target: ModerationTarget<'_>,
    body: AdminTypedConfirmationBody,
    status: &mut DeferredStatus<S>,
    effects: &E,
) -> Result<(), AdminLeaderboardModerationResponse>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    let confirmation_effects = LeaderboardConfirmationEffects { effects, target };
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
            return Err(confirmation_error_response(
                error.status,
                error.body,
                status.take(),
            ));
        }
    };
    let Some(expected_target) = target.resolve() else {
        return Err(failure_response(status.take()));
    };
    // fail closed if trusted metadata escaped its route scope
    if verified.confirmation.action() != action || verified.confirmation.target() != expected_target
    {
        return Err(failure_response(status.take()));
    }
    // discard the phrase-free body and metadata before every service effect
    drop(verified);
    Ok(())
}

/// delegate owner identity while binding one moderation target
struct LeaderboardConfirmationEffects<'effects, 'route, E> {
    effects: &'effects E,
    target: ModerationTarget<'route>,
}

impl<E: AdminLeaderboardModerationEffects> OwnerIdentityEffects
    for LeaderboardConfirmationEffects<'_, '_, E>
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

impl<E: AdminLeaderboardModerationEffects> AdminConfirmationComparison
    for LeaderboardConfirmationEffects<'_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminLeaderboardModerationEffects> AdminTypedConfirmationEffects
    for LeaderboardConfirmationEffects<'_, '_, E>
{
    type TargetError = Infallible;

    /// resolve only the route-owned target after owner authorization
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(self.target.resolve())
    }
}

/// validate the source's nonempty 255-code-unit subject range
fn valid_subject(subject: &str) -> bool {
    let length = subject.encode_utf16().take(256).count();
    length > 0 && length <= 255
}

/// reproduce the source digit regex and JavaScript Number conversion
fn parse_page(value: &AdminLeaderboardQueryValue) -> Option<f64> {
    let AdminLeaderboardQueryValue::String(value) = value else {
        return None;
    };
    // the regular expression requires one or more ASCII decimal digits
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    js_string_number::coerce(value, value.len()).ok()
}

/// authorize one owner read and translate only fixed public failures
async fn authorize_moderation_owner<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: &mut DeferredStatus<S>,
    effects: &E,
) -> Option<AdminLeaderboardModerationResponse>
where
    E: AdminLeaderboardModerationEffects,
    S: FnOnce() -> WsfStatus,
{
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => None,
        OwnerRouteDecision::Respond(error) => {
            Some(owner_error_response(error.status, status.take()))
        }
    }
}

/// translate the parent owner response without identity details
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminLeaderboardModerationResponse {
    let body = match status {
        403 => AdminLeaderboardModerationErrorBody::AdministratorAccessRequired,
        503 => AdminLeaderboardModerationErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// translate shared confirmation failures without weakening status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminLeaderboardModerationResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminLeaderboardModerationErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminLeaderboardModerationErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminLeaderboardModerationErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// build one expected route or owner rejection
fn route_error_response(
    status: u16,
    body: AdminLeaderboardModerationErrorBody,
    wsf_status: WsfStatus,
) -> AdminLeaderboardModerationResponse {
    route_response(
        status,
        AdminLeaderboardModerationResponseBody::Error(body),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// hide private service failures behind the shared API handler
fn failure_response(wsf_status: WsfStatus) -> AdminLeaderboardModerationResponse {
    AdminLeaderboardModerationResponse {
        envelope: AdminLeaderboardModerationApiEnvelope::ErrorHandler {
            body: AdminLeaderboardModerationResponseBody::Error(
                AdminLeaderboardModerationErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// build one ordinary owner leaderboard response
fn route_response(
    status: u16,
    body: AdminLeaderboardModerationResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> AdminLeaderboardModerationResponse {
    AdminLeaderboardModerationResponse {
        envelope: AdminLeaderboardModerationApiEnvelope::Route { body, wsf_status },
        metadata: metadata(status, x_robots_tag),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminLeaderboardModerationResponseMetadata {
    AdminLeaderboardModerationResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
