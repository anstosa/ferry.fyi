//! execute admitted enrollment account management through existing typed owners.
//!
//! authentication and common JSON decoding remain outside this boundary. The existing list,
//! disable, and revocation owners retain feature admission, transaction, response, and error
//! policy while this application binds their output to the admitted ordinary request.

use crate::{
    http::{
        application_auth::AuthorizedUser,
        buffered_response::BufferedPlan,
        buffered_response_writer::{
            BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
        },
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
    persistence::{
        authenticated_enrollment_account::AuthenticatedEnrollmentAccountDatabase,
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
        native_enrollment_revocation::NativeEnrollmentRevocationDatabase,
    },
};

use super::{
    authenticated_enrollment_account_route::{
        AuthenticatedEnrollmentAccountMethod, AuthenticatedEnrollmentAccountResponse,
    },
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeResponse,
        AuthenticatedEnrollmentRevokeStatusPort,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatch, LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRoute,
        LeaderboardOrdinaryRouteFamily, dispatch_leaderboard_ordinary, select_leaderboard_mutation,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// exact existing enrollment account owner selected by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryLeaderboardEnrollmentAccountKind {
    List,
    Disable,
    Revoke,
}

/// retain each existing wire response without flattening its method or metadata policy.
enum OrdinaryLeaderboardEnrollmentAccountWireResponse {
    Account {
        method: AuthenticatedEnrollmentAccountMethod,
        response: AuthenticatedEnrollmentAccountResponse,
    },
    Revoke(AuthenticatedEnrollmentRevokeResponse),
}

/// a completed enrollment account request with admitted and route-owned response fields.
pub struct OrdinaryLeaderboardEnrollmentAccountResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryLeaderboardEnrollmentAccountKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryLeaderboardEnrollmentAccountWireResponse,
}

impl OrdinaryLeaderboardEnrollmentAccountResponse<'_> {
    /// apply the exact GET, HEAD, POST, or DELETE response planner retained by the route owner.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryLeaderboardEnrollmentAccountResponsePlan<'body, 'headers> {
        // retain account and revocation metadata around their distinct buffered planners
        match &self.response {
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Account { method, response } => {
                let metadata = response.metadata();
                let buffered = response.plan(*method, freshness);
                OrdinaryLeaderboardEnrollmentAccountResponsePlan {
                    content_type: (!buffered.strip_content_type).then_some(metadata.content_type),
                    robots: metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Revoke(response) => {
                let metadata = response.metadata();
                let buffered = response.plan(freshness);
                OrdinaryLeaderboardEnrollmentAccountResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(metadata.content_type)
                        .flatten(),
                    robots: metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }

    /// lend only the existing route owner's optional private representation.
    pub fn representation(&self) -> Option<&[u8]> {
        // preserve the account and revocation body contracts independently
        match &self.response {
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Account { response, .. } => {
                Some(response.representation())
            }
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Revoke(response) => {
                response.representation()
            }
        }
    }

    /// deliver the selected private response through the shared typed output sink once.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: plan.robots,
                content_disposition: None,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            plan.buffered,
        )
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryLeaderboardEnrollmentAccountResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every nonmatching admitted request to its original application owner unchanged.
pub enum OrdinaryLeaderboardEnrollmentAccount<'request, T> {
    Response(OrdinaryLeaderboardEnrollmentAccountResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// preserve the nonclone disable body beside every request not owned by this application.
pub enum OrdinaryLeaderboardEnrollmentDisable<'request, 'input, T> {
    Response(OrdinaryLeaderboardEnrollmentAccountResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: LeaderboardOrdinaryDispatchInput<'input>,
    },
}

/// borrow the authenticated identity and existing list owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentListTerminalPorts<'ports, 'identity, A, D, S> {
    pub user: &'ports AuthorizedUser<'identity>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub admission: &'ports mut A,
    pub database: &'ports mut D,
    pub status: &'ports mut S,
}

/// borrow the authenticated identity and existing disable owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentDisableTerminalPorts<'ports, 'identity, D, S> {
    pub user: &'ports AuthorizedUser<'identity>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub database: &'ports mut D,
    pub status: &'ports mut S,
}

/// borrow the authenticated identity and existing revocation owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentRevokeTerminalPorts<'ports, 'identity, A, D, S> {
    pub user: &'ports AuthorizedUser<'identity>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub admission: &'ports mut A,
    pub database: &'ports mut D,
    pub status: &'ports mut S,
}

/// retain both linear values when the disable terminal does not consume the request.
pub struct OrdinaryLeaderboardEnrollmentDisableTerminalHandoff<'request, 'input, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: LeaderboardOrdinaryDispatchInput<'input>,
}

/// execute one exact authenticated enrollment list GET or HEAD after ordinary admission.
pub async fn execute_ordinary_leaderboard_enrollment_list<'request, T, A, D, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    admission: &mut A,
    database: &mut D,
    status: &mut S,
) -> Result<OrdinaryLeaderboardEnrollmentAccount<'request, T>, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
{
    let resolution = request.resolution(environment);
    let route = match dispatch_leaderboard_ordinary(
        &resolution,
        LeaderboardOrdinaryDispatchInput::without_body(),
    ) {
        LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::EnrollmentList(route)) => {
            route
        }
        LeaderboardOrdinaryDispatch::Route(_) | LeaderboardOrdinaryDispatch::Handoff(_) => {
            return Ok(OrdinaryLeaderboardEnrollmentAccount::Other(request));
        }
    };
    let method = route.method();
    let response = route
        .execute(user, now, admission, database, status)
        .await?;
    Ok(OrdinaryLeaderboardEnrollmentAccount::Response(
        finish_leaderboard_enrollment_account(
            request,
            OrdinaryLeaderboardEnrollmentAccountKind::List,
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Account { method, response },
        ),
    ))
}

