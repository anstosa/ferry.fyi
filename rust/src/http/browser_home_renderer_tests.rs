//! Exercise a real pure Node render fed by the admitted Rust home snapshot.

use super::super::{
    assert_marker,
    browser_navigation::{
        BrowserNavigationDocument, BrowserNavigationInput, plan_browser_navigation,
        run_browser_document,
    },
    browser_navigation_wait::NavigationResult,
    snapshot_fixed_routes::FixedEditorial,
    snapshot_home::{HomeAnnouncement, HomeNotices, HomeTerminalLocation, HomeTerminalSummary},
    snapshot_home_loader::{
        HomeCollectionView, HomeSnapshotServices, HomeSourceReadFailure, load_home_route_snapshot,
    },
    snapshot_public_loader::load_public_snapshot,
    supervisor::ProvisionalFixtureRendererSupervisor,
};
use super::{fixed_renderer_tests::fixture_launch, *};
use std::sync::atomic::{AtomicUsize, Ordering};

const HOST: &str = "ferry.fyi";
const ORIGIN: &str = "https://ferry.fyi";
const TERMINALS: &[HomeTerminalSummary<'static>] = &[HomeTerminalSummary {
    source_key: "5",
    abbreviation: "CLI",
    id: "5",
    name: "Isolated Clinton",
    location: HomeTerminalLocation {
        address: None,
        latitude: 47.976_245_333_11,
        link: None,
        longitude: -122.343_054_101_13,
    },
}];
const NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[HomeAnnouncement {
        body: "Isolated sailing notice body",
        id: "isolated-notice",
        title: "Isolated sailing notice",
    }],
    maintenance_enabled: false,
    maintenance_message: "",
};

struct AdFixture {
    fingerprint: String,
    creative: Option<AdCampaignCreative>,
    collections_available: bool,
    rotate_after_render: Option<AdCampaignCreative>,
}

struct HomeRendererSources {
    state: Mutex<AdFixture>,
    child: Mutex<ProvisionalFixtureRendererSupervisor>,
    trace: Mutex<Vec<&'static str>>,
    correlation: AtomicUsize,
}

impl HomeRendererSources {
    /// Record only effect kinds, never source values or opaque errors.
    fn record(&self, effect: &'static str) {
        self.trace.lock().unwrap().push(effect);
    }

    /// Transfer the effects observed by the previous navigation.
    fn take_trace(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.trace.lock().unwrap())
    }
}

impl HomeSnapshotServices for HomeRendererSources {
    type Collections = HomeCollectionView<'static>;

    /// Supply both completed inert public collection reads through the exact seam.
    fn read_home_collections(&self) -> Result<Self::Collections, HomeSourceReadFailure> {
        self.record("collections");
        // let the fixture fail this source without exposing prior cached HTML
        if !self.state.lock().unwrap().collections_available {
            return Err(HomeSourceReadFailure);
        }
        Ok(HomeCollectionView {
            terminals: TERMINALS,
            notices: NOTICES,
        })
    }

    /// Distinguish the later feature read from the paired collection port.
    fn read_home_leaderboards_enabled(&self) -> Result<bool, HomeSourceReadFailure> {
        self.record("features");
        Ok(true)
    }
}

impl BrowserDocumentSources for HomeRendererSources {
    /// Keep the content attempt within one reviewed Pacific refresh window.
    fn clock_millis(&self) -> i64 {
        CLOCK
    }

    /// Keep the separately owned ad serving clock distinct from snapshot time.
    fn serving_clock_millis(&self) -> i64 {
        CLOCK + 100
    }

    /// A null creative still requires an authoritative serving adapter.
    fn ad_serving_available(&self) -> bool {
        true
    }

    /// Select the configured exact creative or authoritative null.
    fn resolve_ad_serving_state(
        &self,
        placement: &str,
        serving_at: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError> {
        assert_eq!(placement, "home");
        assert_eq!(serving_at, CLOCK + 100);
        self.record("ad");
        let state = self.state.lock().unwrap();
        Ok(AdServingState {
            creative: state.creative.clone().map(|value| AdServingCreative {
                placement_key: placement.into(),
                value,
            }),
            fingerprint: state.fingerprint.clone(),
            placement_key: placement.into(),
        })
    }

    /// Compose the real typed home loader without injecting ready-made JSON.
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        let matched = match request.selected {
            DocumentLoad::Public(plan) => &plan.matched,
            DocumentLoad::NotFound(plan) => &plan.matched,
        };
        assert_eq!(
            request.canonical_url,
            format!("{ORIGIN}{}", matched.canonical_path)
        );
        assert_eq!(request.rendered_at_ms, CLOCK as u64);
        self.record("load");
        load_public_snapshot(
            request,
            ad,
            FixedEditorial {
                content_revision: "one-release-owned-projection",
                published_at: None,
                version: "isolated-fixture-release",
            },
            |request, ad| load_home_route_snapshot(request, ad, self),
            |_| panic!("home must not start Today sources"),
        )
    }

