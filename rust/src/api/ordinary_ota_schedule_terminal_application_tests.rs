use std::{
    cell::Cell,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::{Schedule, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const OTA_BODY: &[u8] = b"{\"fixture\":true}";
const CHECKSUM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected OTA/schedule terminal codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected OTA/schedule terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = OtaManifestJson;

    /// reject parsing because schedule and preflight fixtures are bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<OtaManifestJson, OrdinaryJsonDecodeFailure> {
        panic!("unexpected schedule terminal parsing")
    }
}

struct OtaParser {
    value: Option<OtaManifestJson>,
}

impl OrdinaryCommonJsonDecoder for OtaParser {
    type Decoded = OtaManifestJson;

    /// return one controlled decoded OTA tree after observing the framed bytes.
    fn decode(&mut self, bytes: &[u8]) -> Result<OtaManifestJson, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, OTA_BODY);
        Ok(self.value.take().expect("single OTA parser invocation"))
    }
}

#[derive(Default)]
struct Sink {
    appended: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
    set: Vec<BufferedHeaderName>,
    statuses: Vec<u16>,
    fail_status: bool,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// retain the selected status without transmitting it.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // preserve one terminal refusal without admitting later owners
        if self.fail_status {
            return Err(());
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain typed set-header ownership without formatting a header.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// retain typed append-header ownership without formatting a header.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.appended.push(name);
        Ok(())
    }

    /// accept existing Vary tokens without a physical header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept typed header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy test-only representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// admit one bodyless schedule or preflight request through actual ordinary policy.
fn bodyless_dispatch(
    method: &'static str,
    target: &'static str,
    requested_method: Option<&'static str>,
) -> OrdinaryParsedDispatch<'static, OtaManifestJson> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("bodyless OTA/schedule terminal request was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.86").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 6, 8, 6, 8, 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// admit one decoded OTA body through actual framing and ordinary policy.
fn ota_dispatch(
    target: &'static str,
    value: OtaManifestJson,
) -> OrdinaryParsedDispatch<'static, OtaManifestJson> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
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
            declared: DeclaredLength::Decimal(OTA_BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("OTA terminal body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(OTA_BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("OTA terminal framing failed"));
    let decoded = representation
        .decode(&mut OtaParser { value: Some(value) })
        .unwrap_or_else(|_| panic!("OTA terminal parsing failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.87").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 7, 8, 7, 8, 7],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// build one ordered decoded JSON object.
fn object(fields: Vec<(&str, OtaManifestJson)>) -> OtaManifestJson {
    OtaManifestJson::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// build one decoded JSON string.
fn string(value: &str) -> OtaManifestJson {
    OtaManifestJson::String(value.to_owned())
}

/// build one valid updater request owned by the common decoder.
fn ota_request() -> OtaManifestJson {
    object(vec![
        ("app_id", string("fyi.ferry")),
        ("device_id", string("device-fixture")),
        ("is_emulator", OtaManifestJson::Boolean(false)),
        ("is_prod", OtaManifestJson::Boolean(true)),
        ("platform", string("android")),
        ("plugin_version", string("8.50.2")),
        ("version_build", string("200")),
        ("version_code", string("200")),
        ("version_name", string("1.0.0")),
        ("version_os", string("14")),
        ("defaultChannel", string("production")),
    ])
}

struct OtaEffects {
    loads: Cell<usize>,
}

impl OtaManifestEffects for OtaEffects {
    type Error = ();

    /// reject fallback configuration because the request carries an explicit channel.
    fn configured_default_channel(&self) -> Option<super::super::ota_manifest::OtaChannel> {
        panic!("unexpected configured channel")
    }

    /// return one inert release index without network or storage access.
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

    /// accept only the inert immutable fixture URL.
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        value == "https://updates.example.invalid/ferry-2.0.0.zip"
    }
}

struct DatePort {
    reads: usize,
    value: String,
}

impl DatePort {
    /// bind one typed current service date with observable sampling.
    fn new(value: &str) -> Self {
        Self {
            reads: 0,
            value: value.into(),
        }
    }
}

impl OrdinaryCurrentServiceDatePort for DatePort {
    /// return the retained service date only for current POSTs.
    fn current_service_date(&mut self) -> super::super::current_schedule::CurrentServiceDate<'_> {
        self.reads += 1;
        super::super::current_schedule::CurrentServiceDate::new(&self.value)
            .expect("fixture current date")
    }
}

struct SchedulePort {
    schedule: Option<Schedule>,
    trace: Vec<String>,
}

impl SchedulePort {
    /// construct one available in-memory schedule without physical read authority.
    fn available(date: &str, key: &str) -> Self {
        Self {
            schedule: Some(Schedule {
                date: date.into(),
                key: key.into(),
                mate_id: "14".into(),
                slots: Vec::new(),
                terminal_id: "5".into(),
                valid_range: None,
                source_updated_at: Some(Some(42.0)),
            }),
            trace: Vec::new(),
        }
    }

    /// construct one cache miss without fallback authority.
    fn missing() -> Self {
        Self {
            schedule: None,
            trace: Vec::new(),
        }
    }
}

impl PublicScheduleCachePort for SchedulePort {
    type LiveHandle = ();
    type LiveSnapshot = Schedule;

    /// read only the controlled exact in-memory cache identity.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.trace.push(format!("cache:{key}"));
        self.schedule
            .as_ref()
            .is_some_and(|schedule| schedule.key == key)
            .then_some(())
    }

    /// project the controlled cache value without provider or history access.
    fn project_live_schedule(&mut self, _: &Self::LiveHandle) -> Self::LiveSnapshot {
        self.trace.push("project".into());
        self.schedule.clone().expect("available cache fixture")
    }

    /// return one stable response timestamp for an available cache value.
    fn now_milliseconds(&mut self) -> f64 {
        self.trace.push("clock".into());
        1_795_521_600_250.0
    }
}

impl PublicScheduleRouteStatusPort for SchedulePort {
    /// sample final WSF status after each cache-only route settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// settle only inert OTA futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert OTA terminal future remained pending"),
    }
}

