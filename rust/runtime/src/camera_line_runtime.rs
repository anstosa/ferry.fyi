//! Execute reviewed classical camera scans through bounded provider and cache ownership.

use super::{
    fixture_https::{Authority, HttpsClient},
    openai_camera_prepare::PrivateDetector,
};
use bytes::Bytes;
use ferry_application::{
    api::admin_operations_route::AdminOperationName,
    contract::{
        CAMERA_LINE_DETECTION_CAMERA_IDS, CameraLineDetectionStatus, camera_detection_areas_config,
    },
    jobs::{
        camera_detection_projection::{
            DetectorJsonValue, empty_detection_status, successful_detection_status,
        },
        camera_line_detection_refresh::{
            CameraLineDetectionCacheState, CameraLineDetectionCompletionReceipt,
            CameraLineDetectionPublication, CameraLineDetectionToken,
        },
        camera_line_detection_transport::{
            CameraLineDetectorConfiguration, CameraLineDetectorDispatch,
            detector_response_error_message, select_camera_line_detection_transport,
        },
    },
};
use http_body_util::Full;
use hyper::Uri;
use rustls::RootCertStore;
use serde_json::Value;
use std::{
    env, io,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::broadcast,
    time::{Instant, timeout},
};

const SOURCE_LIMIT: usize = 8 * 1024 * 1024;
const RESULT_LIMIT: usize = 1024 * 1024;
const BODY_LIMIT: Duration = Duration::from_secs(10);
type Cache = CameraLineDetectionCacheState<CameraLineDetectionStatus>;

#[derive(Clone)]
pub(super) enum CacheEvent {
    Published(CameraLineDetectionPublication<CameraLineDetectionStatus>),
    Abandoned(CameraLineDetectionCompletionReceipt),
}

/// Share one exact process-local cache without lending any upstream authority to a reader.
pub(super) struct ReadCache {
    state: Mutex<Cache>,
    events: broadcast::Sender<CacheEvent>,
}

impl ReadCache {
    /// Allocate bounded completion custody for one reviewed catalog.
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(Cache::new()),
            events: broadcast::channel(2 * CAMERA_LINE_DETECTION_CAMERA_IDS.len().max(1)).0,
        }
    }

    /// Subscribe before selecting joins so even an immediate producer completion is retained.
    pub(super) fn select<T>(
        &self,
        select: impl FnOnce(&Cache) -> T,
    ) -> (T, broadcast::Receiver<CacheEvent>) {
        let state = self.state.lock().expect("line cache");
        let events = self.events.subscribe();
        (select(&state), events)
    }

    /// Retain only a new eligible generation; recent and in-flight results are never replaced.
    fn reserve(&self, camera: &'static str, at: i64) -> Option<Reservation<'_>> {
        let mut state = self.state.lock().expect("line cache");
        if state.is_recent(camera, at) || state.in_progress(camera).is_some() {
            return None;
        }
        let token = state.begin_in_progress(camera, at);
        Some(Reservation {
            owner: self,
            token,
            camera,
            at,
        })
    }
}

struct Reservation<'a> {
    owner: &'a ReadCache,
    token: CameraLineDetectionToken,
    camera: &'static str,
    at: i64,
}

impl Reservation<'_> {
    /// Complete only this exact generation and wake readers while holding the same cache lock.
    fn publish(self, status: CameraLineDetectionStatus) {
        let mut state = self.owner.state.lock().expect("line cache");
        if let Some(publication) =
            state.complete_with_publication(self.camera, self.token, self.at, status)
        {
            let _ = self.owner.events.send(CacheEvent::Published(publication));
        }
    }
}

impl Drop for Reservation<'_> {
    /// On loss, retire the exact promise without claiming any unobserved outcome.
    fn drop(&mut self) {
        let mut state = self.owner.state.lock().expect("line cache");
        if let Some(receipt) = state.abandon_in_progress(self.camera, self.token) {
            let _ = self.owner.events.send(CacheEvent::Abandoned(receipt));
        }
    }
}

#[derive(Debug)]
pub(super) struct OwnershipLost;

/// Hold fixed WSDOT ingress, already-authorized Python detector, and shared status custody.
pub(super) struct Runtime {
    cache: Arc<ReadCache>,
    source: HttpsClient,
    endpoint: String,
    detector: PrivateDetector,
}

