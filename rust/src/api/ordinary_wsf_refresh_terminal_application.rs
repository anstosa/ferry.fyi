//! terminate completed admitted WSF refreshes while preserving pending task custody.
//!
//! ordinary policy and canonical refresh admission remain in their existing owners. This boundary
//! writes only an already-completed refresh response; join waiters, unique start tasks and their
//! receipts remain inside the existing typed `WsfRefreshApplication` decision for a supervisor.

use crate::http::{
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    bulletin_refresh::{BulletinFreshness, BulletinRefreshGate},
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_wsf_refresh_application::{WsfRefreshApplication, begin_wsf_refresh},
    vessel_refresh::VesselRefreshGate,
    wsf_public_route_wire::WsfPublicRouteStatusPort,
};

/// existing refresh gates, freshness view and final status borrowed for one admission.
pub struct OrdinaryWsfRefreshTerminalPorts<'ports, B, S> {
    pub vessel_gate: &'ports VesselRefreshGate,
    pub bulletin_gate: &'ports BulletinRefreshGate,
    pub bulletins: &'ports B,
    pub status: &'ports mut S,
}

/// pending refresh custody or an untouched parsed dispatch from another owner.
pub type OrdinaryWsfRefreshTerminalHandoff<'request, T> =
    Result<WsfRefreshApplication<'request, T>, OrdinaryParsedDispatch<'request, T>>;

/// write a ready refresh or return its exact pending decision or original dispatch owner.
pub fn execute_ordinary_wsf_refresh_terminal<'request, T, B, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryWsfRefreshTerminalPorts<'_, B, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryWsfRefreshTerminalHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    B: BulletinFreshness,
    S: WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(Err(dispatch)));
    };
    match begin_wsf_refresh(
        request,
        environment,
        ports.vessel_gate,
        ports.bulletin_gate,
        ports.bulletins,
        ports.status,
    ) {
        WsfRefreshApplication::Ready(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        pending @ (WsfRefreshApplication::Join(_) | WsfRefreshApplication::Start { .. }) => {
            Ok(Some(Ok(pending)))
        }
        WsfRefreshApplication::Other(request) => {
            Ok(Some(Err(OrdinaryParsedDispatch::Admitted(request))))
        }
    }
}

#[cfg(test)]
#[path = "ordinary_wsf_refresh_terminal_application_tests.rs"]
mod tests;
