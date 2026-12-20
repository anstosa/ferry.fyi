//! Fetch canonical WSDOT camera bytes and send only saved polygons to the private preprocessor.

use super::{
    fixture_https::{Authority, HttpsClient},
    openai_camera_https::OpenaiCameraPromptImage,
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use ferry_application::{
    contract::generated_camera_diagnostics::{
        OpenaiCameraLaneContours, OpenaiCameraPreparedDisplay, OpenaiDiagnosticImage,
    },
    http::http_date::{HeaderDate, parse_header_date},
    jobs::openai_camera_frame::OpenaiCameraPreparedFrame,
};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Uri, body::Incoming, client::conn::http1};
use hyper_util::rt::TokioIo;
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    future::Future,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::Semaphore,
    task::JoinHandle,
    time::{Instant, timeout_at},
};
use tokio_rustls::TlsConnector;

const SOURCE_BYTES: usize = 8 * 1024 * 1024;
const PREPARED_BYTES: usize = 16 * 1024 * 1024;
const REVIEW_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const REVIEW_PNG_BYTES: usize = 1024 * 1024;
const REVIEW_CACHE_BYTES: usize = 8 * 1024 * 1024;
const REVIEW_CACHE_ENTRIES: usize = 16;
const REVIEW_RING_LIMIT: usize = 512;
const REVIEW_POINT_LIMIT: usize = 16_384;
const IMAGE_TIMEOUT: Duration = Duration::from_secs(15);
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const SOURCE_AUTHORITY: &str = "images.wsdot.wa.gov";
const MAX_PIXELS: u32 = 20_000;
const PACKED_PANEL_LIMIT: usize = 128;

#[derive(Debug)]
pub(super) enum Error {
    Configuration,
    Source,
    Detector,
    Geometry,
}

/// Contain one already saved camera definition and exact detector contract fields.
pub(super) struct Geometry {
    pub(super) camera_id: String,
    pub(super) uri: Uri,
    pub(super) lane_ids: Vec<String>,
    pub(super) header_json: String,
}

impl Geometry {
    /// Authorize only the existing WSDOT image authority and finite saved lane inventory.
    pub(super) fn new(id: &str, saved: &Value) -> Result<Self, Error> {
        let uri = saved["imageUrl"]
            .as_str()
            .and_then(|value| value.parse::<Uri>().ok())
            .filter(|uri| {
                uri.scheme_str() == Some("https")
                    && uri
                        .authority()
                        .is_some_and(|value| value.as_str() == SOURCE_AUTHORITY)
                    && !uri.path().starts_with("//")
            })
            .ok_or(Error::Geometry)?;
        let lanes = saved["allowedAreas"].as_array().ok_or(Error::Geometry)?;
        // each inference image stays within the provider's existing schema limits
        if lanes.is_empty()
            || lanes.len() > 64
            || id.is_empty()
            || !id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(Error::Geometry);
        }
        let mut seen = HashSet::with_capacity(lanes.len());
        let mut lane_ids = Vec::with_capacity(lanes.len());
        // retain the exact saved ordering used by the annotation markers
        for lane in lanes {
            let id = lane["id"]
                .as_str()
                .filter(|value| !value.is_empty() && value.len() <= 160)
                .ok_or(Error::Geometry)?;
            // duplicated targets cannot gather unambiguous provider evidence
            if !seen.insert(id) {
                return Err(Error::Geometry);
            }
            lane_ids.push(id.to_owned());
        }
        let mut header = serde_json::Map::new();
        // preserve only the accepted detector request fields from the saved configuration
        for name in ["allowedAreas", "excludedAreas", "frameSize"] {
            if let Some(value) = saved.get(name) {
                header.insert(name.to_owned(), value.clone());
            }
        }
        let header = serde_json::to_string(&header).map_err(|_| Error::Geometry)?;
        // bound the annotation header before constructing outbound HTTP
        if header.len() > 64 * 1024 {
            return Err(Error::Geometry);
        }
        Ok(Self {
            camera_id: id.to_owned(),
            uri,
            lane_ids,
            header_json: header,
        })
    }
}

