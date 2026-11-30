//! Execute held WSF read owners directly from the admitted ordinary request.

use crate::{
    http::{
        buffered_response::BufferedPlan,
        buffered_response_writer::{
            BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
        },
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest,
        rate_limit::Draft8Headers,
    },
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
    persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlTransport,
};

use super::{
    bulletin_refresh::BulletinFreshness,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_application_dispatch::{
        OrdinaryApplicationBinding, OrdinaryApplicationFamily, OrdinaryApplicationInput,
        OrdinaryApplicationRoute, OrdinaryApplicationSelection, select_ordinary_application,
    },
    wsf_ordinary_dispatch::{
        WsfOrdinaryDispatchInput, WsfOrdinaryRoute, WsfTerminalDetailRoute,
        WsfTerminalDirectoryRoute, WsfVesselDetailRoute, WsfVesselDirectoryRoute,
        WsfVesselSnapshotRoute,
    },
    wsf_public_route_wire::{WsfPublicReadMethod, WsfPublicRouteStatusPort, WsfPublicWireResponse},
    wsf_terminal_public_wire::WsfTerminalPublicDockWarning,
};

/// A completed WSF read response retains its actual outer middleware fields.
pub struct OrdinaryWsfReadResponse<'request> {
    pub cache: CacheHeaders,
    pub allow_origin: Option<&'request str>,
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    method: WsfPublicReadMethod,
    response: WsfPublicWireResponse,
}

impl OrdinaryWsfReadResponse<'_> {
    /// Apply the selected read method and freshness without copying the representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryWsfReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryWsfReadResponsePlan {
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }

    /// Deliver the actual selected WSF response through the held typed output sink.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: plan.robots,
                content_disposition: None,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            plan.buffered,
        )
    }
}

/// Final route-owned representation fields beside the shared buffered sender result.
pub struct OrdinaryWsfReadResponsePlan<'body, 'headers> {
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub buffered: BufferedPlan<'body, 'headers>,
}

/// Return every unrelated owner to its original admitted state without doing work.
pub enum OrdinaryWsfRead<'request, T> {
    Response(OrdinaryWsfReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Allow the freshness source to be served independently of the fleet cache.
pub fn execute_bulletin_freshness_read<'request, T, B, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    bulletins: &B,
    status: &mut S,
) -> OrdinaryWsfRead<'request, T>
where
    B: BulletinFreshness,
    S: WsfPublicRouteStatusPort,
{
    let Some(WsfOrdinaryRoute::BulletinFreshness(route)) = select_wsf_read(&request, environment)
    else {
        return OrdinaryWsfRead::Other(request);
    };
    let method = route.read_method().wsf();
    OrdinaryWsfRead::Response(finish_wsf_read(
        request,
        method,
        route.execute(bulletins, status),
    ))
}

/// Run the concrete vessel and bulletin cached-read owners after ordinary admission.
pub fn execute_cached_wsf_read<'request, T, B, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    vessels: &WsfVesselModelCacheRead,
    bulletins: &B,
    status: &mut S,
) -> OrdinaryWsfRead<'request, T>
where
    B: BulletinFreshness,
    S: WsfPublicRouteStatusPort,
{
    let Some(route) = select_wsf_read(&request, environment) else {
        return OrdinaryWsfRead::Other(request);
    };
    let Some(method) = route.read_method() else {
        return OrdinaryWsfRead::Other(request);
    };
    let response = match route {
        WsfOrdinaryRoute::VesselDirectory(route) => route.execute(vessels, status),
        WsfOrdinaryRoute::VesselSnapshot(route) => route.execute(vessels, status),
        WsfOrdinaryRoute::VesselDetail(route) => route.execute(vessels, status),
        WsfOrdinaryRoute::BulletinFreshness(route) => route.execute(bulletins, status),
        _ => return OrdinaryWsfRead::Other(request),
    };
    OrdinaryWsfRead::Response(finish_wsf_read(request, method.wsf(), response))
}

/// The existing terminal cache and optional dock/bulletin read owners.
pub struct TerminalWsfReadPorts<'a, A, D, W> {
    pub terminals: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    pub docks: &'a mut D,
    pub warn: &'a mut W,
    pub bulletin_authority: &'a mut A,
}

/// Transfer a sealed terminal read to the actor owning process-local cache identities.
pub enum WsfTerminalReadCommand {
    Directory(WsfTerminalDirectoryRoute),
    Detail(WsfTerminalDetailRoute),
}

/// Keep borrowed HTTP metadata out of the actor's independently retained work.
pub struct PendingModelWsfRead<'request, T> {
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: WsfPublicReadMethod,
}

impl<'request, T> PendingModelWsfRead<'request, T> {
    /// Apply the held HTTP metadata to the exact returned actor response.
    pub fn finish(self, response: WsfPublicWireResponse) -> OrdinaryWsfReadResponse<'request> {
        finish_wsf_read(self.request, self.method, response)
    }
}

