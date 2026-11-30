//! Execute admitted public terminal and vessel leaderboard reads through existing owners.
//!
//! The canonical public non-WSF dispatcher retains route identity and decoded period input.
//! Existing leaderboard owners retain feature gating, privacy projection, response bytes and
//! freshness; this layer binds only the already-admitted outer response fields.

use crate::http::{
    buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_feature_read::PublicFeatureReadEffects,
    public_leaderboard_read::PublicLeaderboardReadEffects,
    public_leaderboard_route::{PublicLeaderboardReadMethod, PublicLeaderboardWireResponse},
    public_nonwsf_dispatch::{
        PublicNonWsfDispatch, PublicNonWsfDispatchInput, PublicNonWsfRoute, dispatch_public_nonwsf,
    },
    public_schedule_json::ScheduleWireError,
};

/// A completed leaderboard read retaining every admitted and route-owned response field.
pub struct OrdinaryPublicLeaderboardReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: PublicLeaderboardReadMethod,
    response: PublicLeaderboardWireResponse,
}

impl OrdinaryPublicLeaderboardReadResponse<'_> {
    /// Apply the canonical method and request freshness to the retained public representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryPublicLeaderboardReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryPublicLeaderboardReadResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// Lend only the existing route's public representation bytes.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryPublicLeaderboardReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryPublicLeaderboardRead<'request, T> {
    Response(OrdinaryPublicLeaderboardReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute one canonical terminal or vessel leaderboard after ordinary admission.
pub async fn execute_ordinary_public_leaderboard_read<'request, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    effects: &mut E,
    status: impl FnOnce() -> crate::contract::WsfStatus,
) -> Result<OrdinaryPublicLeaderboardRead<'request, T>, ScheduleWireError>
where
    E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
{
    let Some(route) = select_public_leaderboard_read(&request, environment, input) else {
        return Ok(OrdinaryPublicLeaderboardRead::Other(request));
    };
    let method = route.method();
    let response = route.execute(effects, status).await?;
    Ok(OrdinaryPublicLeaderboardRead::Response(
        finish_public_leaderboard_read(request, method, response),
    ))
}

/// Select only the two canonical public leaderboard variants from the admitted request.
fn select_public_leaderboard_read<'input, T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'input>,
) -> Option<super::public_nonwsf_dispatch::PublicLeaderboardDispatchRoute<'input>> {
    let resolution = request.resolution(environment);
    let route = match dispatch_public_nonwsf(&resolution, input) {
        PublicNonWsfDispatch::Route(route) => route,
        PublicNonWsfDispatch::Handoff(_) => return None,
    };
    // preserve the selected terminal or vessel owner without admitting other public families
    match route {
        PublicNonWsfRoute::TerminalLeaderboard(route)
        | PublicNonWsfRoute::VesselLeaderboard(route) => Some(route),
        _ => None,
    }
}

/// Bind exact route metadata to the already-admitted outer response fields.
fn finish_public_leaderboard_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: PublicLeaderboardReadMethod,
    response: PublicLeaderboardWireResponse,
) -> OrdinaryPublicLeaderboardReadResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryPublicLeaderboardReadResponse {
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
#[path = "ordinary_public_leaderboard_application_tests.rs"]
mod tests;
