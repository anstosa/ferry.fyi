//! terminate an admitted fare quote through its existing public owner and shared sink.
//!
//! common parsing, ordinary policy, canonical dispatch, decoded JSON ownership, nested fare
//! limiting, held query effects and response serialization remain in the existing application.
//! This boundary only connects an exact completed quote response to the shared buffered writer.

use js_json_text::Json;

use crate::http::{
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_fare_quote_application::{
        OrdinaryFareQuoteApplication, OrdinaryFareQuotePorts, execute_ordinary_fare_quote,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_fare_catalog_service::PublicFareQueryEffects,
    public_fare_route::PublicFareRouteStatusPort,
    public_nonwsf_dispatch::PublicNonWsfDispatchInput,
};

/// execute and write only an exact admitted fare-quote request.
pub async fn execute_ordinary_fare_quote_terminal<'request, J, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, J::Node>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    json: &J,
    ports: OrdinaryFareQuotePorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, J::Node>>, OrdinaryTerminalError<O::Error>>
where
    J: Json,
    E: PublicFareQueryEffects + Send + 'static,
    S: PublicFareRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_fare_quote(request, environment, input, json, ports)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryFareQuoteApplication::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryFareQuoteApplication::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

#[cfg(test)]
#[path = "ordinary_fare_quote_terminal_application_tests.rs"]
mod tests;
