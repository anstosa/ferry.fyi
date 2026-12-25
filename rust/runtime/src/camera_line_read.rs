//! Serve public camera lines and verified live or fixture frame reads.

#[path = "camera_frames_read.rs"]
mod camera_frames_read;

use super::camera_line_runtime::{CacheEvent, ReadCache};
use camera_frames_read::FrameRead;
use ferry_application::{
    api::{
        ordinary_api_dispatch::{OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment},
        ordinary_wsf_camera_application::{
            OrdinaryWsfCameraFrameObservation, OrdinaryWsfCameraLineObservation,
            OrdinaryWsfCameraLineStart, OrdinaryWsfCameraPorts, OrdinaryWsfCameraStart,
            begin_ordinary_wsf_camera, begin_ordinary_wsf_camera_line,
        },
        wsf_public_route_wire::WsfPublicRouteStatusPort,
    },
    contract::{
        CAMERA_LINE_DETECTION_CAMERA_IDS, CameraLineDetectionStatus, camera_detection_areas_config,
    },
    http::{
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        js_safe_integer::trim_js, ordinary_request_body::BoundOrdinaryApplicationRequest,
    },
    jobs::{
        camera_detection_projection::empty_detection_status,
        public_camera_line_detection_cache::PublicCameraLineDetectionCachePort,
    },
};
use std::{
    env, io,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Reject a generated catalog whose saved review policy no longer matches its eligible IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CameraLineCatalogMismatch;

/// Share line snapshots and retain the exact saved eligible-camera ordering.
pub(super) struct CameraLineRead {
    cache: Arc<ReadCache>,
    configured_camera_ids: Vec<String>,
    line_enabled: bool,
    frames: Option<FrameRead>,
}

/// Report completed line output, untouched request custody, or an impossible cold-cache join.
pub(super) enum CameraLineOutput {
    Completed,
    Other,
    Unavailable,
}

struct ColdLinePort;

impl CameraLineRead {
    /// Configure frame transport independently from the fixture's empty line cache.
    pub(super) fn configure(deployed: bool, development_host: bool) -> io::Result<Option<Self>> {
        let line_enabled = match env::var("FERRY_LOCAL_ENABLE_CAMERA_LINE_READ") {
            Err(env::VarError::NotPresent) => false,
            Ok(flag) if flag == "1" => true,
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_ENABLE_CAMERA_LINE_READ must be 1 or unset",
                ));
            }
        };
        let frames = FrameRead::configure(deployed, development_host)?;
        // leave both routes unavailable unless their respective owner is configured
        if !line_enabled && frames.is_none() {
            return Ok(None);
        }
        let mut owner = Self::new()
            .map_err(|_| io::Error::other("camera line catalog does not match its source"))?;
        owner.line_enabled = deployed || line_enabled;
        owner.frames = frames;
        Ok(Some(owner))
    }

    /// Bind the read owner only when the generated catalog repeats the source eligibility rule.
    pub(super) fn new() -> Result<Self, CameraLineCatalogMismatch> {
        let catalog = camera_detection_areas_config();
        let configured_camera_ids = catalog
            .camera_ids
            .iter()
            .filter(|camera_id| {
                // match the source filter: enabled, reviewed, and at least one saved include area
                catalog.cameras.get(*camera_id).is_some_and(|camera| {
                    camera.detection_enabled != Some(false)
                        && camera.reviewed
                        && !camera.allowed_areas.is_empty()
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        // refuse startup instead of silently changing which camera polygons are public
        if configured_camera_ids
            .iter()
            .map(String::as_str)
            .ne(CAMERA_LINE_DETECTION_CAMERA_IDS.iter().copied())
        {
            return Err(CameraLineCatalogMismatch);
        }
        Ok(Self {
            cache: Arc::new(ReadCache::new()),
            configured_camera_ids,
            line_enabled: true,
            frames: None,
        })
    }

    /// lend producer custody only when line detection is enabled
    pub(super) fn detector_cache(&self) -> Option<Arc<ReadCache>> {
        self.line_enabled.then(|| Arc::clone(&self.cache))
    }

    /// Lend the exact public frame service to admitted camera documents.
    pub(super) async fn frames_for_document(
        &self,
        ids: &[String],
    ) -> Option<ferry_application::jobs::public_camera_frame_service::PublicCameraFrameServiceResult>
    {
        self.frames.as_ref()?.snapshot(ids).await
    }

    /// Write one camera result without granting a line read transport authority.
    pub(super) async fn write<'request, T, S, O>(
        &self,
        request: BoundOrdinaryApplicationRequest<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        requested_camera_ids: &[String],
        status: &mut S,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<CameraLineOutput, O::Error>
    where
        S: WsfPublicRouteStatusPort,
        O: BufferedResponseSink,
    {
        // frames-only requests must not observe or wait for a line publication
        if !self.line_enabled
            && matches!(
                request.resolution(environment).kind(),
                OrdinaryApiResolutionKind::Endpoint(endpoint)
                    if endpoint.id() == "getCameraLineDetection"
            )
        {
            return Ok(CameraLineOutput::Unavailable);
        }
        let mut port = ColdLinePort;
        let (selected, mut events) = self.cache.select(|cache| {
            begin_ordinary_wsf_camera_line(
                request,
                environment,
                requested_camera_ids,
                &self.configured_camera_ids,
                cache,
                &mut port,
                status,
            )
        });
        let request = match selected {
            OrdinaryWsfCameraLineStart::Response(response) => {
                response.write(freshness, output)?;
                return Ok(CameraLineOutput::Completed);
            }
            OrdinaryWsfCameraLineStart::Pending(mut pending) => {
                // completed and abandoned generations both retain exact join custody
                let waited = tokio::time::timeout(Duration::from_secs(31), async {
                    while let Ok(event) = events.recv().await {
                        let observed = match event {
                            CacheEvent::Published(publication) => {
                                pending.observe_publication(&publication, status)
                            }
                            CacheEvent::Abandoned(receipt) => {
                                pending.observe_abandoned(&receipt, status)
                            }
                        };
                        match observed {
                            OrdinaryWsfCameraLineObservation::Pending(next)
                            | OrdinaryWsfCameraLineObservation::Rejected(next) => pending = next,
                            OrdinaryWsfCameraLineObservation::Completed(response)
                            | OrdinaryWsfCameraLineObservation::Failed(response) => {
                                return Some(response);
                            }
                            OrdinaryWsfCameraLineObservation::NotPending(_) => return None,
                        }
                    }
                    None
                })
                .await;
                let Ok(Some(response)) = waited else {
                    return Ok(CameraLineOutput::Unavailable);
                };
                response.write(freshness, output)?;
                return Ok(CameraLineOutput::Completed);
            }
            OrdinaryWsfCameraLineStart::Other(request) => request,
        };
        let Some(frames) = &self.frames else {
            return Ok(CameraLineOutput::Other);
        };
        let ((selected, mut publications), _) = self.cache.select(|cache| {
            frames.select(|frame_tracker, frame_port| {
                begin_ordinary_wsf_camera(
                    request,
                    environment,
                    requested_camera_ids,
                    OrdinaryWsfCameraPorts {
                        frame_tracker,
                        frame_port,
                        configured_camera_ids: &self.configured_camera_ids,
                        line_cache: cache,
                        line_port: &mut port,
                        status,
                    },
                )
            })
        });
        let (commands, mut pending) = match selected {
            OrdinaryWsfCameraStart::Response(response) => {
                response.write(freshness, output)?;
                return Ok(CameraLineOutput::Completed);
            }
            OrdinaryWsfCameraStart::FramePending { commands, pending } => (commands, pending),
            _ => return Ok(CameraLineOutput::Other),
        };
        frames.dispatch(commands);
        // leave bounded room for the existing five-second transport deadline to publish failure
        let waited = tokio::time::timeout(Duration::from_secs(6), async {
            // unrelated frame publications never take custody of this exact request
            while let Ok(observed) = publications.recv().await {
                match pending.observe_publication(&observed, status) {
                    OrdinaryWsfCameraFrameObservation::Pending(still_waiting)
                    | OrdinaryWsfCameraFrameObservation::Rejected(still_waiting) => {
                        pending = still_waiting;
                    }
                    OrdinaryWsfCameraFrameObservation::Completed(response) => {
                        return Some(response);
                    }
                    OrdinaryWsfCameraFrameObservation::NotPending(_) => return None,
                }
            }
            None
        })
        .await;
        let Ok(Some(response)) = waited else {
            return Ok(CameraLineOutput::Unavailable);
        };
        response.write(freshness, output)?;
        Ok(CameraLineOutput::Completed)
    }
}

impl PublicCameraLineDetectionCachePort for ColdLinePort {
    /// Sample the request clock once per selected camera as the Node cache-miss path does.
    fn now_ms(&mut self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .unwrap_or(-1)
    }

    /// Project the canonical reviewed saved polygons without starting detector work.
    fn configured_empty_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
    ) -> CameraLineDetectionStatus {
        empty_detection_status(
            camera_id,
            checked_at as f64,
            "No cached line detection status".to_owned(),
            camera_detection_areas_config().cameras.get(camera_id),
        )
    }
}

/// Decode Express's single-string `ids` query shape and reject its array shape to defaults.
pub(super) fn requested_camera_ids(query: Option<&str>) -> Vec<String> {
    use super::request_query::{Parameter, parameter};

    // missing and array-shaped values both select configured defaults
    let Parameter::Scalar(ids) = parameter(query, "ids") else {
        return Vec::new();
    };
    ids.split(',')
        .map(trim_js)
        .filter(|camera_id| !camera_id.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Match Express string, repeated-array, percent, plus, empty and unrelated query shapes.
    #[test]
    fn decodes_only_one_exact_ids_string() {
        assert_eq!(requested_camera_ids(None), Vec::<String>::new());
        assert_eq!(
            requested_camera_ids(Some("ids=%209164%2C9166+%20&details=true")),
            ["9164", "9166"]
        );
        assert_eq!(
            requested_camera_ids(Some("ids=9164&ids=9166")),
            Vec::<String>::new()
        );
        assert_eq!(
            requested_camera_ids(Some("ids%5B%5D=9164")),
            Vec::<String>::new()
        );
        assert_eq!(requested_camera_ids(Some("ids=9164%ZZ")), ["9164%ZZ"]);
    }

    /// Bind the generated eligible IDs back to reviewed, enabled, nonempty saved polygons.
    #[test]
    fn accepts_the_generated_saved_catalog() {
        let owner = CameraLineRead::new().expect("generated catalog must match source eligibility");
        assert_eq!(owner.configured_camera_ids.len(), 7);
        assert_eq!(owner.configured_camera_ids[0], "9174");
        assert_eq!(owner.configured_camera_ids[6], "9164");
        // the unreviewed paired view stays out of public line detection
        assert!(!owner.configured_camera_ids.iter().any(|id| id == "9394"));
    }

    /// a frames-only owner cannot supply a detector to the scheduler
    #[test]
    fn frames_only_owner_withholds_detector_cache() {
        let mut owner = CameraLineRead::new().unwrap();
        assert!(owner.detector_cache().is_some());
        owner.line_enabled = false;
        assert!(owner.detector_cache().is_none());
    }
}
