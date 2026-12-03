//! Bind the developer's one-shot camera detector to fixed camera and private inference peers.

use super::{
    fixture_https::{Authority, HttpsClient},
    openai_camera_prepare::PrivateDetector,
};
use bytes::Bytes;
use ferry_application::api::{
    camera_detect_current::{CameraDetectorImage, CameraDetectorMask},
    camera_detect_current_wire::encode_camera_detector_mask,
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue as Json,
};
use http_body_util::Full;
use hyper::Uri;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::{env, fmt, io, time::Duration};
use tokio::time::{Instant, timeout_at};

const CAMERA_HOST: &str = "images.wsdot.wa.gov";
const SOURCE_BUDGET: Duration = Duration::from_secs(20);
const DETECTOR_BUDGET: Duration = Duration::from_secs(60);
const SOURCE_BYTES: usize = 12 * 1024 * 1024;
const RESULT_BYTES: usize = 4 * 1024 * 1024;
const MASK_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug)]
pub(super) struct Error;

pub(super) struct Port {
    source: HttpsClient,
    detector: PrivateDetector,
}

impl Port {
    /// Authorize the exact local configuration, avoiding every live peer in fixture mode.
    pub(super) fn configure(fixture: bool) -> io::Result<Option<Self>> {
        let (source, roots, detector) = if fixture {
            let Some(endpoint) = env::var_os("FERRY_LOCAL_CAMERA_DEBUG_DETECT_FIXTURE") else {
                return Ok(None);
            };
            let endpoint = endpoint
                .into_string()
                .map_err(|_| invalid_configuration())?;
            let (address, roots) = super::configure_provider_fixture(
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA",
            )?;
            let camera = HttpsClient::new(address, roots.clone(), Authority::WsdotCameraImages);
            (camera, roots, endpoint)
        } else {
            let roots =
                super::production_http::load_system_roots().map_err(|_| invalid_configuration())?;
            let endpoint = env::var("FERRY_DETECTOR_URL")
                .ok()
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    env::var("CAR_DETECTION_ENDPOINT")
                        .ok()
                        .filter(|value| !value.is_empty())
                })
                .unwrap_or_else(|| "http://127.0.0.1:8001/detect".to_owned());
            let camera =
                HttpsClient::production_camera(roots.clone(), Authority::WsdotCameraImages);
            (camera, roots, endpoint)
        };
        let source = source.map_err(|_| invalid_configuration())?;
        let detector = PrivateDetector::new(roots, &detector, fixture, &["/detect", "/detect/"])
            .map_err(|_| invalid_configuration())?;
        Ok(Some(Self { source, detector }))
    }

    /// Fetch one already-fixed trusted camera URL without redirects or ambient authority.
    pub(super) async fn fetch(&self, target: &Uri) -> Result<CameraDetectorImage, Error> {
        let deadline = Instant::now() + SOURCE_BUDGET;
        let response = self
            .source
            .get(target.clone(), "*/*", deadline)
            .await
            .map_err(|_| Error)?;
        if !response.status().is_success() {
            return Err(Error);
        }
        let content_type = response
            .headers()
            .get("content-type")
            .map(|value| {
                value
                    .to_str()
                    .ok()
                    .filter(|raw| raw.len() <= 128)
                    .map(str::to_owned)
                    .ok_or(Error)
            })
            .transpose()?
            .unwrap_or_else(|| "image/jpeg".to_owned());
        let bytes = response
            .body(SOURCE_BYTES, deadline)
            .await
            .map_err(|_| Error)?;
        Ok(CameraDetectorImage {
            bytes: bytes.to_vec(),
            content_type,
        })
    }

    /// Submit the exact source pixels and mask once to the configured private detector.
    pub(super) async fn detect(
        &self,
        image: CameraDetectorImage,
        mask: CameraDetectorMask<'_>,
    ) -> Result<Json, Error> {
        let bytes = encode_camera_detector_mask(mask).map_err(|_| Error)?;
        if bytes.len() > MASK_BYTES || image.bytes.is_empty() || image.bytes.len() > SOURCE_BYTES {
            return Err(Error);
        }
        let request = self
            .detector
            .post()
            .header("content-type", image.content_type)
            .header("x-detection-areas", bytes)
            .header("connection", "close")
            .body(Full::new(Bytes::from(image.bytes)))
            .map_err(|_| Error)?;
        timeout_at(Instant::now() + DETECTOR_BUDGET, async {
            let response = self.detector.send(request).await.map_err(|_| Error)?;
            // non-JSON error or markup does not become development evidence
            if !response.status().is_success() || !response.advertises_json() {
                return Err(Error);
            }
            let bytes = response.json_bytes(RESULT_BYTES).await.map_err(|_| Error)?;
            serde_json::from_slice::<Ordered>(&bytes)
                .map(|body| body.0)
                .map_err(|_| Error)
        })
        .await
        .map_err(|_| Error)?
    }
}

