//! owner-only ad campaign, report, and report-share HTTP policy

extern crate alloc;

use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::{convert::Infallible, future::Future};
use std::sync::Mutex;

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

pub use crate::contract::generated_ads::{
    AdCampaign, AdCampaignReport, AdReportShareCreated, AdReportShareSummary,
};

const MAX_PLACEMENT_KEY_UTF16: usize = 300;

/// ordered post-confirmation schedule body passed to the campaign service
pub type AdminAdCampaignObject = Vec<(String, AdminConfirmationJsonValue)>;

/// exact query shape used by the campaign list route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignPlacementFilter<'request> {
    String(&'request str),
    MissingOrOther,
}

/// controller-caught Error.message versus non-Error mutation failures
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignMutationFailure {
    ErrorMessage(String),
    NonError,
}

/// owner identity plus inert campaign, report, and share service ports
pub trait AdminAdCampaignRoutesEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type ReadError: Send;

    /// validate one placement through the canonical shared placement parser
    fn is_canonical_placement_key(&self, placement_key: &str) -> bool;

    /// list campaigns with the controller's optional string-only filter
    fn list_ad_campaigns<'effect>(
        &'effect self,
        placement_key: Option<&'effect str>,
    ) -> impl Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect;

    /// schedule one campaign from the phrase-free ordered body
    fn schedule_ad_campaign(
        &self,
        body: AdminAdCampaignObject,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send;

    /// end one route-identified campaign
    fn end_ad_campaign<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send + 'effect;

    /// read one campaign aggregate report
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect;

    /// serialize one already-read report through the canonical report service
    fn campaign_report_csv(&self, report: &AdCampaignReport) -> String;

    /// list share summaries for one route-identified campaign
    fn list_ad_report_shares<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>> + Send + 'effect;

    /// create one private report share for a confirmed campaign
    fn create_ad_report_share<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect;

    /// revoke one confirmed report share
    fn revoke_ad_report_share<'effect>(
        &'effect self,
        share_id: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareSummary, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect;
}

/// fixed owner, confirmation, forwarded, or caught mutation errors
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignRoutesErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
    Mutation(String),
}

impl AdminAdCampaignRoutesErrorBody {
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

/// every JSON response body emitted by the covered routes
#[derive(Clone, Debug, PartialEq)]
pub enum AdminAdCampaignRoutesResponseBody {
    Campaign(AdCampaign),
    Campaigns(Vec<AdCampaign>),
    CreatedShare(AdReportShareCreated),
    Error(AdminAdCampaignRoutesErrorBody),
    Report(Box<AdCampaignReport>),
    RevokedShare(AdReportShareSummary),
    Shares(Vec<AdReportShareSummary>),
}

/// JSON route envelopes versus the controller's raw CSV attachment
#[derive(Clone, Debug, PartialEq)]
pub enum AdminAdCampaignRoutesEnvelope {
    Route {
        body: AdminAdCampaignRoutesResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminAdCampaignRoutesResponseBody,
        wsf_status: WsfStatus,
    },
    Csv {
        body: String,
        wsf_status: WsfStatus,
    },
}

/// private response metadata retained across every owner outcome
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAdCampaignRoutesMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_disposition: Option<String>,
    pub content_length: Option<usize>,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral admin ad campaign response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminAdCampaignRoutesResponse {
    pub envelope: AdminAdCampaignRoutesEnvelope,
    pub metadata: AdminAdCampaignRoutesMetadata,
}

/// authorize then list campaigns using only a string query filter
pub async fn handle_get_admin_ad_campaigns<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    filter: AdminAdCampaignPlacementFilter<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_get_admin_ad_campaigns_with_status(authorizer, user, filter, || wsf_status, effects)
        .await
}

