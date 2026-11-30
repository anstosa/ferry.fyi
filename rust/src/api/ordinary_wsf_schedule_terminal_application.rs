//! terminate admitted WSF schedule and terminal reads through their existing typed owners.
//!
//! ordinary parsing and policy retain every nonadmitted dispatch. Canonical WSF family selection
//! grants custody to exactly one schedule or terminal owner and leaves every other admitted request
//! unchanged. Existing response writers retain all header and body behavior, while terminal dock
//! and bulletin effects remain behind their established ports.

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
    persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlTransport,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_cached_wsf::{OrdinaryWsfRead, TerminalWsfReadPorts, execute_terminal_wsf_read},
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_schedule_read_application::{
        OrdinaryCurrentServiceDatePort, OrdinaryScheduleRead, execute_ordinary_schedule_read,
    },
    public_schedule_route_wire::{PublicScheduleRouteErrorPort, PublicScheduleRouteStatusPort},
    public_schedule_service::{PublicScheduleActivePort, PublicScheduleService},
    public_schedule_wire::PublicScheduleLiveWire,
    wsf_public_route_wire::WsfPublicRouteStatusPort,
    wsf_terminal_public_wire::WsfTerminalPublicDockWarning,
};

/// existing schedule and terminal owners borrowed for one admitted dispatch.
pub struct OrdinaryWsfScheduleTerminalPorts<'ports, D, P, A, Q, W, S> {
    pub schedule_service: &'ports PublicScheduleService,
    pub dates: &'ports mut D,
    pub schedule: &'ports mut P,
    pub terminals: &'ports WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    pub docks: &'ports mut Q,
    pub warn: &'ports mut W,
    pub bulletin_authority: &'ports mut A,
    pub terminal_status: &'ports mut S,
}

/// write one canonical admitted schedule or terminal read and retain every other dispatch.
pub async fn execute_ordinary_wsf_schedule_terminal<
    'request,
    T,
    D,
    P,
    A,
    Q,
    W,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryWsfScheduleTerminalPorts<'_, D, P, A, Q, W, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    D: OrdinaryCurrentServiceDatePort,
    P: PublicScheduleActivePort
        + PublicScheduleRouteStatusPort
        + PublicScheduleRouteErrorPort<
            <P as crate::jobs::public_schedule_historical_read::PublicScheduleHistoricalPort>::Error,
        >,
    P::LiveSnapshot: PublicScheduleLiveWire,
    A: WsfBulletinNormalizationAuthority,
    Q: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
    S: WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome stays with its current terminal owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    let resolution = request.resolution(environment);
    // canonical dispatch chooses exactly one owner before any selected read can start effects
    let family = match super::wsf_ordinary_dispatch::dispatch_wsf_ordinary(
        &resolution,
        super::wsf_ordinary_dispatch::WsfOrdinaryDispatchInput::default(),
    ) {
        super::wsf_ordinary_dispatch::WsfOrdinaryDispatch::Route(route) => route.family(),
        super::wsf_ordinary_dispatch::WsfOrdinaryDispatch::Handoff(_) => {
            return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
        }
    };

    // invoke exactly the schedule or terminal application selected by the canonical family
    let remaining = match family {
        super::wsf_ordinary_dispatch::WsfOrdinaryRouteFamily::CurrentSchedule
        | super::wsf_ordinary_dispatch::WsfOrdinaryRouteFamily::DatedSchedule => {
            match execute_ordinary_schedule_read(
                request,
                environment,
                ports.schedule_service,
                ports.dates,
                ports.schedule,
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryScheduleRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryScheduleRead::Other(request) => request,
            }
        }
        super::wsf_ordinary_dispatch::WsfOrdinaryRouteFamily::TerminalDirectory
        | super::wsf_ordinary_dispatch::WsfOrdinaryRouteFamily::TerminalDetail => {
            match execute_terminal_wsf_read(
                request,
                environment,
                TerminalWsfReadPorts {
                    terminals: ports.terminals,
                    docks: ports.docks,
                    warn: ports.warn,
                    bulletin_authority: ports.bulletin_authority,
                },
                ports.terminal_status,
            )
            .await
            {
                OrdinaryWsfRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryWsfRead::Other(request) => request,
            }
        }
        // every other WSF family retains its existing application owner and admitted request
        _ => request,
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

#[cfg(test)]
#[path = "ordinary_wsf_schedule_terminal_application_tests.rs"]
mod tests;
