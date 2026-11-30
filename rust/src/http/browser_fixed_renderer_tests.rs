//! Exercise Rust-produced fixed snapshots through the real pure Node fixture.

use super::super::{
    browser_navigation::{BrowserNavigationInput, plan_browser_navigation, run_browser_document},
    browser_navigation_wait::NavigationResult,
    snapshot_fixed_loader::load_fixed_route_snapshot,
    snapshot_fixed_routes::FixedEditorial,
    supervisor::{
        EXPECTED_OPERATION_MANIFEST_VERSION, ProvisionalRendererLaunch,
        restart::{RendererAvailability, SharedProvisionalRenderer},
    },
};
use super::*;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

const NODE: &str = "/home/ubuntu/n/bin/node";
const EDITORIAL: FixedEditorial<'static> = FixedEditorial {
    content_revision: "isolated-fixture-revision",
    published_at: Some("2026-03-01T00:00:00.000Z"),
    version: "isolated-fixture-release",
};

struct PureRendererSources {
    loader_calls: AtomicUsize,
    frames: AtomicUsize,
    correlation: AtomicUsize,
    child: SharedProvisionalRenderer,
}

impl BrowserDocumentSources for PureRendererSources {
    /// Use a deterministic content-clock instant for the entire fixture.
    fn clock_millis(&self) -> i64 {
        CLOCK
    }

    /// Neither supported fixed route can need an ad clock.
    fn serving_clock_millis(&self) -> i64 {
        panic!("fixed route reached an ad clock");
    }

    /// Deliberately install no serving adapter on the fixture.
    fn ad_serving_available(&self) -> bool {
        false
    }

    /// Prove no placement is resolved by this producer.
    fn resolve_ad_serving_state(
        &self,
        _placement: &str,
        _now: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError> {
        panic!("fixed route reached an ad lookup");
    }

    /// Build selected snapshots from Rust fields, not expected JSON fixtures.
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.loader_calls.fetch_add(1, Ordering::Relaxed);
        assert!(ad.is_none());
        let editorial = match request.selected {
            DocumentLoad::NotFound(_) => None,
            DocumentLoad::Public(_) => Some(EDITORIAL),
        };
        load_fixed_route_snapshot(request, editorial)
    }

    /// Keep fixture frame identifiers independent from request data.
    fn next_correlation_id(&self) -> String {
        let id = self.correlation.fetch_add(1, Ordering::Relaxed);
        format!("fixed-snapshot:{id}")
    }

    /// Exchange one validated envelope with the exact pure Node fixture.
    fn render(&self, correlation_id: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.child.render(correlation_id, input)
    }
}

/// Launch only the existing bounded fixture process, never the application or production target.
pub(super) fn fixture_launch(root: &Path) -> ProvisionalRendererLaunch {
    // bind the same explicit fixture release and canonical manifest to both process and supervisor
    let build_identity = "p8-browser-fixture";
    ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            root.join("scripts/register-esbuild.js").into_os_string(),
            OsString::from("ssr/renderer/testProcessEntry.ts"),
            root.join("server/ssr/renderer/testRendererArtifact.ts")
                .into_os_string(),
            OsString::from(build_identity),
            OsString::from(EXPECTED_OPERATION_MANIFEST_VERSION),
        ],
        build_identity.to_owned(),
        root.join("server"),
        64,
        Duration::from_secs(10),
        Duration::from_secs(10),
    )
}

/// Enter the actual browser navigation path with HTTP data retained by the fixture.
fn navigate(
    runtime: &BrowserDocumentRuntime<'_, PureRendererSources>,
    host: &str,
    origin: &str,
    path: &str,
    enabled: bool,
) -> super::super::browser_navigation::BrowserNavigationDocument {
    settle(run_browser_document(
        BrowserNavigationInput {
            url: url(host, path, "?token=private-request-canary"),
            effective_origin: origin,
            ssr_enabled: enabled,
        },
        &mut Store::default(),
        runtime,
    ))
}

// prove an unavailable renderer keeps the public failure response without starting a child
#[test]
fn cold_renderer_uses_the_existing_unavailable_marker() {
    const HOST: &str = "ferry.fyi";
    const ORIGIN: &str = "https://ferry.fyi";
    let root = std::env::current_dir().unwrap();
    let sources = PureRendererSources {
        child: SharedProvisionalRenderer::new(fixture_launch(&root)),
        loader_calls: AtomicUsize::new(0),
        frames: AtomicUsize::new(0),
        correlation: AtomicUsize::new(0),
    };
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let cache = cache(ORIGIN, &template);
    let runtime = BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized(ORIGIN).unwrap(),
        cache: &cache,
        cache_enabled: true,
        sources: &sources,
    };
    let pending = NavigationResult::Ready(navigate(&runtime, HOST, ORIGIN, "/tickets", true));
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(
        BrowserSsrRequest {
            method: "GET",
            accept: None,
            freshness: Freshness::default(),
        },
        &pending,
        &markers,
    ) else {
        panic!("cold fixture must serve the standard failure marker");
    };
    super::super::assert_marker(response, 503, "failure", Some(30));
    assert_eq!(cache.sizes().static_entries, 0);
    assert_eq!(
        sources.child.try_availability(),
        Ok(RendererAvailability::Cold),
    );
}