/// authorize and read before sampling ferry status for the final response
pub async fn handle_get_admin_ad_campaigns_with_status<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    filter: AdminAdCampaignPlacementFilter<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    // stop before every campaign read until owner authorization succeeds
    if let Err(error_status) = require_owner(authorizer, user, effects).await {
        return owner_error_response(error_status, status());
    }
    let placement_key = match filter {
        AdminAdCampaignPlacementFilter::String(value) => Some(value),
        AdminAdCampaignPlacementFilter::MissingOrOther => None,
    };
    match effects.list_ad_campaigns(placement_key).await {
        Ok(campaigns) => json_response(
            200,
            AdminAdCampaignRoutesResponseBody::Campaigns(campaigns),
            status(),
        ),
        Err(_) => failure_response(status()),
    }
}

/// confirm a canonical placement and schedule one campaign
pub async fn handle_post_admin_ad_campaign<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_post_admin_ad_campaign_with_status(authorizer, user, body, || wsf_status, effects).await
}

/// confirm and schedule before sampling ferry status for the final response
pub async fn handle_post_admin_ad_campaign_with_status<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    let target = AdCampaignConfirmationTarget::Schedule {
        placement_key: schedule_placement_key(&body),
    };
    let body = match confirm_mutation(
        authorizer,
        user,
        AdminConfirmationAction::ScheduleAdCampaign,
        &target,
        body,
        &mut status,
        effects,
    )
    .await
    {
        Ok(body) => body,
        Err(response) => return response,
    };
    mutation_response(
        201,
        effects
            .schedule_ad_campaign(body)
            .await
            .map(AdminAdCampaignRoutesResponseBody::Campaign),
        "Invalid ad campaign",
        status(),
    )
}

/// confirm a safe route id and end one campaign
pub async fn handle_post_end_admin_ad_campaign<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_post_end_admin_ad_campaign_with_status(
        authorizer,
        user,
        campaign_id,
        body,
        || wsf_status,
        effects,
    )
    .await
}

/// confirm and end before sampling ferry status for the final response
pub async fn handle_post_end_admin_ad_campaign_with_status<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    let target = AdCampaignConfirmationTarget::EndCampaign(campaign_id);
    // the shared confirmation boundary performs the route's only owner check
    if let Err(response) = confirm_mutation(
        authorizer,
        user,
        AdminConfirmationAction::EndAdCampaign,
        &target,
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    mutation_response(
        200,
        effects
            .end_ad_campaign(campaign_id)
            .await
            .map(AdminAdCampaignRoutesResponseBody::Campaign),
        "Invalid ad campaign",
        status(),
    )
}

/// authorize then return one campaign report as JSON
pub async fn handle_get_admin_ad_campaign_report<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_get_admin_ad_campaign_report_with_status(
        authorizer,
        user,
        campaign_id,
        || wsf_status,
        effects,
    )
    .await
}

/// authorize and read one report before sampling final ferry status
pub async fn handle_get_admin_ad_campaign_report_with_status<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    // stop before report lookup until owner authorization succeeds
    if let Err(error_status) = require_owner(authorizer, user, effects).await {
        return owner_error_response(error_status, status());
    }
    match effects.get_ad_campaign_report(campaign_id).await {
        Ok(report) => json_response(
            200,
            AdminAdCampaignRoutesResponseBody::Report(Box::new(report)),
            status(),
        ),
        Err(_) => failure_response(status()),
    }
}

/// authorize, read once, and return the canonical campaign CSV attachment
pub async fn handle_get_admin_ad_campaign_report_csv<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_get_admin_ad_campaign_report_csv_with_status(
        authorizer,
        user,
        campaign_id,
        || wsf_status,
        effects,
    )
    .await
}

/// authorize and build the attachment before sampling final ferry status
pub async fn handle_get_admin_ad_campaign_report_csv_with_status<
    E: AdminAdCampaignRoutesEffects,
>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    // stop before report lookup until owner authorization succeeds
    if let Err(error_status) = require_owner(authorizer, user, effects).await {
        return owner_error_response(error_status, status());
    }
    let report = match effects.get_ad_campaign_report(campaign_id).await {
        Ok(report) => report,
        Err(_) => return failure_response(status()),
    };
    csv_response(campaign_id, effects.campaign_report_csv(&report), status())
}