/// Detach only the selected terminal owner without transporting borrowed HTTP state.
#[expect(
    clippy::result_large_err,
    reason = "a miss returns the original linear parser owner without allocating"
)]
pub fn start_terminal_wsf_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Result<
    (WsfTerminalReadCommand, PendingModelWsfRead<'request, T>),
    BoundOrdinaryApplicationRequest<'request, T>,
> {
    let Some(route) = select_wsf_read(&request, environment) else {
        return Err(request);
    };
    let Some(method) = route.read_method() else {
        return Err(request);
    };
    let command = match route {
        WsfOrdinaryRoute::TerminalDirectory(route) => WsfTerminalReadCommand::Directory(route),
        WsfOrdinaryRoute::TerminalDetail(route) => WsfTerminalReadCommand::Detail(route),
        _ => return Err(request),
    };
    Ok((
        command,
        PendingModelWsfRead {
            request,
            method: method.wsf(),
        },
    ))
}

/// Transfer a sealed fleet read to the actor owning current Vessel model publications.
pub enum WsfVesselReadCommand {
    Directory(WsfVesselDirectoryRoute),
    Snapshot(WsfVesselSnapshotRoute),
    Detail(WsfVesselDetailRoute),
}

/// Retain borrowed HTTP headers while giving the fleet actor only its typed operation.
#[expect(
    clippy::result_large_err,
    reason = "a miss returns the original linear parser owner without allocating"
)]
pub fn start_vessel_wsf_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Result<
    (WsfVesselReadCommand, PendingModelWsfRead<'request, T>),
    BoundOrdinaryApplicationRequest<'request, T>,
> {
    let Some(route) = select_wsf_read(&request, environment) else {
        return Err(request);
    };
    let Some(method) = route.read_method() else {
        return Err(request);
    };
    let command = match route {
        WsfOrdinaryRoute::VesselDirectory(route) => WsfVesselReadCommand::Directory(route),
        WsfOrdinaryRoute::VesselSnapshot(route) => WsfVesselReadCommand::Snapshot(route),
        WsfOrdinaryRoute::VesselDetail(route) => WsfVesselReadCommand::Detail(route),
        _ => return Err(request),
    };
    Ok((
        command,
        PendingModelWsfRead {
            request,
            method: method.wsf(),
        },
    ))
}

impl WsfVesselReadCommand {
    /// Preserve three independent wire owners while reading the same current cache.
    pub fn execute<S: WsfPublicRouteStatusPort>(
        self,
        vessels: &WsfVesselModelCacheRead,
        status: &mut S,
    ) -> WsfPublicWireResponse {
        match self {
            Self::Directory(route) => route.execute(vessels, status),
            Self::Snapshot(route) => route.execute(vessels, status),
            Self::Detail(route) => route.execute(vessels, status),
        }
    }
}

impl WsfTerminalReadCommand {
    /// Execute on the thread that owns the actual terminal cache.
    pub async fn execute<A, D, W, S>(
        self,
        ports: TerminalWsfReadPorts<'_, A, D, W>,
        status: &mut S,
    ) -> WsfPublicWireResponse
    where
        A: WsfBulletinNormalizationAuthority,
        D: WsfTerminalDockSqlTransport,
        W: FnMut(WsfTerminalPublicDockWarning),
        S: WsfPublicRouteStatusPort,
    {
        match self {
            Self::Directory(route) => {
                route
                    .execute(
                        ports.terminals.read_view(),
                        ports.docks,
                        ports.warn,
                        ports.bulletin_authority,
                        status,
                    )
                    .await
            }
            Self::Detail(route) => {
                route
                    .execute(
                        ports.terminals,
                        ports.docks,
                        ports.warn,
                        ports.bulletin_authority,
                        status,
                    )
                    .await
            }
        }
    }
}

/// Execute the actual terminal directory/detail routes with their existing async effect order.
pub async fn execute_terminal_wsf_read<'request, T, A, D, W, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: TerminalWsfReadPorts<'_, A, D, W>,
    status: &mut S,
) -> OrdinaryWsfRead<'request, T>
where
    A: WsfBulletinNormalizationAuthority,
    D: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
    S: WsfPublicRouteStatusPort,
{
    match start_terminal_wsf_read(request, environment) {
        Ok((command, pending)) => {
            OrdinaryWsfRead::Response(pending.finish(command.execute(ports, status).await))
        }
        Err(request) => OrdinaryWsfRead::Other(request),
    }
}

/// Bind the canonical WSF family while retaining nonmatching requests for their own owners.
fn select_wsf_read<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<WsfOrdinaryRoute> {
    let resolution = request.resolution(environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        return None;
    };
    // unrelated families keep their own input decoding and application owners
    if selected.family() != OrdinaryApplicationFamily::Wsf {
        return None;
    }
    let OrdinaryApplicationBinding::Route(OrdinaryApplicationRoute::Wsf(route)) = selected.bind(
        OrdinaryApplicationInput::Wsf(WsfOrdinaryDispatchInput::default()),
    ) else {
        return None;
    };
    Some(route)
}

/// Finish one concrete read with the admitted outer fields, retaining its representation.
fn finish_wsf_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: WsfPublicReadMethod,
    response: WsfPublicWireResponse,
) -> OrdinaryWsfReadResponse<'request> {
    OrdinaryWsfReadResponse {
        method,
        cache: CacheHeaders {
            cache_control: Some(response.cache_control),
            cdn_cache_control: Some(response.cdn_cache_control),
            surrogate_control: Some(response.surrogate_control),
        },
        strict_transport_security: request.ingress().selection().strict_transport_security,
        allow_origin: request.cors.origin,
        vary_append: request.cors.vary,
        rate: request.rate_headers,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_cached_wsf_tests.rs"]
mod tests;
