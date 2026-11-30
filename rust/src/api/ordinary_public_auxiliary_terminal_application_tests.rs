//! Exercise both public auxiliary families through their shared terminal owner.

use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        ad_exposure_route::{AdExposure, AdExposureAuth, AdExposureOrigin, AdExposureSupporter},
        ad_mutation_route::ForwardedAdMeasurementEvent,
        camera_diagnostic_reads::{
            CameraCaptureRunSummary, CameraDiagnosticDocument, CameraDiagnosticFrame,
            CameraDiagnosticReadRate,
        },
    },
    contract::{WsfStatus, generated_ads::AdCampaignCreative},
    http::{
        application_auth::AuthDecision,
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryRepresentation, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because all fixtures use identity representations
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected auxiliary codec")
    }

    /// reject codec completion because identity bytes bypass a decoder
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected auxiliary codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = usize;

    /// bind every decoded fixture to its stable graph root
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        Ok(0)
    }
}

/// complete actual ingress, body framing, decoding, and ordinary admission
fn parsed<'request>(
    production: bool,
    method: &'request str,
    target: &'request str,
    body: Option<&'request [u8]>,
) -> OrdinaryParsedDispatch<'request, usize> {
    let ingress = dispatch_bound(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let preparation = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: body.is_some(),
            application_json: body.is_some(),
            charset: None,
            declared: body.map_or(DeclaredLength::Absent, |bytes| {
                DeclaredLength::Decimal(bytes.len() as u64)
            }),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    );
    // finish the only admitted body state for this fixture
    let representation: BoundOrdinaryRepresentation<'request> = match (preparation, body) {
        (OrdinaryBodyPreparation::Complete(representation), None) => representation,
        (OrdinaryBodyPreparation::Read(mut reader), Some(bytes)) => {
            reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
            reader
                .end()
                .unwrap_or_else(|_| panic!("auxiliary request framing failed"))
        }
        _ => panic!("auxiliary request body was not admitted"),
    };
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("auxiliary request decoding failed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.88").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 8, 8, 8, 8, 8],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

enum Item<'value> {
    String(&'value str),
    Object(&'value [(&'value str, usize)]),
}

struct Graph<'value>(&'value [Item<'value>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// classify one already-decoded fixture node
    fn kind(&self, node: usize) -> Kind<'_> {
        // expose the retained fixture node kind
        match self.0[node] {
            Item::String(value) => Kind::String(value),
            Item::Object(_) => Kind::Object,
        }
    }

    /// read one own object field
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        // search only retained fixture object fields
        match self.0[node] {
            Item::Object(fields) => fields
                .iter()
                .find_map(|(field, value)| (*field == name).then_some(*value)),
            Item::String(_) => None,
        }
    }

    /// reject arrays because no fixture consumes them
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// reject array traversal because no fixture consumes it
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

#[derive(Default)]
struct AdsEffects {
    trace: Mutex<Vec<String>>,
}

impl AdExposureEffects for AdsEffects {
    /// return an inert supporter state if optional authentication selects it
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("supporter:{subject}"));
        ready(Ok(AdExposureSupporter {
            active: false,
            ads_enabled: false,
        }))
    }

    /// return one inert exposure after existing validation
    fn issue<'effect>(
        &'effect self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<AdExposure, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("issue:{placement_key}"));
        ready(Ok(AdExposure {
            creative: Some(AdCampaignCreative {
                advertiser_name: "Fixture".into(),
                body: "Body".into(),
                campaign_id: "campaign".into(),
                headline: "Headline".into(),
                placement_key: placement_key.into(),
                target_url: "https://example.invalid/target".into(),
            }),
            expires_at: None,
            token: Some("token".into()),
        }))
    }
}

impl AdMutationEffects for AdsEffects {
    /// return an inert supporter state if optional authentication selects it
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("supporter:{subject}"));
        ready(Ok(AdExposureSupporter {
            active: false,
            ads_enabled: false,
        }))
    }

    /// record one validated measurement
    fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("claim:{token}:{}", event.admitted_as().as_str()));
        ready(Ok(()))
    }

    /// record one click and return an inert public destination
    fn resolve_click<'effect>(
        &'effect self,
        campaign_id: &'effect str,
        token: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("click:{campaign_id}:{token}"));
        ready(Ok(Some("https://example.invalid/target".into())))
    }
}

#[derive(Clone, Copy, Debug)]
struct CameraFailure;

struct CameraEffects {
    trace: Mutex<Vec<String>>,
    fail: bool,
}

impl CameraEffects {
    /// create one bounded source-only diagnostic fixture
    const fn new(fail: bool) -> Self {
        Self {
            trace: Mutex::new(Vec::new()),
            fail,
        }
    }
}

impl CameraDiagnosticReadEffects for CameraEffects {
    type Error = CameraFailure;

    /// return exact inert document bytes or the selected typed failure
    fn read_document(
        &self,
        _: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("document".into());
        ready(
            (!self.fail)
                .then(|| b"{\"schemaVersion\":2}\n".to_vec())
                .ok_or(CameraFailure),
        )
    }

