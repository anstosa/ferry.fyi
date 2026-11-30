//! Execute admitted ordinary camera reads through the existing typed WSF owners.

use crate::{
    contract::CameraLineDetectionStatus,
    http::{
        buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
    },
    jobs::{
        camera_frame_status_tracker::{
            CameraFrameHeadCommand, CameraFramePublication, CameraFrameStatusTracker,
        },
        camera_line_detection_refresh::{
            CameraLineDetectionCacheState, CameraLineDetectionCompletionReceipt,
            CameraLineDetectionPublication,
        },
        public_camera_frame_service::{
            PendingPublicCameraFrameServiceRead, PublicCameraFrameServiceObservation,
            PublicCameraFrameServicePort,
        },
        public_camera_line_detection_cache::{
            PendingPublicCameraLineDetectionCacheRead, PublicCameraLineDetectionCacheObservation,
            PublicCameraLineDetectionCachePort,
        },
    },
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_application_dispatch::{
        OrdinaryApplicationBinding, OrdinaryApplicationFamily, OrdinaryApplicationInput,
        OrdinaryApplicationRoute, OrdinaryApplicationSelection, select_ordinary_application,
    },
    wsf_ordinary_dispatch::{
        WsfCameraFramesRoute, WsfCameraFramesStart, WsfCameraLineDetectionRoute,
        WsfCameraLineDetectionStart, WsfOrdinaryDispatchInput, WsfOrdinaryRoute,
    },
    wsf_public_route_wire::{WsfPublicReadMethod, WsfPublicRouteStatusPort, WsfPublicWireResponse},
};

/// Existing frame, line-cache, and final-status owners borrowed for one begin call.
pub struct OrdinaryWsfCameraPorts<'a, F, L, S> {
    pub frame_tracker: &'a mut CameraFrameStatusTracker,
    pub frame_port: &'a mut F,
    pub configured_camera_ids: &'a [String],
    pub line_cache: &'a CameraLineDetectionCacheState<CameraLineDetectionStatus>,
    pub line_port: &'a mut L,
    pub status: &'a mut S,
}

/// A completed camera response retaining the admitted outer middleware fields.
pub struct OrdinaryWsfCameraResponse<'request> {
    pub cache: CacheHeaders,
    pub allow_origin: Option<&'request str>,
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    method: WsfPublicReadMethod,
    response: WsfPublicWireResponse,
}

impl OrdinaryWsfCameraResponse<'_> {
    /// Apply the retained GET or HEAD method and final conditional response policy.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryWsfCameraResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryWsfCameraResponsePlan {
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }
}

/// Final route-owned fields beside the shared buffered response plan.
pub struct OrdinaryWsfCameraResponsePlan<'body, 'headers> {
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub buffered: BufferedPlan<'body, 'headers>,
}

