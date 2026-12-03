//! execute admitted owner camera diagnostic reads through existing typed owners.
//!
//! development admission, authentication and trusted rate inputs remain outside this boundary.
//! existing owners retain owner gating, document and diagnostic service access, response bytes,
//! route-local rate headers, raw transmission semantics and wrapped owner-error behavior.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
};

use super::{
    camera_ai_read_application::CameraAiReadEffects,
    camera_ai_read_wire::{CameraAiReadMethod, CameraAiWireResponse},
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
    public_schedule_json::ScheduleWireError,
};

/// distinguish raw diagnostic effect failures from deterministic AI wire failures.
#[derive(Debug)]
pub enum OrdinaryCameraDiagnosticReadError<E> {
    Diagnostic(CameraDiagnosticRouteError<E>),
    Wire(ScheduleWireError),
}

enum OrdinaryCameraDiagnosticWireResponse {
    Diagnostic {
        method: CameraDiagnosticWireMethod,
        response: CameraDiagnosticWireResponse,
    },
    Ai {
        method: CameraAiReadMethod,
        response: CameraAiWireResponse,
    },
}

/// a completed owner diagnostic read retaining admitted and route-owned response fields.
pub struct OrdinaryCameraDiagnosticReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub ordinary_rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryCameraDiagnosticWireResponse,
}

impl OrdinaryCameraDiagnosticReadResponse<'_> {
    /// apply the selected raw sender or wrapped owner-error sender without changing headers.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryCameraDiagnosticReadResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryCameraDiagnosticWireResponse::Diagnostic { method, response } => {
                let buffered = response.buffered_plan(*method, freshness);
                let content_type = buffered
                    .as_ref()
                    .is_none_or(|plan| !plan.strip_content_type)
                    .then_some(response.metadata.content_type.as_str());
                let raw_body = buffered
                    .is_none()
                    .then(|| response.transmitted_body(*method))
                    .flatten();
                OrdinaryCameraDiagnosticReadResponsePlan {
                    buffered,
                    content_disposition: None,
                    content_length: None,
                    content_type,
                    raw_body,
                    robots: response.metadata.x_robots_tag,
                    x_content_type_options: None,
                    status: response.metadata.status,
                }
            }
            OrdinaryCameraDiagnosticWireResponse::Ai { method, response } => {
                let buffered = response.buffered_plan(*method, freshness);
                let content_type = buffered
                    .as_ref()
                    .is_none_or(|plan| !plan.strip_content_type)
                    .then_some(response.metadata.content_type.as_str());
                let raw_body = buffered
                    .is_none()
                    .then(|| response.transmitted_body(*method))
                    .flatten();
                OrdinaryCameraDiagnosticReadResponsePlan {
                    buffered,
                    content_disposition: response.metadata.content_disposition,
                    content_length: response.metadata.content_length,
                    content_type,
                    raw_body,
                    robots: response.metadata.x_robots_tag,
                    x_content_type_options: response.metadata.x_content_type_options,
                    status: response.metadata.status,
                }
            }
        }
    }

    /// lend the complete existing representation before method-specific suppression.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryCameraDiagnosticWireResponse::Diagnostic { response, .. } => {
                response.representation()
            }
            OrdinaryCameraDiagnosticWireResponse::Ai { response, .. } => response.representation(),
        }
    }

    /// lend the route-local limiter headers in their existing append order.
    pub fn diagnostic_rate_headers(&self) -> &[Draft8Headers] {
        match &self.response {
            OrdinaryCameraDiagnosticWireResponse::Diagnostic { response, .. } => {
                &response.metadata.rate_headers
            }
            OrdinaryCameraDiagnosticWireResponse::Ai { response, .. } => {
                &response.metadata.rate_headers
            }
        }
    }
}