/// execute one parsed family dispatch through both terminal owners.
fn execute_composition<'request>(
    dispatch: OrdinaryParsedDispatch<'request, OtaManifestJson>,
    effects: &OtaEffects,
    service: &PublicScheduleService,
    dates: &mut DatePort,
    schedule: &mut SchedulePort,
    sink: &mut Sink,
) -> Result<Option<OrdinaryParsedDispatch<'request, OtaManifestJson>>, OrdinaryTerminalError<()>> {
    settle(execute_ordinary_ota_schedule_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryOtaScheduleTerminalPorts {
            service,
            dates,
            schedule,
            ota_effects: effects,
        },
        Freshness::default(),
        sink,
    ))
}

/// an admitted OTA manifest reaches its existing owner and shared writer exactly once.
#[test]
fn ota_manifest_terminal_executes_and_writes() {
    let effects = OtaEffects {
        loads: Cell::new(0),
    };
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut schedule = SchedulePort::missing();
    let mut sink = Sink::default();
    let remaining = execute_composition(
        ota_dispatch("/api/ota/manifest", ota_request()),
        &effects,
        &service,
        &mut dates,
        &mut schedule,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(effects.loads.get(), 1);
    assert_eq!(dates.reads, 0);
    assert!(schedule.trace.is_empty());
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
    assert!(sink.bodies[0].as_deref().is_some_and(|body| {
        body.windows(CHECKSUM.len())
            .any(|window| window == CHECKSUM.as_bytes())
    }));
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
}

/// current schedule POST reaches only its existing date, cache and shared output owners.
#[test]
fn current_schedule_terminal_executes_cache_only_owner() {
    let effects = OtaEffects {
        loads: Cell::new(0),
    };
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::available("2026-11-25", "7-3-2026-11-25");
    let mut sink = Sink::default();
    let remaining = execute_composition(
        bodyless_dispatch("POST", "/api/schedule/7/3", None),
        &effects,
        &service,
        &mut dates,
        &mut ports,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(effects.loads.get(), 0);
    assert_eq!(dates.reads, 1);
    assert_eq!(
        ports.trace,
        ["cache:7-3-2026-11-25", "project", "clock", "status"]
    );
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
    assert!(sink.appended.contains(&BufferedHeaderName::RateLimit));
}

/// dated schedule POST retains decoded parameters and writes the existing cache-miss response.
#[test]
fn dated_schedule_terminal_executes_cache_miss_owner() {
    let effects = OtaEffects {
        loads: Cell::new(0),
    };
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::missing();
    let mut sink = Sink::default();
    let remaining = execute_composition(
        bodyless_dispatch(
            "POST",
            "/api/schedule/departing%2Ffixture/arriving%20fixture/2026-W48-3",
            None,
        ),
        &effects,
        &service,
        &mut dates,
        &mut ports,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(effects.loads.get(), 0);
    assert_eq!(dates.reads, 0);
    assert_eq!(
        ports.trace,
        [
            "cache:departing/fixture-arriving fixture-2026-W48-3",
            "status"
        ]
    );
    assert_eq!(sink.statuses, [404]);
    assert_eq!(sink.bodies.len(), 1);
}

/// unrelated admitted bodies retain their typed owners without effects or output.
#[test]
fn unrelated_admitted_dispatches_remain_owned() {
    let effects = OtaEffects {
        loads: Cell::new(0),
    };
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut schedule = SchedulePort::missing();
    let mut ota_sink = Sink::default();
    let ota_remaining = execute_composition(
        ota_dispatch("/api/ads/exposures", OtaManifestJson::Null),
        &effects,
        &service,
        &mut dates,
        &mut schedule,
        &mut ota_sink,
    )
    .unwrap()
    .expect("unrelated OTA dispatch lost its owner");
    let OrdinaryParsedDispatch::Admitted(ota_request) = ota_remaining else {
        panic!("unrelated OTA dispatch changed ownership")
    };
    assert_eq!(ota_request.ingress().request().target, "/api/ads/exposures");
    assert_eq!(ota_request.body(), Some(&OtaManifestJson::Null));
    assert_eq!(effects.loads.get(), 0);
    assert_eq!(dates.reads, 0);
    assert!(schedule.trace.is_empty());
    assert!(ota_sink.statuses.is_empty());
    assert!(ota_sink.bodies.is_empty());

    let mut ports = SchedulePort::missing();
    let mut schedule_sink = Sink::default();
    let schedule_remaining = execute_composition(
        bodyless_dispatch("GET", "/api/features", None),
        &effects,
        &service,
        &mut dates,
        &mut ports,
        &mut schedule_sink,
    )
    .unwrap()
    .expect("unrelated schedule dispatch lost its owner");
    let OrdinaryParsedDispatch::Admitted(schedule_request) = schedule_remaining else {
        panic!("unrelated schedule dispatch changed ownership")
    };
    assert_eq!(schedule_request.ingress().request().target, "/api/features");
    assert_eq!(dates.reads, 0);
    assert!(ports.trace.is_empty());
    assert!(schedule_sink.statuses.is_empty());
    assert!(schedule_sink.bodies.is_empty());
}

/// held preflight ownership crosses the terminal handoff without effects or output.
#[test]
fn preflight_dispatch_remains_held() {
    let effects = OtaEffects {
        loads: Cell::new(0),
    };
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::missing();
    let mut sink = Sink::default();
    let remaining = execute_composition(
        bodyless_dispatch("OPTIONS", "/api/schedule/7/3", Some("POST")),
        &effects,
        &service,
        &mut dates,
        &mut ports,
        &mut sink,
    )
    .unwrap();
    assert!(matches!(
        remaining,
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert_eq!(effects.loads.get(), 0);
    assert_eq!(dates.reads, 0);
    assert!(ports.trace.is_empty());
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}

/// a selected owner's sink refusal terminates the composition without later effects.
#[test]
fn sink_refusal_stops_before_schedule_fallthrough() {
    let effects = OtaEffects {
        loads: Cell::new(0),
    };
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut schedule = SchedulePort::missing();
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let result = execute_composition(
        ota_dispatch("/api/ota/manifest", ota_request()),
        &effects,
        &service,
        &mut dates,
        &mut schedule,
        &mut sink,
    );
    assert!(matches!(result, Err(OrdinaryTerminalError::Output(()))));
    assert_eq!(effects.loads.get(), 1);
    assert_eq!(dates.reads, 0);
    assert!(schedule.trace.is_empty());
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
