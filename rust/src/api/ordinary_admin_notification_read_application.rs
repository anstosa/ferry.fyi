//! Execute admitted owner-admin notification dashboard reads through the existing route owner.
//!
//! This boundary supplies the bodyless admin-business input and admits only GET or implicit HEAD
//! notification-policy routes. Existing owners retain authorization, aggregate-only projection,
//! response serialization, privacy policy, and exact sender behavior; no mutation or send route is
//! executed here.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
    },
};

use super::{
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatch, AdminBusinessDispatchInput, AdminBusinessMethod, AdminBusinessRoute,
        dispatch_admin_business_ordinary,
    },
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_route_wire::AdminNotificationWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_schedule_json::ScheduleWireError,
};

/// Existing owner, aggregate dashboard, and final-status ports for one admitted read.
pub struct OrdinaryAdminNotificationReadPorts<'ports, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports E,
    pub status: S,
}

/// A completed private dashboard read retaining admitted and route-owned fields.
pub struct OrdinaryAdminNotificationReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub method: AdminBusinessMethod,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminNotificationWireResponse,
}

impl OrdinaryAdminNotificationReadResponse<'_> {
    /// Apply the exact selected GET or implicit HEAD through the existing sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminNotificationReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminNotificationReadResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// Lend the complete aggregate representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminNotificationReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return every non-dashboard route to its original admitted owner unchanged.
pub enum OrdinaryAdminNotificationReadApplication<'request, T> {
    Response(OrdinaryAdminNotificationReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute only the canonical notification dashboard GET or implicit HEAD owner.
pub async fn execute_ordinary_admin_notification_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAdminNotificationReadPorts<'_, E, S>,
) -> Result<OrdinaryAdminNotificationReadApplication<'request, T>, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    let AdminBusinessDispatch::Route(route) =
        dispatch_admin_business_ordinary(&resolution, AdminBusinessDispatchInput::without_body())
    else {
        return Ok(OrdinaryAdminNotificationReadApplication::Other(request));
    };
    let method = route.method();
    // prevent every POST policy, preview, and send registration before route execution
    if !matches!(method, AdminBusinessMethod::Get | AdminBusinessMethod::Head) {
        return Ok(OrdinaryAdminNotificationReadApplication::Other(request));
    }
    let AdminBusinessRoute::NotificationPolicy(route) = route else {
        return Ok(OrdinaryAdminNotificationReadApplication::Other(request));
    };
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await?;
    Ok(OrdinaryAdminNotificationReadApplication::Response(
        finish_notification_read(request, method, response),
    ))
}

/// Bind exact dashboard metadata to the already-admitted outer response fields.
fn finish_notification_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    response: AdminNotificationWireResponse,
) -> OrdinaryAdminNotificationReadResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminNotificationReadResponse {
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
#[path = "ordinary_admin_notification_read_application_tests.rs"]
mod tests;
