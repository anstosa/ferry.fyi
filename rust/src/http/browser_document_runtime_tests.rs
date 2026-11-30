//! Verify composed cache, snapshot validation, renderer and HTTP behavior without I/O.

use super::{
    Store,
    browser_document_runtime::{
        BrowserDocumentCache, BrowserDocumentLoadResult, BrowserDocumentRuntime,
        BrowserDocumentSources, BrowserFilledDocument,
    },
    browser_ssr_response::{BrowserSsrOutcome, BrowserSsrRequest, plan_browser_document},
    document_admission::{BrowserDocumentAdmission, admit_browser_document},
    document_cache::{CacheFailure, CacheOutcome},
    document_cache_fill::{
        AdServingCreative, AdServingReadError, AdServingState, AdValidationOutcome,
        DocumentFillEffectError, DocumentFillErrorClass, DocumentFillMetadata,
        EffectiveAdServingBinding, PublicDocumentFillResult, RefreshWindowClass,
    },
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    fixture_snapshot,
    freshness::Freshness,
    marker_document::{PublicSsrMarkerMode, compile_public_ssr_marker_documents},
    marker_plan,
    refresh_window::{REVIEWED_END_MILLIS, REVIEWED_START_MILLIS},
    render_request::{PreparedRenderTemplate, RenderOrigin},
    settle,
    snapshot_json::AdCampaignCreative,
    supervisor::{RenderReply, SupervisorError},
    url,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
};

const CLOCK: i64 = 1_775_000_000_000;
const RELEASE_TEMPLATE: &str =
    "<!doctype html><html><head></head><body><div id=\"root\">fallback</div></body></html>";
const ABOUT: &[u8] = include_bytes!("../ssr/about_snapshot_json_fixture.json");
const MISSING: &[u8] = include_bytes!("../ssr/snapshot_json_fixture.json");
const TRANSIENT: &[u8] = include_bytes!("../ssr/schedule_snapshot_json_fixture.json");
const HOME: &[u8] = include_bytes!("../ssr/home_snapshot_json_fixture.json");
const RENDERED_HTML: &str = "<main>inert cached fixture</main>";
const VALID_RESULT: &[u8] = br#"{"html":"<main>inert cached fixture</main>","mode":"snapshot"}"#;

#[cfg(ferry_fixed_renderer_fixture)]
#[path = "browser_fixed_renderer_tests.rs"]
mod fixed_renderer_tests;
#[cfg(ferry_home_renderer_fixture)]
#[path = "browser_home_renderer_tests.rs"]
mod home_renderer_tests;
#[path = "browser_navigation_tests.rs"]
mod navigation_tests;
#[cfg(ferry_today_renderer_fixture)]
#[path = "browser_today_renderer_tests.rs"]
mod today_renderer_tests;

struct RenderGate {
    started: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct SourceFixture {
    request: Vec<u8>,
    reply: &'static [u8],
    url: &'static str,
    trace: Mutex<Vec<&'static str>>,
    content_clock: Mutex<VecDeque<i64>>,
    selected_ad: Option<AdCampaignCreative>,
    render_gate: Option<RenderGate>,
}

impl SourceFixture {
    /// Attach only inert, checked-in canonical snapshots and a virtual renderer result.
    fn new(url: &'static str, request: impl Into<Vec<u8>>, reply: &'static [u8]) -> Self {
        Self {
            request: request.into(),
            reply,
            url,
            trace: Mutex::default(),
            content_clock: Mutex::default(),
            selected_ad: None,
            render_gate: None,
        }
    }
}

impl BrowserDocumentSources for SourceFixture {
    /// Sample controlled boundary instants or use the in-range fixture clock.
    fn clock_millis(&self) -> i64 {
        self.content_clock
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(CLOCK)
    }

    /// Only the ad fixture uses the serving clock.
    fn serving_clock_millis(&self) -> i64 {
        assert!(self.selected_ad.is_some());
        CLOCK
    }

    /// Only the ad fixture installs its inert serving adapter.
    fn ad_serving_available(&self) -> bool {
        self.selected_ad.is_some()
    }

