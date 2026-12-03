//! Exercise real Rust route admission and HTTP marker selection in one isolated path.

#![forbid(unsafe_code)]

#[path = "../ssr/admission.rs"]
pub mod admission;
pub mod browser_document_runtime;
pub mod browser_navigation;
pub mod browser_navigation_wait;
pub mod browser_ssr_admission;
pub mod browser_ssr_response;
pub mod buffered_response;
pub mod cache;
#[path = "../ssr/canonical_resolver.rs"]
pub mod canonical_resolver;
#[path = "../contract/source_graph.rs"]
pub mod contract;
#[path = "../ssr/document_admission.rs"]
pub mod document_admission;
#[path = "../ssr/document_cache.rs"]
pub mod document_cache;
#[path = "../ssr/document_cache_fill.rs"]
pub mod document_cache_fill;
#[path = "../ssr/document_render.rs"]
pub mod document_render;
pub mod freshness;
pub mod http_entity_digest;
#[path = "../ssr/marker_document.rs"]
pub mod marker_document;
#[path = "../ssr/pacific_projection.rs"]
pub mod pacific_projection;
#[path = "../ssr/protocol.rs"]
pub mod protocol;
#[path = "../ssr/query_policy.rs"]
pub mod query_policy;
#[path = "../ssr/refresh_window.rs"]
pub mod refresh_window;
#[path = "../ssr/render_request.rs"]
pub mod render_request;
pub mod response_location;
#[path = "../ssr/route_match.rs"]
pub mod route_match;
#[cfg(ferry_fixed_renderer_fixture)]
#[path = "../ssr/snapshot_fixed_loader.rs"]
pub mod snapshot_fixed_loader;
#[cfg(ferry_fixed_renderer_fixture)]
#[path = "../ssr/snapshot_fixed_routes.rs"]
pub mod snapshot_fixed_routes;
#[path = "../ssr/snapshot_generation.rs"]
pub mod snapshot_generation;
#[cfg(any(ferry_home_renderer_fixture, ferry_today_renderer_fixture))]
#[path = "../ssr/snapshot_home.rs"]
pub mod snapshot_home;
#[cfg(ferry_home_renderer_fixture)]
#[path = "../ssr/snapshot_home_loader.rs"]
pub mod snapshot_home_loader;
#[path = "../ssr/snapshot_identity.rs"]
pub mod snapshot_identity;
#[path = "../ssr/snapshot_json.rs"]
pub mod snapshot_json;
#[cfg(any(ferry_home_renderer_fixture, ferry_today_renderer_fixture))]
#[path = "../ssr/snapshot_public_loader.rs"]
pub mod snapshot_public_loader;
#[cfg(ferry_today_renderer_fixture)]
pub use snapshot_json::scalars as snapshot_scalars;
#[cfg(ferry_today_renderer_fixture)]
#[path = "../ssr/snapshot_schedule_projection.rs"]
pub mod snapshot_schedule_projection;
#[cfg(ferry_today_renderer_fixture)]
#[path = "../ssr/snapshot_terminal_projection.rs"]
pub mod snapshot_terminal_projection;
#[cfg(ferry_today_renderer_fixture)]
#[path = "../ssr/snapshot_today.rs"]
pub mod snapshot_today;
#[cfg(ferry_today_renderer_fixture)]
#[path = "../ssr/snapshot_today_document.rs"]
pub mod snapshot_today_document;
#[cfg(ferry_today_renderer_fixture)]
#[path = "../ssr/snapshot_today_loader.rs"]
pub mod snapshot_today_loader;
pub mod static_index_redirect;
#[path = "../ssr/supervisor.rs"]
pub mod supervisor;
pub mod ssr {
    pub use crate::admission;
    pub use crate::canonical_resolver;
    pub use crate::document_admission;
    pub use crate::document_cache;
    pub use crate::document_cache_fill;
    pub use crate::document_render;
    pub use crate::refresh_window;
    pub use crate::render_request;
    pub use crate::route_match;
    pub use crate::snapshot_json;
    pub use crate::supervisor;
}
#[path = "browser_document_runtime_tests.rs"]
mod runtime_tests;

