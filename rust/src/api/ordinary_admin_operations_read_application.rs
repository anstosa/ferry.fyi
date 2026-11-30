//! execute admitted owner-admin operation status reads through existing typed owners.
//!
//! required authentication remains outside this boundary. The canonical dispatcher retains
//! route identity and method selection; the existing route owner retains owner authorization,
//! inert registry access, response serialization, validators and implicit HEAD behavior.

use crate::http::{
    application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
    buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
};

use super::{
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::{
        AdminOperationsReadMethod, AdminOperationsRouteStatusPort, AdminOperationsWireResponse,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchInput, OwnerAdminRoute, dispatch_owner_admin_ordinary,
    },
    public_schedule_json::ScheduleWireError,
};

/// a completed owner operation read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminOperationsReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AdminOperationsReadMethod,
    response: AdminOperationsWireResponse,
}

impl OrdinaryAdminOperationsReadResponse<'_> {
    /// apply the existing GET or implicit HEAD sender to the owner-authorized response.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminOperationsReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryAdminOperationsReadResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata().content_type),
            robots: self.response.metadata().x_robots_tag,
            buffered,
        }
    }

    /// lend the complete route-owned representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminOperationsReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every unrelated route to its original admitted owner unchanged.
pub enum OrdinaryAdminOperationsRead<'request, T> {
    Response(OrdinaryAdminOperationsReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute only the canonical owner operation registry GET or implicit HEAD.
pub async fn execute_ordinary_admin_operations_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<OrdinaryAdminOperationsRead<'request, T>, ScheduleWireError>
where
    E: AdminOperationsEffects,
    S: AdminOperationsRouteStatusPort,
{
    let resolution = request.resolution(environment);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::OperationsRead(route)) =
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None)
    else {
        return Ok(OrdinaryAdminOperationsRead::Other(request));
    };
    let method = route.method();
    let response = route.execute(authorizer, user, effects, status).await?;
    Ok(OrdinaryAdminOperationsRead::Response(
        finish_admin_operations_read(request, method, response),
    ))
}

/// bind exact owner-route metadata to the already-admitted outer response fields.
fn finish_admin_operations_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminOperationsReadMethod,
    response: AdminOperationsWireResponse,
) -> OrdinaryAdminOperationsReadResponse<'request> {
    let metadata = response.metadata();
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminOperationsReadResponse {
        allow_origin: request.cors.origin,
        cache,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_operations_read_application_tests.rs"]
mod tests;