    /// Avoid retaining a correlation when no actual fill is attempted.
    fn next_correlation_id(&self) -> String {
        self.record("correlation");
        let id = self.correlation.fetch_add(1, Ordering::Relaxed);
        format!("home-snapshot:{id}")
    }

    /// Submit the full Rust-owned snapshot to the exact existing fixture process.
    fn render(&self, correlation: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        self.record("render");
        let response = self.child.lock().unwrap().render(correlation, input);
        let mut state = self.state.lock().unwrap();
        // allow the next serving check to see a genuine state change
        if let Some(creative) = state.rotate_after_render.take() {
            state.fingerprint = "d".repeat(64);
            state.creative = Some(creative);
        }
        response
    }
}

/// Use the real browser admission path while discarding the irrelevant query.
fn navigate(
    runtime: &BrowserDocumentRuntime<'_, HomeRendererSources>,
    path: &str,
) -> NavigationResult<BrowserNavigationDocument> {
    NavigationResult::Ready(settle(run_browser_document(
        BrowserNavigationInput {
            url: url(HOST, path, "?token=private-request-canary"),
            effective_origin: ORIGIN,
            ssr_enabled: true,
        },
        &mut Store::default(),
        runtime,
    )))
}

/// Prepare one exact authorized creative without a live campaign lookup.
fn creative(campaign_id: &str, headline: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Isolated advertiser".into(),
        body: "Isolated campaign body".into(),
        campaign_id: campaign_id.into(),
        headline: headline.into(),
        placement_key: "home".into(),
        target_url: "https://ferry.fyi/about".into(),
    }
}