use admission::{AdmissionError, IsolatedRenderer};
use browser_ssr_admission::{
    AdmittedBrowserHttp, PreparedBrowserRender, plan_admitted_browser_http,
};
use browser_ssr_response::{
    BrowserDocumentRace, BrowserSsrOutcome, BrowserSsrRequest, BrowserSsrResponse, MarkerSources,
    PreparedSsrMarkers, plan_browser_document,
};
use canonical_resolver::{CanonicalTerminalRow, CanonicalTerminalStore};
use document_admission::{BrowserDocumentAdmission, NotFoundDocumentPlan, admit_browser_document};
use document_cache::HostProfile;
use document_render::{
    DocumentLoad, DocumentRenderError, ExpectedPublicAd, LoadedPublicSnapshot,
    SelectedDocumentRender, SnapshotLoadFailure, render_selected_document,
};
use marker_document::{
    PublicSsrMarkerDocuments, PublicSsrMarkerMode, compile_public_ssr_marker_documents,
};
use render_request::{
    PreparedRenderTemplate, RenderEnvelopeError, RenderEnvironment, RenderOrigin,
};
use route_match::ParsedPublicUrl;
use snapshot_json::OwnedValidatedSnapshot;
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};
use supervisor::{RenderReply, SupervisorError};

#[derive(Default)]
struct Store {
    admissions: u8,
    fails: bool,
}

impl CanonicalTerminalStore for Store {
    type Error = &'static str;

    /// Return only a named terminal pair; never use a database or provider.
    fn load_terminals(
        &mut self,
    ) -> impl Future<Output = Result<Vec<CanonicalTerminalRow>, Self::Error>> {
        self.admissions += 1;
        ready(if self.fails {
            Err("private-store-error-canary")
        } else {
            Ok(vec![CanonicalTerminalRow {
                key: "5".into(),
                id: "5".into(),
                mate_ids: vec!["4".into()],
            }])
        })
    }
}

/// Resolve one ready fake terminal read without starting an executor.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("the terminal fixture must complete immediately"),
    }
}

/// Pass the already parsed request fields, including the uncensored input query.
fn url<'a>(hostname: &'a str, pathname: &'a str, raw_search: &'a str) -> ParsedPublicUrl<'a> {
    ParsedPublicUrl {
        hostname,
        pathname,
        raw_search,
    }
}

/// Hash the immutable marker bodies produced from the checked-in client template.
fn marker_plan(compiled: &PublicSsrMarkerDocuments) -> PreparedSsrMarkers<'_> {
    PreparedSsrMarkers::prepare(MarkerSources {
        callback: compiled.document(PublicSsrMarkerMode::Callback),
        disabled: compiled.document(PublicSsrMarkerMode::Disabled),
        failure: compiled.document(PublicSsrMarkerMode::Failure),
        private: compiled.document(PublicSsrMarkerMode::Private),
    })
}

/// Select a plain GET through the actual response planner.
fn get<'a>(
    admission: &'a BrowserDocumentAdmission,
    markers: &'a PreparedSsrMarkers<'a>,
) -> AdmittedBrowserHttp<'a> {
    plan_admitted_browser_http(
        BrowserSsrRequest {
            method: "GET",
            accept: None,
            freshness: freshness::Freshness::default(),
        },
        admission,
        markers,
    )
}

/// Assert terminal branches have a private marker without leaked request data.
fn assert_marker(response: BrowserSsrResponse<'_>, status: u16, mode: &str, retry: Option<u8>) {
    assert_eq!(response.status, status);
    assert_eq!(response.headers.robots, Some("noindex, noarchive"));
    assert_eq!(response.headers.cache.cache_control, Some("no-store"));
    assert_eq!(response.headers.retry_after_seconds, retry);
    let body = response.body.unwrap();
    let html = std::str::from_utf8(body.as_ref()).unwrap();
    assert!(html.contains(&format!("data-ferry-fyi-render-mode=\"{mode}\"")));
    assert!(!html.contains("private-request-canary"));
    assert!(!html.contains("private-store-error-canary"));
    assert!(!html.contains("ferry-fyi-public-ssr-snapshot"));
}