    /// Return the same authoritative creative on pre/post reads.
    fn resolve_ad_serving_state(
        &self,
        placement: &str,
        millis: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError> {
        let expected = self.selected_ad.as_ref().expect("unrelated ad lookup");
        assert_eq!(placement, expected.placement_key);
        assert_eq!(millis, CLOCK);
        self.trace.lock().unwrap().push("ad");
        Ok(AdServingState {
            creative: Some(AdServingCreative {
                placement_key: placement.into(),
                value: expected.clone(),
            }),
            fingerprint: "a".repeat(64),
            placement_key: placement.into(),
        })
    }

    /// See only the canonical URL and independently verified source input.
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        assert_eq!(request.canonical_url, self.url);
        assert_eq!(request.rendered_at_ms, CLOCK as u64);
        assert_eq!(
            ad.as_ref().and_then(|binding| binding.creative),
            self.selected_ad.as_ref()
        );
        self.trace.lock().unwrap().push("load");
        let matched = match request.selected {
            DocumentLoad::Public(plan) => &plan.matched,
            DocumentLoad::NotFound(plan) => &plan.matched,
        };
        Ok(LoadedPublicSnapshot::from_json(
            matched.clone(),
            fixture_snapshot(&self.request).to_vec(),
        ))
    }

    /// Allocate separable correlation identifiers and observe when allocation occurs.
    fn next_correlation_id(&self) -> String {
        let mut trace = self.trace.lock().unwrap();
        trace.push("correlation");
        format!("cache-flow:{}", trace.len())
    }

    /// Never start a process; require the exact Rust-owned input bytes before returning HTML.
    fn render(&self, correlation: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        assert!(correlation.starts_with("cache-flow:"));
        assert_eq!(input, self.request.trim_ascii());
        self.trace.lock().unwrap().push("render");
        // the navigation fixture can hold a cold render without a live process
        if let Some(gate) = &self.render_gate {
            gate.started
                .send(())
                .expect("navigation fixture observes render");
            gate.release
                .lock()
                .unwrap()
                .recv()
                .expect("navigation fixture releases render");
        }
        Ok(RenderReply::ResultJson(self.reply.to_vec()))
    }
}

/// Select the actual admitted route used by the tested cache path.
fn route(host: &str, path: &str, enabled: bool) -> BrowserDocumentAdmission {
    settle(admit_browser_document(
        url(host, path, "?token=private-request-canary"),
        enabled,
        &mut Store::default(),
    ))
}

/// Configure one isolated renderer adapter without modifying the cache session.
fn runtime<'a>(
    origin: &'a str,
    cache: &'a BrowserDocumentCache<'a>,
    sources: &'a SourceFixture,
) -> BrowserDocumentRuntime<'a, SourceFixture> {
    BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized(origin).unwrap(),
        cache,
        cache_enabled: true,
        sources,
    }
}

/// Use the owning release snapshot and a specific normalized effective origin.
fn cache<'a>(origin: &'a str, template: &'a PreparedRenderTemplate) -> BrowserDocumentCache<'a> {
    BrowserDocumentCache::new(
        RenderOrigin::from_normalized(origin).unwrap(),
        template,
        Default::default(),
    )
}

/// Borrow the exact accepted response and decision from a public fill.
fn cached(
    result: &BrowserDocumentLoadResult,
) -> (&Arc<BrowserFilledDocument>, &DocumentFillMetadata) {
    let BrowserDocumentLoadResult::Public(PublicDocumentFillResult::Served { document, metadata }) =
        result
    else {
        panic!("expected a served public document");
    };
    (document, metadata)
}

