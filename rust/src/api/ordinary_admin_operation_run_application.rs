//! execute admitted owner-admin operation requests through the existing typed run route.
//!
//! authentication, owner authorization, allowlist resolution, typed confirmation and runtime
//! lease ownership remain outside this boundary. This application selects only the registered
//! operation-run variant and binds its existing response to ordinary admission fields.

use crate::http::{
    admin_typed_confirmation::AdminTypedConfirmationBody,
    application_auth::AuthorizedUser,
    application_owner::OwnerAuthorizer,
    buffered_response::BufferedPlan,
    buffered_response_writer::BufferedResponseSink,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    rate_limit::Draft8Headers,
};

use super::{
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::{AdminOperationsRouteStatusPort, AdminOperationsWireResponse},
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::select_owner_admin_operation_run,
    public_schedule_json::ScheduleWireError,
};

/// existing owner, lease service and final status ports borrowed for one run request.
pub struct OrdinaryAdminOperationRunPorts<'ports, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// one completed operation-run response retaining admitted and route-owned fields.
pub struct OrdinaryAdminOperationRunResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminOperationsWireResponse,
}

impl OrdinaryAdminOperationRunResponse<'_> {
    /// apply the existing POST response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminOperationRunPlan<'body, 'headers> {
        let metadata = self.response.metadata();
        let buffered = self.response.plan_post(freshness);
        OrdinaryAdminOperationRunPlan {
            content_type: (!buffered.strip_content_type).then_some(metadata.content_type),
            robots: metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the exact existing route owner's private representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryAdminOperationRunPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every non-run owner-admin route to its original application owner.
pub enum OrdinaryAdminOperationRunApplication<'request, T> {
    Response(OrdinaryAdminOperationRunResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        body: AdminTypedConfirmationBody,
    },
}

/// one unselected parser dispatch retaining its decoded body
pub struct OrdinaryAdminOperationRunHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// execute one registered owner-admin operation through its exact typed run owner.
pub async fn execute_ordinary_admin_operation_run<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminOperationRunPorts<'_, E, S>,
) -> Result<OrdinaryAdminOperationRunApplication<'request, T>, ScheduleWireError>
where
    E: AdminOperationsEffects,
    S: AdminOperationsRouteStatusPort,
{
    let resolution = request.resolution(environment);
    // select only the exact route after decoding its operation name
    let route = match select_owner_admin_operation_run(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(OrdinaryAdminOperationRunApplication::Other { request, body });
        }
    };
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await?;
    Ok(OrdinaryAdminOperationRunApplication::Response(
        finish_operation_run(request, response),
    ))
}

/// deliver the existing typed operation owner response, leaving job execution with its port.
pub async fn execute_ordinary_admin_operation_run_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminOperationRunPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryAdminOperationRunHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: AdminOperationsEffects,
    S: AdminOperationsRouteStatusPort,
    O: BufferedResponseSink,
{
    // preserve every non-admitted parser outcome beside its decoded body
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => return Ok(Some(OrdinaryAdminOperationRunHandoff { dispatch, body })),
    };
    match execute_ordinary_admin_operation_run(request, environment, body, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAdminOperationRunApplication::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAdminOperationRunApplication::Other { request, body } => {
            Ok(Some(OrdinaryAdminOperationRunHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                body,
            }))
        }
    }
}

/// bind existing operation metadata to the already-admitted outer response fields.
fn finish_operation_run<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: AdminOperationsWireResponse,
) -> OrdinaryAdminOperationRunResponse<'request> {
    let metadata = response.metadata();
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminOperationRunResponse {
        allow_origin: request.cors.origin,
        cache,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_operation_run_application_tests.rs"]
pub(super) mod tests;
