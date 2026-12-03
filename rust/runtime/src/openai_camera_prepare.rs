//! Fetch canonical WSDOT camera bytes and send only saved polygons to the private preprocessor.

use super::{
    fixture_https::{Authority, HttpsClient},
    openai_camera_https::OpenaiCameraPromptImage,
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use ferry_application::{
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
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    task::JoinHandle,
    time::{Instant, timeout_at},
};
use tokio_rustls::TlsConnector;

const SOURCE_BYTES: usize = 8 * 1024 * 1024;
const PREPARED_BYTES: usize = 16 * 1024 * 1024;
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
        Request::post(self.uri.path()).header(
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
