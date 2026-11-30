//! Verify sealed OTA and cache-only schedule POST dispatch with inert effects.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::{Schedule, WsfStatus, generated_backend_operations::BACKEND_HTTP_OPERATIONS},
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

const CHECKSUM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Construct one normal development ordinary API ingress head.
fn bound<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Resolve one request through the canonical registered operation index.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// Substitute stable inert values for every generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace every component while preserving all literal segments
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Build one ordered decoded JSON object.
fn object(fields: Vec<(&str, OtaManifestJson)>) -> OtaManifestJson {
    OtaManifestJson::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Build one decoded JSON string.
fn string(value: &str) -> OtaManifestJson {
    OtaManifestJson::String(value.to_owned())
}

/// Build one valid updater request decoded by the existing common JSON boundary.
fn ota_request(version: &str) -> OtaManifestJson {
    object(vec![
        ("app_id", string("fyi.ferry")),
        ("device_id", string("device-fixture")),
        ("is_emulator", OtaManifestJson::Boolean(false)),
        ("is_prod", OtaManifestJson::Boolean(true)),
        ("platform", string("android")),
        ("plugin_version", string("8.50.2")),
        ("version_build", string("200")),
        ("version_code", string("200")),
        ("version_name", string(version)),
        ("version_os", string("14")),
        ("defaultChannel", string("production")),
    ])
}

/// Map one exact registered identity to its retained route family.
fn expected_family(operation_id: &str) -> OtaScheduleOrdinaryRouteFamily {
    match operation_id {
        OTA_MANIFEST => OtaScheduleOrdinaryRouteFamily::OtaManifest,
        CURRENT_SCHEDULE_POST => OtaScheduleOrdinaryRouteFamily::CurrentSchedulePost,
        DATED_SCHEDULE_POST => OtaScheduleOrdinaryRouteFamily::DatedSchedulePost,
        _ => panic!("unexpected OTA or schedule operation {operation_id}"),
    }
}

/// Prove all three registered identities retain their exact method and outer policy.
#[test]
fn selects_every_registered_operation() {
    let operations = BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| is_ota_schedule_operation(operation.id))
        .collect::<Vec<_>>();
    assert_eq!(operations.len(), 3);
    // exercise only methods present in canonical generated metadata
    for operation in operations {
        assert_eq!(operation.methods, ["POST"]);
        let target = sample_path(operation.path);
        let ingress = bound("POST", &target);
        // only the OTA owner consumes the already-decoded body
        let input = if operation.id == OTA_MANIFEST {
            OtaScheduleOrdinaryDispatchInput::ota_manifest(OtaManifestJson::Null)
        } else {
            OtaScheduleOrdinaryDispatchInput::without_ota_body()
        };
        let OtaScheduleOrdinaryDispatch::Route(route) =
            dispatch_ota_schedule_ordinary(&resolve(&ingress), input)
        else {
            panic!("missing registered route for {}", operation.id);
        };
        assert_eq!(route.operation().id, operation.id);
        assert_eq!(route.operation().path, operation.path);
        assert_eq!(route.operation().surface, operation.surface);
        assert_eq!(route.family(), expected_family(operation.id));
        assert_eq!(route.method(), OtaScheduleOrdinaryMethod::Post);
        assert_eq!(route.body_profile(), BodyProfile::CommonJson);
        // preserve the OTA limiter exception and schedule anonymous-read limiter
        assert_eq!(
            route.limiter_policy().map(|policy| policy.identifier),
            (operation.id != OTA_MANIFEST).then_some("anonymous-read")
        );
    }
}

/// Retain the OTA body and all percent-decoded schedule path components exactly once.
#[test]
fn retains_decoded_body_and_schedule_parameters() {
    let body = object(vec![("marker", string("decoded"))]);
    let ingress = bound("POST", "/api/ota/manifest");
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::OtaManifest(route)) =
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::ota_manifest(body.clone()),
        )
    else {
        panic!("missing OTA manifest route");
    };
    assert_eq!(route.body(), &body);

    let ingress = bound(
        "POST",
        "/api/schedule/departing%2Ffixture/arriving%20fixture/date%2Bfixture",
    );
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::DatedSchedulePost(route)) =
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body(),
        )
    else {
        panic!("missing dated schedule POST route");
    };
    let input = route.input();
    assert_eq!(input.departing_id, "departing/fixture");
    assert_eq!(input.arriving_id, "arriving fixture");
    assert_eq!(input.date, "date+fixture");

    let ingress = bound(
        "POST",
        "/api/schedule/departing%2Ffixture/arriving%20fixture",
    );
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::CurrentSchedulePost(route)) =
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body(),
        )
    else {
        panic!("missing current schedule POST route");
    };
    assert_eq!(
        route.terminal_ids(),
        ("departing/fixture", "arriving fixture")
    );
}