/// A warm browser request reuses the same owned HTML and entity tag.
#[test]
fn cache_hit_bypasses_snapshot_loading_render_and_tag_preparation() {
    let sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/about", true) else {
        panic!("fixture must admit the public route");
    };
    let result = runtime.load(DocumentLoad::Public(&plan));
    let hot = runtime.load(DocumentLoad::Public(&plan));
    let (cold_body, cold) = cached(&result);
    let (warm_body, warm) = cached(&hot);
    assert_eq!(cold.cache_outcome, CacheOutcome::Miss);
    assert_eq!(warm.cache_outcome, CacheOutcome::Hit);
    assert_eq!((cold.snapshot_load_count, cold.render_count), (1, 1));
    assert_eq!((warm.snapshot_load_count, warm.render_count), (0, 0));
    assert!(Arc::ptr_eq(cold_body, warm_body));
    let marker_bytes = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&marker_bytes);
    let request = BrowserSsrRequest {
        method: "GET",
        accept: None,
        freshness: Freshness::default(),
    };
    let BrowserSsrOutcome::Send(first) =
        plan_browser_document(request, result.completed(), &markers)
    else {
        panic!("expected normal browser response");
    };
    assert_eq!(first.body.as_deref(), Some(RENDERED_HTML.as_bytes()));
    let BrowserSsrOutcome::Send(revalidated) = plan_browser_document(
        BrowserSsrRequest {
            freshness: Freshness {
                if_none_match: first.etag,
                ..Default::default()
            },
            ..request
        },
        hot.completed(),
        &markers,
    ) else {
        panic!("expected conditional browser response");
    };
    assert_eq!(revalidated.status, 304);
    assert_eq!(revalidated.etag, first.etag);
    assert!(revalidated.body.is_none());
    assert_eq!(
        *sources.trace.lock().unwrap(),
        ["correlation", "load", "render"]
    );
    // static HTML keeps its cache identity outside the dynamic projection
    sources
        .content_clock
        .lock()
        .unwrap()
        .push_back(REVIEWED_END_MILLIS);
    let unchanged = runtime.load(DocumentLoad::Public(&plan));
    assert!(Arc::ptr_eq(warm_body, cached(&unchanged).0));
    assert!(cached(&unchanged).1.refresh_window.is_none());
    let mismatched = super::browser_document_runtime::BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized("https://howmanyboats.today").unwrap(),
        ..runtime
    };
    assert!(matches!(
        mismatched.load(DocumentLoad::Public(&plan)),
        BrowserDocumentLoadResult::Failed(DocumentFillEffectError::Integrity)
    ));
    assert_eq!(
        *sources.trace.lock().unwrap(),
        ["correlation", "load", "render"]
    );
}

/// Transient upstream content may be rendered but must not persist in the dynamic cache.
#[test]
fn validated_transient_snapshot_remains_uncached() {
    let sources = SourceFixture::new("https://howmanyboats.today/", TRANSIENT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://howmanyboats.today", &template);
    let runtime = runtime("https://howmanyboats.today", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("howmanyboats.today", "/", true) else {
        panic!("fixture must admit the status document");
    };
    for _ in 0..2 {
        let result = runtime.load(DocumentLoad::Public(&plan));
        let (body, metadata) = cached(&result);
        assert!(!body.cacheable);
        assert_eq!(metadata.cache_outcome, CacheOutcome::Miss);
        let window = metadata.refresh_window.as_ref().unwrap();
        assert_eq!(window.classification, RefreshWindowClass::Afternoon1500);
        assert_eq!(window.id, "2026-03-31T15:00");
    }
    assert_eq!(
        *sources.trace.lock().unwrap(),
        [
            "correlation",
            "load",
            "render",
            "correlation",
            "load",
            "render"
        ]
    );
}

/// Load the selected creative through the canonical snapshot contract.
fn home_source() -> SourceFixture {
    let mut sources = SourceFixture::new("https://ferry.fyi/", HOME, VALID_RESULT);
    sources.selected_ad = super::snapshot_json::validate_snapshot_json(fixture_snapshot(HOME))
        .unwrap()
        .ad()
        .unwrap()
        .creative
        .clone();
    assert!(sources.selected_ad.is_some());
    sources
}

/// Verify the integrity response contains only the independently prepared unavailable marker.
fn assert_clock_failure(result: &BrowserDocumentLoadResult) -> &DocumentFillMetadata {
    let BrowserDocumentLoadResult::Public(PublicDocumentFillResult::Failed { metadata }) = result
    else {
        panic!("unreviewed clock produced a document");
    };
    assert_eq!(
        metadata.error_class,
        Some(DocumentFillErrorClass::Integrity)
    );
    assert_eq!(metadata.cache_outcome, CacheOutcome::Failed);
    assert_eq!(metadata.ad_retry_count, 0);
    let marker_bytes = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&marker_bytes);
    let BrowserSsrOutcome::Send(response) = plan_browser_document(
        BrowserSsrRequest {
            method: "GET",
            accept: None,
            freshness: Freshness::default(),
        },
        result.completed(),
        &markers,
    ) else {
        panic!("clock failure must produce the unavailable response");
    };
    assert_eq!(response.status, 503);
    assert_eq!(response.headers.retry_after_seconds, Some(30));
    let failure_bytes = marker_bytes.bytes(PublicSsrMarkerMode::Failure);
    assert_eq!(response.body.as_deref(), Some(failure_bytes));
    assert_eq!(
        response.etag,
        Some(
            super::buffered_response::strong_entity_tag(
                failure_bytes,
                super::http_entity_digest::legacy_entity_tag_digest,
            )
            .as_ref(),
        )
    );
    metadata
}

/// A clock outside the projection stops dynamic work before touching even a warm cache.
#[test]
fn out_of_range_clock_never_reads_an_ad_or_serves_warm_html() {
    let sources = home_source();
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/", true) else {
        panic!("fixture must admit the dynamic ad route");
    };
    let selected = || DocumentLoad::Public(&plan);
    assert_eq!(
        cached(&runtime.load(selected())).1.cache_outcome,
        CacheOutcome::Miss
    );
    assert_eq!(cache.sizes().dynamic, 1);
    sources.trace.lock().unwrap().clear();
    // cover both edges with a retained document already in the cache
    for instant in [REVIEWED_START_MILLIS - 1, REVIEWED_END_MILLIS] {
        sources.content_clock.lock().unwrap().push_back(instant);
        let rejected = runtime.load(selected());
        let metadata = assert_clock_failure(&rejected);
        assert!(metadata.cache_failure.is_none());
        assert!(metadata.refresh_window.is_none());
        assert_eq!(
            (
                metadata.ad_resolution_count,
                metadata.snapshot_load_count,
                metadata.render_count
            ),
            (0, 0, 0)
        );
        assert!(sources.trace.lock().unwrap().is_empty());
    }
    assert_eq!(
        cached(&runtime.load(selected())).1.cache_outcome,
        CacheOutcome::Hit
    );
}

