//! Bind the public frame tracker to verified HEAD requests at fixed source authorities.

use crate::{
    configure_provider_fixture,
    fixture_https::{Authority, FixtureHttpsError, HttpsClient},
};
use ferry_application::{
    http::http_date::{HeaderDate, parse_header_date},
    jobs::{
        camera_frame_status_tracker::{
            CameraFrameDateParseBoundary, CameraFrameHeadCommand, CameraFrameHeadHeaders,
            CameraFrameHeadObservation, CameraFrameHeadOutcome, CameraFramePublication,
            CameraFrameSource, CameraFrameStatusTracker,
        },
        public_camera_frame_service::{
            PublicCameraFrameServiceObservation, PublicCameraFrameServicePort,
            PublicCameraFrameServiceResult, PublicCameraFrameServiceStart,
            begin_public_camera_frame_service,
        },
    },
};
use hyper::Uri;
use serde::Deserialize;
use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    io,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::broadcast, task::JoinSet, time::Instant};

const MAX_SOURCES: usize = 128;
const PUBLICATION_BUFFER: usize = 2 * MAX_SOURCES;
const DEVELOPMENT_ENABLE: &str = "FERRY_LOCAL_ENABLE_CAMERA_FRAME_READ";
const FIXTURE_ENABLE: &str = "FERRY_LOCAL_CAMERA_FRAME_FIXTURE";

#[derive(Clone, Deserialize)]
struct Image {
    url: String,
}

#[derive(Deserialize)]
struct SeedCamera {
    id: String,
    image: Image,
}

#[derive(Deserialize)]
struct Seed {
    cameras: HashMap<String, SeedCamera>,
}

#[derive(Deserialize)]
struct CameraOverride {
    image: Option<Image>,
}

pub(super) struct FrameSources<'a>(&'a HashMap<String, CameraFrameSource>);

struct FrameTracker {
    state: Mutex<CameraFrameStatusTracker>,
    publications: broadcast::Sender<CameraFramePublication>,
}

pub(super) struct FrameRead {
    sources: HashMap<String, CameraFrameSource>,
    tracker: Arc<FrameTracker>,
    tasks: Mutex<JoinSet<()>>,
    wsdot: HttpsClient,
    seattle: HttpsClient,
}

impl FrameRead {
    /// Choose verified live sources or an explicitly isolated TLS fixture.
    pub(super) fn configure(deployed: bool, development_host: bool) -> io::Result<Option<Self>> {
        let flag = env::var_os(DEVELOPMENT_ENABLE);
        // a local fixture must never silently use live provider DNS
        if allows_live_frames(
            deployed,
            development_host,
            flag.as_deref(),
            env::var_os(FIXTURE_ENABLE).is_some(),
        )? {
            return Self::live().map(Some);
        }
        Self::fixture()
    }

    /// Load bounded, seeded camera identities and explicit fixture trust roots.
    fn fixture() -> io::Result<Option<Self>> {
        // neither a line read nor a frame query can enable network transport
        match env::var(FIXTURE_ENABLE) {
            Err(env::VarError::NotPresent) => return Ok(None),
            Ok(flag) if flag == "1" => {}
            _ => {
                return Err(io::Error::other(
                    "FERRY_LOCAL_CAMERA_FRAME_FIXTURE must be 1 or unset",
                ));
            }
        }
        let (endpoint, roots) = configure_provider_fixture(
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA",
        )?;
        let invalid = |_| io::Error::other("invalid disposable camera frame TLS configuration");
        let wsdot = HttpsClient::new(endpoint, roots.clone(), Authority::WsdotCameraImages)
            .map_err(invalid)?;
        let seattle =
            HttpsClient::new(endpoint, roots, Authority::SeattleCameraImages).map_err(invalid)?;
        Self::new(wsdot, seattle).map(Some)
    }

    /// Bind standard verified TLS to the WSDOT and Seattle camera hosts.
    fn live() -> io::Result<Self> {
        let invalid = || io::Error::other("invalid live camera certificate roots");
        let roots = crate::production_http::load_system_roots().map_err(|_| invalid())?;
        let wsdot = HttpsClient::production_camera(roots.clone(), Authority::WsdotCameraImages)
            .map_err(|_| invalid())?;
        let seattle = HttpsClient::production_camera(roots, Authority::SeattleCameraImages)
            .map_err(|_| invalid())?;
        Self::new(wsdot, seattle)
    }