/// Return missing and malformed decoded inputs to their installed owners.
#[test]
fn decoder_conditions_are_nonterminal_handoffs() {
    let ingress = bound("POST", "/api/ota/manifest");
    assert!(matches!(
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body()
        ),
        OtaScheduleOrdinaryDispatch::Handoff(OtaScheduleOrdinaryDispatchHandoff::BodyDecoder(
            OtaScheduleBodyProfile::OtaManifestJson
        ))
    ));

    let ingress = bound("POST", "/api/schedule/departing%ZZ/arriving");
    assert!(matches!(
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body()
        ),
        OtaScheduleOrdinaryDispatch::Handoff(OtaScheduleOrdinaryDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

/// Keep unrelated registered, public, preflight, and unmatched outcomes outside this owner.
#[test]
fn unrelated_and_outer_outcomes_are_nonterminal() {
    let ingress = bound("POST", "/api/vessels/refresh");
    assert!(matches!(
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body()
        ),
        OtaScheduleOrdinaryDispatch::Handoff(
            OtaScheduleOrdinaryDispatchHandoff::NotOtaScheduleOperation
        )
    ));

    let ingress = bound("GET", "/api/schedule/7/3");
    assert!(matches!(
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body()
        ),
        OtaScheduleOrdinaryDispatch::Handoff(
            OtaScheduleOrdinaryDispatchHandoff::NotOtaScheduleOperation
        )
    ));

    // preserve preflight and unmatched ownership as ordinary middleware handoffs
    for (method, target) in [
        ("OPTIONS", "/api/ota/manifest"),
        ("GET", "/api/not-registered"),
    ] {
        let ingress = bound(method, target);
        assert!(matches!(
            dispatch_ota_schedule_ordinary(
                &resolve(&ingress),
                OtaScheduleOrdinaryDispatchInput::without_ota_body()
            ),
            OtaScheduleOrdinaryDispatch::Handoff(
                OtaScheduleOrdinaryDispatchHandoff::OrdinaryMiddleware
            )
        ));
    }
}

/// Inert OTA effect owner recording only the retained release-index read.
struct OtaEffects {
    loads: std::cell::Cell<usize>,
}

impl OtaManifestEffects for OtaEffects {
    type Error = ();

    /// The request fixture carries its explicit channel.
    fn configured_default_channel(&self) -> Option<super::super::ota_manifest::OtaChannel> {
        None
    }

    /// Return one inert release index without network or storage access.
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

    /// Accept only the inert immutable fixture URL.
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        value == "https://updates.example.invalid/ferry-2.0.0.zip"
    }
}

/// Cache-only schedule port that rejects every ungranted active-read capability.
#[derive(Default)]
struct MissingSchedulePort {
    keys: Vec<String>,
    status_calls: usize,
}

impl PublicScheduleCachePort for MissingSchedulePort {
    type LiveHandle = ();
    type LiveSnapshot = Schedule;

    /// Record the exact generated cache key and return a source cache miss.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.keys.push(key.to_owned());
        None
    }

    /// Reject projection because a cache miss must terminate before this call.
    fn project_live_schedule(&mut self, _original: &Self::LiveHandle) -> Self::LiveSnapshot {
        panic!("cache-only miss must not project a schedule")
    }

    /// Reject clock access because a cache miss has no successful timestamp.
    fn now_milliseconds(&mut self) -> f64 {
        panic!("cache-only miss must not sample the clock")
    }
}

impl PublicScheduleRouteStatusPort for MissingSchedulePort {
    /// Return one inert ready status only at final response encoding.
    fn wsf_status(&mut self) -> WsfStatus {
        self.status_calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// Settle only inert futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert route future must settle"),
    }
}

/// Execute OTA and both schedule POSTs through their actual retained wire owners.
#[test]
fn executes_actual_retained_route_owners() {
    let ingress = bound("POST", "/api/ota/manifest");
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::OtaManifest(route)) =
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::ota_manifest(ota_request("1.0.0")),
        )
    else {
        panic!("missing OTA route");
    };
    let effects = OtaEffects {
        loads: std::cell::Cell::new(0),
    };
    let response = settle(route.execute(&effects)).expect("OTA wire response");
    assert_eq!(effects.loads.get(), 1);
    assert_eq!(response.status, 200);
    assert!(
        std::str::from_utf8(response.representation())
            .expect("OTA utf8")
            .contains("\"version\":\"2.0.0\"")
    );

    let service = PublicScheduleService::default();
    let ingress = bound("POST", "/api/schedule/7/3");
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::CurrentSchedulePost(route)) =
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body(),
        )
    else {
        panic!("missing current schedule route");
    };
    let date = CurrentServiceDate::new("2026-11-25").expect("valid current date");
    let mut current = MissingSchedulePort::default();
    let response = route
        .execute(&service, date, &mut current)
        .expect("current schedule wire response");
    assert_eq!(current.keys, ["7-3-2026-11-25"]);
    assert_eq!(current.status_calls, 1);
    assert_eq!(response.metadata.status, 404);

    let ingress = bound("POST", "/api/schedule/7/3/2026-W48-3");
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::DatedSchedulePost(route)) =
        dispatch_ota_schedule_ordinary(
            &resolve(&ingress),
            OtaScheduleOrdinaryDispatchInput::without_ota_body(),
        )
    else {
        panic!("missing dated schedule route");
    };
    let mut dated = MissingSchedulePort::default();
    let response = route
        .execute(&service, &mut dated)
        .expect("dated schedule wire response");
    assert_eq!(dated.keys, ["7-3-2026-W48-3"]);
    assert_eq!(dated.status_calls, 1);
    assert_eq!(response.metadata.status, 404);
}
