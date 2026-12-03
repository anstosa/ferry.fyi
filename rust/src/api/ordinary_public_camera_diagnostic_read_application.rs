//! execute admitted public development camera diagnostic reads through existing typed owners.
//!
//! development admission and trusted rate inputs remain outside this boundary. The canonical
//! dispatcher retains the public GET guard and decoded route identity; the public diagnostic owner
//! retains limiter accounting, raw bytes, content type and privacy metadata. Public HEAD remains an
//! outer-middleware handoff because the registered source routes disable implicit HEAD.

use crate::http::{
    buffered_response::BufferedPlan,
    buffered_response_writer::BufferedResponseSink,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    rate_limit::Draft8Headers,
};

use super::{
    camera_diagnostic_dispatch::{
        CameraDiagnosticDispatch, CameraDiagnosticDispatchInput, CameraDiagnosticRoute,
        dispatch_camera_diagnostic,
    },
    camera_diagnostic_read_wire::{
        CameraDiagnosticRouteError, CameraDiagnosticWireMethod, CameraDiagnosticWireResponse,
    },
    camera_diagnostic_reads::{
        CameraDiagnosticReadEffects, CameraDiagnosticReadRate, DevelopmentCameraDiagnostics,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// a completed public diagnostic read retaining admitted and route-owned response fields.
pub struct OrdinaryPublicCameraDiagnosticReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub ordinary_rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: CameraDiagnosticWireResponse,
}

impl OrdinaryPublicCameraDiagnosticReadResponse<'_> {
    /// apply the registered GET-only raw sender without changing route metadata.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryPublicCameraDiagnosticReadResponsePlan<'body, 'headers> {
        let method = CameraDiagnosticWireMethod::Get;
        let buffered = self.response.buffered_plan(method, freshness);
        let content_type = buffered
            .as_ref()
            .is_none_or(|plan| !plan.strip_content_type)
            .then_some(self.response.metadata.content_type.as_str());
        let raw_body = buffered
            .is_none()
            .then(|| self.response.transmitted_body(method))
            .flatten();
        OrdinaryPublicCameraDiagnosticReadResponsePlan {
            buffered,
            content_type,
            raw_body,
            robots: self.response.metadata.x_robots_tag,
            status: self.response.metadata.status,
        }
    }

    /// lend the complete existing raw representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }

    /// lend the public debugger limiter headers in their existing append order.
    pub fn diagnostic_rate_headers(&self) -> &[Draft8Headers] {
        &self.response.metadata.rate_headers
    }
}

/// exact route-owned transmission fields beside an optional shared buffered plan.
pub struct OrdinaryPublicCameraDiagnosticReadResponsePlan<'body, 'headers> {
    pub buffered: Option<BufferedPlan<'body, 'headers>>,
    pub content_type: Option<&'body str>,
    pub raw_body: Option<&'body [u8]>,
    pub robots: Option<&'static str>,
    pub status: u16,
}

/// return HEAD, owner and unrelated routes to their original application owner unchanged.
pub enum OrdinaryPublicCameraDiagnosticRead<'request, T> {
    Response(OrdinaryPublicCameraDiagnosticReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// existing public limiter and read effects borrowed for one admitted request.
pub struct OrdinaryPublicCameraDiagnosticReadPorts<'ports, 'rate, E> {
    pub rate: CameraDiagnosticReadRate<'rate>,
    pub effects: &'ports E,
}

/// execute only one canonical public development diagnostic GET after ordinary admission.
pub async fn execute_ordinary_public_camera_diagnostic_read<'request, 'input, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryPublicCameraDiagnosticReadPorts<'_, '_, E>,
) -> Result<OrdinaryPublicCameraDiagnosticRead<'request, T>, CameraDiagnosticRouteError<E::Error>>
where
    E: CameraDiagnosticReadEffects,
{
    let resolution = request.resolution(environment);
    let CameraDiagnosticDispatch::Route(route) =
        dispatch_camera_diagnostic(&resolution, diagnostics, input)
    else {
        return Ok(OrdinaryPublicCameraDiagnosticRead::Other(request));
    };
    // retain only the dispatcher-proven public GET route and its existing owner
    let CameraDiagnosticRoute::PublicRead(route) = route else {
        return Ok(OrdinaryPublicCameraDiagnosticRead::Other(request));
    };
    let response = route.execute(ports.rate, ports.effects).await?;
    Ok(OrdinaryPublicCameraDiagnosticRead::Response(
        finish_public_camera_diagnostic_read(request, response),
    ))
}

/// execute and write the selected public diagnostic response, retaining unselected ownership.
pub async fn execute_ordinary_public_camera_diagnostic_terminal<'request, T, E, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'_>,
    ports: OrdinaryPublicCameraDiagnosticReadPorts<'_, '_, E>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, T>>,
    OrdinaryTerminalError<O::Error, CameraDiagnosticRouteError<E::Error>>,
>
where
    E: CameraDiagnosticReadEffects,
    O: BufferedResponseSink,
{
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_public_camera_diagnostic_read(
        request,
        environment,
        diagnostics,
        input,
        ports,
    )
    .await
    .map_err(OrdinaryTerminalError::Route)?
    {
        OrdinaryPublicCameraDiagnosticRead::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryPublicCameraDiagnosticRead::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// bind exact diagnostic metadata to already-admitted outer fields.
fn finish_public_camera_diagnostic_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: CameraDiagnosticWireResponse,
) -> OrdinaryPublicCameraDiagnosticReadResponse<'request> {
    let metadata = &response.metadata;
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryPublicCameraDiagnosticReadResponse {
        allow_origin: request.cors.origin,
        cache,
        ordinary_rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_public_camera_diagnostic_read_application_tests.rs"]
mod tests;