    /// Keep the same seeded sources and deduplicated tracker for both profiles.
    fn new(wsdot: HttpsClient, seattle: HttpsClient) -> io::Result<Self> {
        let sources =
            parse_sources().ok_or_else(|| io::Error::other("invalid camera frame seed"))?;
        Ok(Self {
            sources,
            tracker: Arc::new(FrameTracker {
                state: Mutex::new(CameraFrameStatusTracker::new()),
                publications: broadcast::channel(PUBLICATION_BUFFER).0,
            }),
            tasks: Mutex::new(JoinSet::new()),
            wsdot,
            seattle,
        })
    }

    /// Subscribe before selecting exact generations so a fast completion cannot be lost.
    pub(super) fn select<T>(
        &self,
        select: impl FnOnce(&mut CameraFrameStatusTracker, &mut FrameSources<'_>) -> T,
    ) -> (T, broadcast::Receiver<CameraFramePublication>) {
        let mut tracker = self.tracker.state.lock().expect("camera tracker lock");
        let publications = self.tracker.publications.subscribe();
        (
            select(&mut tracker, &mut FrameSources(&self.sources)),
            publications,
        )
    }

    /// Run only new typed commands; waiters and disconnected requests share their original generations.
    pub(super) fn dispatch(&self, commands: Vec<CameraFrameHeadCommand>) {
        let mut tasks = self.tasks.lock().expect("camera task lock");
        // reap completed transport tasks before adding new obligations
        while tasks.try_join_next().is_some() {}
        // the tracker owns at most one outstanding command per seeded camera
        for command in commands {
            let tracker = Arc::clone(&self.tracker);
            let wsdot = self.wsdot.clone();
            let seattle = self.seattle.clone();
            tasks.spawn(async move {
                let outcome = perform_head(&command, &wsdot, &seattle).await;
                let mut state = tracker.state.lock().expect("camera tracker lock");
                // publish under the tracker lock to preserve subscription ordering
                if let CameraFrameHeadObservation::Published(publication) =
                    state.observe_head(command, outcome, &FixtureHttpDate)
                {
                    let _ = tracker.publications.send(publication);
                }
            });
        }
    }

    /// Observe the exact cached or in-flight frame generations without opening image bytes.
    pub(super) async fn snapshot(&self, ids: &[String]) -> Option<PublicCameraFrameServiceResult> {
        let (start, mut publications) = self
            .select(|tracker, sources| begin_public_camera_frame_service(tracker, ids, sources));
        let (commands, mut read) = match start {
            PublicCameraFrameServiceStart::Ready(result) => return Some(result),
            PublicCameraFrameServiceStart::Pending { commands, read } => (commands, read),
        };
        self.dispatch(commands);
        tokio::time::timeout(Duration::from_secs(6), async {
            // observe only publications for the exact cached generations in this read
            while let Ok(observed) = publications.recv().await {
                match read.observe_publication(&observed) {
                    PublicCameraFrameServiceObservation::Completed(result) => return Some(result),
                    PublicCameraFrameServiceObservation::Pending
                    | PublicCameraFrameServiceObservation::Rejected => {}
                    PublicCameraFrameServiceObservation::NotPending => return None,
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
    }
}

/// Require explicit local HTTPS opt-in without widening either production or fixture authority.
fn allows_live_frames(
    deployed: bool,
    development_host: bool,
    development_flag: Option<&OsStr>,
    fixture_configured: bool,
) -> io::Result<bool> {
    match development_flag {
        None => Ok(deployed),
        Some(flag) if flag == "1" && development_host && !deployed && !fixture_configured => {
            Ok(true)
        }
        _ => Err(io::Error::other(
            "live local camera frame reads require the development HTTPS origin without a frame fixture",
        )),
    }
}

/// Resolve only the known seed image paths and the source's optional saved overrides.
fn parse_sources() -> Option<HashMap<String, CameraFrameSource>> {
    let seed: Seed =
        serde_json::from_slice(include_bytes!("../../../shared/data/wsf-core.json")).ok()?;
    let overrides: HashMap<String, CameraOverride> =
        serde_json::from_slice(include_bytes!("../../../shared/data/cameras.json")).ok()?;
    // bound all potential active generations before enabling the port
    if seed.cameras.is_empty() || seed.cameras.len() > MAX_SOURCES {
        return None;
    }
    seed.cameras
        .into_iter()
        .map(|(id, camera)| {
            // model lookup keeps source identity even when an override supplies the image
            if id != camera.id {
                return None;
            }
            let image = overrides
                .get(&id)
                .and_then(|entry| entry.image.as_ref())
                .unwrap_or(&camera.image);
            let url = image.url.parse::<Uri>().ok()?;
            match (
                url.scheme_str(),
                url.authority().map(|value| value.as_str()),
            ) {
                (Some("https"), Some("images.wsdot.wa.gov" | "www.seattle.gov")) => {}
                _ => return None,
            }
            Some((
                id.clone(),
                CameraFrameSource {
                    id,
                    image_url: image.url.clone(),
                },
            ))
        })
        .collect()
}

impl PublicCameraFrameServicePort for FrameSources<'_> {
    /// Match only camera model indexes already present in the checked-in seed.
    fn camera_by_index(&mut self, camera_id: &str) -> Option<CameraFrameSource> {
        self.0.get(camera_id).cloned()
    }

    /// Return the ordinary wall clock for the tracker's existing expiry policy.
    fn now_ms(&mut self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .unwrap_or(-1)
    }
}

struct FixtureHttpDate;

impl CameraFrameDateParseBoundary for FixtureHttpDate {
    /// Accept explicit UTC HTTP dates from the fixture without guessing local time.
    fn observed_milliseconds(&self, value: &str) -> Option<i64> {
        match parse_header_date(Some(value)) {
            HeaderDate::UtcMillis(milliseconds) => Some(milliseconds),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prove live egress cannot be selected by a fixture or a passive local host.
    #[test]
    fn live_frame_reads_require_the_development_host_and_opt_in() {
        let on = Some(OsStr::new("1"));
        assert!(!allows_live_frames(false, true, None, false).unwrap());
        assert!(allows_live_frames(false, true, on, false).unwrap());
        assert!(allows_live_frames(false, false, on, false).is_err());
        assert!(allows_live_frames(false, true, on, true).is_err());
        assert!(allows_live_frames(false, true, Some(OsStr::new("0")), false).is_err());
        assert!(allows_live_frames(true, false, None, false).unwrap());
        assert!(allows_live_frames(true, false, on, false).is_err());
    }
}

/// Observe only the source's bounded header response and keep raw transport errors private.
async fn perform_head(
    command: &CameraFrameHeadCommand,
    wsdot: &HttpsClient,
    seattle: &HttpsClient,
) -> CameraFrameHeadOutcome {
    let url = command.url().parse::<Uri>().expect("validated seed URL");
    let client = match url.host() {
        Some("www.seattle.gov") => seattle,
        _ => wsdot,
    };
    let deadline = Instant::now() + Duration::from_millis(command.timeout_ms() as u64);
    match client.head_camera(&url, deadline).await {
        Ok(response) => {
            // join repeat fields exactly as the Fetch Headers API does
            let value = |name: &'static str| {
                let headers = response.headers().get_all(name);
                let mut fields = headers.iter().map(|value| {
                    value
                        .as_bytes()
                        .iter()
                        .copied()
                        .map(char::from)
                        .collect::<String>()
                });
                let first = fields.next()?;
                Some(fields.fold(first, |joined, field| joined + ", " + &field))
            };
            CameraFrameHeadOutcome::Response {
                status: response.status().as_u16(),
                headers: CameraFrameHeadHeaders {
                    etag: value("etag"),
                    last_modified: value("last-modified"),
                    content_length: value("content-length"),
                },
            }
        }
        Err(error) => CameraFrameHeadOutcome::Failure {
            error: match error {
                FixtureHttpsError::HeaderTimeout => "This operation was aborted",
                _ => "fetch failed",
            }
            .to_owned(),
        },
    }
}