/// authorize then list private report-share summaries
pub async fn handle_get_admin_ad_report_shares<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_get_admin_ad_report_shares_with_status(
        authorizer,
        user,
        campaign_id,
        || wsf_status,
        effects,
    )
    .await
}

/// authorize and list shares before sampling final ferry status
pub async fn handle_get_admin_ad_report_shares_with_status<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    // stop before share lookup until owner authorization succeeds
    if let Err(error_status) = require_owner(authorizer, user, effects).await {
        return owner_error_response(error_status, status());
    }
    match effects.list_ad_report_shares(campaign_id).await {
        Ok(shares) => json_response(
            200,
            AdminAdCampaignRoutesResponseBody::Shares(shares),
            status(),
        ),
        Err(_) => failure_response(status()),
    }
}

/// confirm a safe campaign id and create one private report share
pub async fn handle_post_admin_ad_report_share<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_post_admin_ad_report_share_with_status(
        authorizer,
        user,
        campaign_id,
        body,
        || wsf_status,
        effects,
    )
    .await
}

/// confirm and create one share before sampling final ferry status
pub async fn handle_post_admin_ad_report_share_with_status<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    let target = AdCampaignConfirmationTarget::CreateShare(campaign_id);
    // the shared confirmation boundary performs the route's only owner check
    if let Err(response) = confirm_mutation(
        authorizer,
        user,
        AdminConfirmationAction::CreateAdReportShare,
        &target,
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    mutation_response(
        201,
        effects
            .create_ad_report_share(campaign_id)
            .await
            .map(AdminAdCampaignRoutesResponseBody::CreatedShare),
        "Invalid report share",
        status(),
    )
}

/// confirm a safe share id and revoke one private report share
pub async fn handle_post_revoke_admin_ad_report_share<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    share_id: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    handle_post_revoke_admin_ad_report_share_with_status(
        authorizer,
        user,
        share_id,
        body,
        || wsf_status,
        effects,
    )
    .await
}

/// confirm and revoke one share before sampling final ferry status
pub async fn handle_post_revoke_admin_ad_report_share_with_status<
    E: AdminAdCampaignRoutesEffects,
>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    share_id: &str,
    body: AdminTypedConfirmationBody,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdCampaignRoutesResponse {
    let target = AdCampaignConfirmationTarget::RevokeShare(share_id);
    // the shared confirmation boundary performs the route's only owner check
    if let Err(response) = confirm_mutation(
        authorizer,
        user,
        AdminConfirmationAction::RevokeAdReportShare,
        &target,
        body,
        &mut status,
        effects,
    )
    .await
    {
        return response;
    }
    mutation_response(
        200,
        effects
            .revoke_ad_report_share(share_id)
            .await
            .map(AdminAdCampaignRoutesResponseBody::RevokedShare),
        "Invalid report share",
        status(),
    )
}

/// route-owned trusted target inputs resolved only after owner authorization
enum AdCampaignConfirmationTarget<'route> {
    Schedule { placement_key: Option<String> },
    EndCampaign(&'route str),
    CreateShare(&'route str),
    RevokeShare(&'route str),
}

impl AdCampaignConfirmationTarget<'_> {
    /// resolve one exact source-defined target without client metadata
    fn resolve<E: AdminAdCampaignRoutesEffects>(&self, effects: &E) -> Option<String> {
        match self {
            Self::Schedule {
                placement_key: Some(placement_key),
            } if placement_key
                .encode_utf16()
                .take(MAX_PLACEMENT_KEY_UTF16 + 1)
                .count()
                <= MAX_PLACEMENT_KEY_UTF16
                && effects.is_canonical_placement_key(placement_key) =>
            {
                Some(format!("ad-campaign:{placement_key}"))
            }
            Self::EndCampaign(id) if is_safe_id(id) => Some(format!("ad-campaign:{id}:end")),
            Self::CreateShare(id) if is_safe_id(id) => Some(format!("ad-campaign:{id}:share")),
            Self::RevokeShare(id) if is_safe_id(id) => Some(format!("ad-report-share:{id}")),
            Self::Schedule { .. }
            | Self::EndCampaign(_)
            | Self::CreateShare(_)
            | Self::RevokeShare(_) => None,
        }
    }
}

/// confirmation adapter that caches only the trusted resolved target
struct AdCampaignConfirmationEffects<'effects, 'target, 'route, E> {
    effects: &'effects E,
    resolved_target: Mutex<Option<Option<String>>>,
    target: &'target AdCampaignConfirmationTarget<'route>,
}

