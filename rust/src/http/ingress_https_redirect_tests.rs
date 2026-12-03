use super::*;
use crate::http::{
    cache::CachePolicy,
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
};

/// Select the normal production request before running the redirect sender.
fn request<'a>(method: &'a str, target: &'a str, secure: bool) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: secure },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Preserve the API cache middleware and exact default text response.
#[test]
fn live_api_redirect_retains_original_policy() {
    let ingress = request("GET", "/api/terminals", false);
    let reply = plan_early_https_redirect(&ingress, None).unwrap();
    let expected = b"Moved Permanently. Redirecting to https://ferry.fyi/api/terminals";
    assert_eq!(reply.status, 301);
    assert_eq!(reply.location, "https://ferry.fyi/api/terminals");
    assert_eq!(reply.cache, CachePolicy::Live.headers());
    assert_eq!(reply.strict_transport_security, None);
    assert_eq!(reply.vary, "Accept");
    assert_eq!(reply.content_type, Some("text/plain; charset=utf-8"));
    assert_eq!(reply.content_length, expected.len());
    assert_eq!(reply.body.as_deref(), Some(expected.as_slice()));
}

/// Preserve query spelling and HTML representation under the same negotiation owner.
#[test]
fn html_redirect_uses_selected_location() {
    let ingress = request("GET", "/schedules?route=sea&day=today", false);
    let reply = plan_early_https_redirect(&ingress, Some("text/html")).unwrap();
    let expected = b"<!DOCTYPE html><head><title>Moved Permanently</title></head><body><p>Moved Permanently. Redirecting to https://ferry.fyi/schedules?route=sea&amp;day=today</p></body>";
    assert_eq!(
        reply.location,
        "https://ferry.fyi/schedules?route=sea&day=today"
    );
    assert_eq!(reply.cache, CachePolicy::RouteOwned.headers());
    assert_eq!(reply.content_type, Some("text/html; charset=utf-8"));
    assert_eq!(reply.content_length, expected.len());
    assert_eq!(reply.body.as_deref(), Some(expected.as_slice()));
}

/// HEAD retains representation length while never sending its bytes.
#[test]
fn head_redirect_preserves_get_length() {
    let get = request("GET", "/", false);
    let head = request("HEAD", "/", false);
    let get = plan_early_https_redirect(&get, Some("text/html")).unwrap();
    let head = plan_early_https_redirect(&head, Some("text/html")).unwrap();
    assert_eq!(head.content_type, get.content_type);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.body, None);
}

/// An unsupported response media type retains the redirect with an empty body.
#[test]
fn nonmatching_accept_still_redirects() {
    let ingress = request("POST", "/api/terminals", false);
    let reply = plan_early_https_redirect(&ingress, Some("application/json")).unwrap();
    assert_eq!(reply.status, 301);
    assert_eq!(reply.content_type, None);
    assert_eq!(reply.content_length, 0);
    assert_eq!(reply.body, Some(Vec::new()));
}

/// Probes and secure traffic do not enter the global redirect sender.
#[test]
fn other_mounts_do_not_render_global_redirect() {
    assert!(plan_early_https_redirect(&request("GET", "/healthz", false), None).is_none());
    assert!(plan_early_https_redirect(&request("GET", "/", true), None).is_none());
}
