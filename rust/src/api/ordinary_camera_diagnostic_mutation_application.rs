//! execute admitted owner camera document and capture mutations through existing typed owners.
//!
//! development admission and diagnostic JSON decoding remain outside this boundary. Existing
//! route owners retain owner authorization, limiter order, validation, service containment,
//! response bytes and raw-versus-buffered sender behavior.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
};

use super::{
    camera_capture_mutation::{CameraCaptureMutationEffects, CameraCaptureRateInput},
    camera_capture_mutation_wire::CameraCaptureMutationWireResponse,
    camera_diagnostic_dispatch::{
        CameraDiagnosticDispatchInput, CameraDiagnosticExistingMutationRoute,
        select_camera_diagnostic_mutation,
    },
    camera_diagnostic_document_mutation::{
        CameraDiagnosticDocumentMutationEffects, CameraDiagnosticRateInput,
    },
    camera_diagnostic_document_mutation_wire::{
        CameraDiagnosticDocumentMutationRouteError, CameraDiagnosticDocumentMutationWireResponse,
    },
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// distinguish held document failures from deterministic capture serialization failures.
#[derive(Debug)]
pub enum OrdinaryCameraDiagnosticMutationError<E> {
    Document(CameraDiagnosticDocumentMutationRouteError<E>),
    Wire(ScheduleWireError),
}

/// identify which existing diagnostic mutation owner completed the request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryCameraDiagnosticMutationKind {
    Document,
    Capture,
}

enum OrdinaryCameraDiagnosticMutationWireResponse {
    Document(CameraDiagnosticDocumentMutationWireResponse),
    Capture(CameraCaptureMutationWireResponse),
}

/// a completed diagnostic mutation retaining admitted and route-owned response fields.
pub struct OrdinaryCameraDiagnosticMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryCameraDiagnosticMutationKind,
    pub ordinary_rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryCameraDiagnosticMutationWireResponse,
}

impl OrdinaryCameraDiagnosticMutationResponse<'_> {
    /// apply the existing raw debugger or buffered owner-error sender without changing metadata.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryCameraDiagnosticMutationResponsePlan<'body, 'headers> {
        let (buffered, content_type, raw_body, robots, status) = match &self.response {
            OrdinaryCameraDiagnosticMutationWireResponse::Document(response) => {
                let buffered = response.buffered_plan(freshness);
                let content_type = buffered
                    .as_ref()
                    .is_none_or(|plan| !plan.strip_content_type)
                    .then_some(response.metadata.content_type);
                let raw_body = buffered.is_none().then_some(response.representation());
                (
                    buffered,
                    content_type,
                    raw_body,
                    response.metadata.x_robots_tag,
                    response.metadata.status,
                )
            }
            OrdinaryCameraDiagnosticMutationWireResponse::Capture(response) => {
                let buffered = response.buffered_plan(freshness);
                let content_type = buffered
                    .as_ref()
                    .is_none_or(|plan| !plan.strip_content_type)
                    .then_some(response.metadata.content_type);
                let raw_body = buffered.is_none().then_some(response.representation());
                (
                    buffered,
                    content_type,
                    raw_body,
                    response.metadata.x_robots_tag,
                    response.metadata.status,
                )
            }
        };
        OrdinaryCameraDiagnosticMutationResponsePlan {
            buffered,
            content_type,
            raw_body,
            robots,
            status,
        }
    }

    /// lend the complete existing representation before sender selection.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryCameraDiagnosticMutationWireResponse::Document(response) => {
                response.representation()
            }
            OrdinaryCameraDiagnosticMutationWireResponse::Capture(response) => {
                response.representation()
            }
        }
    }

    /// lend route-local limiter headers in their existing append order.
    pub fn diagnostic_rate_headers(&self) -> &[Draft8Headers] {
        match &self.response {
            OrdinaryCameraDiagnosticMutationWireResponse::Document(response) => {
                &response.metadata.rate_headers
            }
            OrdinaryCameraDiagnosticMutationWireResponse::Capture(response) => {
                &response.metadata.rate_headers
            }
        }
    }
}

/// exact route-owned transmission fields beside an optional shared buffered plan.
pub struct OrdinaryCameraDiagnosticMutationResponsePlan<'body, 'headers> {
    pub buffered: Option<BufferedPlan<'body, 'headers>>,
    pub content_type: Option<&'static str>,
    pub raw_body: Option<&'body [u8]>,
    pub robots: Option<&'static str>,
    pub status: u16,
}

/// return reads, AI mutations and unrelated routes to their original owners unchanged.
pub enum OrdinaryCameraDiagnosticMutation<'request, 'input, T> {
    Response(OrdinaryCameraDiagnosticMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: CameraDiagnosticDispatchInput<'input>,
    },
}

