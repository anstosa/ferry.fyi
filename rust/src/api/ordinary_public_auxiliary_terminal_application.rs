//! Compose public ads and development camera reads behind one ordinary terminal owner.
//!
//! The global ordinary parser remains authoritative for both families. Ads retain their
//! authentication, origin, and JSON owners; camera reads retain development admission, their
//! independent limiter, and raw-response sender.

use js_json_text::Json;

use crate::http::{
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    ad_exposure_route::AdExposureEffects,
    ad_mutation_route::AdMutationEffects,
    camera_diagnostic_dispatch::CameraDiagnosticDispatchInput,
    camera_diagnostic_read_wire::CameraDiagnosticRouteError,
    camera_diagnostic_reads::{CameraDiagnosticReadEffects, DevelopmentCameraDiagnostics},
    ordinary_ads_application::OrdinaryPublicAdsPorts,
    ordinary_ads_terminal_application::execute_ordinary_public_ads_terminal,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_public_camera_diagnostic_read_application::{
        OrdinaryPublicCameraDiagnosticReadPorts, execute_ordinary_public_camera_diagnostic_terminal,
    },
};

/// Borrow both disjoint public auxiliary effect families for one admitted request.
pub struct OrdinaryPublicAuxiliaryTerminalPorts<
    'ports,
    'decision,
    'identity,
    'origin,
    'rate,
    A,
    M,
    S,
    C,
> {
    pub ads: OrdinaryPublicAdsPorts<'ports, 'decision, 'identity, 'origin, A, M, S>,
    pub camera: OrdinaryPublicCameraDiagnosticReadPorts<'ports, 'rate, C>,
}

/// Keep the existing development admission and decoded camera input together.
pub struct OrdinaryPublicAuxiliaryCameraInput<'request> {
    pub diagnostics: DevelopmentCameraDiagnostics,
    pub input: CameraDiagnosticDispatchInput<'request>,
}

/// Execute at most one selected public ads or camera-diagnostic terminal.
pub async fn execute_ordinary_public_auxiliary_terminal<'request, J, A, M, S, C, O>(
    dispatch: OrdinaryParsedDispatch<'request, J::Node>,
    environment: OrdinaryRuntimeEnvironment,
    json: &J,
    camera_input: OrdinaryPublicAuxiliaryCameraInput<'_>,
    ports: OrdinaryPublicAuxiliaryTerminalPorts<'_, '_, '_, '_, '_, A, M, S, C>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, J::Node>>,
    OrdinaryTerminalError<O::Error, CameraDiagnosticRouteError<C::Error>>,
>
where
    J: Json,
    A: AdExposureEffects,
    M: AdMutationEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    C: CameraDiagnosticReadEffects,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    let OrdinaryPublicAuxiliaryTerminalPorts { ads, camera } = ports;
    // public ads have the earlier installed family owner and stop this chain when selected
    let Some(dispatch) =
        execute_ordinary_public_ads_terminal(dispatch, environment, json, ads, freshness, output)
            .await
            // widen only the ads terminal's impossible route-error slot
            .map_err(|error| match error {
                Error::Wire(error) => Error::Wire(error),
                Error::Output(error) => Error::Output(error),
                Error::Route(never) => match never {},
            })?
    else {
        return Ok(None);
    };

    // only an untouched request may reach the separately gated development camera owner
    execute_ordinary_public_camera_diagnostic_terminal(
        dispatch,
        environment,
        camera_input.diagnostics,
        camera_input.input,
        camera,
        freshness,
        output,
    )
    .await
}

#[cfg(test)]
#[path = "ordinary_public_auxiliary_terminal_application_tests.rs"]
mod tests;
