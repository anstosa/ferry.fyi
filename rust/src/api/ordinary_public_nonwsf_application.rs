//! Execute admitted ordinary fare-catalog and public-feature reads through existing owners.
//!
//! The admitted request retains outer CORS, rate, and transport headers. Route owners
//! retain query parsing, cached-read policy, response bytes, metadata, and freshness.

use std::sync::Arc;

use crate::http::{
    buffered_response::BufferedPlan,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest,
    rate_limit::{Draft8Headers, IpPartition},
};

use super::{
    ordinary_api_dispatch::{
        OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment, RouteParameterDecodeError,
    },
    public_fare_catalog_service::PublicFareQueryEffects,
    public_fare_route::{PublicFareRoute, PublicFareRouteStatusPort},
    public_fare_route_wire::{PublicFareReadMethod, PublicFareWireResponse},
    public_feature_read::PublicFeatureReadEffects,
    public_feature_route::{PublicFeatureReadMethod, PublicFeatureRouteResponse},
    public_nonwsf_dispatch::{
        PublicFareExecution, PublicNonWsfDispatch, PublicNonWsfDispatchHandoff,
        PublicNonWsfDispatchInput, PublicNonWsfRoute, PublicWeatherDispatchRoute,
        dispatch_public_nonwsf,
    },
    public_schedule_json::ScheduleWireError,
};

/// select weather parameters only after public admission
pub fn select_public_weather_read<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Result<Option<PublicWeatherDispatchRoute>, RouteParameterDecodeError> {
    let resolution = request.resolution(environment);
    let OrdinaryApiResolutionKind::Endpoint(endpoint) = resolution.kind() else {
        return Ok(None);
    };
    // reject unrelated admitted registrations before decoding weather parameters
    if endpoint.id() != "getRouteWeatherAdvisories" {
        return Ok(None);
    }
    match dispatch_public_nonwsf(&resolution, PublicNonWsfDispatchInput::without_query()) {
        PublicNonWsfDispatch::Route(PublicNonWsfRoute::WeatherAdvisories(route)) => Ok(Some(route)),
        PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::RouteParameters(error)) => {
            Err(error)
        }
        _ => Ok(None),
    }
}

/// keep weather timestamp serialization consistent with public documents
pub fn weather_wire_timestamp(epoch_millis: i64) -> Option<String> {
    crate::ssr::snapshot_scalars::ecmascript_iso(epoch_millis)
}

/// A completed read retaining every final outer and route-owned response header.
pub struct OrdinaryPublicNonWsfReadResponse<'request> {
    pub cache: CacheHeaders,
    pub allow_origin: Option<&'request str>,
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    response: OrdinaryPublicNonWsfResponse,
}

enum OrdinaryPublicNonWsfResponse {
    Fare {
        method: PublicFareReadMethod,
        response: Box<PublicFareWireResponse>,
    },
    Features {
        method: PublicFeatureReadMethod,
        response: Box<PublicFeatureRouteResponse>,
    },
}

impl OrdinaryPublicNonWsfReadResponse<'_> {
    /// Apply the selected route method and request freshness to its exact representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryPublicNonWsfReadResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryPublicNonWsfResponse::Fare { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryPublicNonWsfReadResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryPublicNonWsfResponse::Features { method, response } => {
                let metadata = response.response();
                let buffered = response.plan_read(*method, freshness);
                OrdinaryPublicNonWsfReadResponsePlan {
                    content_type: (!buffered.strip_content_type).then_some(metadata.content_type),
                    robots: metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }
}

/// Final route-owned representation fields beside the shared buffered sender result.
pub struct OrdinaryPublicNonWsfReadResponsePlan<'body, 'headers> {
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub buffered: BufferedPlan<'body, 'headers>,
}

