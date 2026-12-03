//! terminate admitted cached WSF reads through their existing owner and buffered sink.
//!
//! ordinary parsing and policy retain every nonadmitted dispatch. The existing cached WSF
//! application retains route selection, cache reads, status sampling, serialization and response
//! metadata; this boundary only connects its completed response to the existing typed sink.

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
    jobs::wsf_vessel_model_cache::WsfVesselModelCacheRead,
};

use super::{
    bulletin_refresh::BulletinFreshness,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_cached_wsf::{OrdinaryWsfRead, execute_cached_wsf_read},
    wsf_public_route_wire::WsfPublicRouteStatusPort,
};

/// write one admitted cached WSF response or return its original dispatch owner unchanged.
pub fn execute_ordinary_cached_wsf_terminal<'request, T, B, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    vessels: &WsfVesselModelCacheRead,
    bulletins: &B,
    status: &mut S,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, O::Error>
where
    B: BulletinFreshness,
    S: WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_cached_wsf_read(request, environment, vessels, bulletins, status) {
        OrdinaryWsfRead::Response(response) => {
            response.write(freshness, output)?;
            Ok(None)
        }
        OrdinaryWsfRead::Other(request) => Ok(Some(OrdinaryParsedDispatch::Admitted(request))),
    }
}

#[cfg(test)]
#[path = "ordinary_cached_wsf_terminal_application_tests.rs"]
mod tests;