/// Early marker cases must not turn into application cache or renderer work.
#[test]
fn markers_and_host_gate_precede_public_loading() {
    let compiled =
        compile_public_ssr_marker_documents(include_str!("../../../client/index.html")).unwrap();
    let markers = marker_plan(&compiled);
    let mut store = Store {
        fails: true,
        ..Default::default()
    };
    let immediate = [
        ("fixture.invalid", "/clinton", true, 404, "private"),
        ("ferry.fyi", "/callback", false, 200, "callback"),
        ("ferry.fyi", "/account", false, 200, "private"),
        ("ferry.fyi", "/about", false, 200, "disabled"),
        ("ferry.fyi", "/clinton", false, 200, "disabled"),
    ];
    // exercise both recognized private markers and the pre-resolver host gate
    for (host, path, enabled, status, mode) in immediate {
        let step = settle(admit_browser_document(
            url(host, path, "?code=private-request-canary"),
            enabled,
            &mut store,
        ));
        let AdmittedBrowserHttp::Respond(BrowserSsrOutcome::Send(response)) = get(&step, &markers)
        else {
            panic!("expected terminal marker for {path}");
        };
        assert_marker(response, status, mode, None);
    }
    assert_eq!(store.admissions, 0);
}

/// A canonical redirect remains terminal even when ordinary SSR is disabled.
#[test]
fn redirects_preserve_only_normalized_query_fields() {
    let compiled =
        compile_public_ssr_marker_documents(include_str!("../../../client/index.html")).unwrap();
    let markers = marker_plan(&compiled);
    let mut store = Store::default();
    for (host, path, expected) in [
        ("ferry.fyi", "/forecasting-explained", "/forecasting"),
        (
            "howmanyboats.today",
            "/support",
            "https://ferry.fyi/support",
        ),
    ] {
        let step = settle(admit_browser_document(
            url(host, path, "?token=private-request-canary"),
            false,
            &mut store,
        ));
        let AdmittedBrowserHttp::Respond(BrowserSsrOutcome::Send(response)) = get(&step, &markers)
        else {
            panic!("expected redirect for {path}");
        };
        assert_eq!(response.status, 301);
        assert_eq!(response.location.as_deref(), Some(expected));
        assert_eq!(response.headers.vary, "Host, Accept");
    }
    assert_eq!(store.admissions, 0);
}

/// Only the request-neutral 404 remains renderable when SSR is disabled.
#[test]
fn not_found_work_does_not_inherit_attempted_url_or_query() {
    let compiled =
        compile_public_ssr_marker_documents(include_str!("../../../client/index.html")).unwrap();
    let markers = marker_plan(&compiled);
    let mut store = Store::default();
    let step = settle(admit_browser_document(
        url(
            "ferry.fyi",
            "/synthetic-unmapped-path",
            "?token=private-request-canary",
        ),
        false,
        &mut store,
    ));
    let AdmittedBrowserHttp::Load(DocumentLoad::NotFound(plan)) = get(&step, &markers) else {
        panic!("not-found has dedicated rendering even when disabled");
    };
    assert_eq!(plan.host, HostProfile::FerryFyi);
    assert_eq!(NotFoundDocumentPlan::LOAD_PATH, "/404");
    assert_eq!(plan.matched.canonical_path, "/404");
    assert_eq!(plan.matched.query.query_key().0, "");
    assert_eq!(plan.matched.params, Default::default());
    assert_eq!(store.admissions, 0);
}

/// Carry stateful route direction to the public cache, or fail closed before it.
#[test]
fn only_enabled_public_plans_expose_cache_loads() {
    let compiled =
        compile_public_ssr_marker_documents(include_str!("../../../client/index.html")).unwrap();
    let markers = marker_plan(&compiled);
    let mut store = Store::default();
    let step = settle(admit_browser_document(
        url("ferry.fyi", "/clinton", ""),
        true,
        &mut store,
    ));
    let AdmittedBrowserHttp::Load(DocumentLoad::Public(plan)) = get(&step, &markers) else {
        panic!("expected admitted public route");
    };
    assert_eq!(
        plan.ad_placement_binding
            .as_ref()
            .map(|ad| ad.placement_key.as_str()),
        Some("schedule--5--4")
    );
    assert!(canonical_resolver::is_exact_terminal_ad_binding(
        &plan.matched,
        plan.ad_placement_binding
            .as_ref()
            .expect("held schedule binding"),
    ));
    assert_eq!(store.admissions, 1);
    store.fails = true;
    let step = settle(admit_browser_document(
        url("ferry.fyi", "/clinton", ""),
        true,
        &mut store,
    ));
    let AdmittedBrowserHttp::Respond(BrowserSsrOutcome::Send(response)) = get(&step, &markers)
    else {
        panic!("expected no-store failure marker");
    };
    assert_marker(response, 503, "failure", Some(30));
    assert_eq!(store.admissions, 2);
}