/// Split independently validated detector output from any paid call or artifact storage.
pub(super) struct Frame {
    pub(super) source: Bytes,
    pub(super) content_type: &'static str,
    pub(super) frame_token: String,
    pub(super) frame_updated_at_ms: Option<i64>,
    pub(super) prepared: Value,
}

impl Frame {
    /// Move only the prepared image and exact position identities into provider custody.
    pub(super) fn into_inference(
        self,
        geometry: &Geometry,
    ) -> Result<OpenaiCameraPreparedFrame<OpenaiCameraPromptImage>, Error> {
        // never submit a prepared payload detached from a usable source frame
        if self.source.is_empty() || !matches!(self.content_type, "image/jpeg" | "image/png") {
            return Err(Error::Source);
        }
        let Value::Object(mut prepared) = self.prepared else {
            return Err(Error::Geometry);
        };
        let take_string = |value: Option<Value>| match value {
            Some(Value::String(text)) => Ok(text),
            _ => Err(Error::Geometry),
        };
        Ok(OpenaiCameraPreparedFrame {
            fingerprint: take_string(prepared.remove("fingerprint"))?,
            frame_token: self.frame_token,
            frame_updated_at_ms: self.frame_updated_at_ms,
            image: OpenaiCameraPromptImage {
                camera_id: geometry.camera_id.clone(),
                image_base64: take_string(prepared.remove("imageBase64"))?,
                lane_ids: geometry.lane_ids.clone(),
            },
        })
    }
}

/// Own both fixed upstream fetch and owner-configured private detector endpoints.
pub(super) struct Processor {
    source: HttpsClient,
    detector: PrivateDetector,
    review_slots: Semaphore,
    review_cache: Mutex<ReviewCache>,
}

#[derive(Default)]
struct ReviewCache {
    entries: VecDeque<(String, OpenaiCameraPreparedDisplay, usize)>,
    bytes: usize,
}

impl ReviewCache {
    /// Touch a previously verified replay without opening its source again.
    fn get(&mut self, key: &str) -> Option<OpenaiCameraPreparedDisplay> {
        let position = self
            .entries
            .iter()
            .position(|(stored, _, _)| stored == key)?;
        let entry = self.entries.remove(position)?;
        let display = entry.1.clone();
        self.entries.push_back(entry);
        Some(display)
    }

    /// Keep only a bounded memory cache with no new persisted artifact.
    fn remember(&mut self, key: String, display: OpenaiCameraPreparedDisplay, bytes: usize) {
        // a concurrent request cannot count the same archived pair twice
        if self.get(&key).is_some() {
            return;
        }
        self.entries.push_back((key, display, bytes));
        self.bytes += bytes;
        // evict least-recently used replays until both cache budgets are met
        while self.entries.len() > REVIEW_CACHE_ENTRIES || self.bytes > REVIEW_CACHE_BYTES {
            self.bytes -= self
                .entries
                .pop_front()
                .expect("review cache is not empty")
                .2;
        }
    }
}

/// Own one fixed private detector identity for an explicitly selected Python route.
pub(super) struct PrivateDetector {
    uri: Uri,
    tls: TlsConnector,
    fixture_only: bool,
}

impl Processor {
    /// Bind the production image source to its verified TLS identity.
    pub(super) fn production(roots: RootCertStore, detector: &str) -> Result<Self, Error> {
        let source = HttpsClient::production_camera(roots.clone(), Authority::WsdotCameraImages)
            .map_err(|_| Error::Configuration)?;
        Self::new(source, roots, detector, false)
    }

    /// Keep the strong production authority while connecting only to loopback in the fixture.
    pub(super) fn fixture(
        source: SocketAddr,
        roots: RootCertStore,
        detector: &str,
    ) -> Result<Self, Error> {
        let source = HttpsClient::new(source, roots.clone(), Authority::WsdotCameraImages)
            .map_err(|_| Error::Configuration)?;
        Self::new(source, roots, detector, true)
    }

