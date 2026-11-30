//! Verify that the top-level route selection controls which requests can start readiness.

use super::{
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    freshness::Freshness,
    ingress_dispatch::{IngressBody, IngressMount, IngressRequest, TransportPath},
    ingress_probe_handoff::{IngressProbeHandoff, dispatch_probe},
    probes::ProbeRoute,
    scheduler_ownership::{AdmissionError, OwnerEpoch, SchedulerOwnership, SchedulerState},
};
use std::{
    future::Future,
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

const READY_TAG: &str = "\"5-dcBTNzDK8feFYcCIP7h7yNmO8Es\"";

/// Use explicit transport metadata without a listener or forwarded credentials.
fn request<'a>(method: &'a str, target: &'a str) -> IngressRequest<'a> {
    IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    }
}

/// Keep readiness state advancement separate from request polling.
fn poll<T>(future: Pin<&mut impl Future<Output = T>>) -> Poll<T> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

/// Health and automatic OPTIONS bypass HTTPS but never request database readiness.
#[test]
fn health_and_options_do_not_claim_the_first_readiness_effect() {
    let readiness = ReadinessCoordinator::new();
    readiness.mark_initialized();
    let now = Instant::now();
    // both early probe kinds remain immediate on a direct insecure transport
    for (method, path, probe, body) in [
        (
            "GET",
            "/HEALTHZ/?fixture=web",
            ProbeRoute::Health,
            b"ok".as_slice(),
        ),
        (
            "OPTIONS",
            "/READYZ/",
            ProbeRoute::Options,
            b"GET, HEAD".as_slice(),
        ),
    ] {
        let IngressProbeHandoff::Respond(result) =
            dispatch_probe(request(method, path), Freshness::default(), &readiness, now)
        else {
            panic!("immediate probe must not join the database flight");
        };
        assert_eq!(result.ingress.transport_path, TransportPath::ProbeFirst);
        assert_eq!(result.ingress.mount, IngressMount::Probe(probe));
        assert_eq!(result.ingress.body, IngressBody::None);
        assert_eq!(result.response.status, 200);
        assert_eq!(result.response.body, body);
    }
    let IngressProbeHandoff::NonProbe(post) = dispatch_probe(
        request("POST", "/readyz"),
        Freshness::default(),
        &readiness,
        now,
    ) else {
        panic!("non-probe method continues through HTTPS");
    };
    assert!(matches!(
        post.mount,
        IngressMount::HttpsRedirect { status: 301, .. }
    ));
    assert!(matches!(
        dispatch_probe(
            request("GET", "/readyz"),
            Freshness::default(),
            &readiness,
            now
        ),
        IngressProbeHandoff::Await {
            initiate: Some(_),
            ..
        }
    ));
}

/// A conditional response waits for the actual shared query outcome before 304.
#[test]
fn head_and_conditional_get_share_one_read_before_sending_headers() {
    let readiness = ReadinessCoordinator::new();
    readiness.mark_initialized();
    let now = Instant::now();
    let IngressProbeHandoff::Await {
        initiate: Some(probe),
        pending: head,
    } = dispatch_probe(
        request("HEAD", "/readyz"),
        Freshness::default(),
        &readiness,
        now,
    )
    else {
        panic!("first HEAD owns the exact read ticket");
    };
    let IngressProbeHandoff::Await {
        initiate: None,
        pending: conditional,
    } = dispatch_probe(
        request("GET", "/READYZ/?fixture=web"),
        Freshness {
            if_none_match: Some(READY_TAG),
            ..Default::default()
        },
        &readiness,
        now,
    )
    else {
        panic!("conditional GET must join instead of guessing 304");
    };
    let mut head = pin!(head.response());
    let mut conditional = pin!(conditional.response());
    assert!(poll(head.as_mut()).is_pending());
    assert!(poll(conditional.as_mut()).is_pending());
    assert!(readiness.finish_probe(&probe, true, now));
    let Poll::Ready(head) = poll(head.as_mut()) else {
        panic!("query settlement releases HEAD");
    };
    let Poll::Ready(conditional) = poll(conditional.as_mut()) else {
        panic!("query settlement releases conditional GET");
    };
    assert_eq!(head.response.status, 200);
    assert_eq!(head.response.content_length, Some(5));
    assert_eq!(head.response.etag, Some(READY_TAG));
    assert!(head.response.body.is_empty());
    assert_eq!(conditional.response.status, 304);
    assert_eq!(conditional.response.etag, Some(READY_TAG));
    assert_eq!(conditional.response.content_length, None);
    assert!(conditional.response.body.is_empty());
}

/// Scheduler loss closes scheduled work without affecting successful web probes.
#[test]
fn lost_scheduler_does_not_gate_web_ready_and_expired_read_does_not_return_304() {
    let readiness = ReadinessCoordinator::new();
    readiness.mark_initialized();
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    let epoch = OwnerEpoch::new(11);
    scheduler.activate(epoch).unwrap();
    scheduler.lose_owner(epoch).unwrap();
    assert_eq!(
        scheduler.admit(),
        Err(AdmissionError::Closed(SchedulerState::SchedulerLost))
    );
    let now = Instant::now();
    let freshness = Freshness {
        if_none_match: Some("*"),
        ..Default::default()
    };
    let IngressProbeHandoff::Await {
        initiate: Some(probe),
        pending,
    } = dispatch_probe(request("GET", "/readyz"), freshness, &readiness, now)
    else {
        panic!("lost scheduler cannot stop web from starting readiness");
    };
    let mut response = pin!(pending.response());
    assert!(poll(response.as_mut()).is_pending());
    assert!(readiness.expire_probe(&probe, probe.deadline()));
    let Poll::Ready(result) = poll(response.as_mut()) else {
        panic!("expiration must finish suspended HTTP");
    };
    assert_eq!(result.response.status, 503);
    assert_eq!(result.response.retry_after, Some("5"));
    assert_eq!(result.response.body, b"not ready");
    let after_cache = probe.deadline() + Duration::from_secs(5);
    let IngressProbeHandoff::Await {
        initiate: Some(second),
        pending,
    } = dispatch_probe(
        request("GET", "/readyz"),
        Freshness::default(),
        &readiness,
        after_cache,
    )
    else {
        panic!("web may retry without scheduler ownership");
    };
    let mut response = pin!(pending.response());
    assert!(readiness.finish_probe(&second, true, after_cache));
    let Poll::Ready(recovered) = poll(response.as_mut()) else {
        panic!("completed web probe must release HTTP independently");
    };
    assert_eq!(recovered.response.status, 200);
    assert_eq!(recovered.response.body, b"ready");
    assert_eq!(scheduler.state(), SchedulerState::SchedulerLost);
}
