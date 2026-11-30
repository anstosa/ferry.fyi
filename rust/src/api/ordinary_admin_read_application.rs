//! Execute admitted current feature and terminal-location owner-admin reads.
//!
//! The canonical owner-admin dispatcher retains route identity and method selection. Existing
//! route owners retain authorization, service access, response serialization, validators, and
//! implicit HEAD behavior; this layer binds only already-admitted outer response fields.

use crate::{
    contract::{HttpMethod, WsfStatus},
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
    },
};

use super::{
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_feature_route_wire::AdminFeatureWireResponse,
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_terminal_locations_route_wire::{
        AdminTerminalLocationsReadMethod, AdminTerminalLocationsWireResponse,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchInput, OwnerAdminRoute, dispatch_owner_admin_ordinary,
    },
    public_schedule_json::ScheduleWireError,
};

/// Existing owner and service ports borrowed for one admitted read.
pub struct OrdinaryAdminReadPorts<'ports, F, T, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub feature_effects: &'ports F,
    pub terminal_effects: &'ports T,
    pub status: &'ports mut S,
}

/// Identify the exact existing read owner selected by the canonical dispatcher.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminReadKind {
    Feature,
    TerminalLocations,
}

enum OrdinaryAdminReadWireResponse {
    Feature {
        method: HttpMethod,
        response: AdminFeatureWireResponse,
    },
    TerminalLocations {
        method: AdminTerminalLocationsReadMethod,
        response: AdminTerminalLocationsWireResponse,
    },
}

/// A completed owner-admin read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminReadKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAdminReadWireResponse,
}

impl OrdinaryAdminReadResponse<'_> {
    /// Apply the selected existing GET or implicit HEAD response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminReadResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryAdminReadWireResponse::Feature { method, response } => {
                let buffered = response.plan(method.as_str(), freshness);
                OrdinaryAdminReadResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryAdminReadWireResponse::TerminalLocations { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAdminReadResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }

    /// Lend the complete route-owned representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryAdminReadWireResponse::Feature { response, .. } => response.representation(),
            OrdinaryAdminReadWireResponse::TerminalLocations { response, .. } => {
                response.representation()
            }
        }
    }
}

/// Final route fields beside the shared buffered sender result.
pub struct OrdinaryAdminReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return every unrelated route to its original admitted owner unchanged.
pub enum OrdinaryAdminReadApplication<'request, T> {
    Response(OrdinaryAdminReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute one canonical feature or terminal-location read through its existing route owner.
pub async fn execute_ordinary_admin_read<'request, T, F, L, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAdminReadPorts<'_, F, L, S>,
) -> Result<OrdinaryAdminReadApplication<'request, T>, ScheduleWireError>
where
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    let OwnerAdminDispatch::Route(route) =
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None)
    else {
        return Ok(OrdinaryAdminReadApplication::Other(request));
    };
    let response = match route {
        OwnerAdminRoute::FeatureRead(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.feature_effects,
                )
                .await?;
            finish_feature_read(request, method, response)
        }
        OwnerAdminRoute::TerminalLocationsRead(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.terminal_effects,
                )
                .await?;
            finish_terminal_locations_read(request, method, response)
        }
        _ => return Ok(OrdinaryAdminReadApplication::Other(request)),
    };
    Ok(OrdinaryAdminReadApplication::Response(response))
}

/// Bind one feature response to its already-admitted outer fields.
fn finish_feature_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: HttpMethod,
    response: AdminFeatureWireResponse,
) -> OrdinaryAdminReadResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        kind: OrdinaryAdminReadKind::Feature,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response: OrdinaryAdminReadWireResponse::Feature { method, response },
    }
}

/// Bind one terminal-location response to its already-admitted outer fields.
fn finish_terminal_locations_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminTerminalLocationsReadMethod,
    response: AdminTerminalLocationsWireResponse,
) -> OrdinaryAdminReadResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        kind: OrdinaryAdminReadKind::TerminalLocations,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response: OrdinaryAdminReadWireResponse::TerminalLocations { method, response },
    }
}

#[cfg(test)]
#[path = "ordinary_admin_read_application_tests.rs"]
mod tests;