#[derive(Default)]
struct Renderer {
    calls: Vec<(String, Vec<u8>)>,
}

impl IsolatedRenderer for Renderer {
    /// Observe only already validated bytes instead of starting a renderer process.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.calls
            .push((correlation_id.to_owned(), render_input_json.to_vec()));
        Ok(RenderReply::ResultJson(
            br#"{"html":"<main id=\"page\">fixture \ud83d\ude00</main>","mode":"snapshot"}"#
                .to_vec(),
        ))
    }
}

/// Both public load branches must validate the actual canonical snapshot before IPC.
#[test]
fn snapshot_protocol_is_reached_only_after_selected_load_validation() {
    let compiled =
        compile_public_ssr_marker_documents(include_str!("../../../client/index.html")).unwrap();
    let markers = marker_plan(&compiled);
    let mut store = Store::default();
    let mut renderer = Renderer::default();
    let template = PreparedRenderTemplate::prepare(
        "<!doctype html><html><head></head><body><div id=\"root\">fallback</div></body></html>",
    )
    .unwrap();
    let cases = [
        (
            "ferry.fyi",
            "/about",
            "/about",
            true,
            false,
            &include_bytes!("../ssr/about_snapshot_json_fixture.json")[..],
        ),
        (
            "ferry.fyi",
            "/synthetic-unmapped",
            "/404",
            false,
            true,
            &include_bytes!("../ssr/snapshot_json_fixture.json")[..],
        ),
        (
            "howmanyboats.today",
            "/",
            "/",
            true,
            false,
            &include_bytes!("../ssr/status_snapshot_json_fixture.json")[..],
        ),
    ];
    // observe both branches against valid production-shaped render input fixtures
    for (host, path, canonical, enabled, expected_not_found, bytes) in cases {
        let origin = format!("https://{host}");
        let environment = RenderEnvironment {
            origin: RenderOrigin::from_normalized(&origin).unwrap(),
            rendered_at_ms: 1_775_000_000_000,
            template: &template,
        };
        let step = settle(admit_browser_document(
            url(host, path, "?token=private-request-canary"),
            enabled,
            &mut store,
        ));
        let AdmittedBrowserHttp::Load(load) = get(&step, &markers) else {
            panic!("typed rendering was not admitted");
        };
        let calls_before = renderer.calls.len();
        let snapshot = fixture_snapshot(bytes);
        // a loader cannot substitute a fully formed envelope for a snapshot
        let altered = std::str::from_utf8(bytes)
            .unwrap()
            .replacen(origin.as_str(), "https://fixture.invalid", 1)
            .replacen("fallback", "loader-owned template", 1);
        assert_ne!(altered.as_bytes(), bytes);
        for data in [b"{}".as_slice(), bytes, altered.as_bytes(), snapshot] {
            let outcome = render_selected_document(
                load,
                environment,
                None,
                "full-flow:1",
                |origin| {
                    assert_eq!(origin.canonical_url, format!("https://{host}{canonical}"));
                    assert_eq!(origin.rendered_at_ms, environment.rendered_at_ms);
                    let matched = match origin.selected {
                        DocumentLoad::Public(plan) => &plan.matched,
                        DocumentLoad::NotFound(plan) => {
                            assert_eq!(plan.matched.canonical_path, "/404");
                            assert_eq!(plan.matched.query.query_key().0, "");
                            &plan.matched
                        }
                    };
                    Ok(LoadedPublicSnapshot::from_json(
                        matched.clone(),
                        data.to_vec(),
                    ))
                },
                &mut renderer,
            );
            // an invalid envelope must stop before any renderer request
            if data != snapshot {
                assert!(matches!(
                    outcome,
                    Err(DocumentRenderError::Admission(
                        AdmissionError::SnapshotJson(_)
                    ))
                ));
                assert_eq!(renderer.calls.len(), calls_before);
                continue;
            }
            let selected = outcome.expect("canonical wire fixture");
            assert_eq!(
                matches!(
                    selected.reply(),
                    SelectedDocumentRender::NotFound(RenderReply::ResultJson(_))
                ),
                expected_not_found
            );
            assert_eq!(renderer.calls.len(), calls_before + 1);
            assert_eq!(renderer.calls.last().unwrap().1, bytes.trim_ascii());
            let prepared = PreparedBrowserRender::from_render(selected.reply()).unwrap();
            let BrowserSsrOutcome::Send(response) = plan_browser_document(
                BrowserSsrRequest {
                    method: "GET",
                    accept: None,
                    freshness: Default::default(),
                },
                BrowserDocumentRace::Ready(prepared.reply()),
                &markers,
            ) else {
                panic!("validated reply could not be sent");
            };
            assert_eq!(response.status, if expected_not_found { 404 } else { 200 });
            assert_eq!(
                response.body.as_deref(),
                Some("<main id=\"page\">fixture 😀</main>".as_bytes())
            );
        }
    }
}