/// Observe actual HTML/conditional requests and fail closed across serving changes.
#[test]
fn home_uses_selected_ad_and_retains_only_current_dynamic_variant() {
    let root = std::env::current_dir().unwrap();
    let sources = HomeRendererSources {
        state: Mutex::new(AdFixture {
            fingerprint: "a".repeat(64),
            creative: None,
            collections_available: true,
            rotate_after_render: None,
        }),
        child: Mutex::new(
            ProvisionalFixtureRendererSupervisor::spawn(fixture_launch(&root)).unwrap(),
        ),
        trace: Mutex::default(),
        correlation: AtomicUsize::new(0),
    };
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let cache = cache(ORIGIN, &template);
    let runtime = BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized(ORIGIN).unwrap(),
        cache: &cache,
        cache_enabled: true,
        sources: &sources,
    };
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);
    let get = BrowserSsrRequest {
        method: "GET",
        accept: None,
        freshness: Freshness::default(),
    };
    let first = navigate(&runtime, "/");
    let BrowserSsrOutcome::Send(cold) = plan_browser_navigation(get, &first, &markers) else {
        panic!("home must render with an authoritative null ad");
    };
    assert_eq!(cold.status, 200);
    let html = std::str::from_utf8(cold.body.as_deref().unwrap()).unwrap();
    assert!(html.contains("Rendered /"));
    assert!(html.contains(r#""creative":null,"placementKey":"home""#));
    assert!(html.contains("Isolated Clinton"));
    assert!(html.contains("47.97624533311"));
    assert!(html.contains("Isolated sailing notice"));
    assert!(html.contains(r#""leaderboardsEnabled":true"#));
    assert!(!html.contains("private-request-canary"));
    let cold_trace = [
        "ad",
        "correlation",
        "load",
        "collections",
        "features",
        "render",
        "ad",
    ];
    assert_eq!(sources.take_trace(), cold_trace);
    assert_eq!(cache.sizes().dynamic, 1);

    let revalidate = BrowserSsrRequest {
        freshness: Freshness {
            if_none_match: cold.etag,
            ..Default::default()
        },
        ..get
    };
    let warm = navigate(&runtime, "/");
    let BrowserSsrOutcome::Send(warm) = plan_browser_navigation(revalidate, &warm, &markers) else {
        panic!("warm home document should revalidate");
    };
    assert_eq!(warm.status, 304);
    assert_eq!(warm.etag, cold.etag);
    assert_eq!(sources.take_trace(), ["ad"]);

    {
        let mut state = sources.state.lock().unwrap();
        state.fingerprint = "b".repeat(64);
        state.creative = Some(creative(
            "isolated-campaign",
            "New authorized home creative",
        ));
        state.collections_available = false;
    }
    let rejected = navigate(&runtime, "/");
    let BrowserSsrOutcome::Send(rejected) = plan_browser_navigation(get, &rejected, &markers)
    else {
        panic!("failed collections must yield only the safe failure marker");
    };
    assert_marker(rejected, 503, "failure", Some(30));
    assert_eq!(
        sources.take_trace(),
        ["ad", "correlation", "load", "collections"]
    );

    sources.state.lock().unwrap().collections_available = true;
    let changed = navigate(&runtime, "/");
    let BrowserSsrOutcome::Send(changed) = plan_browser_navigation(revalidate, &changed, &markers)
    else {
        panic!("changed authorized creative must render anew");
    };
    assert_eq!(changed.status, 200);
    assert_ne!(changed.etag, cold.etag);
    let changed_html = std::str::from_utf8(changed.body.as_deref().unwrap()).unwrap();
    assert!(changed_html.contains("New authorized home creative"));
    assert!(changed_html.contains("isolated-campaign"));
    assert!(!changed_html.contains("private-request-canary"));
    assert_eq!(sources.take_trace(), cold_trace);
    assert_eq!(cache.sizes().dynamic, 1);

    {
        let mut state = sources.state.lock().unwrap();
        state.fingerprint = "c".repeat(64);
        state.creative = Some(creative("revoked-campaign", "Revoked during render"));
        state.rotate_after_render = Some(creative("replacement-campaign", "Replacement home ad"));
    }
    let rotated = navigate(&runtime, "/");
    let BrowserSsrOutcome::Send(rotated) = plan_browser_navigation(get, &rotated, &markers) else {
        panic!("one changed creative should retry the whole fill");
    };
    assert_eq!(rotated.status, 200);
    let rotated_html = std::str::from_utf8(rotated.body.as_deref().unwrap()).unwrap();
    assert!(rotated_html.contains("Replacement home ad"));
    assert!(!rotated_html.contains("Revoked during render"));
    assert_eq!(sources.take_trace(), cold_trace.repeat(2));
    assert_eq!(cache.sizes().dynamic, 1);

    let fixed = navigate(&runtime, "/tickets");
    let BrowserSsrOutcome::Send(fixed) = plan_browser_navigation(get, &fixed, &markers) else {
        panic!("same dispatcher must handle its static producer");
    };
    assert_eq!(fixed.status, 200);
    let fixed_html = std::str::from_utf8(fixed.body.as_deref().unwrap()).unwrap();
    assert!(fixed_html.contains("Rendered /tickets"));
    assert!(fixed_html.contains("one-release-owned-projection"));
    assert_eq!(sources.take_trace(), ["correlation", "load", "render"]);
    assert_eq!(
        (cache.sizes().static_entries, cache.sizes().dynamic),
        (1, 1)
    );

    let unsupported = navigate(&runtime, "/leaderboards");
    let BrowserSsrOutcome::Send(unsupported) = plan_browser_navigation(get, &unsupported, &markers)
    else {
        panic!("unimplemented dynamic route must fail closed");
    };
    assert_marker(unsupported, 503, "failure", Some(30));
    assert_eq!(sources.take_trace(), ["correlation", "load"]);

    let BrowserDocumentAdmission::Public(plan) = route(HOST, "/", true) else {
        panic!("fixture must admit home");
    };
    let load = SnapshotLoad {
        selected: DocumentLoad::Public(&plan),
        canonical_url: "https://ferry.fyi/",
        rendered_at_ms: CLOCK as u64,
    };
    assert!(matches!(
        load_home_route_snapshot(load, None, &sources),
        Err(SnapshotLoadFailure::Integrity)
    ));
    let mut bad_binding = plan.ad_placement_binding.clone().unwrap();
    bad_binding.route_identity.canonical_path = "/tickets".into();
    assert!(matches!(
        load_home_route_snapshot(
            load,
            Some(EffectiveAdServingBinding {
                canonical: &bad_binding,
                creative: None,
                fingerprint: "",
            }),
            &sources,
        ),
        Err(SnapshotLoadFailure::Integrity)
    ));
    assert!(sources.take_trace().is_empty());
    assert_eq!(sources.correlation.load(Ordering::Relaxed), 7);
    let mut child = sources.child.into_inner().unwrap();
    child.shutdown().unwrap();
    assert!(child.is_reaped());
}
