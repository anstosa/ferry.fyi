use super::*;
use crate::http::{
    buffered_response_writer::tests::{Event, Sink},
    cache::CachePolicy,
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ingress_https_redirect::plan_early_https_redirect,
    ingress_probe_handoff::{IngressProbeHandoff, dispatch_probe},
    static_index_redirect::plan_index_redirect,
};
use std::time::Instant;

/// select an ordinary production request without performing any transport.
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

/// preserve the selected redirect status, location and exact representation.
#[test]
fn early_redirect_writes_selected_representation() {
    let ingress = dispatch_bound(request("GET", "/schedules"));
    let response = plan_early_https_redirect(&ingress, None).unwrap();
    let mut sink = Sink::default();
    response.write(&mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(301)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::Location, response.location.clone()))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(response.body)));
}

/// retain the original index representation length for HEAD without sending bytes.
#[test]
fn index_redirect_head_retains_length() {
    let response = plan_index_redirect("HEAD", "/index.html", Some("text/html")).unwrap();
    let mut sink = Sink::default();
    response.write(None, &mut sink).unwrap();
    assert!(
        sink.events
            .contains(&Event::Set(Name::Location, "/".into()))
    );
    assert!(sink.events.contains(&Event::Set(
        Name::ContentLength,
        response.content_length.to_string()
    )));
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
}

/// deliver an immediate health response without involving database readiness.
#[test]
fn health_probe_writes_exact_selected_body() {
    let readiness = ReadinessCoordinator::new();
    let IngressProbeHandoff::Respond(response) = dispatch_probe(
        request("GET", "/healthz"),
        Freshness::default(),
        &readiness,
        Instant::now(),
    ) else {
        panic!("expected immediate health response");
    };
    let mut sink = Sink::default();
    response.write(&mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert_eq!(sink.events.last(), Some(&Event::End(Some(b"ok".to_vec()))));
}

/// carry finalized browser metadata and body without rebuilding the renderer output.
#[test]
fn browser_response_retains_finalized_representation() {
    let response = BrowserSsrResponse {
        status: 200,
        headers: crate::http::browser_ssr_response::BrowserSsrHeaders {
            cache: CachePolicy::Live.headers(),
            vary: "Host",
            robots: None,
            retry_after_seconds: None,
        },
        content_type: Some("text/html; charset=utf-8"),
        content_length: Some(14),
        etag: Some("\"fixture\""),
        location: None,
        body: Some(Cow::Borrowed(b"<html>x</html>")),
    };
    let mut sink = Sink::default();
    response
        .write(&StaticPolicyQuota::default(), None, &mut sink)
        .unwrap();
    assert!(
        sink.events
            .contains(&Event::Set(Name::Etag, "\"fixture\"".into()))
    );
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(b"<html>x</html>".to_vec())))
    );
}