/// Extract the nested retained source fixture without changing its canonical bytes.
fn fixture_snapshot(bytes: &[u8]) -> &[u8] {
    let fixture = std::str::from_utf8(bytes).unwrap();
    let (_, snapshot_and_template) = fixture.split_once(",\"snapshot\":").unwrap();
    let (snapshot, _) = snapshot_and_template.rsplit_once(",\"template\":").unwrap();
    snapshot.as_bytes()
}

/// Structural proof never replaces the current request's semantic route checks.
#[test]
fn structurally_valid_owned_snapshot_cannot_cross_a_different_selected_route() {
    let BrowserDocumentAdmission::Public(plan) = settle(admit_browser_document(
        url("ferry.fyi", "/about", ""),
        true,
        &mut Store::default(),
    )) else {
        panic!("fixture must select about");
    };
    let fixed_json = fixture_snapshot(include_bytes!("../ssr/snapshot_json_fixture.json")).to_vec();
    let original = fixed_json.as_ptr();
    let validated = OwnedValidatedSnapshot::from_json(fixed_json).unwrap();
    assert_eq!(validated.json().as_ptr(), original);
    assert_eq!(
        validated.identity().as_snapshot_identity().canonical_path,
        "/404"
    );
    let template = PreparedRenderTemplate::prepare("<html>").unwrap();
    let mut renderer = Renderer::default();
    let result = render_selected_document(
        DocumentLoad::Public(&plan),
        RenderEnvironment {
            origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
            rendered_at_ms: 1_775_000_000_000,
            template: &template,
        },
        None,
        "wrong-owned-identity:1",
        |_| {
            Ok(LoadedPublicSnapshot::from_validated(
                plan.matched.clone(),
                validated,
            ))
        },
        &mut renderer,
    );
    assert!(matches!(
        result,
        Err(DocumentRenderError::Admission(AdmissionError::Identity(_)))
    ));
    assert!(renderer.calls.is_empty());
}

/// The loader receives the current effective origin and approved normalized query only.
#[test]
fn loader_uses_the_same_owned_canonical_request_as_the_renderer() {
    let mut store = Store::default();
    let step = settle(admit_browser_document(
        url(
            "dev.ferry.fyi",
            "/clinton",
            "?token=private-request-canary&date=2026-11-23",
        ),
        true,
        &mut store,
    ));
    let BrowserDocumentAdmission::Public(plan) = &step else {
        panic!("expected a valid terminal snapshot route");
    };
    let template = PreparedRenderTemplate::prepare("<html>").unwrap();
    let valid = RenderEnvironment {
        origin: RenderOrigin::from_normalized("https://dev.ferry.fyi:4040").unwrap(),
        rendered_at_ms: 17,
        template: &template,
    };
    let mut renderer = Renderer::default();
    let outcome = render_selected_document(
        DocumentLoad::Public(plan),
        valid,
        Some(ExpectedPublicAd {
            placement_key: &plan.ad_placement_binding.as_ref().unwrap().placement_key,
            creative: None,
        }),
        "query:1",
        |attempt| {
            assert_eq!(
                attempt.canonical_url,
                "https://dev.ferry.fyi:4040/clinton?date=2026-11-23"
            );
            assert_eq!(attempt.rendered_at_ms, 17);
            Err(SnapshotLoadFailure::Unavailable)
        },
        &mut renderer,
    );
    assert_eq!(
        outcome,
        Err(DocumentRenderError::SnapshotLoad(
            SnapshotLoadFailure::Unavailable
        ))
    );
    assert!(renderer.calls.is_empty());
}

