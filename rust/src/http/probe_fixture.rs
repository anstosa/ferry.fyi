//! Private socket-pair fixture only: no request parser, service listener or DB.

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

pub mod api_policy;
pub mod body_policy;
pub mod buffered_response;
pub mod cache;
mod coordinated_readiness;
pub mod early_policy;
pub mod freshness;
pub mod ingress_dispatch;
mod ingress_probe_handoff;
mod ingress_probe_handoff_tests;
pub mod probe_conditional;
mod probes;
mod readiness;
#[path = "../jobs/ownership.rs"]
pub mod scheduler_ownership;

use coordinated_readiness::{ReadinessCoordinator, ReadinessRequest};
use readiness::{ReadinessPoll, WebReadiness};
use std::future::Future;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

// exchange exactly one preselected synthetic request on a private socket pair
fn round_trip(method: &str, path: &str, ready: bool) -> Vec<u8> {
    round_trip_with(method, path, || ready)
}

// exercise a supplied readiness check after receiving the request bytes
fn round_trip_with(method: &str, path: &str, check_ready: impl FnOnce() -> bool + Send) -> Vec<u8> {
    let frame_bytes = format!("{method} {path} HTTP/1.1\r\nHost: fixture.invalid\r\n\r\n");
    let request = frame_bytes.as_bytes();
    let (mut client, mut stream) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    client
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();

    thread::scope(|scope| {
        // dispatch fixed fixture metadata only after the exact bytes arrived
        let server = scope.spawn(move || {
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut frame = vec![0; request.len()];
            stream.read_exact(&mut frame).unwrap();
            assert_eq!(frame, request);
            let pathname = path.split_once('?').map_or(path, |(path, _)| path);
            // only the readiness route invokes the supplied database check
            let ready = probes::recognize_probe(method, pathname)
                == Some(probes::ProbeRoute::Ready)
                && check_ready();
            let response = probes::handle_probe(method, path, ready).unwrap();
            // write only the two status lines used by this fixture
            let reason = match response.status {
                200 => "OK",
                503 => "Service Unavailable",
                _ => panic!("unexpected probe status"),
            };
            write!(
                stream,
                "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\n",
                response.status, response.content_type
            )
            .unwrap();
            // ordinary probe handlers set cache headers, automatic options does not
            if let Some(value) = response.cache_control {
                write!(stream, "Cache-Control: {value}\r\n").unwrap();
            }
            write!(stream, "Content-Length: {}\r\n", response.content_length).unwrap();
            // emit only the actual handler or router response headers
            for (name, value) in [
                ("ETag", response.etag),
                ("Allow", response.allow),
                ("X-Content-Type-Options", response.content_type_options),
            ] {
                if let Some(value) = value {
                    write!(stream, "{name}: {value}\r\n").unwrap();
                }
            }
            stream.write_all(b"Connection: close\r\n").unwrap();
            // include retry advice only on unavailable readiness
            if let Some(value) = response.retry_after {
                write!(stream, "Retry-After: {value}\r\n").unwrap();
            }
            stream.write_all(b"\r\n").unwrap();
            stream.write_all(response.body).unwrap();
        });
        client.write_all(request).unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut response = Vec::new();
        (&mut client).take(1024).read_to_end(&mut response).unwrap();
        server.join().unwrap();
        response
    })
}

// prove the handler outputs on a real private transport across lifecycle states
#[test]
fn serves_health_and_readiness_over_private_socket_pair() {
    let unavailable = b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: 9\r\nETag: \"9-lwJY32wfPxstoe0hXIhqNeTxIQE\"\r\nConnection: close\r\nRetry-After: 5\r\n\r\nnot ready";
    let healthy = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: 2\r\nETag: \"2-eoX0dku9ba8cNUXvu/DyeabcC+s\"\r\nConnection: close\r\n\r\nok";
    let mut readiness = WebReadiness::new();
    let now = Instant::now();
    assert_eq!(readiness.poll(now), ReadinessPoll::Ready(false));
    assert_eq!(round_trip("GET", "/healthz", false), healthy);
    assert_eq!(round_trip("GET", "/HEALTHZ/", false), healthy);
    assert_eq!(round_trip("GET", "/readyz", false), unavailable);
    readiness.mark_initialized();
    let ReadinessPoll::StartProbe(probe) = readiness.poll(now) else {
        panic!("expected an initiated probe");
    };
    assert!(readiness.finish_probe(probe.id, true, now));
    let ReadinessPoll::Ready(is_ready) = readiness.poll(now) else {
        panic!("expected a cached readiness response");
    };
    assert_eq!(round_trip("HEAD", "/readyz", is_ready), b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: 5\r\nETag: \"5-dcBTNzDK8feFYcCIP7h7yNmO8Es\"\r\nConnection: close\r\n\r\n");
    assert!(probes::handle_probe("GET", "/other", is_ready).is_none());
    assert!(probes::handle_probe("POST", "/readyz", is_ready).is_none());
    readiness.mark_draining();
    let ReadinessPoll::Ready(is_ready) = readiness.poll(now) else {
        panic!("expected no probe after drain");
    };
    assert_eq!(round_trip("GET", "/readyz", is_ready), unavailable);
    assert_eq!(
        round_trip("GET", "/readyz?probe=web", is_ready),
        unavailable
    );
}

// prove the first request wakes even when its injected database check never returns
#[test]
fn readiness_timeout_wakes_the_initiating_request() {
    let response = round_trip_with("GET", "/readyz", || {
        let readiness = ReadinessCoordinator::new();
        readiness.mark_initialized();
        let ReadinessRequest::Initiate { effect, wait } = readiness.request(Instant::now()) else {
            panic!("expected initial probe");
        };
        let mut wait = std::pin::pin!(wait);
        let mut context = Context::from_waker(Waker::noop());
        assert!(wait.as_mut().poll(&mut context).is_pending());
        let (_held_sender, receiver) = mpsc::channel::<bool>();
        assert_eq!(
            receiver.recv_timeout(effect.deadline().saturating_duration_since(Instant::now())),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        assert!(readiness.expire_probe(&effect, Instant::now()));
        match wait.as_mut().poll(&mut context) {
            Poll::Ready(ready) => ready,
            Poll::Pending => panic!("readiness did not settle on the owned deadline"),
        }
    });
    assert!(response.starts_with(b"HTTP/1.1 503 Service Unavailable\r\n"));
    assert!(response.ends_with(b"\r\n\r\nnot ready"));
}

// the implicit router response advertises methods without invoking readiness
#[test]
fn automatic_probe_options_matches_the_router_response() {
    let expected = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 9\r\nAllow: GET, HEAD\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\nGET, HEAD";
    assert_eq!(round_trip("OPTIONS", "/healthz", false), expected);
    assert_eq!(
        round_trip_with("OPTIONS", "/READYZ/?mode=fixture", || panic!(
            "unexpected readiness check"
        )),
        expected
    );
}
