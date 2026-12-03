use super::*;
use crate::{
    api::ordinary_wsf_refresh_application::WsfRefreshTask,
    contract::WsfStatus,
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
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

const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every refresh fixture is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected refresh terminal codec")
    }

    /// reject codec completion because every refresh fixture is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected refresh terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because every refresh fixture is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected refresh terminal parsing")
    }
}

struct Bulletins;

impl BulletinFreshness for Bulletins {
    /// expose one inert marker already inside the retained freshness window.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        Some(100.0)
    }

    /// retain a clock that makes the existing bulletin decision immediately fresh.
    fn now_ms(&self) -> i64 {
        101_000
    }
}

struct Status(usize);

impl WsfPublicRouteStatusPort for Status {
    /// count only status samples for completed ready responses.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

#[derive(Default)]
struct Sink {
    bodies: Vec<Option<Vec<u8>>>,
    set: Vec<BufferedHeaderName>,
    statuses: Vec<u16>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// retain the selected status without transmitting it.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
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

    /// accept typed append-header ownership without a physical header.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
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

    /// copy test-only response bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// admit one bodyless refresh, unrelated read or preflight through ordinary policy.
fn dispatch(
    method: &'static str,
    target: &'static str,
    requested_method: Option<&'static str>,
) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("refresh terminal body was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("refresh parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.91").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 1, 9, 1, 9, 1],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// fresh bulletin refresh completes synchronously and writes through the shared sink.
#[test]
fn ready_bulletin_refresh_writes_existing_response() {
    let mut status = Status(0);
    let mut sink = Sink::default();
    let result = execute_ordinary_wsf_refresh_terminal(
        dispatch("POST", "/api/terminals/bulletins/refresh", None),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryWsfRefreshTerminalPorts {
            vessel_gate: &VesselRefreshGate::default(),
            bulletin_gate: &BulletinRefreshGate::default(),
            bulletins: &Bulletins,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    )
    .unwrap();
    assert!(result.is_none());
    assert_eq!(status.0, 1);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
    assert!(
        sink.bodies[0]
            .as_deref()
            .is_some_and(|body| body.windows(3).any(|window| window == b"100"))
    );
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
}

/// vessel start and join decisions retain their exact tasks and waiter custody without execution.
#[test]
fn vessel_refresh_preserves_start_and_join_custody() {
    let vessel_gate = VesselRefreshGate::default();
    let bulletin_gate = BulletinRefreshGate::default();
    let mut status = Status(0);
    let mut sink = Sink::default();
    let Some(first) = execute_ordinary_wsf_refresh_terminal(
        dispatch("POST", "/api/vessels/refresh", None),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryWsfRefreshTerminalPorts {
            vessel_gate: &vessel_gate,
            bulletin_gate: &bulletin_gate,
            bulletins: &Bulletins,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    )
    .unwrap() else {
        panic!("start decision was consumed")
    };
    let Ok(first) = first else {
        panic!("start decision became a parsed dispatch")
    };
    let WsfRefreshApplication::Start {
        task: WsfRefreshTask::Vessel(task),
        waiter: first_waiter,
    } = first
    else {
        panic!("first vessel refresh did not retain start custody")
    };
    let Some(second) = execute_ordinary_wsf_refresh_terminal(
        dispatch("POST", "/api/vessels/refresh", None),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryWsfRefreshTerminalPorts {
            vessel_gate: &vessel_gate,
            bulletin_gate: &bulletin_gate,
            bulletins: &Bulletins,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    )
    .unwrap() else {
        panic!("join decision was consumed")
    };
    let Ok(second) = second else {
        panic!("join decision became a parsed dispatch")
    };
    let WsfRefreshApplication::Join(second_waiter) = second else {
        panic!("second vessel refresh did not retain join custody")
    };
    assert_eq!(status.0, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
    drop(second_waiter);
    drop(first_waiter);
    drop(task);
}

/// unrelated admitted and preflight dispatches retain ownership without work or output.
#[test]
fn unrelated_and_preflight_dispatches_remain_owned() {
    let vessel_gate = VesselRefreshGate::default();
    let bulletin_gate = BulletinRefreshGate::default();
    let mut status = Status(0);
    let mut sink = Sink::default();
    let Some(unrelated) = execute_ordinary_wsf_refresh_terminal(
        dispatch("GET", "/api/vessels", None),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryWsfRefreshTerminalPorts {
            vessel_gate: &vessel_gate,
            bulletin_gate: &bulletin_gate,
            bulletins: &Bulletins,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    )
    .unwrap() else {
        panic!("unrelated dispatch was consumed")
    };
    let Err(unrelated) = unrelated else {
        panic!("unrelated dispatch became refresh custody")
    };
    let OrdinaryParsedDispatch::Admitted(request) = unrelated else {
        panic!("unrelated admitted dispatch changed ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/vessels");

    let Some(preflight) = execute_ordinary_wsf_refresh_terminal(
        dispatch("OPTIONS", "/api/vessels/refresh", Some("POST")),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryWsfRefreshTerminalPorts {
            vessel_gate: &vessel_gate,
            bulletin_gate: &bulletin_gate,
            bulletins: &Bulletins,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    )
    .unwrap() else {
        panic!("preflight dispatch was consumed")
    };
    let Err(preflight) = preflight else {
        panic!("preflight dispatch became refresh custody")
    };
    assert!(matches!(
        preflight,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert_eq!(status.0, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