impl<'effects, 'target, 'route, E> AdCampaignConfirmationEffects<'effects, 'target, 'route, E> {
    /// construct one empty owner-first target cache
    fn new(effects: &'effects E, target: &'target AdCampaignConfirmationTarget<'route>) -> Self {
        Self {
            effects,
            resolved_target: Mutex::new(None),
            target,
        }
    }

    /// return the target resolved by the shared guard after owner authorization
    fn resolved_target(&self) -> Option<String> {
        self.resolved_target.lock().ok()?.as_ref()?.clone()
    }
}

impl<E: AdminAdCampaignRoutesEffects> OwnerIdentityEffects
    for AdCampaignConfirmationEffects<'_, '_, '_, E>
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

impl<E: AdminAdCampaignRoutesEffects> AdminConfirmationComparison
    for AdCampaignConfirmationEffects<'_, '_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminAdCampaignRoutesEffects> AdminTypedConfirmationEffects
    for AdCampaignConfirmationEffects<'_, '_, '_, E>
{
    type TargetError = Infallible;

    /// resolve and cache the trusted target only after owner authorization
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        let target = self.target.resolve(self.effects);
        // poisoning must refuse confirmation rather than reuse an unproved target
        let Ok(mut resolved) = self.resolved_target.lock() else {
            return Ok(None);
        };
        *resolved = Some(target.clone());
        Ok(target)
    }
}

/// authorize and verify one route-owned mutation target exactly once
async fn confirm_mutation<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    action: AdminConfirmationAction,
    target: &AdCampaignConfirmationTarget<'_>,
    body: AdminTypedConfirmationBody,
    status: &mut impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignObject, AdminAdCampaignRoutesResponse> {
    let confirmation_effects = AdCampaignConfirmationEffects::new(effects, target);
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
                status(),
            ));
        }
    };
    let Some(expected_target) = confirmation_effects.resolved_target() else {
        return Err(failure_response(status()));
    };
    // fail closed if trusted metadata crosses its route scope
    if verified.confirmation.action() != action || verified.confirmation.target() != expected_target
    {
        return Err(failure_response(status()));
    }
    Ok(verified.body)
}

/// extract the effective string placement key before moving the parsed body
fn schedule_placement_key(body: &AdminTypedConfirmationBody) -> Option<String> {
    let AdminTypedConfirmationBody::Object(entries) = body else {
        return None;
    };
    let mut placement_key = None;
    // inspect the effective placement field without retaining other body values
    for (key, value) in entries {
        // ignore every unrelated scheduling field
        if key != "placementKey" {
            continue;
        }
        let AdminConfirmationJsonValue::String(value) = value else {
            return None;
        };
        // parsed JavaScript objects have one effective key, so reject adapter duplicates
        if placement_key.replace(value.clone()).is_some() {
            return None;
        }
    }
    placement_key
}

/// match the controller's exact case-insensitive safe-id regex
fn is_safe_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    // accepted values contain only ASCII and therefore share byte and UTF-16 length
    if bytes.len() != 36 {
        return false;
    }
    bytes[..8].iter().all(u8::is_ascii_hexdigit)
        && bytes[8] == b'-'
        && bytes[9..]
            .iter()
            .all(|byte| byte.is_ascii_hexdigit() || *byte == b'-')
}

