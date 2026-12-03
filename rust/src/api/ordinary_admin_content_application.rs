//! Execute admitted owner-admin content reads and mutations through existing route owners.
//!
//! The admin-business dispatcher retains registration, method, decoded identifier, and typed body
//! ownership. Existing content owners retain authorization, confirmation, privacy, business
//! effects, response serialization, and exact GET, implicit HEAD, POST, or PUT sender behavior.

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
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatchInput, AdminBusinessMethod, select_admin_content,
        select_admin_content_mutation,
    },
    admin_content_policy::AdminContentPolicyEffects,
    admin_content_route_wire::AdminContentWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// Existing owner, content, and final-status ports borrowed for one admitted request.
pub struct OrdinaryAdminContentPorts<'ports, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports E,
    pub status: S,
}

/// A completed content response retaining admitted and route-owned fields.
pub struct OrdinaryAdminContentResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub method: AdminBusinessMethod,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminContentWireResponse,
}

impl OrdinaryAdminContentResponse<'_> {
    /// Apply the exact selected method through the existing content sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminContentResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminContentResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// Lend the complete private representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminContentResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return every unrelated business-admin route to its original admitted owner unchanged.
pub enum OrdinaryAdminContentApplication<'request, T> {
    Response(OrdinaryAdminContentResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: AdminBusinessDispatchInput,
    },
}

/// One unselected parser dispatch retaining its independently decoded business-admin input.
pub struct OrdinaryAdminContentMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: AdminBusinessDispatchInput,
}

/// Execute one canonical content registration through its existing typed route owner.
pub async fn execute_ordinary_admin_content<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminContentPorts<'_, E, S>,
) -> Result<OrdinaryAdminContentApplication<'request, T>, ScheduleWireError>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // move input only after exact content selection and retain it on every other route
    let route = match select_admin_content(&resolution, input) {
        Ok(route) => route,
        Err(input) => {
            return Ok(OrdinaryAdminContentApplication::Other { request, input });
        }
    };
    let method = route.method();
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await?;
    Ok(OrdinaryAdminContentApplication::Response(
        finish_admin_content(request, method, response),
    ))
}

/// Execute and write only a canonical admitted owner-admin content mutation.
pub async fn execute_ordinary_admin_content_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminContentPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryAdminContentMutationHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: AdminContentPolicyEffects,
    S: FnOnce() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome retains both its request and decoded sidecar owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminContentMutationHandoff {
                dispatch,
                input,
            }));
        }
    };
    let resolution = request.resolution(environment);
    // transfer input custody only after exact content mutation selection and parameter decoding
    let route = match select_admin_content_mutation(&resolution, input) {
        Ok(route) => route,
        Err(input) => {
            return Ok(Some(OrdinaryAdminContentMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }));
        }
    };
    let method = route.method();
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await
        .map_err(Error::Wire)?;
    let response = finish_admin_content(request, method, response);
    response.write(freshness, output).map_err(Error::Output)?;
    Ok(None)
}

/// Bind exact content metadata to the already-admitted outer response fields.
fn finish_admin_content<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    response: AdminContentWireResponse,
) -> OrdinaryAdminContentResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminContentResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        method,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_content_application_tests.rs"]
mod tests;