/// Exercise both neutral 404s, ticket guidance and every static editorial document.
#[test]
fn rust_fixed_snapshots_cross_real_node_validation_and_keep_cache_semantics() {
    let root = std::env::current_dir().unwrap();
    let child = SharedProvisionalRenderer::new(fixture_launch(&root));
    assert_eq!(child.poll_startup().unwrap(), RendererAvailability::Ready);
    let sources = PureRendererSources {
        child,
        loader_calls: AtomicUsize::new(0),
        frames: AtomicUsize::new(0),
        correlation: AtomicUsize::new(0),
    };
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let get = BrowserSsrRequest {
        method: "GET",
        accept: None,
        freshness: Freshness::default(),
    };
    // a neutral 404 must survive disabled SSR without reusing attempted path or query
    for (host, origin) in [
        ("ferry.fyi", "https://ferry.fyi"),
        ("howmanyboats.today", "https://howmanyboats.today"),
    ] {
        let cache = cache(origin, &template);
        let runtime = BrowserDocumentRuntime {
            origin: RenderOrigin::from_normalized(origin).unwrap(),
            cache: &cache,
            cache_enabled: true,
            sources: &sources,
        };
        let ready = NavigationResult::Ready(navigate(
            &runtime,
            host,
            origin,
            "/fixture-unmapped-private-path",
            false,
        ));
        let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get, &ready, &markers)
        else {
            panic!("fixture must emit the rendered 404");
        };
        assert_eq!(response.status, 404, "neutral 404 for {host}");
        assert_eq!(response.headers.robots, Some("noindex, noarchive"));
        let body = response.body.unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        assert!(html.contains("Rendered /404"));
        assert!(html.contains("ferry-fyi-public-ssr-snapshot"));
        assert!(html.contains("2026-03-31T23:33:20.000Z"));
        assert!(html.contains(&format!(r#""hostProfile":"{host}""#)));
        assert!(!html.contains("rel=\"canonical\""));
        assert!(!html.contains("fixture-unmapped-private-path"));
        assert!(!html.contains("private-request-canary"));
        assert_eq!(cache.sizes().static_entries, 0);
    }
    const HOST: &str = "ferry.fyi";
    const ORIGIN: &str = "https://ferry.fyi";
    let cache = cache(ORIGIN, &template);
    let runtime = BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized(ORIGIN).unwrap(),
        cache: &cache,
        cache_enabled: true,
        sources: &sources,
    };
    let first = NavigationResult::Ready(navigate(&runtime, HOST, ORIGIN, "/tickets", true));
    let BrowserSsrOutcome::Send(ticket) = plan_browser_navigation(get, &first, &markers) else {
        panic!("fixture must render ticket guidance");
    };
    assert_eq!(ticket.status, 200);
    let html = std::str::from_utf8(ticket.body.as_deref().unwrap()).unwrap();
    assert!(html.contains("Rendered /tickets"));
    assert!(html.contains("Ferry tickets"));
    assert!(html.contains("isolated-fixture-release"));
    assert!(!html.contains("private-request-canary"));
    let etag = ticket.etag.unwrap();
    let warm = NavigationResult::Ready(navigate(&runtime, HOST, ORIGIN, "/tickets", true));
    let BrowserSsrOutcome::Send(revalidated) = plan_browser_navigation(
        BrowserSsrRequest {
            freshness: Freshness {
                if_none_match: Some(etag),
                ..Default::default()
            },
            ..get
        },
        &warm,
        &markers,
    ) else {
        panic!("warm ticket render must support conditional GET");
    };
    assert_eq!(revalidated.status, 304);
    assert_eq!(revalidated.etag, Some(etag));
    assert!(revalidated.body.is_none());
    // neither snapshot construction nor correlated IPC repeats on warm ticket access
    assert_eq!(sources.loader_calls.load(Ordering::Relaxed), 3);
    assert_eq!(sources.frames.load(Ordering::Relaxed), 3);
    assert_eq!(sources.correlation.load(Ordering::Relaxed), 3);
    const EDITORIAL_ROUTES: [&str; 8] = [
        "/about",
        "/data-sources",
        "/forecasting",
        "/install",
        "/privacy",
        "/support",
        "/supporter",
        "/terms",
    ];
    // each supported static route must reach Node with only its canonical payload
    for path in EDITORIAL_ROUTES {
        let document = NavigationResult::Ready(navigate(&runtime, HOST, ORIGIN, path, true));
        let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get, &document, &markers)
        else {
            panic!("editorial document should render");
        };
        assert_eq!(response.status, 200, "editorial publish for {path}");
        let body = response.body.unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        assert!(html.contains(&format!("Rendered {path}")));
        assert!(html.contains("isolated-fixture-revision"));
        assert!(!html.contains("private-request-canary"));
    }
    assert_eq!(cache.sizes().static_entries, 1 + EDITORIAL_ROUTES.len());
    let frames = 3 + EDITORIAL_ROUTES.len();
    assert_eq!(sources.frames.load(Ordering::Relaxed), frames);
    let unsupported =
        NavigationResult::Ready(navigate(&runtime, HOST, ORIGIN, "/leaderboards", true));
    let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get, &unsupported, &markers)
    else {
        panic!("unsupported source composition must not render");
    };
    super::super::assert_marker(response, 503, "failure", Some(30));
    assert_eq!(cache.sizes().dynamic, 0);
    assert_eq!(sources.loader_calls.load(Ordering::Relaxed), frames + 1);
    assert_eq!(sources.frames.load(Ordering::Relaxed), frames);
    // reap the exact fixture child after proving warm response skipped IPC
    sources.child.shutdown().unwrap();
    assert_eq!(
        sources.child.try_availability(),
        Ok(RendererAvailability::Closed)
    );
}