/// authorize one read without touching a domain service first
async fn require_owner<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
) -> Result<(), u16> {
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => Ok(()),
        OwnerRouteDecision::Respond(error) => Err(error.status),
    }
}

/// map one controller-caught mutation to its exact status and fallback
fn mutation_response(
    success_status: u16,
    result: Result<AdminAdCampaignRoutesResponseBody, AdminAdCampaignMutationFailure>,
    fallback: &'static str,
    wsf_status: WsfStatus,
) -> AdminAdCampaignRoutesResponse {
    match result {
        Ok(body) => json_response(success_status, body, wsf_status),
        Err(AdminAdCampaignMutationFailure::ErrorMessage(message)) => route_error_response(
            400,
            AdminAdCampaignRoutesErrorBody::Mutation(message),
            wsf_status,
        ),
        Err(AdminAdCampaignMutationFailure::NonError) => route_error_response(
            400,
            AdminAdCampaignRoutesErrorBody::Mutation(fallback.into()),
            wsf_status,
        ),
    }
}

/// translate the parent owner response without identity disclosure
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminAdCampaignRoutesResponse {
    let body = match status {
        403 => AdminAdCampaignRoutesErrorBody::AdministratorAccessRequired,
        503 => AdminAdCampaignRoutesErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// translate shared confirmation errors without weakening status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminAdCampaignRoutesResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminAdCampaignRoutesErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminAdCampaignRoutesErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminAdCampaignRoutesErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// hide uncaught read failures behind the shared API error handler
fn failure_response(wsf_status: WsfStatus) -> AdminAdCampaignRoutesResponse {
    AdminAdCampaignRoutesResponse {
        envelope: AdminAdCampaignRoutesEnvelope::ErrorHandler {
            body: AdminAdCampaignRoutesResponseBody::Error(
                AdminAdCampaignRoutesErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: json_metadata(500, Some("noindex, noarchive")),
    }
}

/// build one ordinary wrapped JSON owner response
fn json_response(
    status: u16,
    body: AdminAdCampaignRoutesResponseBody,
    wsf_status: WsfStatus,
) -> AdminAdCampaignRoutesResponse {
    AdminAdCampaignRoutesResponse {
        envelope: AdminAdCampaignRoutesEnvelope::Route { body, wsf_status },
        metadata: json_metadata(status, None),
    }
}

/// build one expected wrapped route error
fn route_error_response(
    status: u16,
    body: AdminAdCampaignRoutesErrorBody,
    wsf_status: WsfStatus,
) -> AdminAdCampaignRoutesResponse {
    AdminAdCampaignRoutesResponse {
        envelope: AdminAdCampaignRoutesEnvelope::Route {
            body: AdminAdCampaignRoutesResponseBody::Error(body),
            wsf_status,
        },
        metadata: json_metadata(status, Some("noindex, noarchive")),
    }
}

/// build the controller's raw CSV attachment response
fn csv_response(
    campaign_id: &str,
    csv: String,
    wsf_status: WsfStatus,
) -> AdminAdCampaignRoutesResponse {
    AdminAdCampaignRoutesResponse {
        envelope: AdminAdCampaignRoutesEnvelope::Csv {
            body: csv,
            wsf_status,
        },
        metadata: AdminAdCampaignRoutesMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_disposition: Some(format!(
                "attachment; filename=ad-campaign-{campaign_id}.csv"
            )),
            content_length: None,
            content_type: "application/json; charset=utf-8",
            status: 200,
            surrogate_control: "no-store",
            x_robots_tag: None,
        },
    }
}

/// preserve private JSON metadata on every owner route outcome
fn json_metadata(status: u16, x_robots_tag: Option<&'static str>) -> AdminAdCampaignRoutesMetadata {
    AdminAdCampaignRoutesMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_disposition: None,
        content_length: None,
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