    /// return one already-summarized inert capture run
    fn list_capture_runs(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunSummary>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("captures".into());
        ready(Ok(vec![CameraCaptureRunSummary {
            camera_ids: vec!["9166".into()],
            created_at: None,
            duplicate_frames: 0.0,
            failed_frames: 0.0,
            image_limit: 1.0,
            imported_frames: 1.0,
            interval_seconds: 30.0,
            log_tail: "complete".into(),
            rounds_completed: 1.0,
            session_id: "fixture".into(),
            status: "completed".into(),
            stored_bytes: 4.0,
            stored_frames: 1.0,
        }]))
    }

    /// return one exact manifest-selected inert frame
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("frame:{filename}"));
        ready(Ok(Some(CameraDiagnosticFrame {
            content_type: "image/jpeg".into(),
            bytes: vec![0xff, 0xd8, 0xff, 0xd9],
        })))
    }
}

#[derive(Default)]
struct Sink {
    fail: bool,
    statuses: Vec<u16>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// retain or reject the first physical operation
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // surface the configured output failure before mutation
        if self.fail {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// accept typed fields without serializing them
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept ordered typed fields without serializing them
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept the retained variance owner
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept sender-owned field removal
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// retain one final body
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// poll only source-only futures whose inert effects settle immediately
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // accept only immediately ready source-only fixtures
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("auxiliary fixture remained pending"),
    }
}

/// run one exact composition with isolated family effects
fn execute<'request>(
    dispatch: OrdinaryParsedDispatch<'request, usize>,
    environment: OrdinaryRuntimeEnvironment,
    graph: &Graph<'_>,
    ads: &AdsEffects,
    camera: &CameraEffects,
    limits: &CameraDiagnosticRateLimits,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, usize>>,
    OrdinaryTerminalError<&'static str, CameraDiagnosticRouteError<CameraFailure>>,
> {
    let auth = AuthDecision::Anonymous;
    let mut status = || STATUS;
    settle(execute_ordinary_public_auxiliary_terminal(
        dispatch,
        environment,
        graph,
        OrdinaryPublicAuxiliaryCameraInput {
            diagnostics: DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
            input: CameraDiagnosticDispatchInput::without_body(),
        },
        OrdinaryPublicAuxiliaryTerminalPorts {
            ads: OrdinaryPublicAdsPorts {
                auth: AdExposureAuth::Decision(&auth),
                origin: AdExposureOrigin {
                    configured_origins: &[],
                    origin: None,
                    production: true,
                    request_origin: "https://ferry.fyi",
                },
                exposure_effects: ads,
                mutation_effects: ads,
                status: &mut status,
            },
            camera: OrdinaryPublicCameraDiagnosticReadPorts {
                rate: CameraDiagnosticReadRate {
                    limits,
                    partition: IpPartition::from_trusted_text("192.0.2.88").unwrap(),
                    now_ms: 1_000,
                    partition_digest: [8, 8, 8, 8, 8, 8],
                },
                effects: camera,
            },
        },
        Freshness::default(),
        sink,
    ))
}

