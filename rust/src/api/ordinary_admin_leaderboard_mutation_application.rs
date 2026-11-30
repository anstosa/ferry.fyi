//! execute admitted owner leaderboard moderation mutations through existing typed owners.
//!
//! required authentication and confirmation decoding remain outside this boundary. The canonical
//! business-admin dispatcher retains method, target and body identity; the moderation owner keeps
//! authorization, confirmation policy, privacy, service effects, bytes and response metadata.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
};

use super::{
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatchInput, AdminBusinessMethod, select_admin_leaderboard_mutation,
    },
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_leaderboard_moderation_route_wire::AdminLeaderboardModerationWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// existing owner, moderation and final-status ports for one admitted mutation.
pub struct OrdinaryAdminLeaderboardMutationPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// a completed moderation mutation retaining admitted and route-owned response fields.
pub struct OrdinaryAdminLeaderboardMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AdminBusinessMethod,
    response: AdminLeaderboardModerationWireResponse,
}

impl OrdinaryAdminLeaderboardMutationResponse<'_> {
    /// apply the exact DELETE or POST method through the shared buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminLeaderboardMutationResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminLeaderboardMutationResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete route-owned moderation representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminLeaderboardMutationResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return reads and unrelated admin routes to their original owner unchanged.
pub enum OrdinaryAdminLeaderboardMutation<'request, T> {
    Response(OrdinaryAdminLeaderboardMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: AdminBusinessDispatchInput,
    },
}

/// One unselected parser dispatch retaining its independently decoded business-admin input.
pub struct OrdinaryAdminLeaderboardMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: AdminBusinessDispatchInput,
}

/// execute only canonical check-in, subject and rebuild moderation mutations.
pub async fn execute_ordinary_admin_leaderboard_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminLeaderboardMutationPorts<'_, '_, E, S>,
) -> Result<OrdinaryAdminLeaderboardMutation<'request, T>, ScheduleWireError>
where
    E: AdminLeaderboardModerationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer input only after exact leaderboard mutation and parameter selection
    let route = match select_admin_leaderboard_mutation(&resolution, input) {
        Ok(route) => route,
        Err(input) => {
            return Ok(OrdinaryAdminLeaderboardMutation::Other { request, input });
        }
    };
    let method = route.method();
    let response = route
        .execute(
            ports.authorizer,
            ports.user,
            ports.effects,
            &mut *ports.status,
        )
        .await?;
    Ok(OrdinaryAdminLeaderboardMutation::Response(
        finish_admin_leaderboard_mutation(request, method, response),
    ))
}

/// execute the selected existing owner and write its finalized response once.
pub async fn execute_ordinary_admin_leaderboard_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminLeaderboardMutationPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminLeaderboardMutationHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: AdminLeaderboardModerationEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // non-admitted parser outcomes retain both request and decoded sidecar ownership
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminLeaderboardMutationHandoff {
                dispatch,
                input,
            }));
        }
    };
    let resolution = request.resolution(environment);
    // return every unselected route and its original non-clone input intact
    let route = match select_admin_leaderboard_mutation(&resolution, input) {
        Ok(route) => route,
        Err(input) => {
            return Ok(Some(OrdinaryAdminLeaderboardMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }));
        }
    };
    let method = route.method();
    let response = route
        .execute(
            ports.authorizer,
            ports.user,
            ports.effects,
            &mut *ports.status,
        )
        .await
        .map_err(Error::Wire)?;
    finish_admin_leaderboard_mutation(request, method, response)
        .write(freshness, output)
        .map_err(Error::Output)?;
    Ok(None)
}

/// bind exact moderation metadata to already-admitted outer response fields.
fn finish_admin_leaderboard_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    response: AdminLeaderboardModerationWireResponse,
) -> OrdinaryAdminLeaderboardMutationResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminLeaderboardMutationResponse {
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
#[path = "ordinary_admin_leaderboard_mutation_application_tests.rs"]
mod tests;
