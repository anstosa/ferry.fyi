//! execute admitted account deletions through their existing typed route owners.
//!
//! required authentication, destructive confirmation, feature admission and transaction
//! semantics remain outside this boundary. This application only selects exact registered
//! delete routes and binds their existing responses to ordinary admission fields.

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
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, dispatch_account_ordinary,
    },
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardMethod,
        AuthenticatedLeaderboardStatusPort, AuthenticatedLeaderboardWireResponse,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatch, LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRoute,
        dispatch_leaderboard_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
    user_delete::{UserDeleteEffects, UserDeleteInput},
    user_route_wire::{UserRouteStatusPort, UserWireResponse},
};

/// identify the existing deletion owner retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAccountDeleteKind {
    UserAccount,
    LeaderboardAccount,
}

enum OrdinaryAccountDeleteWireResponse {
    User(UserWireResponse),
    Leaderboard(AuthenticatedLeaderboardWireResponse),
}

/// a completed account deletion retaining admitted and route-owned response fields.
pub struct OrdinaryAccountDeleteResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAccountDeleteKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAccountDeleteWireResponse,
}

impl OrdinaryAccountDeleteResponse<'_> {
    /// apply the exact existing DELETE response planner.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAccountDeletePlan<'body, 'headers> {
        // retain each owner's content-type and robots metadata around its buffered plan
        match &self.response {
            OrdinaryAccountDeleteWireResponse::User(response) => {
                let buffered = response.plan_delete(freshness);
                OrdinaryAccountDeletePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryAccountDeleteWireResponse::Leaderboard(response) => {
                let metadata = response.metadata();
                let buffered = response.plan(AuthenticatedLeaderboardMethod::Delete, freshness);
                OrdinaryAccountDeletePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(metadata.content_type)
                        .flatten(),
                    robots: metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }

    /// lend only the existing route owner's optional representation.
    pub fn representation(&self) -> Option<&[u8]> {
        // preserve the user's JSON body and the leaderboard owner's optional body independently
        match &self.response {
            OrdinaryAccountDeleteWireResponse::User(response) => Some(response.representation()),
            OrdinaryAccountDeleteWireResponse::Leaderboard(response) => response.representation(),
        }
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryAccountDeletePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every nonmatching admitted route to its original application owner.
pub enum OrdinaryAccountDelete<'request, T> {
    Response(OrdinaryAccountDeleteResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute `/api/user` DELETE through exact confirmation and deletion owners.
pub async fn execute_ordinary_user_account_delete<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    input: UserDeleteInput<'_>,
    effects: &E,
    status: &mut S,
) -> Result<OrdinaryAccountDelete<'request, T>, ScheduleWireError>
where
    E: UserDeleteEffects,
    S: UserRouteStatusPort,
{
    let resolution = request.resolution(environment);
    // select only the exact existing current-user deletion route
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::UserDelete(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        return Ok(OrdinaryAccountDelete::Other(request));
    };
    let response = route.execute(user, input, effects, status).await?;
    Ok(OrdinaryAccountDelete::Response(finish_account_delete(
        request,
        OrdinaryAccountDeleteKind::UserAccount,
        OrdinaryAccountDeleteWireResponse::User(response),
    )))
}

/// execute `/api/leaderboards/account` DELETE through feature admission and account owner.
pub async fn execute_ordinary_leaderboard_account_delete<'request, 'input, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'input>,
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
) -> Result<OrdinaryAccountDelete<'request, T>, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    let resolution = request.resolution(environment);
    // select only the exact existing leaderboard account deletion route
    let LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::AccountDelete(route)) =
        dispatch_leaderboard_ordinary(&resolution, input)
    else {
        return Ok(OrdinaryAccountDelete::Other(request));
    };
    let response = route.execute(user, effects, status).await?;
    Ok(OrdinaryAccountDelete::Response(finish_account_delete(
        request,
        OrdinaryAccountDeleteKind::LeaderboardAccount,
        OrdinaryAccountDeleteWireResponse::Leaderboard(response),
    )))
}

/// Borrow the already-authorized user and existing account-deletion ports.
pub struct OrdinaryUserDeleteTerminalPorts<'ports, 'identity, E, S> {
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// Borrow the existing leaderboard account owner without replacing its admission policy.
pub struct OrdinaryLeaderboardDeleteTerminalPorts<'ports, 'identity, E, S> {
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports mut E,
    pub status: &'ports mut S,
}

/// write the selected current-user deletion owner's exact response.
pub async fn execute_ordinary_user_account_delete_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: UserDeleteInput<'_>,
    ports: OrdinaryUserDeleteTerminalPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: UserDeleteEffects,
    S: UserRouteStatusPort,
    O: BufferedResponseSink,
{
    // preserve parser-owned and held outcomes before entering the existing account owner
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_user_account_delete(
        request,
        environment,
        ports.user,
        input,
        ports.effects,
        ports.status,
    )
    .await
    .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAccountDelete::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAccountDelete::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// write the selected leaderboard account deletion owner's exact response.
pub async fn execute_ordinary_leaderboard_account_delete_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'_>,
    ports: OrdinaryLeaderboardDeleteTerminalPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
    O: BufferedResponseSink,
{
    // preserve parser-owned and held outcomes before entering the existing account owner
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_leaderboard_account_delete(
        request,
        environment,
        input,
        ports.user,
        ports.effects,
        ports.status,
    )
    .await
    .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAccountDelete::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAccountDelete::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// bind route metadata to the already-admitted outer response fields.
fn finish_account_delete<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAccountDeleteKind,
    response: OrdinaryAccountDeleteWireResponse,
) -> OrdinaryAccountDeleteResponse<'request> {
    // copy only immutable response metadata from the selected existing owner
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAccountDeleteWireResponse::User(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAccountDeleteWireResponse::Leaderboard(response) => {
            let metadata = response.metadata();
            (
                metadata.cache_control,
                metadata.cdn_cache_control,
                metadata.surrogate_control,
            )
        }
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAccountDeleteResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        kind,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_account_delete_application_tests.rs"]
mod tests;
