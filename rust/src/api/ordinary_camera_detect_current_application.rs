//! Execute the admitted owner camera detect-current mutation through its existing typed owner.
//!
//! Development admission, authentication and diagnostic JSON decoding remain outside this
//! boundary. Exact selection preserves decoded-input custody on handoff; the existing route owner
//! retains authorization, limiter order, contained effects, response bytes and sender behavior.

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
    camera_detect_current::{CameraDetectCurrentEffects, CameraDetectCurrentRateInput},
    camera_detect_current_wire::CameraDetectCurrentWireResponse,
    camera_diagnostic_dispatch::{
        CameraDiagnosticDispatchInput, select_owner_camera_detect_current,
    },
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// A completed detect-current mutation retaining admitted and route-owned response fields.
pub struct OrdinaryCameraDetectCurrentResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub ordinary_rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: CameraDetectCurrentWireResponse,
}

impl OrdinaryCameraDetectCurrentResponse<'_> {
    /// Apply the existing raw debugger or buffered owner-error sender without changing metadata.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryCameraDetectCurrentResponsePlan<'body, 'headers> {
        let buffered = self.response.buffered_plan(freshness);
        let content_type = buffered
            .as_ref()
            .is_none_or(|plan| !plan.strip_content_type)
            .then_some(self.response.metadata.content_type);
        let raw_body = buffered.is_none().then_some(self.response.representation());
        OrdinaryCameraDetectCurrentResponsePlan {
            buffered,
            content_type,
            raw_body,
            robots: self.response.metadata.x_robots_tag,
            status: self.response.metadata.status,
        }
    }

    /// Lend the complete route-owned representation before sender selection.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }

    /// Lend both owner-debug limiter headers in their existing append order.
    pub fn diagnostic_rate_headers(&self) -> &[Draft8Headers] {
        &self.response.metadata.rate_headers
    }
}

/// Exact route-owned transmission fields beside an optional shared buffered plan.
pub struct OrdinaryCameraDetectCurrentResponsePlan<'body, 'headers> {
    pub buffered: Option<BufferedPlan<'body, 'headers>>,
    pub content_type: Option<&'static str>,
    pub raw_body: Option<&'body [u8]>,
    pub robots: Option<&'static str>,
    pub status: u16,
}

/// Return every unselected camera request and its decoded sidecar to the original owner.
pub enum OrdinaryCameraDetectCurrent<'request, 'input, T> {
    Response(OrdinaryCameraDetectCurrentResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: CameraDiagnosticDispatchInput<'input>,
    },
}

/// One nonterminal parser outcome retaining its independently decoded camera sidecar.
pub struct OrdinaryCameraDetectCurrentHandoff<'request, 'input, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: CameraDiagnosticDispatchInput<'input>,
}

/// Existing owner, trusted limiters, status and held detector ports for one admitted request.
pub struct OrdinaryCameraDetectCurrentPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub limits: &'ports CameraDiagnosticRateLimits,
    pub rate: CameraDetectCurrentRateInput,
    pub effects: &'ports E,
    pub status: S,
}

/// Execute only the canonical detect-current mutation after ordinary admission.
pub async fn execute_ordinary_camera_detect_current<'request, 'input, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraDetectCurrentPorts<'_, '_, E, S>,
) -> Result<OrdinaryCameraDetectCurrent<'request, 'input, T>, ScheduleWireError>
where
    E: CameraDetectCurrentEffects,
    S: FnOnce() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // move decoded input only after exact detect-current selection
    let route = match select_owner_camera_detect_current(&resolution, diagnostics, input) {
        Ok(route) => route,
        Err(input) => return Ok(OrdinaryCameraDetectCurrent::Other { request, input }),
    };
    let response = route
        .execute(
            ports.authorizer,
            ports.user,
            ports.limits,
            ports.rate,
            ports.effects,
            ports.status,
        )
        .await?;
    Ok(OrdinaryCameraDetectCurrent::Response(
        finish_camera_detect_current(request, response),
    ))
}

/// Execute and write one selected detector response without replaying completed effects.
pub async fn execute_ordinary_camera_detect_current_terminal<'request, 'input, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryCameraDetectCurrentPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryCameraDetectCurrentHandoff<'request, 'input, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: CameraDetectCurrentEffects,
    S: FnOnce() -> WsfStatus,
    O: BufferedResponseSink,
{
    // preserve every held or already-terminal parser outcome with its decoded sidecar
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => return Ok(Some(OrdinaryCameraDetectCurrentHandoff { dispatch, input })),
    };
    match execute_ordinary_camera_detect_current(request, environment, diagnostics, input, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryCameraDetectCurrent::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryCameraDetectCurrent::Other { request, input } => {
            Ok(Some(OrdinaryCameraDetectCurrentHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// Bind exact detector metadata to the already-admitted outer response fields.
fn finish_camera_detect_current<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: CameraDetectCurrentWireResponse,
) -> OrdinaryCameraDetectCurrentResponse<'request> {
    let metadata = &response.metadata;
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryCameraDetectCurrentResponse {
        allow_origin: request.cors.origin,
        cache,
        ordinary_rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_camera_detect_current_application_tests.rs"]
pub(super) mod tests;