impl Runtime {
    /// Use reviewed public camera sources and only the development loopback detector.
    pub(super) fn development(
        cache: Arc<ReadCache>,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        let source = HttpsClient::production_camera(roots.clone(), Authority::WsdotCameraImages)
            .map_err(|_| io::Error::other("invalid WSDOT camera authority"))?;
        Self::configured(
            cache,
            source,
            roots,
            "http://127.0.0.1:8001/detect".to_owned(),
            true,
        )
    }

    /// Disable scheduled transport when the deployment has no installed detector endpoint.
    pub(super) fn production(
        cache: Arc<ReadCache>,
        roots: RootCertStore,
    ) -> io::Result<Option<Arc<Self>>> {
        let endpoint = match env::var("CAR_DETECTION_ENDPOINT") {
            Err(env::VarError::NotPresent) => return Ok(None),
            Ok(value) if value.is_empty() => return Ok(None),
            Ok(value) => value,
            Err(_) => return Err(io::Error::other("invalid camera detector endpoint")),
        };
        let source = HttpsClient::production_camera(roots.clone(), Authority::WsdotCameraImages)
            .map_err(|_| io::Error::other("invalid WSDOT camera authority"))?;
        Self::configured(cache, source, roots, endpoint, false).map(Some)
    }

    /// Keep the same host identity with only loopback network access in a marked test.
    pub(super) fn fixture(
        cache: Arc<ReadCache>,
        endpoint: String,
        address: SocketAddr,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        let source = HttpsClient::new(address, roots.clone(), Authority::WsdotCameraImages)
            .map_err(|_| io::Error::other("invalid camera fixture authority"))?;
        Self::configured(cache, source, roots, endpoint, true)
    }

    /// Select only the installed detector path and never transport to a caller's URL.
    fn configured(
        cache: Arc<ReadCache>,
        source: HttpsClient,
        roots: RootCertStore,
        endpoint: String,
        fixture_only: bool,
    ) -> io::Result<Arc<Self>> {
        let detector =
            PrivateDetector::new(roots, &endpoint, fixture_only, &["/detect", "/detect/"])
                .map_err(|_| io::Error::other("invalid camera detection endpoint"))?;
        Ok(Arc::new(Self {
            cache,
            source,
            endpoint,
            detector,
        }))
    }

    /// Run reviewed cameras serially, stopping new transport and publication on owner loss.
    pub(super) async fn run(&self, admitted: Arc<AtomicBool>) -> Result<(), OwnershipLost> {
        self.scan(CAMERA_LINE_DETECTION_CAMERA_IDS, &admitted).await
    }