/// Admit the fixed TLS peer and detach the path so no caller can choose a port or authority.
pub(super) fn validate(value: Option<&Json>) -> Result<Uri, Error> {
    let Some(Json::String(value)) = value else {
        return Err(Error);
    };
    let input = value.trim();
    if input.len() > 4096 {
        return Err(Error);
    }
    let absolute = input
        .split_once('#')
        .map_or(input, |(path, _)| path)
        .parse::<Uri>()
        .map_err(|_| Error)?;
    let host_ok = absolute
        .host()
        .is_some_and(|name| name.eq_ignore_ascii_case(CAMERA_HOST));
    // prevent credential-bearing syntax and alternate outbound authorities
    if absolute.scheme_str() != Some("https")
        || !host_ok
        || absolute
            .authority()
            .is_none_or(|entry| entry.as_str().contains('@'))
        || absolute.port_u16().is_some_and(|port| port != 443)
    {
        return Err(Error);
    }
    absolute
        .path_and_query()
        .map_or("/", |target| target.as_str())
        .parse()
        .map_err(|_| Error)
}

struct Ordered(Json);

impl<'de> Deserialize<'de> for Ordered {
    /// Keep source property order instead of routing the response through a sorted map.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(OrderedVisitor)
    }
}

struct OrderedVisitor;

impl<'de> Visitor<'de> for OrderedVisitor {
    type Value = Ordered;

    /// Keep serialization diagnostics independent of the content being projected.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a supported detector JSON value")
    }

    /// Decode an explicit null.
    fn visit_unit<E>(self) -> Result<Ordered, E> {
        Ok(Ordered(Json::Null))
    }

    /// Decode a boolean as an independent JSON scalar.
    fn visit_bool<E>(self, value: bool) -> Result<Ordered, E> {
        Ok(Ordered(Json::Bool(value)))
    }

    /// Match the source JavaScript's double-precision number type.
    fn visit_i64<E>(self, value: i64) -> Result<Ordered, E> {
        Ok(Ordered(Json::Number(value as f64)))
    }

    /// Match the source JavaScript's double-precision number type.
    fn visit_u64<E>(self, value: u64) -> Result<Ordered, E> {
        Ok(Ordered(Json::Number(value as f64)))
    }

    /// Carry one serialized bounded floating-point number.
    fn visit_f64<E>(self, value: f64) -> Result<Ordered, E> {
        Ok(Ordered(Json::Number(value)))
    }

    /// Own the original Unicode field content without reading any external data.
    fn visit_str<E>(self, value: &str) -> Result<Ordered, E> {
        Ok(Ordered(Json::String(value.to_owned())))
    }

    /// Retain exact sequence order.
    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<Ordered, A::Error> {
        let mut values = Vec::new();
        while let Some(Ordered(value)) = access.next_element()? {
            values.push(value);
        }
        Ok(Ordered(Json::Array(values)))
    }

    /// Preserve ECMAScript insertion and index-key order while replacing later duplicates.
    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Ordered, A::Error> {
        let mut order = Vec::new();
        let mut positions = std::collections::HashMap::new();
        while let Some((name, Ordered(value))) = access.next_entry::<String, Ordered>()? {
            if let Some(&index) = positions.get(&name) {
                order[index] = (name, value);
            } else {
                positions.insert(name.clone(), order.len());
                order.push((name, value));
            }
        }
        order.sort_by_key(|(name, _)| js_index(name));
        Ok(Ordered(Json::Object(order)))
    }
}

/// Move true finite ECMAScript index keys ahead of other properties.
fn js_index(value: &str) -> u32 {
    value
        .parse::<u32>()
        .ok()
        .filter(|index| index.to_string() == value)
        .unwrap_or(u32::MAX)
}

/// Do not expose configured detector URLs or any sidecar detail.
fn invalid_configuration() -> io::Error {
    io::Error::other("invalid development camera detector configuration")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Retain the fixed camera origin while keeping frame paths and queries exact.
    #[test]
    fn camera_url_cannot_select_another_transport() {
        let selected = |value: &str| validate(Some(&Json::String(value.to_owned())));
        assert_eq!(
            selected("https://images.wsdot.wa.gov:443/wsf/fixture.jpg?fresh=1#ui")
                .expect("validated camera")
                .to_string(),
            "/wsf/fixture.jpg?fresh=1"
        );
        for invalid in [
            "http://images.wsdot.wa.gov/wsf/fixture.jpg",
            "https://images.wsdot.wa.gov.invalid/wsf/fixture.jpg",
            "https://example.com@images.wsdot.wa.gov/wsf/fixture.jpg",
            "https://images.wsdot.wa.gov:8000/wsf/fixture.jpg",
            "/wsf/fixture.jpg",
        ] {
            assert!(selected(invalid).is_err(), "{invalid}");
        }
    }

    /// Preserve the detector's output fields, replacing duplicate keys like JSON.parse.
    #[test]
    fn detector_json_keeps_source_projection_order() {
        let Ordered(Json::Object(fields)) =
            serde_json::from_str(r#"{"z":0,"2":2,"a":1,"1":1,"z":3}"#).expect("detector json")
        else {
            panic!("detector object")
        };
        assert_eq!(
            fields
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>(),
            ["1", "2", "z", "a"]
        );
        assert_eq!(fields[2].1, Json::Number(3.0));
    }
}
