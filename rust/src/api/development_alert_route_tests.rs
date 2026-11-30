use super::*;
use crate::{
    contract::generated_backend_operations::BackendRuntimeEnvironment,
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

#[derive(Default)]
struct Authority {
    html_calls: usize,
    slug_calls: usize,
}

impl WsfBulletinNormalizationAuthority for Authority {
    type HtmlError = &'static str;
    type ParsedUrl = ();

    /// Keep the declared fixture text path inert.
    fn html_to_text(&mut self, _html: &str) -> Result<String, Self::HtmlError> {
        self.html_calls += 1;
        Ok("converted".to_owned())
    }

    /// Reject aliases because fixture titles have no route prefix.
    fn terminal_abbreviation(&mut self, _alias: &str) -> Option<String> {
        None
    }

    /// Observe constructor normalization without exposing a static manifest.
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

/// Bind one ordinary request using the same native ingress owner as the application.
fn bound<'request>(
    method: &'request str,
    target: &'request str,
    production: bool,
) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Resolve one request through the sealed ordinary operation index.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
    environment: BackendRuntimeEnvironment,
) -> OrdinaryApiResolution<'head, 'request> {
    let environment = match environment {
        BackendRuntimeEnvironment::Production => {
            super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Production
        }
        BackendRuntimeEnvironment::Development => {
            super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development
        }
        BackendRuntimeEnvironment::Test => {
            super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Test
        }
        BackendRuntimeEnvironment::All => {
            super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Other
        }
    };
    super::super::ordinary_api_dispatch::resolve_ordinary_api(ingress, environment)
}

/// Construct one source-contract Bulletin input with no physical effects.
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

/// Encode the stable source-observation fields used by the actual Node oracle.
fn trace(label: &str, bulletin: &WsfSerializedBulletin, keys: &[String]) {
    println!(
        "TRACE [\"{label}\",[\"{}\",\"{}\",{},\"{}\",\"{}\",\"{}\",\"{}\",null,[\"{}\"]]]",
        bulletin.body_html,
        bulletin.body_text,
        bulletin.date,
        bulletin.level.as_str(),
        bulletin.route_prefix,
        bulletin.terminal_id,
        bulletin.title,
        keys.join("\",\"")
    );
}

#[test]
fn dispatches_only_the_exact_development_registration() {
    let ingress = bound("POST", "/api/debug/alert", false);
    let resolution = resolve(&ingress, BackendRuntimeEnvironment::Development);
    let DevelopmentAlertDispatch::Route(route) = dispatch_development_alert(&resolution) else {
        panic!("development alert must dispatch")
    };
    assert_eq!(route.operation().id, DEVELOPMENT_ALERT_OPERATION);
    assert_eq!(route.operation().surface, "api-debug");
}

#[test]
fn rejects_production_and_neighboring_debug_operations() {
    let production = bound("POST", "/api/debug/alert", true);
    let production_resolution = resolve(&production, BackendRuntimeEnvironment::Production);
    assert!(matches!(
        dispatch_development_alert(&production_resolution),
        DevelopmentAlertDispatch::Handoff(DevelopmentAlertDispatchHandoff::OrdinaryMiddleware)
    ));

    let camera = bound(
        "GET",
        "/api/debug/camera-detection/camera-benchmark.json",
        false,
    );
    let camera_resolution = resolve(&camera, BackendRuntimeEnvironment::Development);
    assert!(matches!(
        dispatch_development_alert(&camera_resolution),
        DevelopmentAlertDispatch::Handoff(DevelopmentAlertDispatchHandoff::NotDevelopmentAlert)
    ));
}

#[test]
fn creates_once_and_retains_notification_custody_without_executing_it() {
    let ingress = bound("POST", "/api/debug/alert", false);
    let resolution = resolve(&ingress, BackendRuntimeEnvironment::Development);
    let DevelopmentAlertDispatch::Route(route) = dispatch_development_alert(&resolution) else {
        panic!("development alert must dispatch")
    };
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::default();
    let result = route
        .execute(
            &input("<p>Original</p>", "Original"),
            &mut cache,
            &mut authority,
        )
        .expect("fixture bulletin creates");
    assert!(result.creation_notification.is_some());
    assert_eq!(authority.html_calls, 0);
    assert_eq!(authority.slug_calls, 1);
    let keys = cache
        .ordered_handles()
        .iter()
        .map(|bulletin| bulletin.snapshot().id)
        .collect::<Vec<_>>();
    assert_eq!(keys, ["14-1000-Fixture bulletin"]);
    trace("development-alert-create", &result.serialized, &keys);
}

#[test]
fn cache_hit_ignores_replacement_data_like_get_or_create() {
    let ingress = bound("POST", "/api/debug/alert", false);
    let resolution = resolve(&ingress, BackendRuntimeEnvironment::Development);
    let DevelopmentAlertDispatch::Route(first_route) = dispatch_development_alert(&resolution)
    else {
        panic!("development alert must dispatch")
    };
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::default();
    let created = first_route
        .execute(
            &input("<p>Original</p>", "Original"),
            &mut cache,
            &mut authority,
        )
        .expect("fixture bulletin creates");
    assert!(created.creation_notification.is_some());

    let DevelopmentAlertDispatch::Route(second_route) = dispatch_development_alert(&resolution)
    else {
        panic!("development alert must redispatch")
    };
    let existing = second_route
        .execute(
            &input("<p>Replacement</p>", "Replacement"),
            &mut cache,
            &mut authority,
        )
        .expect("fixture bulletin remains cached");
    assert!(existing.creation_notification.is_none());
    assert_eq!(existing.serialized.body_html, "<p>Original</p>");
    assert_eq!(existing.serialized.body_text, "Original");
    assert_eq!(authority.slug_calls, 1);
    let keys = cache
        .ordered_handles()
        .iter()
        .map(|bulletin| bulletin.snapshot().id)
        .collect::<Vec<_>>();
    trace("development-alert-existing", &existing.serialized, &keys);
}