/// execute one exact authenticated enrollment disable POST after ordinary admission.
pub fn execute_ordinary_leaderboard_enrollment_disable<'request, 'input, T, D, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'input>,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    database: &mut D,
    status: &mut S,
) -> Result<OrdinaryLeaderboardEnrollmentDisable<'request, 'input, T>, ScheduleWireError>
where
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
{
    let resolution = request.resolution(environment);
    // select the exact canonical registration before transferring decoder-owned input
    let route = match select_leaderboard_mutation(
        &resolution,
        input,
        &[LeaderboardOrdinaryRouteFamily::EnrollmentDisable],
    ) {
        Ok(LeaderboardOrdinaryRoute::EnrollmentDisable(route)) => route,
        Ok(_) => unreachable!("exact disable selector returned another family"),
        Err(input) => return Ok(OrdinaryLeaderboardEnrollmentDisable::Other { request, input }),
    };
    let response = route.execute(user, now, database, status)?;
    Ok(OrdinaryLeaderboardEnrollmentDisable::Response(
        finish_leaderboard_enrollment_account(
            request,
            OrdinaryLeaderboardEnrollmentAccountKind::Disable,
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Account {
                method: AuthenticatedEnrollmentAccountMethod::Post,
                response,
            },
        ),
    ))
}

/// execute one exact authenticated enrollment DELETE after ordinary admission.
pub async fn execute_ordinary_leaderboard_enrollment_revoke<'request, T, A, D, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    admission: &mut A,
    database: &mut D,
    status: &mut S,
) -> Result<OrdinaryLeaderboardEnrollmentAccount<'request, T>, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    D: NativeEnrollmentRevocationDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
{
    let resolution = request.resolution(environment);
    let route = match dispatch_leaderboard_ordinary(
        &resolution,
        LeaderboardOrdinaryDispatchInput::without_body(),
    ) {
        LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::EnrollmentRevoke(route)) => {
            route
        }
        LeaderboardOrdinaryDispatch::Route(_) | LeaderboardOrdinaryDispatch::Handoff(_) => {
            return Ok(OrdinaryLeaderboardEnrollmentAccount::Other(request));
        }
    };
    let response = route
        .execute(user, now, admission, database, status)
        .await?;
    Ok(OrdinaryLeaderboardEnrollmentAccount::Response(
        finish_leaderboard_enrollment_account(
            request,
            OrdinaryLeaderboardEnrollmentAccountKind::Revoke,
            OrdinaryLeaderboardEnrollmentAccountWireResponse::Revoke(response),
        ),
    ))
}

/// execute and write only one exact admitted enrollment list GET or HEAD.
pub async fn execute_ordinary_leaderboard_enrollment_list_terminal<'request, T, A, D, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryLeaderboardEnrollmentListTerminalPorts<'_, '_, A, D, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    A: AuthenticatedEnrollmentAdmission,
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_leaderboard_enrollment_list(
        request,
        environment,
        ports.user,
        ports.now,
        ports.admission,
        ports.database,
        ports.status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentAccount::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentAccount::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// execute and write only one exact admitted enrollment disable POST.
pub fn execute_ordinary_leaderboard_enrollment_disable_terminal<'request, 'input, T, D, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'input>,
    ports: OrdinaryLeaderboardEnrollmentDisableTerminalPorts<'_, '_, D, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryLeaderboardEnrollmentDisableTerminalHandoff<'request, 'input, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(OrdinaryLeaderboardEnrollmentDisableTerminalHandoff {
            dispatch,
            input,
        }));
    };
    match execute_ordinary_leaderboard_enrollment_disable(
        request,
        environment,
        input,
        ports.user,
        ports.now,
        ports.database,
        ports.status,
    )
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentDisable::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentDisable::Other { request, input } => {
            Ok(Some(OrdinaryLeaderboardEnrollmentDisableTerminalHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// execute and write only one exact admitted enrollment revocation DELETE.
pub async fn execute_ordinary_leaderboard_enrollment_revoke_terminal<'request, T, A, D, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryLeaderboardEnrollmentRevokeTerminalPorts<'_, '_, A, D, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    A: AuthenticatedEnrollmentAdmission,
    D: NativeEnrollmentRevocationDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_leaderboard_enrollment_revoke(
        request,
        environment,
        ports.user,
        ports.now,
        ports.admission,
        ports.database,
        ports.status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentAccount::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentAccount::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// bind exact private route metadata to the already-admitted outer response fields.
fn finish_leaderboard_enrollment_account<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryLeaderboardEnrollmentAccountKind,
    response: OrdinaryLeaderboardEnrollmentAccountWireResponse,
) -> OrdinaryLeaderboardEnrollmentAccountResponse<'request> {
    // copy only immutable cache metadata from the selected existing route owner
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryLeaderboardEnrollmentAccountWireResponse::Account { response, .. } => {
            let metadata = response.metadata();
            (
                metadata.cache_control,
                metadata.cdn_cache_control,
                metadata.surrogate_control,
            )
        }
        OrdinaryLeaderboardEnrollmentAccountWireResponse::Revoke(response) => {
            let metadata = response.metadata();
            (
                metadata.cache_control,
                metadata.cdn_cache_control,
                metadata.surrogate_control,
            )
        }
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryLeaderboardEnrollmentAccountResponse {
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
#[path = "ordinary_leaderboard_enrollment_account_application_tests.rs"]
mod tests;
