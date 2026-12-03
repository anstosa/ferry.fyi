//! execute admitted authenticated leaderboard account reads through existing typed owners.
//!
//! required authentication remains outside this boundary and supplies only an `AuthorizedUser`.
//! the existing dispatcher retains route identity; the existing route owner retains subject
//! scoping, detail-free status projection, preference projection, response bytes and metadata.

use crate::http::{
    application_auth::AuthorizedUser, buffered_response::BufferedPlan, cache::CacheHeaders,
    freshness::Freshness, ordinary_request_body::BoundOrdinaryApplicationRequest,
    rate_limit::Draft8Headers,
};

use super::{
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardMethod,
        AuthenticatedLeaderboardStatusPort, AuthenticatedLeaderboardWireResponse,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatch, LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRoute,
        dispatch_leaderboard_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_schedule_json::ScheduleWireError,
};

/// a completed subject-scoped read retaining every admitted and route-owned response field.
pub struct OrdinaryLeaderboardAccountReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AuthenticatedLeaderboardMethod,
    response: AuthenticatedLeaderboardWireResponse,
}

impl OrdinaryLeaderboardAccountReadResponse<'_> {
    /// apply the canonical method and request freshness to the retained private representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryLeaderboardAccountReadResponsePlan<'body, 'headers> {
        let metadata = self.response.metadata();
        let buffered = self.response.plan(self.method, freshness);
        OrdinaryLeaderboardAccountReadResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(metadata.content_type)
                .flatten(),
            robots: metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend only the existing route owner's optional private representation.
    pub fn representation(&self) -> Option<&[u8]> {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryLeaderboardAccountReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return non-read and unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryLeaderboardAccountRead<'request, T> {
    Response(OrdinaryLeaderboardAccountReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute one authenticated check-in status or preference read after ordinary admission.
pub async fn execute_ordinary_leaderboard_account_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
) -> Result<OrdinaryLeaderboardAccountRead<'request, T>, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    let Some(route) = select_leaderboard_account_read(&request, environment) else {
        return Ok(OrdinaryLeaderboardAccountRead::Other(request));
    };
    let (method, response) = match route {
        LeaderboardOrdinaryRoute::CheckinStatus(route) => {
            let method = route.method();
            let response = route.execute(user, effects, status).await?;
            (method, response)
        }
        LeaderboardOrdinaryRoute::PreferencesRead(route) => {
            let method = route.method();
            let response = route.execute(user, effects, status).await?;
            (method, response)
        }
        // selection admits only the two authenticated read owners above
        _ => unreachable!("non-read leaderboard route passed account-read selection"),
    };
    Ok(OrdinaryLeaderboardAccountRead::Response(
        finish_leaderboard_account_read(request, method, response),
    ))
}

/// select only canonical authenticated reads without performing authentication locally.
fn select_leaderboard_account_read<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<LeaderboardOrdinaryRoute<'static>> {
    let resolution = request.resolution(environment);
    let route = match dispatch_leaderboard_ordinary(
        &resolution,
        LeaderboardOrdinaryDispatchInput::without_body(),
    ) {
        LeaderboardOrdinaryDispatch::Route(route) => route,
        LeaderboardOrdinaryDispatch::Handoff(_) => return None,
    };
    // leave mutations and credential lifecycle reads with their existing application owners
    match route {
        route @ (LeaderboardOrdinaryRoute::CheckinStatus(_)
        | LeaderboardOrdinaryRoute::PreferencesRead(_)) => Some(route),
        _ => None,
    }
}

/// bind exact private route metadata to the already-admitted outer response fields.
fn finish_leaderboard_account_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AuthenticatedLeaderboardMethod,
    response: AuthenticatedLeaderboardWireResponse,
) -> OrdinaryLeaderboardAccountReadResponse<'request> {
    let metadata = response.metadata();
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryLeaderboardAccountReadResponse {
        allow_origin: request.cors.origin,
        cache,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_leaderboard_account_read_application_tests.rs"]
mod tests;
