//! execute admitted owner leaderboard moderation reads through existing typed owners.
//!
//! required authentication and common query decoding remain outside this boundary. The canonical
//! business-admin dispatcher retains route identity and method selection; the existing moderation
//! owner retains authorization, validation, privacy projection, bytes and response metadata.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
    },
};

use super::{
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatch, AdminBusinessDispatchInput, AdminBusinessMethod, AdminBusinessRoute,
        dispatch_admin_business_ordinary,
    },
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_leaderboard_moderation_route_wire::AdminLeaderboardModerationWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_schedule_json::ScheduleWireError,
};

/// existing owner, moderation and final-status ports for one admitted read.
pub struct OrdinaryAdminLeaderboardReadPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// a completed moderation read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminLeaderboardReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AdminBusinessMethod,
    response: AdminLeaderboardModerationWireResponse,
}

impl OrdinaryAdminLeaderboardReadResponse<'_> {
    /// apply the exact GET or implicit HEAD method through the shared buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminLeaderboardReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminLeaderboardReadResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete owner response even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminLeaderboardReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return mutations and unrelated admin routes to their original owner unchanged.
pub enum OrdinaryAdminLeaderboardRead<'request, T> {
    Response(OrdinaryAdminLeaderboardReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute only canonical moderation metrics and exact-subject reads.
pub async fn execute_ordinary_admin_leaderboard_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminLeaderboardReadPorts<'_, '_, E, S>,
) -> Result<OrdinaryAdminLeaderboardRead<'request, T>, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    let AdminBusinessDispatch::Route(route) = dispatch_admin_business_ordinary(&resolution, input)
    else {
        return Ok(OrdinaryAdminLeaderboardRead::Other(request));
    };
    let method = route.method();
    // admit only the two read registrations before entering the shared moderation route type
    if !matches!(method, AdminBusinessMethod::Get | AdminBusinessMethod::Head) {
        return Ok(OrdinaryAdminLeaderboardRead::Other(request));
    }
    let AdminBusinessRoute::LeaderboardModeration(route) = route else {
        return Ok(OrdinaryAdminLeaderboardRead::Other(request));
    };
    let response = route
        .execute(
            ports.authorizer,
            ports.user,
            ports.effects,
            &mut *ports.status,
        )
        .await?;
    Ok(OrdinaryAdminLeaderboardRead::Response(
        finish_admin_leaderboard_read(request, method, response),
    ))
}

/// bind exact moderation metadata to already-admitted outer response fields.
fn finish_admin_leaderboard_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    response: AdminLeaderboardModerationWireResponse,
) -> OrdinaryAdminLeaderboardReadResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminLeaderboardReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_leaderboard_read_application_tests.rs"]
mod tests;