    /// Complete an explicitly selected subset only from the generated reviewed roster.
    async fn scan(&self, ids: &[&'static str], admitted: &AtomicBool) -> Result<(), OwnershipLost> {
        for &camera in ids {
            held(admitted)?;
            let at = wall_ms().ok_or(OwnershipLost)?;
            let Some(reservation) = self.cache.reserve(camera, at) else {
                continue;
            };
            let config = camera_detection_areas_config()
                .cameras
                .get(camera)
                .ok_or(OwnershipLost)?;
            let observed = self.detect(camera, admitted).await;
            held(admitted)?;
            let result = match observed {
                Ok(detections) => {
                    successful_detection_status(camera, at as f64, config, &detections, false)
                }
                Err(message) => empty_detection_status(camera, at as f64, message, Some(config)),
            };
            reservation.publish(result);
        }
        Ok(())
    }

    /// Verify an exact new publication and immediate unchanged-cache reuse under fixture authority.
    pub(super) async fn verify_one(&self, camera: &str) -> io::Result<()> {
        let id = CAMERA_LINE_DETECTION_CAMERA_IDS
            .iter()
            .copied()
            .find(|id| *id == camera)
            .ok_or_else(|| io::Error::other("camera is not reviewed"))?;
        let active = AtomicBool::new(true);
        let invalid = |_| io::Error::other("line scan ownership");
        self.scan(&[id], &active).await.map_err(invalid)?;
        let (first, _) = self.cache.select(|state| state.status_snapshot(id));
        let first = first
            .filter(|result| result.error.is_none() && result.detections.is_none())
            .ok_or_else(|| {
                io::Error::other("line scan did not publish sanitized detector success")
            })?;
        self.scan(&[id], &active).await.map_err(invalid)?;
        let (second, _) = self.cache.select(|state| state.status_snapshot(id));
        if !second.is_some_and(|second| Arc::ptr_eq(&first, &second)) {
            return Err(io::Error::other(
                "line scan did not reuse the recent exact result",
            ));
        }
        Ok(())
    }

    /// Settle each outbound stage before admitting the next exact provider request.
    async fn detect(
        &self,
        camera: &'static str,
        admitted: &AtomicBool,
    ) -> Result<Vec<ferry_application::contract::VehicleDetection>, String> {
        let target = select_camera_line_detection_transport(
            AdminOperationName::CameraLineDetectionRefresh,
            camera,
        )
        .map_err(|_| "Camera detection configuration mismatch".to_owned())?;
        let image = target.image_request();
        let uri = image
            .url()
            .parse::<Uri>()
            .map_err(|_| "Invalid image URL".to_owned())?;
        // generated pixel source must remain on the pinned WSDOT authority
        if uri.scheme_str() != Some("https") || uri.host() != Some("images.wsdot.wa.gov") {
            return Err("Invalid image URL".to_owned());
        }
        let target = uri
            .path_and_query()
            .ok_or("Invalid image URL")?
            .as_str()
            .parse()
            .map_err(|_| "Invalid image URL".to_owned())?;
        let until = Instant::now() + Duration::from_millis(image.header_timeout_ms() as u64);
        held(admitted).map_err(|_| "Camera line ownership lost".to_owned())?;
        let response = self
            .source
            .get(target, "*/*", until)
            .await
            .map_err(|_| "Image request failed".to_owned())?;
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let image = image
            .observe_headers(response.status().as_u16(), content_type)
            .map_err(|error| error.source_message())?;
        let bytes = response
            .body(SOURCE_LIMIT, Instant::now() + BODY_LIMIT)
            .await
            .map_err(|_| "Image response body failed".to_owned())?;
        let detector = image
            .complete(bytes.to_vec())
            .prepare_detector(CameraLineDetectorConfiguration::endpoint(Some(
                &self.endpoint,
            )))
            .map_err(|error| error.source_message().to_owned())?;
        let CameraLineDetectorDispatch::Endpoint(detector) = detector else {
            return Err("Detector request failed".to_owned());
        };
        let mut request = self.detector.post().header("connection", "close");
        for (name, value) in detector.headers() {
            request = request.header(name, value);
        }
        let request = request
            .body(Full::new(Bytes::copy_from_slice(detector.body())))
            .map_err(|_| "Detector request failed".to_owned())?;
        held(admitted).map_err(|_| "Camera line ownership lost".to_owned())?;
        let response = timeout(
            Duration::from_millis(detector.header_timeout_ms() as u64),
            self.detector.send(request),
        )
        .await
        .map_err(|_| "Detector request timed out".to_owned())?
        .map_err(|_| "Detector request failed".to_owned())?;
        let response_json = detector
            .observe_headers(response.status().as_u16())
            .map_err(|error| error.source_message())?;
        let value = timeout(BODY_LIMIT, response.json(RESULT_LIMIT))
            .await
            .map_err(|_| "Detector response body timed out".to_owned())?
            .map_err(|_| "Detector response body failed".to_owned())?;
        response_json
            .complete(&detector_json(value))
            .map_err(|error| detector_response_error_message(error).to_owned())
    }
}

/// Interpret all ordinary JSON types without making any new fields authoritative.
fn detector_json(value: Value) -> DetectorJsonValue {
    match value {
        Value::Array(items) => {
            DetectorJsonValue::Array(items.into_iter().map(detector_json).collect())
        }
        Value::Bool(value) => DetectorJsonValue::Bool(value),
        Value::Number(value) => DetectorJsonValue::Number(value.as_f64().unwrap_or(f64::NAN)),
        Value::Null => DetectorJsonValue::Null,
        Value::Object(fields) => DetectorJsonValue::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, detector_json(value)))
                .collect(),
        ),
        Value::String(value) => DetectorJsonValue::String(value),
    }
}

/// Read the current UTC millisecond for strict source interval and publication bookkeeping.
fn wall_ms() -> Option<i64> {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()
}

/// Keep the physical owner's admission mandatory before each irreversible or published effect.
fn held(admitted: &AtomicBool) -> Result<(), OwnershipLost> {
    admitted
        .load(Ordering::Acquire)
        .then_some(())
        .ok_or(OwnershipLost)
}
