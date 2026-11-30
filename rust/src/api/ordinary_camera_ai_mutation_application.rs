//! execute admitted owner camera AI mutations through the existing typed owner.
//!
//! development admission, authentication and common JSON decoding remain outside this boundary.
//! the canonical dispatcher retains operation and typed-confirmation identity while the existing
//! route owner retains limiter order, confirmation policy, held effects, bytes and sender behavior.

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
    camera_ai_mutation::{
        CameraAiMutationAdmission, CameraAiMutationEffects, CameraAiMutationResponse,
    },
    camera_diagnostic_dispatch::{CameraDiagnosticDispatchInput, select_camera_ai_mutation},
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// a completed owner AI mutation retaining admitted and route-owned response fields.
pub struct OrdinaryCameraAiMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub ordinary_rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: CameraAiMutationResponse,
}

impl OrdinaryCameraAiMutationResponse<'_> {
    /// apply the existing raw debugger or buffered middleware sender without changing metadata.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryCameraAiMutationResponsePlan<'body, 'headers> {
        let buffered = self.response.buffered_plan(freshness);
        let content_type = buffered
            .as_ref()
            .is_none_or(|plan| !plan.strip_content_type)
            .then_some(CameraAiMutationResponse::CONTENT_TYPE);
        let raw_body = buffered.is_none().then_some(self.response.representation());
        OrdinaryCameraAiMutationResponsePlan {
            buffered,
            content_type,
            raw_body,
            robots: self.response.x_robots_tag,
            status: self.response.status,
        }
    }

    /// lend the complete route-owned representation before sender selection.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }

    /// lend the owner-AI limiter headers in their existing append order.
    pub fn diagnostic_rate_headers(&self) -> &[Draft8Headers] {
        &self.response.rate_headers
    }
}

/// exact route-owned transmission fields beside an optional shared buffered plan.
pub struct OrdinaryCameraAiMutationResponsePlan<'body, 'headers> {
    pub buffered: Option<BufferedPlan<'body, 'headers>>,
    pub content_type: Option<&'static str>,
    pub raw_body: Option<&'body [u8]>,
    pub robots: Option<&'static str>,
    pub status: u16,
}

/// return reads and other camera mutations to their original owners unchanged.
pub enum OrdinaryCameraAiMutation<'request, 'input, T> {
    Response(OrdinaryCameraAiMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: CameraDiagnosticDispatchInput<'input>,
    },
}

/// one nonterminal parser outcome retaining its independently decoded camera sidecar.
pub struct OrdinaryCameraAiMutationHandoff<'request, 'input, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: CameraDiagnosticDispatchInput<'input>,
}

/// existing owner, trusted limiter, status and held AI ports for one admitted request.
pub struct OrdinaryCameraAiMutationPorts<'ports, 'identity, 'rate, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub admission: CameraAiMutationAdmission<'rate>,
    pub status: &'ports mut S,
    pub effects: &'ports E,
}

/// execute only the canonical crop, start and reset mutations after ordinary admission.
pub async fn execute_ordinary_camera_ai_mutation<'request, 'input, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraAiMutationPorts<'_, '_, '_, E, S>,
) -> Result<OrdinaryCameraAiMutation<'request, 'input, T>, ScheduleWireError>
where
    E: CameraAiMutationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer input only after exact ai-mutation selection
    let route = match select_camera_ai_mutation(&resolution, diagnostics, input) {
        Ok(route) => route,
        Err(input) => return Ok(OrdinaryCameraAiMutation::Other { request, input }),
    };
    let response = route
        .execute(
            ports.authorizer,
            ports.user,
            ports.admission,
            &mut *ports.status,
            ports.effects,
        )
        .await?;
    Ok(OrdinaryCameraAiMutation::Response(
        finish_camera_ai_mutation(request, response),
    ))
}

/// Execute and write one admitted camera AI mutation after its existing owner completes.
pub async fn execute_ordinary_camera_ai_mutation_terminal<'request, 'input, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraAiMutationPorts<'_, '_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryCameraAiMutationHandoff<'request, 'input, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: CameraAiMutationEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned or already-terminal outcome retains decoded input custody
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => return Ok(Some(OrdinaryCameraAiMutationHandoff { dispatch, input })),
    };
    // the existing application retains canonical dispatch and every held AI effect
    match execute_ordinary_camera_ai_mutation(request, environment, diagnostics, input, ports)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryCameraAiMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryCameraAiMutation::Other { request, input } => {
            Ok(Some(OrdinaryCameraAiMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind exact route metadata to the already-admitted outer response fields.
fn finish_camera_ai_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: CameraAiMutationResponse,
) -> OrdinaryCameraAiMutationResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryCameraAiMutationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(CameraAiMutationResponse::CACHE_CONTROL),
            cdn_cache_control: None,
            surrogate_control: None,
        },
        ordinary_rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_camera_ai_mutation_application_tests.rs"]
pub(super) mod tests;