/// A completion clock outside the projection discards rendered bytes and never retries.
#[test]
fn clock_leaving_reviewed_range_after_render_never_commits_html() {
    let sources = home_source();
    sources
        .content_clock
        .lock()
        .unwrap()
        .extend([CLOCK, REVIEWED_END_MILLIS, REVIEWED_END_MILLIS]);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/", true) else {
        panic!("fixture must admit the dynamic ad route");
    };
    let rejected = runtime.load(DocumentLoad::Public(&plan));
    let metadata = assert_clock_failure(&rejected);
    assert_eq!(metadata.cache_failure, Some(CacheFailure::Validation));
    assert_eq!(
        metadata.refresh_window.as_ref().unwrap().id,
        "2026-03-31T15:00"
    );
    assert_eq!(
        (metadata.snapshot_load_count, metadata.render_count),
        (1, 1)
    );
    assert_eq!(cache.sizes().dynamic, 0);
    sources.trace.lock().unwrap().clear();
    let next = runtime.load(DocumentLoad::Public(&plan));
    assert_eq!(cached(&next).1.cache_outcome, CacheOutcome::Miss);
    assert_eq!(cache.sizes().dynamic, 1);
}

/// An out-of-range dynamic status request has no ad validation to misclassify.
#[test]
fn status_clock_failure_has_no_ad_validation_outcome() {
    let sources = SourceFixture::new("https://howmanyboats.today/", TRANSIENT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://howmanyboats.today", &template);
    let runtime = runtime("https://howmanyboats.today", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("howmanyboats.today", "/", true) else {
        panic!("fixture must admit the status document");
    };
    // sample an invalid instant first at admission and then after an otherwise valid render
    for samples in [
        [REVIEWED_END_MILLIS].as_slice(),
        [CLOCK, REVIEWED_END_MILLIS, REVIEWED_END_MILLIS].as_slice(),
    ] {
        sources.content_clock.lock().unwrap().extend(samples);
        let result = runtime.load(DocumentLoad::Public(&plan));
        let metadata = assert_clock_failure(&result);
        assert_eq!(
            metadata.ad_validation_outcome,
            AdValidationOutcome::NotApplicable
        );
        assert_eq!(metadata.ad_resolution_count, 0);
        assert_eq!(cache.sizes().dynamic, 0);
    }
}

/// A normal in-range window transition can serve the result without retaining it.
#[test]
fn crossing_an_in_range_boundary_serves_without_retaining() {
    const NEXT_WINDOW: i64 = CLOCK + 12 * 60 * 60 * 1_000;
    let sources = home_source();
    sources
        .content_clock
        .lock()
        .unwrap()
        .extend([CLOCK, NEXT_WINDOW, NEXT_WINDOW]);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/", true) else {
        panic!("fixture must admit the dynamic ad route");
    };
    let result = runtime.load(DocumentLoad::Public(&plan));
    let (document, metadata) = cached(&result);
    assert!(document.cacheable);
    assert_eq!(metadata.cache_outcome, CacheOutcome::Miss);
    assert_eq!(
        metadata.refresh_window.as_ref().unwrap().id,
        "2026-03-31T15:00"
    );
    assert_eq!(metadata.ad_retry_count, 0);
    assert_eq!(document.completed_at_millis, NEXT_WINDOW);
    assert_eq!(cache.sizes().dynamic, 0);
}

/// A corrupt child result never populates cache or escapes into the failure body.
#[test]
fn rejected_renderer_result_is_not_retained_or_exposed() {
    let sources = SourceFixture::new(
        "https://ferry.fyi/about",
        ABOUT,
        br#"{"html":"private-error-canary","mode":"private"}"#,
    );
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/about", true) else {
        panic!("fixture must admit the public path");
    };
    let marker_bytes = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&marker_bytes);
    for _ in 0..2 {
        let result = runtime.load(DocumentLoad::Public(&plan));
        let BrowserDocumentLoadResult::Public(PublicDocumentFillResult::Failed { metadata }) =
            &result
        else {
            panic!("incorrectly kept a rejected child result");
        };
        assert_eq!(metadata.error_class, Some(DocumentFillErrorClass::Render));
        assert_eq!(metadata.cache_outcome, CacheOutcome::Failed);
        let BrowserSsrOutcome::Send(response) = plan_browser_document(
            BrowserSsrRequest {
                method: "GET",
                accept: None,
                freshness: Freshness {
                    if_none_match: Some("*"),
                    ..Default::default()
                },
            },
            result.completed(),
            &markers,
        ) else {
            panic!("expected default 503 response");
        };
        assert_eq!(response.status, 503);
        assert_eq!(response.headers.retry_after_seconds, Some(30));
        let body = response.body.unwrap();
        assert!(
            !std::str::from_utf8(&body)
                .unwrap()
                .contains("private-error-canary")
        );
    }
    assert_eq!(sources.trace.lock().unwrap().len(), 6);
}