/// exact route-owned transmission fields beside an optional shared buffered plan.
pub struct OrdinaryCameraDiagnosticReadResponsePlan<'body, 'headers> {
    pub buffered: Option<BufferedPlan<'body, 'headers>>,
    pub content_disposition: Option<&'body str>,
    pub content_length: Option<usize>,
    pub content_type: Option<&'body str>,
    pub raw_body: Option<&'body [u8]>,
    pub robots: Option<&'static str>,
    pub x_content_type_options: Option<&'static str>,
    pub status: u16,
}

/// return public, mutating and unrelated routes to their original owner unchanged.
pub enum OrdinaryCameraDiagnosticRead<'request, T> {
    Response(OrdinaryCameraDiagnosticReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// existing owner, limiter, status and read ports borrowed for one admitted request.
pub struct OrdinaryCameraDiagnosticReadPorts<'ports, 'identity, 'rate, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub rate: CameraDiagnosticReadRate<'rate>,
    pub status: &'ports mut S,
    pub effects: &'ports E,
}

/// execute one canonical owner diagnostic or AI read after ordinary admission.
pub async fn execute_ordinary_camera_diagnostic_read<'request, 'input, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraDiagnosticReadPorts<'_, '_, '_, E, S>,
) -> Result<
    OrdinaryCameraDiagnosticRead<'request, T>,
    OrdinaryCameraDiagnosticReadError<<E as CameraDiagnosticReadEffects>::Error>,
>
where
    E: CameraAiReadEffects + CameraDiagnosticReadEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    let CameraDiagnosticDispatch::Route(route) =
        dispatch_camera_diagnostic(&resolution, diagnostics, input)
    else {
        return Ok(OrdinaryCameraDiagnosticRead::Other(request));
    };
    let response = match route {
        CameraDiagnosticRoute::OwnerRead(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    ports.rate,
                    &mut *ports.status,
                    ports.effects,
                )
                .await
                .map_err(OrdinaryCameraDiagnosticReadError::Diagnostic)?;
            OrdinaryCameraDiagnosticWireResponse::Diagnostic { method, response }
        }
        CameraDiagnosticRoute::AiRead(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.effects,
                    ports.rate,
                )
                .await
                .map_err(OrdinaryCameraDiagnosticReadError::Wire)?;
            OrdinaryCameraDiagnosticWireResponse::Ai { method, response }
        }
        // retain public reads and every mutation with their existing application owners
        _ => return Ok(OrdinaryCameraDiagnosticRead::Other(request)),
    };
    Ok(OrdinaryCameraDiagnosticRead::Response(
        finish_camera_diagnostic_read(request, response),
    ))
}

/// Execute and write one exact admitted owner diagnostic or AI read.
pub async fn execute_ordinary_camera_diagnostic_read_terminal<'request, 'input, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraDiagnosticReadPorts<'_, '_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, T>>,
    OrdinaryTerminalError<
        O::Error,
        CameraDiagnosticRouteError<<E as CameraDiagnosticReadEffects>::Error>,
    >,
>
where
    E: CameraAiReadEffects + CameraDiagnosticReadEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome remains with its current middleware owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    // the existing read application alone selects authorized diagnostic and AI reads
    let selected =
        execute_ordinary_camera_diagnostic_read(request, environment, diagnostics, input, ports)
            .await
            .map_err(|error| match error {
                OrdinaryCameraDiagnosticReadError::Diagnostic(error) => Error::Route(error),
                OrdinaryCameraDiagnosticReadError::Wire(error) => Error::Wire(error),
            })?;
    match selected {
        OrdinaryCameraDiagnosticRead::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryCameraDiagnosticRead::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// bind exact route metadata to already-admitted outer fields.
fn finish_camera_diagnostic_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: OrdinaryCameraDiagnosticWireResponse,
) -> OrdinaryCameraDiagnosticReadResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryCameraDiagnosticWireResponse::Diagnostic { response, .. } => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryCameraDiagnosticWireResponse::Ai { response, .. } => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryCameraDiagnosticReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        ordinary_rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_camera_diagnostic_read_application_tests.rs"]
mod tests;
