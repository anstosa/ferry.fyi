//! Execute an admitted ordinary fare-quote POST through the existing fare owner.
//!
//! The common body decoder retains the typed JSON root. The canonical public dispatcher,
//! nested fare limiter, route owner, POST sender, and outer response headers remain unchanged.

use std::sync::Arc;

use js_json_text::Json;

use crate::http::{
    buffered_response::BufferedPlan,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest,
    rate_limit::{Draft8Headers, IpPartition},
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_fare_catalog_service::PublicFareQueryEffects,
    public_fare_route::{PublicFareRoute, PublicFareRouteStatusPort},
    public_fare_route_wire::PublicFareWireResponse,
    public_nonwsf_dispatch::{
        PublicFareExecution, PublicNonWsfDispatch, PublicNonWsfDispatchInput, PublicNonWsfRoute,
        dispatch_public_nonwsf,
    },
    public_schedule_json::ScheduleWireError,
};

/// A completed fare quote retaining every final outer and nested response header.
pub struct OrdinaryFareQuoteResponse<'request> {
    pub cache: CacheHeaders,
    pub allow_origin: Option<&'request str>,
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    response: PublicFareWireResponse,
}

impl OrdinaryFareQuoteResponse<'_> {
    /// Apply the source POST sender to the completed fare quote representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryFareQuoteResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryFareQuoteResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }
}

/// Final route-owned representation fields beside the shared buffered sender result.
pub struct OrdinaryFareQuoteResponsePlan<'body, 'headers> {
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub buffered: BufferedPlan<'body, 'headers>,
}

/// Return every unrelated owner to its original admitted state without doing work.
pub enum OrdinaryFareQuoteApplication<'request, T> {
    Response(OrdinaryFareQuoteResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Existing fare owner, held effects, nested limiter identity, and final status source.
pub struct OrdinaryFareQuotePorts<'owner, 'status, E, S> {
    pub owner: &'owner PublicFareRoute,
    pub effects: Arc<E>,
    pub trusted_partition: IpPartition,
    pub partition_digest: [u8; 6],
    pub now_ms: u64,
    pub status: &'status mut S,
}

/// Execute the actual fare-quote POST after complete body parsing and ordinary admission.
pub async fn execute_ordinary_fare_quote<'request, J, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, J::Node>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    json: &J,
    ports: OrdinaryFareQuotePorts<'_, '_, E, S>,
) -> Result<OrdinaryFareQuoteApplication<'request, J::Node>, ScheduleWireError>
where
    J: Json,
    E: PublicFareQueryEffects + Send + 'static,
    S: PublicFareRouteStatusPort,
{
    let Some(route) = select_fare_quote(&request, environment, input) else {
        return Ok(OrdinaryFareQuoteApplication::Other(request));
    };
    let root = request.body().copied();
    let response = route
        .execute(
            PublicFareExecution {
                owner: ports.owner,
                effects: ports.effects,
                trusted_partition: ports.trusted_partition,
                now_ms: ports.now_ms,
                status: ports.status,
            },
            json,
            root,
        )
        .await?;
    Ok(OrdinaryFareQuoteApplication::Response(finish_fare_quote(
        request,
        response,
        ports.partition_digest,
    )))
}

/// Finish the quote with nested limiter precedence and exact route metadata.
fn finish_fare_quote<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: PublicFareWireResponse,
    partition_digest: [u8; 6],
) -> OrdinaryFareQuoteResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    // the route-mounted fare limiter runs after and therefore replaces outer rate fields
    let rate = response
        .rate_limit
        .map(|limit| limit.draft8_headers(partition_digest))
        .or(request.rate_headers);
    OrdinaryFareQuoteResponse {
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        allow_origin: request.cors.origin,
        vary_append: request.cors.vary,
        rate,
        strict_transport_security,
        response,
    }
}

/// Select only the canonical fare-quote registration from the admitted request head.
fn select_fare_quote<'input, T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'input>,
) -> Option<super::public_nonwsf_dispatch::PublicFareQuoteDispatchRoute> {
    let resolution = request.resolution(environment);
    // every non-quote condition remains owned by its original ordinary boundary
    match dispatch_public_nonwsf(&resolution, input) {
        PublicNonWsfDispatch::Route(PublicNonWsfRoute::FareQuote(route)) => Some(route),
        PublicNonWsfDispatch::Route(_) | PublicNonWsfDispatch::Handoff(_) => None,
    }
}

#[cfg(test)]
#[path = "ordinary_fare_quote_application_tests.rs"]
mod tests;