    /// Accept only the configured detector prepare path without any caller authority.
    fn new(
        source: HttpsClient,
        roots: RootCertStore,
        detector: &str,
        fixture_only: bool,
    ) -> Result<Self, Error> {
        Ok(Self {
            source,
            detector: PrivateDetector::new(
                roots,
                detector,
                fixture_only,
                &["/prepare", "/prepare/"],
            )?,
            review_slots: Semaphore::new(2),
            review_cache: Mutex::new(ReviewCache::default()),
        })
    }

    /// Fetch one bounded source frame and require a valid saved-geometry result before paid work.
    pub(super) async fn prepare(&self, geometry: &Geometry) -> Result<Frame, Error> {
        let deadline = Instant::now() + IMAGE_TIMEOUT;
        let target = geometry
            .uri
            .path_and_query()
            .ok_or(Error::Geometry)?
            .as_str()
            .parse()
            .map_err(|_| Error::Geometry)?;
        let source = self
            .source
            .get(target, "*/*", deadline)
            .await
            .map_err(|_| Error::Source)?;
        // failed source responses must never be classified as empty lanes
        if !source.status().is_success() {
            return Err(Error::Source);
        }
        let header = |name| {
            source
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
        };
        let content_type = match header("content-type")
            .unwrap_or("image/jpeg")
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "image/jpeg" => "image/jpeg",
            "image/png" => "image/png",
            _ => return Err(Error::Source),
        };
        let modified = header("last-modified");
        let frame_updated_at_ms = match parse_header_date(modified) {
            HeaderDate::UtcMillis(value) => Some(value),
            _ => None,
        };
        let mut hash = Sha256::new();
        hash.update(header("etag").unwrap_or_default().as_bytes());
        hash.update(modified.unwrap_or_default().as_bytes());
        let bytes = source
            .body(SOURCE_BYTES, deadline)
            .await
            .map_err(|_| Error::Source)?;
        hash.update(&bytes);
        let frame_token = lower_hash(&hash.finalize());
        let request = self
            .detector
            .post()
            .header("content-type", content_type)
            .header("x-camera-id", &geometry.camera_id)
            .header("x-detection-areas", &geometry.header_json)
            .header("connection", "close")
            .body(Full::new(bytes.clone()))
            .map_err(|_| Error::Geometry)?;
        let prepared = timeout_at(deadline, async {
            let response = self.detector.send(request).await?;
            // preprocessing must succeed before validating packed geometry
            if !response.status().is_success() {
                return Err(Error::Detector);
            }
            response.json(PREPARED_BYTES).await
        })
        .await
        .map_err(|_| Error::Detector)??;
        validate_prepared(&prepared, &geometry.lane_ids)?;
        Ok(Frame {
            source: bytes,
            content_type,
            frame_token,
            frame_updated_at_ms,
            prepared,
        })
    }

    /// Replay exact retained source bytes only through the configured detector's review route.
    pub(super) async fn prepare_review<F>(
        &self,
        geometry: &Geometry,
        image: &OpenaiDiagnosticImage,
        read_source: impl FnOnce() -> F,
        deadline: Instant,
    ) -> Result<OpenaiCameraPreparedDisplay, Error>
    where
        F: Future<Output = Result<Vec<u8>, Error>>,
    {
        let source = image.source.as_ref().ok_or(Error::Geometry)?;
        let prepared = image.prepared.as_ref().ok_or(Error::Geometry)?;
        let width = review_dimension(image.width)?;
        let height = review_dimension(image.height)?;
        // reject mismatched inventory, MIME or archived dimensions before reading a frame
        if image.camera_id != geometry.camera_id
            || image.lane_ids.as_ref() != Some(&geometry.lane_ids)
            || source.size > SOURCE_BYTES as f64
            || !matches!(source.content_type.as_str(), "image/jpeg" | "image/png")
            || geometry.header_json.len() > 60 * 1024
        {
            return Err(Error::Geometry);
        }
        let binding = ReviewBinding {
            source_sha256: &source.sha256,
            prepared_sha256: &prepared.sha256,
            width,
            height,
            lane_ids: &geometry.lane_ids,
        };
        let key = format!(
            "{}:{}:{}:{width}:{height}",
            image.camera_id, source.sha256, prepared.sha256
        );
        timeout_at(deadline, async {
            // reserve at most two private preparations and no provider capacity
            let _lease = self
                .review_slots
                .acquire()
                .await
                .map_err(|_| Error::Detector)?;
            // a cache hit needs neither a new image read nor a detector request
            if let Some(display) = self
                .review_cache
                .lock()
                .map_err(|_| Error::Detector)?
                .get(&key)
            {
                return Ok(display);
            }
            let bytes = read_source().await?;
            // do not forward an unverified or modified retained source to the review detector
            if bytes.len() > SOURCE_BYTES
                || bytes.len() as f64 != source.size
                || lower_hash(&Sha256::digest(&bytes)) != source.sha256
            {
                return Err(Error::Source);
            }
            let request = self
                .detector
                .post_path("/prepare-review")
                .header("content-type", &source.content_type)
                .header("x-camera-id", &geometry.camera_id)
                .header("x-detection-areas", &geometry.header_json)
                .header("x-prepared-sha256", &prepared.sha256)
                .header("connection", "close")
                .body(Full::new(Bytes::from(bytes)))
                .map_err(|_| Error::Geometry)?;
            let response = self.detector.send(request).await?;
            // an unavailable or rejected replay never yields a labelable display
            if response.status() != hyper::StatusCode::OK || !response.advertises_json() {
                return Err(Error::Detector);
            }
            let bytes = response.json_bytes(REVIEW_RESPONSE_BYTES).await?;
            let display = validate_review_display(&bytes, binding)?;
            self.review_cache
                .lock()
                .map_err(|_| Error::Detector)?
                .remember(key, display.clone(), bytes.len());
            Ok(display)
        })
        .await
        .map_err(|_| Error::Detector)?
    }
}

