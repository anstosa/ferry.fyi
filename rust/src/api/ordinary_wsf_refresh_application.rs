//! Bind canonical refresh POSTs to their existing detached upstream work owners.

use crate::{
    http::{
        buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
    },
    jobs::wsf_vessel_model_cache::WsfVesselModelCacheRead,
};

use super::{
    bulletin_refresh::{
        BulletinFreshness, BulletinRefreshAdmission, BulletinRefreshGate, BulletinRefreshTask,
        BulletinRefreshWait,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    vessel_refresh::{
        LocalVesselRefreshFailure, VesselRefreshAdmission, VesselRefreshGate, VesselRefreshTask,
        VesselRefreshWait,
    },
    vessels::VesselErrorBody,
    wsf_ordinary_dispatch::{
        WsfBulletinRefreshRoute, WsfOrdinaryDispatch, WsfOrdinaryDispatchInput, WsfOrdinaryRoute,
        WsfVesselRefreshRoute, dispatch_wsf_ordinary,
    },
    wsf_public_route_wire::{
        WsfPublicRouteStatusPort, WsfPublicWireResponse, error_body, route_bytes,
    },
    wsf_public_routes::{WsfPublicRefreshWorkerStopped, bulletin_freshness_response},
};

/// Retain the installed admission fields even when a worker cannot complete.
pub struct RefreshResponseHeaders<'request> {
    pub allow_origin: Option<&'request str>,
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
}

impl<'request> RefreshResponseHeaders<'request> {
    /// Consume the admitted request and release its unused parsed POST body.
    fn from_request<T>(request: BoundOrdinaryApplicationRequest<'request, T>) -> Self {
        Self {
            strict_transport_security: request.ingress().selection().strict_transport_security,
            allow_origin: request.cors.origin,
            vary_append: request.cors.vary,
            rate: request.rate_headers,
        }
    }
}

/// A completed native refresh response retains exact route bytes and admitted headers.
pub struct OrdinaryWsfRefreshResponse<'request> {
    pub headers: RefreshResponseHeaders<'request>,
    response: WsfPublicWireResponse,
}

impl OrdinaryWsfRefreshResponse<'_> {
    /// Preserve the route's complete cache policy and exact POST sender semantics.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> WsfRefreshResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        WsfRefreshResponsePlan {
            cache: CacheHeaders {
                cache_control: Some(self.response.cache_control),
                cdn_cache_control: Some(self.response.cdn_cache_control),
                surrogate_control: Some(self.response.surrogate_control),
            },
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }
}

/// Final representation and route metadata for the physical response owner.
pub struct WsfRefreshResponsePlan<'body, 'headers> {
    pub cache: CacheHeaders,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub buffered: BufferedPlan<'body, 'headers>,
}

/// The unique existing task authority transfers to the retained detached supervisor.
#[must_use = "transfer the existing refresh task to its owning supervisor"]
pub enum WsfRefreshTask {
    Vessel(VesselRefreshTask),
    Bulletin(BulletinRefreshTask),
}

/// Keep request waiter custody separate from detached task ownership.
#[must_use = "await the refresh waiter or drop it on request disconnect"]
pub struct PendingWsfRefresh<'request> {
    headers: RefreshResponseHeaders<'request>,
    route: PendingRoute,
}

enum PendingRoute {
    Vessel(WsfVesselRefreshRoute, VesselRefreshWait),
    Bulletin(WsfBulletinRefreshRoute, BulletinRefreshWait),
}

/// A worker stop remains an explicit non-wire handoff with its admitted headers.
pub struct WsfRefreshStopped<'request> {
    pub headers: RefreshResponseHeaders<'request>,
    pub failure: WsfPublicRefreshWorkerStopped,
}

impl<'request> PendingWsfRefresh<'request> {
    /// Finish each admitted waiter through its existing selected native route owner.
    pub async fn finish<B: BulletinFreshness, S: WsfPublicRouteStatusPort>(
        self,
        vessels: &WsfVesselModelCacheRead,
        bulletins: &B,
        status: &mut S,
    ) -> Result<OrdinaryWsfRefreshResponse<'request>, WsfRefreshStopped<'request>> {
        let Self { headers, route } = self;
        let response = match route {
            PendingRoute::Vessel(route, wait) => route.finish(wait, vessels, status).await,
            PendingRoute::Bulletin(route, wait) => route.finish(wait, bulletins, status).await,
        };
        Self::complete(headers, response)
    }