/// A completed response, retained typed task custody, or untouched unrelated request.
pub enum OrdinaryWsfCameraStart<'request, T> {
    Response(OrdinaryWsfCameraResponse<'request>),
    FramePending {
        commands: Vec<CameraFrameHeadCommand>,
        pending: PendingOrdinaryWsfCameraFrames<'request, T>,
    },
    LinePending(PendingOrdinaryWsfCameraLineDetection<'request, T>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// A line-only completed response, exact pending cache join, or untouched request owner.
pub enum OrdinaryWsfCameraLineStart<'request, T> {
    Response(OrdinaryWsfCameraResponse<'request>),
    Pending(PendingOrdinaryWsfCameraLineDetection<'request, T>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Retain admitted request, route, method, and exact frame-service join until completion.
#[must_use = "pending ordinary frame reads retain admitted response custody"]
pub struct PendingOrdinaryWsfCameraFrames<'request, T> {
    request: BoundOrdinaryApplicationRequest<'request, T>,
    route: WsfCameraFramesRoute,
    method: WsfPublicReadMethod,
    read: PendingPublicCameraFrameServiceRead,
}

/// Preserve pending or rejected custody until one exact frame publication completes it.
pub enum OrdinaryWsfCameraFrameObservation<'request, T> {
    Pending(PendingOrdinaryWsfCameraFrames<'request, T>),
    Completed(OrdinaryWsfCameraResponse<'request>),
    Rejected(PendingOrdinaryWsfCameraFrames<'request, T>),
    NotPending(PendingOrdinaryWsfCameraFrames<'request, T>),
}

/// Retain admitted request, route, method, and exact line-cache joins until terminal output.
#[must_use = "pending ordinary line reads retain admitted response custody"]
pub struct PendingOrdinaryWsfCameraLineDetection<'request, T> {
    request: BoundOrdinaryApplicationRequest<'request, T>,
    route: WsfCameraLineDetectionRoute,
    method: WsfPublicReadMethod,
    read: PendingPublicCameraLineDetectionCacheRead,
}

/// Preserve line-cache custody or expose its exact completed or failed response.
pub enum OrdinaryWsfCameraLineObservation<'request, T> {
    Pending(PendingOrdinaryWsfCameraLineDetection<'request, T>),
    Completed(OrdinaryWsfCameraResponse<'request>),
    Failed(OrdinaryWsfCameraResponse<'request>),
    Rejected(PendingOrdinaryWsfCameraLineDetection<'request, T>),
    NotPending(PendingOrdinaryWsfCameraLineDetection<'request, T>),
}

/// Select and begin one admitted ordinary camera route through its existing typed owner.
pub fn begin_ordinary_wsf_camera<'request, T, F, L, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    camera_ids: &[String],
    ports: OrdinaryWsfCameraPorts<'_, F, L, S>,
) -> OrdinaryWsfCameraStart<'request, T>
where
    F: PublicCameraFrameServicePort,
    L: PublicCameraLineDetectionCachePort,
    S: WsfPublicRouteStatusPort,
{
    let Some(route) = select_camera_route(&request, environment, camera_ids) else {
        return OrdinaryWsfCameraStart::Other(request);
    };
    let Some(method) = route.read_method().map(|method| method.wsf()) else {
        return OrdinaryWsfCameraStart::Other(request);
    };
    match route {
        WsfOrdinaryRoute::CameraFrames(route) => {
            match route.begin(ports.frame_tracker, ports.frame_port, ports.status) {
                WsfCameraFramesStart::Ready(response) => OrdinaryWsfCameraStart::Response(
                    finish_camera_response(request, method, response),
                ),
                WsfCameraFramesStart::Pending { commands, read } => {
                    OrdinaryWsfCameraStart::FramePending {
                        commands,
                        pending: PendingOrdinaryWsfCameraFrames {
                            request,
                            route,
                            method,
                            read,
                        },
                    }
                }
            }
        }
        WsfOrdinaryRoute::CameraLineDetection(route) => match route.begin(
            ports.configured_camera_ids,
            ports.line_cache,
            ports.line_port,
            ports.status,
        ) {
            WsfCameraLineDetectionStart::Ready(response) => {
                OrdinaryWsfCameraStart::Response(finish_camera_response(request, method, response))
            }
            WsfCameraLineDetectionStart::Pending(read) => {
                OrdinaryWsfCameraStart::LinePending(PendingOrdinaryWsfCameraLineDetection {
                    request,
                    route,
                    method,
                    read,
                })
            }
        },
        _ => OrdinaryWsfCameraStart::Other(request),
    }
}

/// Select only the public line route without admitting frame tracker or transport work.
pub fn begin_ordinary_wsf_camera_line<'request, T, L, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    camera_ids: &[String],
    configured_camera_ids: &[String],
    line_cache: &CameraLineDetectionCacheState<CameraLineDetectionStatus>,
    line_port: &mut L,
    status: &mut S,
) -> OrdinaryWsfCameraLineStart<'request, T>
where
    L: PublicCameraLineDetectionCachePort,
    S: WsfPublicRouteStatusPort,
{
    let Some(selected) = select_camera_route(&request, environment, camera_ids) else {
        return OrdinaryWsfCameraLineStart::Other(request);
    };
    let Some(method) = selected.read_method().map(|method| method.wsf()) else {
        return OrdinaryWsfCameraLineStart::Other(request);
    };
    let WsfOrdinaryRoute::CameraLineDetection(route) = selected else {
        return OrdinaryWsfCameraLineStart::Other(request);
    };
    match route.begin(configured_camera_ids, line_cache, line_port, status) {
        WsfCameraLineDetectionStart::Ready(response) => {
            OrdinaryWsfCameraLineStart::Response(finish_camera_response(request, method, response))
        }
        WsfCameraLineDetectionStart::Pending(read) => {
            OrdinaryWsfCameraLineStart::Pending(PendingOrdinaryWsfCameraLineDetection {
                request,
                route,
                method,
                read,
            })
        }
    }
}

impl<'request, T> PendingOrdinaryWsfCameraFrames<'request, T> {
    /// Observe one immutable exact tracker publication and retain custody until completion.
    pub fn observe_publication<S: WsfPublicRouteStatusPort>(
        mut self,
        publication: &CameraFramePublication,
        status: &mut S,
    ) -> OrdinaryWsfCameraFrameObservation<'request, T> {
        match self.read.observe_publication(publication) {
            PublicCameraFrameServiceObservation::Pending => {
                OrdinaryWsfCameraFrameObservation::Pending(self)
            }
            PublicCameraFrameServiceObservation::Completed(result) => {
                let response = self.route.finish(&result, status);
                OrdinaryWsfCameraFrameObservation::Completed(finish_camera_response(
                    self.request,
                    self.method,
                    response,
                ))
            }
            PublicCameraFrameServiceObservation::Rejected => {
                OrdinaryWsfCameraFrameObservation::Rejected(self)
            }
            PublicCameraFrameServiceObservation::NotPending => {
                OrdinaryWsfCameraFrameObservation::NotPending(self)
            }
        }
    }
}

impl<'request, T> PendingOrdinaryWsfCameraLineDetection<'request, T> {
    /// Observe one exact immutable cache publication and retain all unmatched custody.
    pub fn observe_publication<S: WsfPublicRouteStatusPort>(
        mut self,
        publication: &CameraLineDetectionPublication<CameraLineDetectionStatus>,
        status: &mut S,
    ) -> OrdinaryWsfCameraLineObservation<'request, T> {
        let observation = self.read.observe_publication(publication);
        self.finish_observation(observation, status)
    }

    /// Observe exact reservation abandonment without reading replacement cache state.
    pub fn observe_abandoned<S: WsfPublicRouteStatusPort>(
        mut self,
        receipt: &CameraLineDetectionCompletionReceipt,
        status: &mut S,
    ) -> OrdinaryWsfCameraLineObservation<'request, T> {
        let observation = self.read.observe_abandoned(receipt);
        self.finish_observation(observation, status)
    }

    /// Convert one retained cache observation without manufacturing task completion.
    fn finish_observation<S: WsfPublicRouteStatusPort>(
        self,
        observation: PublicCameraLineDetectionCacheObservation,
        status: &mut S,
    ) -> OrdinaryWsfCameraLineObservation<'request, T> {
        match observation {
            PublicCameraLineDetectionCacheObservation::Pending => {
                OrdinaryWsfCameraLineObservation::Pending(self)
            }
            PublicCameraLineDetectionCacheObservation::Completed(outcome) => {
                let response = self.route.finish(&outcome, status);
                OrdinaryWsfCameraLineObservation::Completed(finish_camera_response(
                    self.request,
                    self.method,
                    response,
                ))
            }
            PublicCameraLineDetectionCacheObservation::Failed(outcome) => {
                let response = self.route.finish(&outcome, status);
                OrdinaryWsfCameraLineObservation::Failed(finish_camera_response(
                    self.request,
                    self.method,
                    response,
                ))
            }
            PublicCameraLineDetectionCacheObservation::Rejected => {
                OrdinaryWsfCameraLineObservation::Rejected(self)
            }
            PublicCameraLineDetectionCacheObservation::NotPending => {
                OrdinaryWsfCameraLineObservation::NotPending(self)
            }
        }
    }
}

/// Bind only camera routes while retaining unrelated admitted request ownership.
fn select_camera_route<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
    camera_ids: &[String],
) -> Option<WsfOrdinaryRoute> {
    let resolution = request.resolution(environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        return None;
    };
    // another application family retains its own decoded input and effects
    if selected.family() != OrdinaryApplicationFamily::Wsf {
        return None;
    }
    let OrdinaryApplicationBinding::Route(OrdinaryApplicationRoute::Wsf(route)) =
        selected.bind(OrdinaryApplicationInput::Wsf(WsfOrdinaryDispatchInput {
            camera_ids,
        }))
    else {
        return None;
    };
    Some(route)
}

/// Combine final route bytes with the already-admitted ordinary outer response fields.
fn finish_camera_response<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: WsfPublicReadMethod,
    response: WsfPublicWireResponse,
) -> OrdinaryWsfCameraResponse<'request> {
    OrdinaryWsfCameraResponse {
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
#[path = "ordinary_wsf_camera_application_tests.rs"]
mod tests;
