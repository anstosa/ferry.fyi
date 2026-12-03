use super::*;
use crate::{
    http::{
        early_policy::PeerTransport,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
    },
    jobs::wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
};

use super::super::{
    development_alert_route::{DevelopmentAlertDispatch, dispatch_development_alert},
    ordinary_api_dispatch::{OrdinaryRuntimeEnvironment, resolve_ordinary_api},
};

#[derive(Default)]
struct Authority {
    slug_calls: usize,
}

impl WsfBulletinNormalizationAuthority for Authority {
    type HtmlError = &'static str;
    type ParsedUrl = ();

    /// Keep the declared text path inert.
    fn html_to_text(&mut self, _html: &str) -> Result<String, Self::HtmlError> {
        panic!("provided body text must bypass conversion")
    }

    /// Reject aliases because fixture titles have no route prefix.
    fn terminal_abbreviation(&mut self, _alias: &str) -> Option<String> {
        None
    }

    /// Observe constructor normalization without exposing static data.
    fn static_terminal_slug(&mut self, _terminal_id: &str) -> Option<String> {
        self.slug_calls += 1;
        None
    }

    /// Keep URL parsing unreachable for fixtures without a URL.
    fn parse_whatwg_url(&mut self, _url: &str, _base: &str) -> Option<Self::ParsedUrl> {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep parsed hostname access unreachable.
    fn whatwg_hostname(&self, _parsed: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep parsed pathname access unreachable.
    fn whatwg_pathname(&self, _parsed: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep parsed query access unreachable.
    fn whatwg_search(&self, _parsed: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep parsed fragment access unreachable.
    fn whatwg_hash(&self, _parsed: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep parsed mutation unreachable.
    fn set_whatwg_pathname(&mut self, _parsed: &mut Self::ParsedUrl, _pathname: &str) {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep parsed serialization unreachable.
    fn whatwg_href(&self, _parsed: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// Keep host-profile lookup unreachable.
    fn is_ferry_fyi_public_host(&mut self, _hostname: &str) -> bool {
        panic!("URL parsing must remain unreachable")
    }
}

/// Resolve the exact development POST registration through sealed ingress.
fn route() -> DevelopmentAlertRoute {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target: "/api/debug/alert",
        authority: Some("ferry.fyi"),
        hostname: None,
    });
    let resolution = resolve_ordinary_api(&ingress, OrdinaryRuntimeEnvironment::Development);
    let DevelopmentAlertDispatch::Route(route) = dispatch_development_alert(&resolution) else {
        panic!("development alert must dispatch")
    };
    route
}

/// Construct one source-contract Bulletin input without external effects.
fn input(body_html: &str, body_text: &str) -> WsfBulletinInput {
    WsfBulletinInput {
        body_html: body_html.to_owned(),
        body_text: Some(body_text.to_owned()),
        date: 1_000.0,
        terminal_id: "14".to_owned(),
        title: "Fixture bulletin".to_owned(),
        url: None,
    }
}

/// Emit one stable response observation for the actual TypeScript wire oracle.
fn trace(label: &str, response: &DevelopmentAlertWireResponse) {
    println!(
        "TRACE [\"{label}\",{},\"{}\",\"{}\",\"{}\",\"{}\",{}]",
        response.status,
        response.content_type,
        response.cache_control,
        response.cdn_cache_control,
        response.surrogate_control,
        std::str::from_utf8(response.representation()).expect("JSON is UTF-8")
    );
}

/// Return the fixed final status sampled by the ordinary wrapper fixture.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

#[test]
fn wraps_created_bulletin_and_preserves_buffered_post_metadata() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::default();
    let response = match serve_development_alert_route(
        route(),
        &input("<p>Original</p>", "Original"),
        &mut cache,
        &mut authority,
        status,
    ) {
        Ok(response) => response,
        Err(_) => panic!("fixture route must encode"),
    };
    assert!(response.creation_notification.is_some());
    assert_eq!(response.x_robots_tag, None);
    let plan = response.plan_post(Freshness {
        if_none_match: Some("*"),
        ..Freshness::default()
    });
    assert_eq!(plan.status, 200);
    assert_eq!(plan.body, Some(response.representation()));
    assert!(plan.etag.is_some());
    assert_eq!(
        plan.content_length,
        crate::http::buffered_response::ContentLengthPlan::Set(response.representation().len())
    );
    trace("development-alert-wire-create", &response);
}

#[test]
fn wraps_cached_bulletin_without_repeating_constructor_custody() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::default();
    let first = serve_development_alert_route(
        route(),
        &input("<p>Original</p>", "Original"),
        &mut cache,
        &mut authority,
        status,
    );
    let Ok(first) = first else {
        panic!("fixture route must encode")
    };
    assert!(first.creation_notification.is_some());
    let second = serve_development_alert_route(
        route(),
        &input("<p>Replacement</p>", "Replacement"),
        &mut cache,
        &mut authority,
        status,
    );
    let Ok(second) = second else {
        panic!("cached route must encode")
    };
    assert!(second.creation_notification.is_none());
    assert_eq!(authority.slug_calls, 1);
    trace("development-alert-wire-existing", &second);
}