/// Reject a cross-profile or untrusted environment before any loader or renderer effect.
#[test]
fn invalid_render_environment_does_not_admit_snapshot_effects() {
    let mut store = Store::default();
    let step = settle(admit_browser_document(
        url("ferry.fyi", "/about", ""),
        true,
        &mut store,
    ));
    let BrowserDocumentAdmission::Public(plan) = &step else {
        panic!("expected a valid ordinary route");
    };
    let template = PreparedRenderTemplate::prepare("<html>").unwrap();
    let mut renderer = Renderer::default();
    let invalid = [
        (
            "https://howmanyboats.today",
            1,
            "scope:1",
            RenderEnvelopeError::Origin,
        ),
        (
            "https://ferry.fyi",
            u64::MAX,
            "scope:1",
            RenderEnvelopeError::Clock,
        ),
        ("https://ferry.fyi", 1, "", RenderEnvelopeError::Correlation),
    ];
    // each unsafe environment fails before reading a snapshot
    for (origin, rendered_at_ms, correlation, expected) in invalid {
        let outcome = render_selected_document(
            DocumentLoad::Public(plan),
            RenderEnvironment {
                origin: RenderOrigin::from_normalized(origin).unwrap(),
                rendered_at_ms,
                template: &template,
            },
            None,
            correlation,
            |_| panic!("invalid envelope must not call the loader"),
            &mut renderer,
        );
        assert_eq!(outcome, Err(DocumentRenderError::Envelope(expected)));
    }
    assert!(renderer.calls.is_empty());
}

/// Never forward the raw IPC result, an unknown field or invalid JSON syntax.
#[test]
fn rejects_invalid_child_results_before_the_http_sender() {
    for data in [
        br#"{"html":"inert","mode":"private"}"#.as_slice(),
        br#"{"html":"inert","mode":"snapshot","message":"private-error-canary"}"#,
        br#"{"html":"\ud90z","mode":"snapshot"}"#,
        br#"{"html":"inert","mode":"snapshot"}{}"#,
    ] {
        let render = SelectedDocumentRender::Public(RenderReply::ResultJson(data.to_vec()));
        assert_eq!(
            PreparedBrowserRender::from_render(&render),
            Err(snapshot_json::RenderOutputError::InvalidResult)
        );
    }
    assert_eq!(
        PreparedBrowserRender::from_render(&SelectedDocumentRender::NotFound(
            RenderReply::RenderFailed
        )),
        Ok(PreparedBrowserRender::Unavailable)
    );
}

/// Preserve Express's UTF-8 representation of a well-formed JS string result.
#[test]
fn renders_unpaired_utf16_like_node_buffer_without_changing_identity_rules() {
    let raw = br#"{"html":"\ud900\u0061\udc00\ud83d\ude00","mode":"snapshot"}"#;
    assert_eq!(snapshot_json::decode_render_output(raw).unwrap(), "�a�😀");
    let snapshot = include_str!("../ssr/about_snapshot_json_fixture.json");
    let invalid_identity = snapshot.replacen(
        "\"description\":\"Learn how",
        "\"description\":\"\\ud900Learn how",
        1,
    );
    assert_ne!(invalid_identity, snapshot);
    assert_eq!(
        snapshot_json::validate_render_input_json("identity:1", invalid_identity.as_bytes()),
        Err(snapshot_json::SnapshotJsonError::InvalidJson)
    );
}

/// Reject incomplete object syntax before preserving the raw nested snapshot.
#[test]
fn snapshot_validation_refuses_root_and_nested_trailing_commas() {
    let approved = fixture_snapshot(include_bytes!("../ssr/about_snapshot_json_fixture.json"));
    let approved = std::str::from_utf8(approved).unwrap();
    let trailing_root = format!("{},\n}}", approved.strip_suffix('}').unwrap());
    let title = "\"title\":\"About Ferry FYI - Washington State Ferries Schedules\"}";
    assert!(approved.contains(title));
    let trailing_nested = approved.replacen(
        title,
        "\"title\":\"About Ferry FYI - Washington State Ferries Schedules\",\n}",
        1,
    );
    for invalid in [trailing_root, trailing_nested] {
        assert_eq!(
            snapshot_json::validate_snapshot_json(invalid.as_bytes()),
            Err(snapshot_json::SnapshotJsonError::InvalidJson)
        );
    }
}