impl PrivateDetector {
    /// Reject public authority syntax and paths outside the selected detector contract.
    pub(super) fn new(
        roots: RootCertStore,
        endpoint: &str,
        fixture_only: bool,
        paths: &[&str],
    ) -> Result<Self, Error> {
        let uri = endpoint.parse::<Uri>().map_err(|_| Error::Configuration)?;
        // neither redirects nor caller-supplied destinations are allowed
        if !matches!(uri.scheme_str(), Some("http" | "https"))
            || !paths.contains(&uri.path())
            || uri.query().is_some()
            || uri
                .authority()
                .is_none_or(|authority| authority.as_str().contains('@'))
            || uri.port_u16() == Some(0)
        {
            return Err(Error::Configuration);
        }
        Ok(Self {
            uri,
            tls: TlsConnector::from(Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )),
            fixture_only,
        })
    }

    /// Hold the verified HTTP request path and Host across every use of this transport.
    pub(super) fn post(&self) -> hyper::http::request::Builder {
        self.post_path(self.uri.path())
    }

    /// Reuse the approved detector authority for the one fixed local sibling route.
    fn post_path(&self, path: &str) -> hyper::http::request::Builder {
        Request::post(path).header(
            "host",
            self.uri
                .authority()
                .expect("configured detector authority")
                .as_str(),
        )
    }

    /// Pin a single verified private TCP address before sending any image or polygon bytes.
    pub(super) async fn send(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<DetectorResponse, Error> {
        let host = self.uri.host().ok_or(Error::Configuration)?;
        let secure = self.uri.scheme_str() == Some("https");
        let port = self.uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
        let addresses = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
            .await
            .map_err(|_| Error::Detector)?;
        let mut approved = addresses.filter(|address| private(address.ip(), self.fixture_only));
        let mut tcp = None;
        // bounded DNS fallback across only internal addresses
        for address in approved.by_ref().take(4) {
            if let Ok(socket) = TcpStream::connect(address).await {
                tcp = Some(socket);
                break;
            }
        }
        let tcp = tcp.ok_or(Error::Detector)?;
        // authenticate HTTPS detector hosts under the explicit certificate policy
        if secure {
            let name = ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
                .map_err(|_| Error::Configuration)?;
            let socket = self
                .tls
                .connect(name, tcp)
                .await
                .map_err(|_| Error::Detector)?;
            send_http(socket, request).await
        } else {
            send_http(tcp, request).await
        }
    }
}

