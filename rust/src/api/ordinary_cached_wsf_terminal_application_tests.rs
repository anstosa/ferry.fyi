use super::*;
use crate::{
    api::ordinary_intake_terminal::execute_ordinary_sync_terminal,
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
    jobs::wsf_vessel_model_cache::WsfVesselModelCache,
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture read is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected cached WSF terminal codec")
    }

    /// reject codec completion because every fixture read is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected cached WSF terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because every fixture read is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected cached WSF terminal parsing")
    }
}

struct Bulletins;

impl BulletinFreshness for Bulletins {
    /// expose one inert published marker through the existing read owner.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        Some(100.0)
    }

    /// reject the refresh clock because freshness reads do not consult it.
    fn now_ms(&self) -> i64 {
        panic!("unexpected bulletin refresh clock")
    }
}

struct Status(usize);

impl WsfPublicRouteStatusPort for Status {
    /// count only status samples selected by an actual cached route.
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
    appended: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
    removed: Vec<BufferedHeaderName>,
    set: Vec<BufferedHeaderName>,
    statuses: Vec<u16>,
    vary: Vec<String>,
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

    /// retain typed append-header ownership without formatting a header.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.appended.push(name);
        Ok(())
    }

    /// retain the existing Vary tokens without a physical response.
    fn vary(&mut self, tokens: &str) -> Result<(), Self::Error> {
        self.vary.push(tokens.to_owned());
        Ok(())
    }

    /// retain typed header removal without a physical response.
    fn remove(&mut self, name: BufferedHeaderName) -> Result<(), Self::Error> {
        self.removed.push(name);
        Ok(())
    }

    /// copy test-only representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// run actual ordinary ingress and policy admission without physical middleware effects.
fn admitted(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("cached WSF read body was not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("cached WSF read parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.84").unwrap(),
                now_ms: 1_000,
                partition_digest: [8, 4, 8, 4, 8, 4],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("normal admission sampled status"),
        )
        .unwrap()
}

/// exact four cached reads terminate through the existing typed output writer.
#[test]
fn admitted_cached_reads_execute_and_write_existing_responses() {
    let cache = WsfVesselModelCache::new();
    let vessels = cache.read_view();
    let mut status = Status(0);
    // cover only the four route variants owned by the synchronous cached WSF application
    for (target, expected_status) in [
        ("/api/vessels", 200),
        ("/api/vessels/snapshot", 200),
        ("/api/vessels/fixture", 404),
        ("/api/terminals/bulletins/freshness", 200),
    ] {
        let previous_status_calls = status.0;
        let mut sink = Sink::default();
        let remaining = execute_ordinary_sync_terminal(
            admitted("GET", target),
            OrdinaryRuntimeEnvironment::Production,
            &vessels,
            &Bulletins,
            &mut status,
            Freshness::default(),
            &mut sink,
        )
        .unwrap();
        assert!(remaining.is_none(), "cached owner did not consume {target}");
        assert_eq!(sink.statuses, [expected_status]);
        assert_eq!(sink.bodies.len(), 1);
        assert!(sink.bodies[0].is_some());
        assert!(sink.set.contains(&BufferedHeaderName::ContentType));
        assert!(sink.appended.contains(&BufferedHeaderName::RateLimit));
        assert!(status.0 > previous_status_calls);
    }
}

/// an unrelated admitted route retains its original dispatch and emits no output.
#[test]
fn unrelated_admitted_route_keeps_original_owner_without_output() {
    let cache = WsfVesselModelCache::new();
    let vessels = cache.read_view();
    let mut status = Status(0);
    let mut sink = Sink::default();
    let remaining = execute_ordinary_sync_terminal(
        admitted("GET", "/api/terminals"),
        OrdinaryRuntimeEnvironment::Production,
        &vessels,
        &Bulletins,
        &mut status,
        Freshness::default(),
        &mut sink,
    )
    .unwrap()
    .expect("unrelated route lost its original dispatch");
    let OrdinaryParsedDispatch::Admitted(request) = remaining else {
        panic!("unrelated admitted route changed dispatch ownership")
    };
    assert_eq!(request.ingress().request().target, "/api/terminals");
    assert_eq!(status.0, 0);
    assert!(sink.statuses.is_empty());
    assert!(sink.set.is_empty());
    assert!(sink.appended.is_empty());
    assert!(sink.bodies.is_empty());
}
