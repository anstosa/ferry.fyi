//! Connect parsed ordinary ingress to its existing terminal middleware owners.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        router_options::{RouterOptionsPrivacy, write_router_options},
    },
    jobs::wsf_vessel_model_cache::WsfVesselModelCacheRead,
};

use super::{
    bulletin_refresh::BulletinFreshness,
    ordinary_api_dispatch::{
        OrdinaryApiResolutionKind, OrdinaryChildOptionsMatch, OrdinaryRuntimeEnvironment,
        match_ordinary_child_options,
    },
    ordinary_cached_wsf_terminal_application::execute_ordinary_cached_wsf_terminal,
    ordinary_development_guard_application::{
        OrdinaryDevelopmentGuard, execute_ordinary_development_guard,
    },
    ordinary_ingress_policy_wire::{
        OrdinaryTopLevelNotFound, finalize_ordinary_options_child_fallback,
        finalize_ordinary_top_level_not_found,
    },
    ordinary_options_child::ordinary_options_local_path,
    public_schedule_json::ScheduleWireError,
    wsf_public_route_wire::WsfPublicRouteStatusPort,
};

/// Preserve existing serialization failures separately from the held sink's failures.
#[derive(Debug)]
pub enum OrdinaryTerminalError<E, Route = std::convert::Infallible> {
    Wire(ScheduleWireError),
    Route(Route),
    Output(E),
}

/// Write a parsed terminal or a source-owned middleware end before any handler executes.
pub fn execute_ordinary_intake_terminal<'request, T, O: BufferedResponseSink>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    status: impl FnOnce() -> WsfStatus,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>> {
    use OrdinaryTerminalError as Error;
    let request = match dispatch {
        OrdinaryParsedDispatch::Terminal { ingress, response } => {
            response
                .write(ingress.selection().strict_transport_security, output)
                .map_err(Error::Output)?;
            return Ok(None);
        }
        OrdinaryParsedDispatch::Admitted(request) => request,
        // held preflight and inconsistent selection retain the original parser owner
        held @ (OrdinaryParsedDispatch::PreflightHeld { .. }
        | OrdinaryParsedDispatch::InconsistentSelection(_)) => return Ok(Some(held)),
    };
    let kind = request.resolution(environment).kind();
    // features and dev alert have method-local handlers only and no inherited auth
    if matches!(
        kind,
        OrdinaryApiResolutionKind::Preflight | OrdinaryApiResolutionKind::Unmatched
    ) {
        let target = request.ingress().request().target;
        let mounted = ordinary_options_local_path(target, "/api/features")
            .map(|local| ("/api/features", local))
            .or_else(|| {
                // the public camera guard was already selected with higher precedence
                (environment == OrdinaryRuntimeEnvironment::Development)
                    .then(|| ordinary_options_local_path(target, "/api/debug"))
                    .flatten()
                    .map(|local| ("/api/debug", local))
            });
        // automatic options cannot execute route-local auth or alert effects
        if let Some((mount, local)) = mounted {
            let matched = if kind == OrdinaryApiResolutionKind::Preflight {
                match_ordinary_child_options(mount, local, environment)
            } else {
                OrdinaryChildOptionsMatch::Unmatched
            };
            return finish_unguarded_child_options(request, matched, status, output);
        }
    }
    let remaining = match kind {
        OrdinaryApiResolutionKind::DevelopmentGuard(_) => {
            match execute_ordinary_development_guard(request, environment) {
                OrdinaryDevelopmentGuard::End(response) => {
                    response.write(output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryDevelopmentGuard::Other(request) => request,
            }
        }
        OrdinaryApiResolutionKind::Unmatched | OrdinaryApiResolutionKind::Preflight => {
            // the existing not-found owner alone decides whether a child router remains
            match finalize_ordinary_top_level_not_found(request, environment, status)
                .map_err(Error::Wire)?
            {
                OrdinaryTopLevelNotFound::Terminal(terminal) => {
                    terminal
                        .response
                        .write(terminal.strict_transport_security, output)
                        .map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryTopLevelNotFound::Other(request) => request,
            }
        }
        // canonical endpoints and mismatched environments keep their owners
        OrdinaryApiResolutionKind::Endpoint(_)
        | OrdinaryApiResolutionKind::NotOrdinaryApi
        | OrdinaryApiResolutionKind::EnvironmentMismatch => request,
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

/// Settle automatic OPTIONS where no router-level middleware remains.
fn finish_unguarded_child_options<'request, T, O: BufferedResponseSink>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    matched: OrdinaryChildOptionsMatch,
    wsf_status: impl FnOnce() -> WsfStatus,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>> {
    use OrdinaryChildOptionsMatch as Match;
    use OrdinaryTerminalError as Error;
    // keep unsupported methods held rather than inventing a source response
    match matched {
        Match::Held => return Ok(Some(OrdinaryParsedDispatch::Admitted(request))),
        Match::Matched(methods) => write_router_options(
            request.ingress(),
            methods,
            request.rate_headers.as_ref(),
            RouterOptionsPrivacy::Inherit,
            output,
        )
        .map_err(Error::Output)?,
        fallback @ (Match::Unmatched | Match::InvalidParameter) => {
            let hsts = request.ingress().selection().strict_transport_security;
            let response = finalize_ordinary_options_child_fallback(
                request,
                matches!(fallback, Match::InvalidParameter),
                wsf_status,
            )
            .map_err(Error::Wire)?;
            response.write(hsts, output).map_err(Error::Output)?;
        }
    }
    Ok(None)
}

/// Complete the ordinary synchronous middleware and cached read path before async ownership.
pub fn execute_ordinary_sync_terminal<'request, T, B, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    vessels: &WsfVesselModelCacheRead,
    bulletins: &B,
    status: &mut S,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    B: BulletinFreshness,
    S: WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    // the cached owner only acts on an admitted canonical endpoint, so terminal policy and
    // guard outcomes reach intake unchanged; a cache hit needs only one route resolution
    let Some(dispatch) = execute_ordinary_cached_wsf_terminal(
        dispatch,
        environment,
        vessels,
        bulletins,
        status,
        freshness,
        output,
    )
    .map_err(OrdinaryTerminalError::Output)?
    else {
        return Ok(None);
    };
    execute_ordinary_intake_terminal(dispatch, environment, || status.wsf_status(), output)
}
