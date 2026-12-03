use super::*;
use crate::{
    contract::WsfStatus,
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
    jobs::wsf_vessel_model_cache::WsfVesselModelCache,
};
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

struct NoCodec;
impl BodyDecoder for NoCodec {
    /// These bodyless route fixtures never start a codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected codec")
    }
    /// These bodyless route fixtures never finalize a codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected codec finish")
    }
}
struct NoParser;
impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();
    /// Bodyless POST uses the actual parser fallthrough.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected parser")
    }
}
struct Status(usize);
impl WsfPublicRouteStatusPort for Status {
    /// Sample status once per completed response.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}
struct Bulletins;
impl BulletinFreshness for Bulletins {
    /// Use the actual fresh-marker route branch.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        Some(100.0)
    }
    /// Return a clock within the retained freshness window.
    fn now_ms(&self) -> i64 {
        101_000
    }
}
struct VesselWorker(usize);
impl super::super::vessel_refresh::LocalVesselRefreshEffects for VesselWorker {
    type Error = ();
    /// Settle a test-only detached update without provider work.
    fn update_vessel_status(&mut self) -> impl Future<Output = Result<(), ()>> {
        self.0 += 1;
        ready(Ok(()))
    }
}

/// Drive the actual selected POST through common parser, CORS and quota admission.
fn admitted(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec") },
    ) else {
        panic!("bodyless POST not admitted")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("parser fallthrough failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                now_ms: 1000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admission sampled status"),
        )
        .unwrap()
    else {
        panic!("normal POST not admitted")
    };
    request
}

/// Settle only fixture futures whose retained typed effects are ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("ready fixture remained pending"),
    }
}

/// A fresh bulletin marker returns the actual captured value without starting a worker.
#[test]
fn fresh_bulletin_retains_post_headers_and_body() {
    let mut status = Status(0);
    let WsfRefreshApplication::Ready(reply) = begin_wsf_refresh(
        admitted("/api/terminals/bulletins/refresh"),
        OrdinaryRuntimeEnvironment::Production,
        &VesselRefreshGate::default(),
        &BulletinRefreshGate::default(),
        &Bulletins,
        &mut status,
    ) else {
        panic!("fresh bulletin created work")
    };
    assert_eq!(status.0, 1);
    assert_eq!(reply.headers.allow_origin, Some("https://ferry.fyi"));
    assert!(
        reply
            .headers
            .rate
            .as_ref()
            .unwrap()
            .rate_limit
            .contains("upstream-refresh")
    );
    let plan = reply.plan(Freshness {
        if_none_match: Some("*"),
        ..Default::default()
    });
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.cache.cache_control, Some("no-store"));
    assert!(
        plan.buffered
            .body
            .unwrap()
            .windows(3)
            .any(|window| window == b"100")
    );
}

/// Two admitted refreshes share the actual detached task but independently finish their responses.
#[test]
fn overlapping_vessel_refreshes_share_one_task() {
    let vessel_gate = VesselRefreshGate::default();
    let bulletin_gate = BulletinRefreshGate::default();
    let mut status = Status(0);
    let WsfRefreshApplication::Start {
        task: WsfRefreshTask::Vessel(task),
        waiter: first,
    } = begin_wsf_refresh(
        admitted("/api/vessels/refresh"),
        OrdinaryRuntimeEnvironment::Production,
        &vessel_gate,
        &bulletin_gate,
        &Bulletins,
        &mut status,
    )
    else {
        panic!("first refresh did not start")
    };
    let WsfRefreshApplication::Join(second) = begin_wsf_refresh(
        admitted("/api/vessels/refresh"),
        OrdinaryRuntimeEnvironment::Production,
        &vessel_gate,
        &bulletin_gate,
        &Bulletins,
        &mut status,
    ) else {
        panic!("second refresh did not join")
    };
    assert_eq!(status.0, 0);
    let mut worker = VesselWorker(0);
    settle(task.run_local(&mut worker));
    assert_eq!(worker.0, 1);
    let cache = WsfVesselModelCache::new().read_view();
    let first = settle(first.finish(&cache, &Bulletins, &mut status))
        .unwrap_or_else(|_| panic!("first stopped"));
    let second = settle(second.finish(&cache, &Bulletins, &mut status))
        .unwrap_or_else(|_| panic!("second stopped"));
    assert_eq!(status.0, 2);
    assert_eq!(first.plan(Freshness::default()).buffered.status, 200);
    assert_eq!(
        first.plan(Freshness::default()).buffered.body,
        second.plan(Freshness::default()).buffered.body
    );
}

/// A stopped held worker transfers its admitted headers instead of fabricating a response.
#[test]
fn worker_stop_remains_nonwire() {
    let mut status = Status(0);
    let WsfRefreshApplication::Start { task, waiter } = begin_wsf_refresh(
        admitted("/api/vessels/refresh"),
        OrdinaryRuntimeEnvironment::Production,
        &VesselRefreshGate::default(),
        &BulletinRefreshGate::default(),
        &Bulletins,
        &mut status,
    ) else {
        panic!("refresh did not start")
    };
    drop(task);
    let cache = WsfVesselModelCache::new().read_view();
    let stopped = match settle(waiter.finish(&cache, &Bulletins, &mut status)) {
        Err(stopped) => stopped,
        Ok(_) => panic!("stopped worker fabricated response"),
    };
    assert_eq!(status.0, 0);
    assert!(stopped.headers.rate.is_some());
    assert_eq!(stopped.failure, WsfPublicRefreshWorkerStopped);
}

struct PublishedBulletins(std::cell::Cell<Option<f64>>);
impl BulletinFreshness for PublishedBulletins {
    /// Lend the actor-local currently published marker.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        self.0.get()
    }
    /// Start the fixture with a stale publication at the retained clock.
    fn now_ms(&self) -> i64 {
        100_000
    }
}
struct BulletinWorker<'a>(&'a PublishedBulletins);
impl super::super::bulletin_refresh::LocalBulletinRefreshEffects for BulletinWorker<'_> {
    type Error = ();
    /// Publish one inert new marker before completing the detached task.
    fn refresh_terminals(&mut self, force_bulletins: bool) -> impl Future<Output = Result<(), ()>> {
        assert!(force_bulletins);
        self.0.0.set(Some(100.0));
        ready(Ok(()))
    }
}

/// Stale bulletin POSTs use the actual forced task and the waiter reads its publication.
#[test]
fn stale_bulletin_refresh_observes_new_publication() {
    let bulletins = PublishedBulletins(std::cell::Cell::new(Some(1.0)));
    let mut status = Status(0);
    let WsfRefreshApplication::Start {
        task: WsfRefreshTask::Bulletin(task),
        waiter,
    } = begin_wsf_refresh(
        admitted("/api/terminals/bulletins/refresh"),
        OrdinaryRuntimeEnvironment::Production,
        &VesselRefreshGate::default(),
        &BulletinRefreshGate::default(),
        &bulletins,
        &mut status,
    )
    else {
        panic!("stale bulletin refresh did not start")
    };
    assert_eq!(status.0, 0);
    settle(task.run_local(&mut BulletinWorker(&bulletins)));
    let cache = WsfVesselModelCache::new().read_view();
    let reply = settle(waiter.finish(&cache, &bulletins, &mut status))
        .unwrap_or_else(|_| panic!("bulletin task stopped"));
    assert_eq!(status.0, 1);
    let plan = reply.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(
        plan.buffered
            .body
            .unwrap()
            .windows(3)
            .any(|window| window == b"100")
    );
}