/// A neutral 404 independently renders even when ordinary SSR was disabled.
#[test]
fn neutral_404_never_uses_the_public_document_cache() {
    let sources = SourceFixture::new("https://ferry.fyi/404", MISSING, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache("https://ferry.fyi", &template);
    let runtime = runtime("https://ferry.fyi", &cache, &sources);
    let marker_bytes = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&marker_bytes);
    for attempted in ["/invalid-one", "/invalid-two"] {
        let BrowserDocumentAdmission::NotFound(plan) = route("ferry.fyi", attempted, false) else {
            panic!("fixture must admit the neutral missing route");
        };
        let result = runtime.load(DocumentLoad::NotFound(&plan));
        assert!(matches!(result, BrowserDocumentLoadResult::NotFound(_)));
        let BrowserSsrOutcome::Send(response) = plan_browser_document(
            BrowserSsrRequest {
                method: "GET",
                accept: None,
                freshness: Freshness::default(),
            },
            result.completed(),
            &markers,
        ) else {
            panic!("expected missing document");
        };
        assert_eq!(response.status, 404);
        assert_eq!(response.body.as_deref(), Some(RENDERED_HTML.as_bytes()));
    }
    assert_eq!(sources.trace.lock().unwrap().len(), 6);
    assert_eq!(cache.sizes().static_entries, 0);
    assert_eq!(cache.sizes().dynamic, 0);
}

/// Public host aliases must not share retained absolute canonical links.
#[test]
fn same_profile_origins_have_separate_cache_custody() {
    const DEV: &str = "https://dev.ferry.fyi:4040";
    const PUBLIC: &str = "https://ferry.fyi";
    let altered = std::str::from_utf8(ABOUT).unwrap().replacen(PUBLIC, DEV, 2);
    let dev_sources = SourceFixture::new("https://dev.ferry.fyi:4040/about", altered, VALID_RESULT);
    let public_sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let dev_cache = cache(DEV, &template);
    let dev = runtime(DEV, &dev_cache, &dev_sources);
    let BrowserDocumentAdmission::Public(dev_plan) = route("dev.ferry.fyi", "/about", true) else {
        panic!("fixture must admit the developer origin");
    };
    let warm = dev.load(DocumentLoad::Public(&dev_plan));
    assert_eq!(cached(&warm).1.cache_outcome, CacheOutcome::Miss);
    let BrowserDocumentAdmission::Public(public_plan) = route("ferry.fyi", "/about", true) else {
        panic!("fixture must admit the published origin");
    };
    let cross_origin = runtime(PUBLIC, &dev_cache, &public_sources);
    assert!(matches!(
        cross_origin.load(DocumentLoad::Public(&public_plan)),
        BrowserDocumentLoadResult::Failed(DocumentFillEffectError::Integrity)
    ));
    assert!(public_sources.trace.lock().unwrap().is_empty());
    let public_cache = cache(PUBLIC, &template);
    let legitimate = runtime(PUBLIC, &public_cache, &public_sources);
    let public_outcome = legitimate.load(DocumentLoad::Public(&public_plan));
    assert_eq!(cached(&public_outcome).1.cache_outcome, CacheOutcome::Miss);
}

