//! execute admitted owner-admin OpenAI camera status reads through the existing typed owner.
//!
//! required authentication and credential-free status assembly remain outside this boundary. The
//! canonical owner-admin dispatcher retains route and method identity; `AdminOpenaiCamerasRoute`
//! retains owner authorization, cached-state handling, serialization, validators and implicit HEAD.
//! No update route exists in the current typed registration, so non-read methods remain untouched.

use crate::http::{
    application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
    buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
};

use super::{
    admin_openai_camera::AdminOpenaiCameraEffects,
    admin_openai_camera_route_wire::{AdminOpenaiCameraReadMethod, AdminOpenaiCameraWireResponse},
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchInput, OwnerAdminRoute, dispatch_owner_admin_ordinary,
    },
    public_schedule_json::ScheduleWireError,
};

/// a completed owner camera status read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminOpenaiCameraResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AdminOpenaiCameraReadMethod,
    response: AdminOpenaiCameraWireResponse,
}

impl OrdinaryAdminOpenaiCameraResponse<'_> {
    /// apply the existing GET or implicit HEAD sender to the owner-authorized representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminOpenaiCameraResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method, freshness);
        OrdinaryAdminOpenaiCameraResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete route-owned representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminOpenaiCameraResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return non-read and unrelated owner-admin routes to their original owner unchanged.
pub enum OrdinaryAdminOpenaiCamera<'request, T> {
    Response(OrdinaryAdminOpenaiCameraResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// existing owner, cached-status and final-status ports borrowed for one admitted request.
pub struct OrdinaryAdminOpenaiCameraPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// execute only the canonical cached OpenAI camera GET or implicit HEAD.
pub async fn execute_ordinary_admin_openai_camera<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAdminOpenaiCameraPorts<'_, '_, E, S>,
) -> Result<OrdinaryAdminOpenaiCamera<'request, T>, ScheduleWireError>
where
    E: AdminOpenaiCameraEffects,
    S: FnMut() -> crate::contract::WsfStatus,
{
    let resolution = request.resolution(environment);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::OpenaiCameras(route)) =
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None)
    else {
        return Ok(OrdinaryAdminOpenaiCamera::Other(request));
    };
    let method = route.method();
    let response = route
        .execute(
            ports.authorizer,
            ports.user,
            &mut *ports.status,
            ports.effects,
        )
        .await?;
    Ok(OrdinaryAdminOpenaiCamera::Response(
        finish_admin_openai_camera(request, method, response),
    ))
}

/// bind exact private route metadata to already-admitted outer response fields.
fn finish_admin_openai_camera<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminOpenaiCameraReadMethod,
    response: AdminOpenaiCameraWireResponse,
) -> OrdinaryAdminOpenaiCameraResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminOpenaiCameraResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_openai_camera_application_tests.rs"]
mod tests;
