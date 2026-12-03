//! execute admitted authenticated leaderboard mutations through existing typed owners.
//!
//! required authentication and common JSON decoding remain outside this boundary. Existing
//! route owners retain subject admission, business policy, privacy, response bytes and metadata.

use crate::http::{
    application_auth::AuthorizedUser,
    buffered_response::BufferedPlan,
    buffered_response_writer::BufferedResponseSink,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    rate_limit::Draft8Headers,
};

use super::{
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardMethod,
        AuthenticatedLeaderboardStatusPort, AuthenticatedLeaderboardWireResponse,
        reject_malformed_mutation,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRoute, LeaderboardOrdinaryRouteFamily,
        select_leaderboard_mutation,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// existing opaque user, held mutation effects and final status for one leaderboard request.
pub struct OrdinaryLeaderboardAccountMutationTerminalPorts<'ports, E, S> {
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports mut E,
    pub status: &'ports mut S,
}

/// a completed subject-scoped mutation retaining admitted and route-owned response fields.
pub struct OrdinaryLeaderboardAccountMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AuthenticatedLeaderboardMethod,
    response: AuthenticatedLeaderboardWireResponse,
}

impl OrdinaryLeaderboardAccountMutationResponse<'_> {
    /// apply the canonical mutation method to the retained private response.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryLeaderboardAccountMutationResponsePlan<'body, 'headers> {
        let metadata = self.response.metadata();
        let buffered = self.response.plan(self.method, freshness);
        OrdinaryLeaderboardAccountMutationResponsePlan {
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
pub struct OrdinaryLeaderboardAccountMutationResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return unrelated mutations to their original application owner unchanged.
pub enum OrdinaryLeaderboardAccountMutation<'request, T> {
    Response(OrdinaryLeaderboardAccountMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: LeaderboardOrdinaryDispatchInput<'request>,
    },
}

/// return the parser and exact decoded leaderboard input to the next terminal owner.
pub struct OrdinaryLeaderboardAccountMutationTerminalHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: LeaderboardOrdinaryDispatchInput<'request>,
}

/// Preserve admission and response bytes when a selected mutation has a malformed body.
pub async fn reject_ordinary_leaderboard_account_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
    message: &'static str,
) -> Result<OrdinaryLeaderboardAccountMutationResponse<'request>, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    let method = if request.ingress().request().method == "PUT" {
        AuthenticatedLeaderboardMethod::Put
    } else {
        AuthenticatedLeaderboardMethod::Post
    };
    let response = reject_malformed_mutation(user, effects, status, message).await?;
    Ok(finish_leaderboard_account_mutation(
        request, method, response,
    ))
}

/// execute one decoded preference, check-in or presence mutation after ordinary admission.
pub async fn execute_ordinary_leaderboard_account_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
) -> Result<OrdinaryLeaderboardAccountMutation<'request, T>, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    let resolution = request.resolution(environment);
    let route = match select_leaderboard_mutation(
        &resolution,
        input,
        &[
            LeaderboardOrdinaryRouteFamily::PreferencesUpdate,
            LeaderboardOrdinaryRouteFamily::VesselCheckin,
            LeaderboardOrdinaryRouteFamily::TerminalCheckin,
            LeaderboardOrdinaryRouteFamily::TerminalPresence,
        ],
    ) {
        Ok(route) => route,
        Err(input) => {
            return Ok(OrdinaryLeaderboardAccountMutation::Other { request, input });
        }
    };
    let (method, response) = match route {
        LeaderboardOrdinaryRoute::PreferencesUpdate(route) => (
            AuthenticatedLeaderboardMethod::Put,
            route.execute(user, effects, status).await?,
        ),
        LeaderboardOrdinaryRoute::VesselCheckin(route) => (
            AuthenticatedLeaderboardMethod::Post,
            route.execute(user, effects, status).await?,
        ),
        LeaderboardOrdinaryRoute::TerminalCheckin(route) => (
            AuthenticatedLeaderboardMethod::Post,
            route.execute(user, effects, status).await?,
        ),
        LeaderboardOrdinaryRoute::TerminalPresence(route) => (
            AuthenticatedLeaderboardMethod::Post,
            route.execute(user, effects, status).await?,
        ),
        // retain account deletion, reads and credential lifecycle with their existing owners
        _ => unreachable!("account mutation selector returned an unlisted family"),
    };
    Ok(OrdinaryLeaderboardAccountMutation::Response(
        finish_leaderboard_account_mutation(request, method, response),
    ))
}

/// execute and write only an exact admitted preference, check-in or presence mutation.
pub async fn execute_ordinary_leaderboard_account_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    ports: OrdinaryLeaderboardAccountMutationTerminalPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryLeaderboardAccountMutationTerminalHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(OrdinaryLeaderboardAccountMutationTerminalHandoff {
            dispatch,
            input,
        }));
    };
    match execute_ordinary_leaderboard_account_mutation(
        request,
        environment,
        input,
        ports.user,
        ports.effects,
        ports.status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardAccountMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardAccountMutation::Other { request, input } => {
            Ok(Some(OrdinaryLeaderboardAccountMutationTerminalHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind exact private route metadata to the already-admitted outer response fields.
fn finish_leaderboard_account_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AuthenticatedLeaderboardMethod,
    response: AuthenticatedLeaderboardWireResponse,
) -> OrdinaryLeaderboardAccountMutationResponse<'request> {
    let metadata = response.metadata();
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryLeaderboardAccountMutationResponse {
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
#[path = "ordinary_leaderboard_account_mutation_application_tests.rs"]
mod tests;