/// A new release template owns an empty cache rather than inheriting old HTML.
#[test]
fn new_release_owns_a_new_template_and_cannot_reuse_old_html() {
    let initial_sources = SourceFixture::new("https://ferry.fyi/about", ABOUT, VALID_RESULT);
    let initial_template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let initial_cache = cache("https://ferry.fyi", &initial_template);
    let before = runtime("https://ferry.fyi", &initial_cache, &initial_sources);
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/about", true) else {
        panic!("fixture must admit about");
    };
    let old = before.load(DocumentLoad::Public(&plan));
    assert_eq!(cached(&old).1.cache_outcome, CacheOutcome::Miss);
    let after_template_source = RELEASE_TEMPLATE.replace("fallback", "release B");
    let after_template = PreparedRenderTemplate::prepare(&after_template_source).unwrap();
    let after_cached = cache("https://ferry.fyi", &after_template);
    let after_request = std::str::from_utf8(ABOUT)
        .unwrap()
        .replacen("fallback", "release B", 1);
    let after_sources = SourceFixture::new(
        "https://ferry.fyi/about",
        after_request,
        br#"{"html":"<main>Release B</main>","mode":"snapshot"}"#,
    );
    let after = runtime("https://ferry.fyi", &after_cached, &after_sources);
    let fresh = after.load(DocumentLoad::Public(&plan));
    assert_eq!(cached(&fresh).1.cache_outcome, CacheOutcome::Miss);
    assert_ne!(cached(&old).0.document, cached(&fresh).0.document);
    assert_eq!(
        *after_sources.trace.lock().unwrap(),
        ["correlation", "load", "render"]
    );
}

/// A stable provider fingerprint cannot hide a loader's different ad value.
#[test]
fn unselected_ad_creatives_and_placements_never_reach_the_renderer() {
    let selected_ad = super::snapshot_json::validate_snapshot_json(fixture_snapshot(HOME))
        .unwrap()
        .ad()
        .unwrap()
        .creative
        .clone()
        .unwrap();
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let BrowserDocumentAdmission::Public(plan) = route("ferry.fyi", "/", true) else {
        panic!("fixture must admit the site-wide ad route");
    };
    let wire = std::str::from_utf8(HOME).unwrap();
    for (expected_failure, candidate) in [
        (false, wire.to_owned()),
        (
            true,
            wire.replace(
                "\"campaignId\":\"fixture\"",
                "\"campaignId\":\"another-fixture\"",
            ),
        ),
        (
            true,
            wire.replace(
                "\"placementKey\":\"home\"",
                "\"placementKey\":\"another-fixture\"",
            ),
        ),
    ] {
        let mut sources = SourceFixture::new("https://ferry.fyi/", candidate, VALID_RESULT);
        sources.selected_ad = Some(selected_ad.clone());
        let cache = cache("https://ferry.fyi", &template);
        let runtime = runtime("https://ferry.fyi", &cache, &sources);
        let result = runtime.load(DocumentLoad::Public(&plan));
        if expected_failure {
            let BrowserDocumentLoadResult::Public(PublicDocumentFillResult::Failed { metadata }) =
                result
            else {
                panic!("incorrectly admitted a different ad value");
            };
            assert_eq!(
                metadata.error_class,
                Some(DocumentFillErrorClass::Integrity)
            );
            assert_eq!(metadata.render_count, 0);
            assert!(!sources.trace.lock().unwrap().contains(&"render"));
            assert_eq!(cache.sizes().dynamic + cache.sizes().static_entries, 0);
        } else {
            assert_eq!(cached(&result).1.cache_outcome, CacheOutcome::Miss);
            assert!(sources.trace.lock().unwrap().contains(&"render"));
        }
    }
}