/// Return every unrelated owner to its original admitted state without doing work.
pub enum OrdinaryPublicNonWsfRead<'request, T> {
    Response(OrdinaryPublicNonWsfReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Existing fare owner, held effects, nested limiter identity, and final status source.
pub struct OrdinaryPublicFareCatalogPorts<'owner, 'status, E, S> {
    pub owner: &'owner PublicFareRoute,
    pub effects: Arc<E>,
    pub trusted_partition: IpPartition,
    pub partition_digest: [u8; 6],
    pub now_ms: u64,
    pub status: &'status mut S,
}

/// Execute the actual fare-catalog owner after complete ordinary admission.
pub async fn execute_ordinary_public_fare_catalog_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    ports: OrdinaryPublicFareCatalogPorts<'_, '_, E, S>,
) -> Result<OrdinaryPublicNonWsfRead<'request, T>, ScheduleWireError>
where
    E: PublicFareQueryEffects + Send + 'static,
    S: PublicFareRouteStatusPort,
{
    let Some(PublicNonWsfRoute::FareCatalog(route)) =
        select_public_nonwsf_read(&request, environment, input)
    else {
        return Ok(OrdinaryPublicNonWsfRead::Other(request));
    };
    let method = route.method();
    let response = route
        .execute(PublicFareExecution {
            owner: ports.owner,
            effects: ports.effects,
            trusted_partition: ports.trusted_partition,
            now_ms: ports.now_ms,
            status: ports.status,
        })
        .await?;
    Ok(OrdinaryPublicNonWsfRead::Response(finish_fare_read(
        request,
        method,
        response,
        ports.partition_digest,
    )))
}

/// Execute the actual public-feature owner after complete ordinary admission.
pub async fn execute_ordinary_public_feature_read<'request, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    effects: &mut E,
    status: impl FnOnce() -> crate::contract::WsfStatus,
) -> OrdinaryPublicNonWsfRead<'request, T>
where
    E: PublicFeatureReadEffects,
{
    let Some(PublicNonWsfRoute::Features(route)) =
        select_public_nonwsf_read(&request, environment, input)
    else {
        return OrdinaryPublicNonWsfRead::Other(request);
    };
    let method = route.method();
    let response = route.execute(effects, status).await;
    OrdinaryPublicNonWsfRead::Response(finish_feature_read(request, method, response))
}

/// Bind only the canonical public non-WSF dispatcher from the admitted request head.
fn select_public_nonwsf_read<'input, T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'input>,
) -> Option<PublicNonWsfRoute<'input>> {
    let resolution = request.resolution(environment);
    // every non-route condition remains owned by its original ordinary boundary
    match dispatch_public_nonwsf(&resolution, input) {
        PublicNonWsfDispatch::Route(route) => Some(route),
        PublicNonWsfDispatch::Handoff(_) => None,
    }
}

/// Finish one fare read with nested limiter precedence and exact route metadata.
fn finish_fare_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: PublicFareReadMethod,
    response: PublicFareWireResponse,
    partition_digest: [u8; 6],
) -> OrdinaryPublicNonWsfReadResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    // the route-mounted fare limiter runs after and therefore replaces outer rate fields
    let rate = response
        .rate_limit
        .map(|limit| limit.draft8_headers(partition_digest))
        .or(request.rate_headers);
    OrdinaryPublicNonWsfReadResponse {
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        allow_origin: request.cors.origin,
        vary_append: request.cors.vary,
        rate,
        strict_transport_security,
        response: OrdinaryPublicNonWsfResponse::Fare {
            method,
            response: Box::new(response),
        },
    }
}

/// Finish one feature read with outer admission and exact route metadata.
fn finish_feature_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: PublicFeatureReadMethod,
    response: PublicFeatureRouteResponse,
) -> OrdinaryPublicNonWsfReadResponse<'request> {
    let metadata = response.response();
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryPublicNonWsfReadResponse {
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        allow_origin: request.cors.origin,
        vary_append: request.cors.vary,
        rate: request.rate_headers,
        strict_transport_security,
        response: OrdinaryPublicNonWsfResponse::Features {
            method,
            response: Box::new(response),
        },
    }
}

#[cfg(test)]
#[path = "ordinary_public_nonwsf_application_tests.rs"]
mod tests;