/// one nonterminal parser outcome retaining its independently decoded camera sidecar.
pub struct OrdinaryCameraDiagnosticMutationHandoff<'request, 'input, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: CameraDiagnosticDispatchInput<'input>,
}

/// existing owner, limiter, status and held service ports for one admitted mutation.
pub struct OrdinaryCameraDiagnosticMutationPorts<'ports, 'identity, D, C, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub limits: &'ports CameraDiagnosticRateLimits,
    pub document_rate: CameraDiagnosticRateInput,
    pub capture_rate: CameraCaptureRateInput,
    pub document_effects: &'ports D,
    pub capture_effects: &'ports C,
    pub status: &'ports mut S,
}

/// execute one canonical document or capture mutation after ordinary admission.
pub async fn execute_ordinary_camera_diagnostic_mutation<'request, 'input, T, D, C, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraDiagnosticMutationPorts<'_, '_, D, C, S>,
) -> Result<
    OrdinaryCameraDiagnosticMutation<'request, 'input, T>,
    OrdinaryCameraDiagnosticMutationError<D::MutationError>,
>
where
    D: CameraDiagnosticDocumentMutationEffects,
    C: CameraCaptureMutationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer input only after exact document-or-capture selection
    let route = match select_camera_diagnostic_mutation(&resolution, diagnostics, input) {
        Ok(route) => route,
        Err(input) => {
            return Ok(OrdinaryCameraDiagnosticMutation::Other { request, input });
        }
    };
    // enter only the two typed mutation owners selected for this application boundary
    let (kind, response) = match route {
        CameraDiagnosticExistingMutationRoute::Document(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    ports.limits,
                    ports.document_rate,
                    ports.document_effects,
                    &mut *ports.status,
                )
                .await
                .map_err(OrdinaryCameraDiagnosticMutationError::Document)?;
            (
                OrdinaryCameraDiagnosticMutationKind::Document,
                OrdinaryCameraDiagnosticMutationWireResponse::Document(response),
            )
        }
        CameraDiagnosticExistingMutationRoute::Capture(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    ports.limits,
                    ports.capture_rate,
                    ports.capture_effects,
                    &mut *ports.status,
                )
                .await
                .map_err(OrdinaryCameraDiagnosticMutationError::Wire)?;
            (
                OrdinaryCameraDiagnosticMutationKind::Capture,
                OrdinaryCameraDiagnosticMutationWireResponse::Capture(response),
            )
        }
    };
    Ok(OrdinaryCameraDiagnosticMutation::Response(
        finish_camera_diagnostic_mutation(request, kind, response),
    ))
}

/// Execute and write one admitted document or capture mutation after its existing owner completes.
pub async fn execute_ordinary_camera_diagnostic_mutation_terminal<'request, 'input, T, D, C, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraDiagnosticMutationPorts<'_, '_, D, C, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryCameraDiagnosticMutationHandoff<'request, 'input, T>>,
    OrdinaryTerminalError<O::Error, CameraDiagnosticDocumentMutationRouteError<D::MutationError>>,
>
where
    D: CameraDiagnosticDocumentMutationEffects,
    C: CameraCaptureMutationEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned or already-terminal outcome retains decoded input custody
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryCameraDiagnosticMutationHandoff {
                dispatch,
                input,
            }));
        }
    };
    // the existing application retains canonical dispatch and every held mutation effect
    let application = execute_ordinary_camera_diagnostic_mutation(
        request,
        environment,
        diagnostics,
        input,
        ports,
    )
    .await
    .map_err(|error| match error {
        OrdinaryCameraDiagnosticMutationError::Document(error) => Error::Route(error),
        OrdinaryCameraDiagnosticMutationError::Wire(error) => Error::Wire(error),
    })?;
    // write only a completed route response and return every other owner unchanged
    match application {
        OrdinaryCameraDiagnosticMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryCameraDiagnosticMutation::Other { request, input } => {
            Ok(Some(OrdinaryCameraDiagnosticMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind exact route metadata to the already-admitted outer response fields.
fn finish_camera_diagnostic_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryCameraDiagnosticMutationKind,
    response: OrdinaryCameraDiagnosticMutationWireResponse,
) -> OrdinaryCameraDiagnosticMutationResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryCameraDiagnosticMutationWireResponse::Document(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryCameraDiagnosticMutationWireResponse::Capture(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryCameraDiagnosticMutationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        kind,
        ordinary_rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_camera_diagnostic_mutation_application_tests.rs"]
pub(super) mod tests;