    /// Read the already projected snapshot only after the detached updates have settled.
    pub async fn finish_detached<B, S, F>(
        self,
        vessel_snapshot: impl FnOnce() -> F,
        bulletins: &B,
        status: &mut S,
    ) -> Result<OrdinaryWsfRefreshResponse<'request>, WsfRefreshStopped<'request>>
    where
        B: BulletinFreshness,
        S: WsfPublicRouteStatusPort,
        F: std::future::Future<Output = Option<WsfPublicWireResponse>>,
    {
        let Self { headers, route } = self;
        let response = match route {
            PendingRoute::Vessel(_, wait) => {
                let failure = |status: &mut S| {
                    route_bytes(
                        502,
                        error_body(VesselErrorBody::RefreshUnavailable.value()),
                        status.wsf_status(),
                        Some("noindex, noarchive"),
                    )
                };
                match wait.await_local_update().await {
                    Ok(()) => Ok(vessel_snapshot().await.unwrap_or_else(|| failure(status))),
                    Err(LocalVesselRefreshFailure::Rejected) => Ok(failure(status)),
                    Err(LocalVesselRefreshFailure::WorkerStopped) => {
                        Err(WsfPublicRefreshWorkerStopped)
                    }
                }
            }
            PendingRoute::Bulletin(route, wait) => route.finish(wait, bulletins, status).await,
        };
        Self::complete(headers, response)
    }

    /// Retain the same admitted outer metadata when the refresh writes a wire response.
    fn complete(
        headers: RefreshResponseHeaders<'request>,
        response: Result<WsfPublicWireResponse, WsfPublicRefreshWorkerStopped>,
    ) -> Result<OrdinaryWsfRefreshResponse<'request>, WsfRefreshStopped<'request>> {
        match response {
            Ok(response) => Ok(OrdinaryWsfRefreshResponse { headers, response }),
            Err(failure) => Err(WsfRefreshStopped { headers, failure }),
        }
    }
}

/// Return either an existing immediate response, independent work, or another owner.
pub enum WsfRefreshApplication<'request, T> {
    Ready(OrdinaryWsfRefreshResponse<'request>),
    Join(PendingWsfRefresh<'request>),
    Start {
        task: WsfRefreshTask,
        waiter: PendingWsfRefresh<'request>,
    },
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Bind only canonical refresh POSTs after the existing ordinary origin and quota checks.
pub fn begin_wsf_refresh<'request, T, B, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    vessel_gate: &VesselRefreshGate,
    bulletin_gate: &BulletinRefreshGate,
    bulletins: &B,
    status: &mut S,
) -> WsfRefreshApplication<'request, T>
where
    B: BulletinFreshness,
    S: WsfPublicRouteStatusPort,
{
    let WsfOrdinaryDispatch::Route(route) = dispatch_wsf_ordinary(
        &request.resolution(environment),
        WsfOrdinaryDispatchInput::default(),
    ) else {
        return WsfRefreshApplication::Other(request);
    };
    match route {
        WsfOrdinaryRoute::VesselRefresh(route) => {
            let headers = RefreshResponseHeaders::from_request(request);
            match route.admit(vessel_gate) {
                VesselRefreshAdmission::Join(wait) => {
                    WsfRefreshApplication::Join(PendingWsfRefresh {
                        headers,
                        route: PendingRoute::Vessel(route, wait),
                    })
                }
                VesselRefreshAdmission::Start { task, wait } => WsfRefreshApplication::Start {
                    task: WsfRefreshTask::Vessel(task),
                    waiter: PendingWsfRefresh {
                        headers,
                        route: PendingRoute::Vessel(route, wait),
                    },
                },
            }
        }
        WsfOrdinaryRoute::BulletinRefresh(route) => {
            let headers = RefreshResponseHeaders::from_request(request);
            match route.admit(bulletin_gate, bulletins) {
                BulletinRefreshAdmission::Fresh(reply) => {
                    WsfRefreshApplication::Ready(OrdinaryWsfRefreshResponse {
                        headers,
                        response: bulletin_freshness_response(
                            reply.source_updated_at,
                            status.wsf_status(),
                        ),
                    })
                }
                BulletinRefreshAdmission::Join(wait) => {
                    WsfRefreshApplication::Join(PendingWsfRefresh {
                        headers,
                        route: PendingRoute::Bulletin(route, wait),
                    })
                }
                BulletinRefreshAdmission::Start { task, wait } => WsfRefreshApplication::Start {
                    task: WsfRefreshTask::Bulletin(task),
                    waiter: PendingWsfRefresh {
                        headers,
                        route: PendingRoute::Bulletin(route, wait),
                    },
                },
            }
        }
        _ => WsfRefreshApplication::Other(request),
    }
}

#[cfg(test)]
#[path = "ordinary_wsf_refresh_application_tests.rs"]
mod tests;