/// every ads route stops before camera dispatch and writes exactly once
#[test]
fn ads_routes_reach_only_their_selected_owner() {
    let cases = [
        (
            "/api/ads/exposures",
            br#"{"placementKey":"schedule--3--7"}"#.as_slice(),
            Graph(&[
                Item::Object(&[("placementKey", 1)]),
                Item::String("schedule--3--7"),
            ]),
            "issue:schedule--3--7",
        ),
        (
            "/api/ads/measure",
            br#"{"event":"viewable","token":"token-2"}"#.as_slice(),
            Graph(&[
                Item::Object(&[("event", 1), ("token", 2)]),
                Item::String("viewable"),
                Item::String("token-2"),
            ]),
            "claim:token-2:viewable",
        ),
        (
            "/api/ads/click",
            br#"{"campaignId":"campaign","token":"token-3"}"#.as_slice(),
            Graph(&[
                Item::Object(&[("campaignId", 1), ("token", 2)]),
                Item::String("campaign"),
                Item::String("token-3"),
            ]),
            "click:campaign:token-3",
        ),
    ];
    // exercise all three JSON-bearing owners through the composed terminal
    for (target, body, graph, expected) in cases {
        let ads = AdsEffects::default();
        let camera = CameraEffects::new(false);
        let limits = CameraDiagnosticRateLimits::default();
        let mut sink = Sink::default();
        assert!(
            execute(
                parsed(true, "POST", target, Some(body)),
                OrdinaryRuntimeEnvironment::Production,
                &graph,
                &ads,
                &camera,
                &limits,
                &mut sink,
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(ads.trace.lock().unwrap().as_slice(), [expected]);
        assert!(camera.trace.lock().unwrap().is_empty());
        assert_eq!(sink.statuses.len(), 1);
        assert_eq!(sink.bodies.len(), 1);
    }
}

/// every camera route survives ads handoff and reaches exactly one read owner
#[test]
fn camera_routes_reach_only_their_selected_owner() {
    // exercise every read owner after the ads terminal declines custody
    for (target, expected) in [
        (
            "/api/debug/camera-detection/camera-detection-areas.json",
            "document",
        ),
        ("/api/debug/camera-detection/capture-runs", "captures"),
        (
            "/api/debug/camera-detection/camera-benchmark-frame/known%20frame.jpg",
            "frame:known frame.jpg",
        ),
    ] {
        let graph = Graph(&[Item::Object(&[])]);
        let ads = AdsEffects::default();
        let camera = CameraEffects::new(false);
        let limits = CameraDiagnosticRateLimits::default();
        let mut sink = Sink::default();
        assert!(
            execute(
                parsed(false, "GET", target, None),
                OrdinaryRuntimeEnvironment::Development,
                &graph,
                &ads,
                &camera,
                &limits,
                &mut sink,
            )
            .unwrap()
            .is_none()
        );
        assert!(ads.trace.lock().unwrap().is_empty());
        assert_eq!(camera.trace.lock().unwrap().as_slice(), [expected]);
        assert_eq!(sink.statuses, [200]);
        assert_eq!(sink.bodies.len(), 1);
    }
}

/// disabled camera mounts and unrelated ordinary routes retain exact custody
#[test]
fn disabled_and_unselected_requests_remain_untouched() {
    let cases = [
        (
            parsed(
                true,
                "GET",
                "/api/debug/camera-detection/camera-detection-areas.json",
                None,
            ),
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            parsed(true, "GET", "/api/terminals", None),
            OrdinaryRuntimeEnvironment::Production,
        ),
    ];
    // neither family may reinterpret a disabled or separately owned request
    for (dispatch, environment) in cases {
        let graph = Graph(&[Item::Object(&[])]);
        let ads = AdsEffects::default();
        let camera = CameraEffects::new(false);
        let limits = CameraDiagnosticRateLimits::default();
        let mut sink = Sink::default();
        let Some(OrdinaryParsedDispatch::Admitted(request)) = execute(
            dispatch,
            environment,
            &graph,
            &ads,
            &camera,
            &limits,
            &mut sink,
        )
        .unwrap() else {
            panic!("unselected request lost custody")
        };
        assert!(request.ingress().request().target.starts_with("/api/"));
        assert!(ads.trace.lock().unwrap().is_empty());
        assert!(camera.trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
    }
}

/// camera limiter refusal remains terminal and never invokes a read effect
#[test]
fn camera_limit_stops_before_effects() {
    let graph = Graph(&[Item::Object(&[])]);
    let ads = AdsEffects::default();
    let camera = CameraEffects::new(false);
    let limits = CameraDiagnosticRateLimits::default();
    let mut last = None;
    // consume exactly the installed public budget plus one refusal
    for _ in 0..=60 {
        let mut sink = Sink::default();
        let result = execute(
            parsed(
                false,
                "GET",
                "/api/debug/camera-detection/camera-detection-areas.json",
                None,
            ),
            OrdinaryRuntimeEnvironment::Development,
            &graph,
            &ads,
            &camera,
            &limits,
            &mut sink,
        )
        .unwrap();
        assert!(result.is_none());
        last = Some(sink);
    }
    assert_eq!(camera.trace.lock().unwrap().len(), 60);
    assert_eq!(last.unwrap().statuses, [429]);
    assert!(ads.trace.lock().unwrap().is_empty());
}

/// route and sink failures stop the composition without a later fallback
#[test]
fn typed_failures_never_fall_through() {
    let graph = Graph(&[Item::Object(&[])]);
    let ads = AdsEffects::default();
    let limits = CameraDiagnosticRateLimits::default();
    let camera = CameraEffects::new(true);
    let mut sink = Sink::default();
    let route = execute(
        parsed(
            false,
            "GET",
            "/api/debug/camera-detection/camera-detection-areas.json",
            None,
        ),
        OrdinaryRuntimeEnvironment::Development,
        &graph,
        &ads,
        &camera,
        &limits,
        &mut sink,
    );
    assert!(matches!(route, Err(OrdinaryTerminalError::Route(_))));
    assert_eq!(camera.trace.lock().unwrap().as_slice(), ["document"]);
    assert!(sink.statuses.is_empty());

    let ads = AdsEffects::default();
    let camera = CameraEffects::new(false);
    let limits = CameraDiagnosticRateLimits::default();
    let mut sink = Sink {
        fail: true,
        ..Sink::default()
    };
    let output = execute(
        parsed(
            true,
            "POST",
            "/api/ads/exposures",
            Some(br#"{"placementKey":"schedule--3--7"}"#),
        ),
        OrdinaryRuntimeEnvironment::Production,
        &Graph(&[
            Item::Object(&[("placementKey", 1)]),
            Item::String("schedule--3--7"),
        ]),
        &ads,
        &camera,
        &limits,
        &mut sink,
    );
    assert!(matches!(
        output,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(
        ads.trace.lock().unwrap().as_slice(),
        ["issue:schedule--3--7"]
    );
    assert!(camera.trace.lock().unwrap().is_empty());
}
