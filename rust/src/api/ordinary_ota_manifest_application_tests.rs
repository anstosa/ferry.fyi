use std::{
    cell::Cell,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    early_policy::PeerTransport,
    framed_request_body::RequestBodyFrame,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
    },
    ordinary_request_body::{
        BoundOrdinaryApplicationRequest, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
        OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
    },
    rate_limit::IpPartition,
};

use super::*;

const BODY: &[u8] = b"{\"fixture\":true}";
const CHECKSUM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Identity bodies never construct a content codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }

    /// Identity bodies finish through their bounded representation.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }
}

struct Parser {
    value: Option<OtaManifestJson>,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = OtaManifestJson;

    /// Return one owned decoded tree after observing the actual framed bytes.
    fn decode(&mut self, bytes: &[u8]) -> Result<OtaManifestJson, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(self.value.take().expect("single parser invocation"))
    }
}

/// Obtain one real admitted ordinary request with an owned decoded OTA body.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
    body: OtaManifestJson,
) -> BoundOrdinaryApplicationRequest<'request, OtaManifestJson> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("ordinary body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("ordinary body framing failed"));
    let decoded = representation
        .decode(&mut Parser { value: Some(body) })
        .unwrap_or_else(|_| panic!("ordinary body decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("ordinary request did not reach the application")
    };
    request
}

/// Build one ordered decoded JSON object.
fn object(fields: Vec<(&str, OtaManifestJson)>) -> OtaManifestJson {
    OtaManifestJson::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Build one decoded JSON string.
fn string(value: &str) -> OtaManifestJson {
    OtaManifestJson::String(value.to_owned())
}

/// Build one valid updater request decoded by the common JSON boundary.
fn ota_request(version: &str) -> OtaManifestJson {
    object(vec![
        ("app_id", string("fyi.ferry")),
        ("device_id", string("device-fixture")),
        ("is_emulator", OtaManifestJson::Boolean(false)),
        ("is_prod", OtaManifestJson::Boolean(true)),
        ("platform", string("android")),
        ("plugin_version", string("8.50.2")),
        ("version_build", string("200")),
        ("version_code", string("200")),
        ("version_name", string(version)),
        ("version_os", string("14")),
        ("defaultChannel", string("production")),
    ])
}

struct Effects {
    loads: Cell<usize>,
}

impl OtaManifestEffects for Effects {
    type Error = ();

    /// Reject fallback configuration because the request carries an explicit channel.
    fn configured_default_channel(&self) -> Option<super::super::ota_manifest::OtaChannel> {
        panic!("unexpected configured channel")
    }

    /// Return one inert release index without network or storage access.
    fn load_release_index(
        &self,
    ) -> impl Future<Output = Result<OtaManifestJson, Self::Error>> + Send {
        self.loads.set(self.loads.get() + 1);
        ready(Ok(object(vec![(
            "releases",
            OtaManifestJson::Array(vec![object(vec![
                ("channel", string("production")),
                ("checksum", string(CHECKSUM)),
                (
                    "url",
                    string("https://updates.example.invalid/ferry-2.0.0.zip"),
                ),
                ("version", string("2.0.0")),
            ])]),
        )])))
    }

    /// Accept only the inert immutable fixture URL.
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        value == "https://updates.example.invalid/ferry-2.0.0.zip"
    }
}

/// Settle only inert futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert OTA future must settle"),
    }
}

/// The admitted application preserves raw OTA bytes, outer headers, and POST semantics.
#[test]
fn executes_raw_ota_owner_after_common_body_admission() {
    let effects = Effects {
        loads: Cell::new(0),
    };
    let result = settle(execute_ordinary_ota_manifest(
        admitted("POST", "/api/ota/manifest", ota_request("1.0.0")),
        OrdinaryRuntimeEnvironment::Production,
        &effects,
    ))
    .expect("OTA application wire");
    let OrdinaryOtaManifest::Response(response) = result else {
        panic!("OTA route missing")
    };
    let initial = response.plan(Freshness::default());
    let etag = initial
        .buffered
        .etag
        .as_deref()
        .expect("OTA etag")
        .to_owned();
    let conditional = response.plan(Freshness {
        if_none_match: Some(&etag),
        ..Default::default()
    });

    assert_eq!(effects.loads.get(), 1);
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, None);
    assert_eq!(response.cache.cdn_cache_control, None);
    assert_eq!(response.cache.surrogate_control, None);
    assert_eq!(response.rate, None);
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(
        response.representation(),
        format!(
            "{{\"channel\":\"production\",\"checksum\":\"{CHECKSUM}\",\"url\":\"https://updates.example.invalid/ferry-2.0.0.zip\",\"version\":\"2.0.0\"}}"
        )
        .as_bytes()
    );
    assert_eq!(conditional.buffered.status, 200);
    assert!(conditional.buffered.body.is_some());
    // the shared output sink retains the exact selected route representation
    let mut sink = crate::http::buffered_response_writer::tests::Sink::default();
    response.write(Freshness::default(), &mut sink).unwrap();
    assert_eq!(
        sink.events.last(),
        Some(&crate::http::buffered_response_writer::tests::Event::End(
            Some(response.representation().to_vec())
        ))
    );
    assert_eq!(
        conditional.content_type,
        Some("application/json; charset=utf-8")
    );
    assert_eq!(conditional.robots, None);
}

/// Invalid decoded OTA input retains the route's raw no-update response without effects.
#[test]
fn invalid_decoded_body_returns_raw_no_update() {
    let effects = Effects {
        loads: Cell::new(0),
    };
    let result = settle(execute_ordinary_ota_manifest(
        admitted("POST", "/api/ota/manifest", OtaManifestJson::Null),
        OrdinaryRuntimeEnvironment::Production,
        &effects,
    ))
    .expect("OTA no-update wire");
    let OrdinaryOtaManifest::Response(response) = result else {
        panic!("OTA route missing")
    };

    assert_eq!(effects.loads.get(), 0);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"no_new_version_available\",\"kind\":\"up_to_date\",\"message\":\"No new version available\"}"
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
}

/// Unrelated admitted bodies return to their original owner without OTA effects.
#[test]
fn unrelated_admitted_body_remains_owned() {
    let effects = Effects {
        loads: Cell::new(0),
    };
    let result = settle(execute_ordinary_ota_manifest(
        admitted("POST", "/api/ads/exposures", OtaManifestJson::Null),
        OrdinaryRuntimeEnvironment::Production,
        &effects,
    ))
    .expect("unrelated OTA application handoff");
    let OrdinaryOtaManifest::Other(request) = result else {
        panic!("OTA application consumed an unrelated owner")
    };

    assert_eq!(request.ingress().request().target, "/api/ads/exposures");
    assert_eq!(request.body(), Some(&OtaManifestJson::Null));
    assert_eq!(effects.loads.get(), 0);
}