/// Render exact lowercase source digest hex.
pub(super) fn lower_hash(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // emit both nibble characters, including leading zeroes
    for byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 15)] as char);
    }
    output
}

/// Permit only loopback or existing private detector networks.
fn private(address: IpAddr, fixture_only: bool) -> bool {
    // loopback is the only routable configuration in the disposable fixtures
    if address.is_loopback() {
        return true;
    }
    if fixture_only {
        return false;
    }
    match address {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

struct Connection(JoinHandle<()>);

impl Drop for Connection {
    /// Abort unfinished socket work when the common absolute deadline elapses.
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Retain socket custody across independent header and body phases.
pub(super) struct DetectorResponse {
    response: hyper::Response<Incoming>,
    _connection: Connection,
}

impl DetectorResponse {
    /// Expose the original status without reading a rejected body.
    pub(super) fn status(&self) -> hyper::StatusCode {
        self.response.status()
    }

    /// Check the detector's declared JSON representation before consuming it.
    pub(super) fn advertises_json(&self) -> bool {
        self.response
            .headers()
            .get("content-type")
            .and_then(|header| header.to_str().ok())
            .is_some_and(|media| media.contains("application/json"))
    }

    /// Admit only identity-coded, size-bounded bytes from the exact detector endpoint.
    pub(super) async fn json_bytes(self, maximum: usize) -> Result<Bytes, Error> {
        if self.response.headers().get("content-encoding").is_some() {
            return Err(Error::Detector);
        }
        Limited::new(self.response.into_body(), maximum)
            .collect()
            .await
            .map(|body| body.to_bytes())
            .map_err(|_| Error::Detector)
    }

    /// Decode one bounded preprocessing result as ordinary JSON.
    pub(super) async fn json(self, maximum: usize) -> Result<Value, Error> {
        let bytes = self.json_bytes(maximum).await?;
        serde_json::from_slice(&bytes).map_err(|_| Error::Detector)
    }
}

/// Drive one bounded single-request HTTP connection without redirects.
async fn send_http(
    socket: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    request: Request<Full<Bytes>>,
) -> Result<DetectorResponse, Error> {
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(64 * 1024)
        .handshake(TokioIo::new(socket))
        .await
        .map_err(|_| Error::Detector)?;
    let connection = Connection(tokio::spawn(async move {
        let _ = connection.await;
    }));
    let response = sender
        .send_request(request)
        .await
        .map_err(|_| Error::Detector)?;
    Ok(DetectorResponse {
        response,
        _connection: connection,
    })
}

struct ReviewBinding<'a> {
    source_sha256: &'a str,
    prepared_sha256: &'a str,
    width: u32,
    height: u32,
    lane_ids: &'a [String],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewLaneContours {
    lane_id: String,
    contours: Vec<Vec<[u32; 2]>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewReply {
    source_sha256: String,
    prepared_sha256: String,
    image_base64: String,
    width: u32,
    height: u32,
    lane_contours: Vec<ReviewLaneContours>,
}

/// Accept only an exact bounded raster dimension before integer conversion.
fn review_dimension(value: Option<f64>) -> Result<u32, Error> {
    value
        .filter(|value| (1.0..=f64::from(MAX_PIXELS)).contains(value) && value.fract() == 0.0)
        .map(|value| value as u32)
        .ok_or(Error::Geometry)
}

/// Verify both frame hashes, the clean PNG header and every native-pixel contour.
fn validate_review_display(
    bytes: &[u8],
    expected: ReviewBinding<'_>,
) -> Result<OpenaiCameraPreparedDisplay, Error> {
    let reply: ReviewReply = serde_json::from_slice(bytes).map_err(|_| Error::Geometry)?;
    // bind the verified processor output to the exact retained frame pair
    if reply.source_sha256 != expected.source_sha256
        || reply.prepared_sha256 != expected.prepared_sha256
        || reply.width != expected.width
        || reply.height != expected.height
        || reply.image_base64.len() > REVIEW_PNG_BYTES.div_ceil(3) * 4
        || reply.lane_contours.len() != expected.lane_ids.len()
    {
        return Err(Error::Geometry);
    }
    let png = BASE64
        .decode(&reply.image_base64)
        .map_err(|_| Error::Geometry)?;
    // verify the complete PNG header and its source dimensions, not merely base64 syntax
    if !(33..=REVIEW_PNG_BYTES).contains(&png.len())
        || !png.starts_with(PNG_SIGNATURE)
        || png[8..12] != 13_u32.to_be_bytes()
        || &png[12..16] != b"IHDR"
        || png[16..20] != reply.width.to_be_bytes()
        || png[20..24] != reply.height.to_be_bytes()
    {
        return Err(Error::Geometry);
    }
    let mut rings = 0;
    let mut points = 0;
    let mut lane_contours = Vec::with_capacity(reply.lane_contours.len());
    // keep the same marker order that the original prepared frame carried
    for (lane, expected_id) in reply.lane_contours.into_iter().zip(expected.lane_ids) {
        rings += lane.contours.len();
        // bound the disconnected rings and reject any substituted lane
        if &lane.lane_id != expected_id || rings > REVIEW_RING_LIMIT {
            return Err(Error::Geometry);
        }
        let mut contours = Vec::with_capacity(lane.contours.len());
        // retain only closed contours with bounded integral pixel-square vertices
        for contour in lane.contours {
            points += contour.len();
            // the right/bottom raster edges may be present as inclusive boundary vertices
            if contour.len() < 3
                || points > REVIEW_POINT_LIMIT
                || contour
                    .iter()
                    .any(|[x, y]| *x > reply.width || *y > reply.height)
            {
                return Err(Error::Geometry);
            }
            contours.push(
                contour
                    .into_iter()
                    .map(|point| point.map(f64::from))
                    .collect(),
            );
        }
        lane_contours.push(OpenaiCameraLaneContours {
            lane_id: lane.lane_id,
            contours,
        });
    }
    Ok(OpenaiCameraPreparedDisplay {
        source_sha256: reply.source_sha256,
        prepared_sha256: reply.prepared_sha256,
        image_base64: reply.image_base64,
        width: f64::from(reply.width),
        height: f64::from(reply.height),
        lane_contours,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Panel {
    lane_ids: Vec<String>,
    source_bounds: [u32; 4],
    packed_bounds: [u32; 4],
    rotation_degrees: f64,
}

/// Check positive contained half-open raster bounds.
fn bounds([left, top, right, bottom]: [u32; 4], width: u32, height: u32) -> bool {
    left < right && top < bottom && right <= width && bottom <= height
}

/// Reject ambiguous lane markers, unsupported image bytes, and invalid packed panels.
fn validate_prepared(value: &Value, lanes: &[String]) -> Result<(), Error> {
    let size = |name| {
        value[name]
            .as_u64()
            .filter(|value| (1..=u64::from(MAX_PIXELS)).contains(value))
            .map(|value| value as u32)
            .ok_or(Error::Geometry)
    };
    let (width, height, source_width, source_height) = (
        size("width")?,
        size("height")?,
        size("sourceWidth")?,
        size("sourceHeight")?,
    );
    let angle = value["rotationDegrees"]
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or(Error::Geometry)?;
    let hash = value["fingerprint"].as_str().ok_or(Error::Geometry)?;
    let image = value["imageBase64"]
        .as_str()
        .filter(|value| value.len() <= PREPARED_BYTES)
        .ok_or(Error::Geometry)?;
    let supplied = value["laneIds"].as_array().ok_or(Error::Geometry)?;
    // preserve the exact saved marker order and verify that the prepared image is a PNG
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        || supplied.len() != lanes.len()
        || supplied
            .iter()
            .zip(lanes)
            .any(|(actual, intended)| actual.as_str() != Some(intended))
        || !BASE64
            .decode(image)
            .is_ok_and(|image| image.starts_with(PNG_SIGNATURE))
    {
        return Err(Error::Geometry);
    }
    // an older detector may omit packing metadata but may not publish null
    let Some(panels) = value.get("sections") else {
        return Ok(());
    };
    let Some(array) = panels
        .as_array()
        .filter(|array| !array.is_empty() && array.len() <= PACKED_PANEL_LIMIT)
    else {
        return Err(Error::Geometry);
    };
    // independently rotated panels cannot claim one global transform
    if array.len() > 1 && angle != 0.0 {
        return Err(Error::Geometry);
    }
    let mut coverage = HashSet::with_capacity(lanes.len());
    let mut boxes: Vec<[u32; 4]> = Vec::with_capacity(array.len());
    // validate and bind each panel's input and output raster geometry
    for panel in array {
        let panel: Panel = serde_json::from_value(panel.clone()).map_err(|_| Error::Geometry)?;
        let [left, top, right, bottom] = panel.packed_bounds;
        if !bounds(panel.source_bounds, source_width, source_height)
            || !bounds(panel.packed_bounds, width, height)
            || !(-180.0..=180.0).contains(&panel.rotation_degrees)
            || panel.lane_ids.is_empty()
            || boxes
                .iter()
                .any(|[l, t, r, b]| left < *r && *l < right && top < *b && *t < bottom)
        {
            return Err(Error::Geometry);
        }
        let mut previous = None;
        // keep marker subsets in ascending source order and track total coverage
        for id in panel.lane_ids {
            let index = lanes
                .iter()
                .position(|lane| lane == &id)
                .ok_or(Error::Geometry)?;
            if previous.is_some_and(|previous| previous >= index) {
                return Err(Error::Geometry);
            }
            coverage.insert(index);
            previous = Some(index);
        }
        boxes.push(panel.packed_bounds);
    }
    // every declared target must be accounted for in the packed output
    if coverage.len() != lanes.len() {
        return Err(Error::Geometry);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accept a bound clean preview, then reject changes to provenance and contour bounds.
    #[test]
    fn review_replay_requires_matching_hashes_and_contained_contours() {
        let lanes = vec!["lane-a".to_owned()];
        let source_hash = "a".repeat(64);
        let prepared_hash = "b".repeat(64);
        let expected = || ReviewBinding {
            source_sha256: &source_hash,
            prepared_sha256: &prepared_hash,
            width: 1,
            height: 1,
            lane_ids: &lanes,
        };
        let mut reply = serde_json::json!({
            "sourceSha256": source_hash,
            "preparedSha256": prepared_hash,
            "imageBase64": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X+XcAAAAASUVORK5CYII=",
            "width": 1,
            "height": 1,
            "laneContours": [{
                "laneId": "lane-a",
                "contours": [[[0, 0], [1, 0], [1, 1], [0, 1]]]
            }]
        });
        let original = serde_json::to_vec(&reply).expect("fixture reply");
        let display = validate_review_display(&original, expected()).expect("matching replay");
        assert_eq!(display.lane_contours[0].contours[0].len(), 4);
        reply["laneContours"][0]["contours"][0][1][0] = serde_json::json!(2);
        let outside = serde_json::to_vec(&reply).expect("outside point");
        assert!(validate_review_display(&outside, expected()).is_err());
        reply["laneContours"][0]["contours"][0][1][0] = serde_json::json!(1);
        reply["preparedSha256"] = serde_json::json!("c".repeat(64));
        let stale = serde_json::to_vec(&reply).expect("other prepared digest");
        assert!(validate_review_display(&stale, expected()).is_err());
    }
}
