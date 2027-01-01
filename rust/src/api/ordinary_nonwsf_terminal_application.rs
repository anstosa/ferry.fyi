//! Terminate admitted ordinary public non-WSF reads through their exact existing owner.
//!
//! Canonical dispatch selects one route family before any effect starts. Each selected owner
//! retains its validation, privacy projection, serialization, and final buffered output plan.

use std::sync::Arc;

use crate::http::{
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch, rate_limit::IpPartition,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_public_leaderboard_application::{
        OrdinaryPublicLeaderboardRead, execute_ordinary_public_leaderboard_read,
    },
    ordinary_public_nonwsf_application::{
        OrdinaryPublicFareCatalogPorts, OrdinaryPublicNonWsfRead,
        execute_ordinary_public_fare_catalog_read, execute_ordinary_public_feature_read,
    },
    public_fare_catalog_service::PublicFareQueryEffects,
    public_fare_route::{PublicFareRoute, PublicFareRouteStatusPort},
    public_feature_read::PublicFeatureReadEffects,
    public_leaderboard_read::PublicLeaderboardReadEffects,
    public_nonwsf_dispatch::{
        PublicNonWsfDispatch, PublicNonWsfDispatchInput, PublicNonWsfRouteFamily,
        dispatch_public_nonwsf,
    },
};

/// Existing owners and inert runtime ports needed by the selected public read.
pub struct OrdinaryNonWsfTerminalPorts<'ports, F, E, FS, S> {
    pub fare_owner: &'ports PublicFareRoute,
    pub fare_effects: Arc<F>,
    pub fare_status: &'ports mut FS,
    pub public_effects: &'ports mut E,
    pub status: &'ports mut S,
    pub trusted_partition: IpPartition,
    pub partition_digest: [u8; 6],
    pub now_ms: u64,
}

/// Execute and write only the canonical non-WSF read selected after ordinary admission.
pub async fn execute_ordinary_nonwsf_terminal<'request, T, F, E, FS, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    ports: OrdinaryNonWsfTerminalPorts<'_, F, E, FS, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    F: PublicFareQueryEffects + Send + 'static,
    E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
    FS: PublicFareRouteStatusPort,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome stays with its current terminal owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    let resolution = request.resolution(environment);
    // canonical dispatch decides one owner before any selected application can start effects
    let family = match dispatch_public_nonwsf(&resolution, input) {
        PublicNonWsfDispatch::Route(route) => route.family(),
        PublicNonWsfDispatch::Handoff(_) => {
            return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
        }
    };

    // invoke exactly one application owner selected by the canonical endpoint family
    let remaining = match family {
        PublicNonWsfRouteFamily::FareCatalog => {
            match execute_ordinary_public_fare_catalog_read(
                request,
                environment,
                input,
                OrdinaryPublicFareCatalogPorts {
                    owner: ports.fare_owner,
                    effects: ports.fare_effects,
                    trusted_partition: ports.trusted_partition,
                    partition_digest: ports.partition_digest,
                    now_ms: ports.now_ms,
                    status: ports.fare_status,
                },
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryPublicNonWsfRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryPublicNonWsfRead::Other(request) => request,
            }
        }
        PublicNonWsfRouteFamily::Features => {
            match execute_ordinary_public_feature_read(
                request,
                environment,
                input,
                ports.public_effects,
                || (ports.status)(),
            )
            .await
            {
                OrdinaryPublicNonWsfRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryPublicNonWsfRead::Other(request) => request,
            }
        }
        PublicNonWsfRouteFamily::TerminalLeaderboard
        | PublicNonWsfRouteFamily::VesselLeaderboard => {
            match execute_ordinary_public_leaderboard_read(
                request,
                environment,
                input,
                ports.public_effects,
                || (ports.status)(),
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryPublicLeaderboardRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryPublicLeaderboardRead::Other(request) => request,
            }
        }
        // route-specific transports retain their own terminal ownership
        PublicNonWsfRouteFamily::FareQuote | PublicNonWsfRouteFamily::WeatherAdvisories => request,
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

#[cfg(test)]
#[path = "ordinary_nonwsf_terminal_application_tests.rs"]
mod tests;
