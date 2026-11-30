//! terminate admitted OTA and cache-only schedule POSTs through their existing owners.
//!
//! common parsing and ordinary policy retain their typed dispatch ownership. The existing OTA and
//! schedule applications retain route selection, validation, cache access, serialization and
//! sender policy; these functions only connect exact completed responses to the shared sink.

use crate::http::{
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_cached_schedule_post_application::{
        OrdinaryCachedSchedulePost, execute_ordinary_cached_schedule_post,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_ota_manifest_application::{OrdinaryOtaManifest, execute_ordinary_ota_manifest},
    ordinary_schedule_read_application::OrdinaryCurrentServiceDatePort,
    ota_manifest::{OtaManifestEffects, OtaManifestJson},
    public_schedule_route_wire::PublicScheduleRouteStatusPort,
    public_schedule_service::{PublicScheduleCachePort, PublicScheduleService},
    public_schedule_wire::PublicScheduleLiveWire,
};

/// Borrow the two disjoint OTA and cache-only schedule owners for one parsed family dispatch.
pub struct OrdinaryOtaScheduleTerminalPorts<'ports, D, P, E> {
    pub service: &'ports PublicScheduleService,
    pub dates: &'ports mut D,
    pub schedule: &'ports mut P,
    pub ota_effects: &'ports E,
}

/// Advance one typed OTA/schedule dispatch through its two existing terminal owners.
pub async fn execute_ordinary_ota_schedule_terminal<'request, D, P, E, O>(
    dispatch: OrdinaryParsedDispatch<'request, OtaManifestJson>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryOtaScheduleTerminalPorts<'_, D, P, E>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, OtaManifestJson>>,
    OrdinaryTerminalError<O::Error>,
>
where
    D: OrdinaryCurrentServiceDatePort,
    P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
    P::LiveSnapshot: PublicScheduleLiveWire,
    E: OtaManifestEffects,
    O: BufferedResponseSink,
{
    let OrdinaryOtaScheduleTerminalPorts {
        service,
        dates,
        schedule,
        ota_effects,
    } = ports;
    // stop after the raw manifest owner writes or reports a typed failure
    let Some(dispatch) = execute_ordinary_ota_manifest_terminal(
        dispatch,
        environment,
        ota_effects,
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };
    // release only manifest fallthrough to the cache-only schedule owner
    execute_ordinary_cached_schedule_post_terminal(
        dispatch,
        environment,
        service,
        dates,
        schedule,
        freshness,
        output,
    )
}

/// execute and write only an exact admitted OTA manifest request.
pub async fn execute_ordinary_ota_manifest_terminal<'request, E, O>(
    dispatch: OrdinaryParsedDispatch<'request, OtaManifestJson>,
    environment: OrdinaryRuntimeEnvironment,
    effects: &E,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, OtaManifestJson>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: OtaManifestEffects,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_ota_manifest(request, environment, effects)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryOtaManifest::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryOtaManifest::Other(request) => Ok(Some(OrdinaryParsedDispatch::Admitted(request))),
    }
}

/// execute and write only an exact admitted cache-only schedule POST request.
pub fn execute_ordinary_cached_schedule_post_terminal<'request, T, D, P, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    service: &PublicScheduleService,
    dates: &mut D,
    ports: &mut P,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    D: OrdinaryCurrentServiceDatePort,
    P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
    P::LiveSnapshot: PublicScheduleLiveWire,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_cached_schedule_post(request, environment, service, dates, ports)
        .map_err(Error::Wire)?
    {
        OrdinaryCachedSchedulePost::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryCachedSchedulePost::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

#[cfg(test)]
#[path = "ordinary_ota_schedule_terminal_application_tests.rs"]
mod tests;
