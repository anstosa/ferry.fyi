use super::*;
use crate::ssr::{
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::DocumentLoad,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, StaticTerminalResolver, classify_public_route_pure,
    },
    snapshot_fixed_loader::load_fixed_route_snapshot,
};
use std::sync::Mutex;

const EDITORIAL: FixedEditorial<'static> = FixedEditorial {
    content_revision: "fixture-revision",
    published_at: None,
    version: "fixture-release",
};
const CLOCK: u64 = 1_775_000_000_000;

#[derive(Default)]
struct Loaders {
    trace: Mutex<Vec<&'static str>>,
}

impl Loaders {
    /// record the actual selected dynamic owner before returning a held source outage
    fn unavailable(&self, name: &'static str) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.trace.lock().unwrap().push(name);
        Err(SnapshotLoadFailure::Unavailable)
    }
}

impl PendingPublicSnapshotLoaders for Loaders {
    /// execute the actual accepted fixed loader with the supplied editorial state
    fn load_fixed(
        &self,
        request: SnapshotLoad<'_>,
        editorial: Option<FixedEditorial<'_>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.trace.lock().unwrap().push("fixed");
        load_fixed_route_snapshot(request, editorial)
    }
    /// observe the exact dynamic home owner
    fn load_home(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("home")
    }
    /// observe the exact today owner
    fn load_today(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("today")
    }
    /// observe the exact leaderboard owner
    fn load_leaderboard(
        &self,
        _: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("leaderboard")
    }
    /// observe the exact camera owner
    fn load_camera(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("camera")
    }
    /// observe the exact schedule owner
    fn load_schedule(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("schedule")
    }
    /// observe the exact map owner
    fn load_map(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("map")
    }
    /// observe the exact fare owner
    fn load_fare(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("fare")
    }
    /// observe the exact alert owner
    fn load_alert(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("alert")
    }
    /// observe the exact terminal details owner
    fn load_terminal_details(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.unavailable("terminal")
    }
}

#[derive(Default)]
struct Ports {
    trace: Mutex<Vec<String>>,
}
impl BrowserApplicationDocumentPorts for Ports {
    /// return an independent held content clock
    fn content_clock_millis(&self) -> i64 {
        CLOCK as i64
    }
    /// return the separate held serving clock
    fn serving_clock_millis(&self) -> i64 {
        CLOCK as i64 + 1
    }
    /// expose the fixture's serving owner availability
    fn ad_serving_available(&self) -> bool {
        true
    }
    /// retain actual generated public creative state and source fingerprint
    fn resolve_public_ad(
        &self,
        placement_key: &str,
        now: i64,
    ) -> Result<PublicAdServingState, AdServingReadError> {
        self.trace
            .lock()
            .unwrap()
            .push(format!("ad:{placement_key}:{now}"));
        Ok(PublicAdServingState {
            fingerprint: "f".repeat(64),
            placement_key: placement_key.into(),
            creative: Some(AdCampaignCreative {
                advertiser_name: "Fixture".into(),
                body: "Body".into(),
                campaign_id: "campaign".into(),
                headline: "Headline".into(),
                placement_key: placement_key.into(),
                target_url: "https://example.com/".into(),
            }),
        })
    }
    /// observe correlation allocation
    fn next_correlation_id(&self) -> String {
        self.trace.lock().unwrap().push("correlation".into());
        "fixture:1".into()
    }
}

#[derive(Default)]
struct Renderer {
    trace: Mutex<Vec<String>>,
    render_success: bool,
}

impl BrowserApplicationRenderer for Renderer {
    /// observe validated bytes without launching a renderer
    fn render_document(
        &self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.trace
            .lock()
            .unwrap()
            .push(format!("render:{correlation_id}:{}", input.len()));
        // retain the existing failing fixture unless the complete navigation opts into a reply
        if self.render_success {
            Ok(RenderReply::ResultJson(
                br#"{"html":"<main>fixture</main>","mode":"snapshot"}"#.to_vec(),
            ))
        } else {
            Ok(RenderReply::RenderFailed)
        }
    }
}

/// use the real route selector to construct an admitted fixture plan
fn plan(path: &str) -> PublicDocumentPlan {
    let matched = match classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    ) {
        CanonicalResolution::Eligible(value)
        | CanonicalResolution::Private(value)
        | CanonicalResolution::Redirect { matched: value, .. } => value,
        CanonicalResolution::Unknown => panic!("known fixture route"),
    };
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// construct one exact source request
fn request<'a>(plan: &'a PublicDocumentPlan, url: &'a str) -> SnapshotLoad<'a> {
    SnapshotLoad {
        selected: DocumentLoad::Public(plan),
        canonical_url: url,
        rendered_at_ms: CLOCK,
    }
}

/// prove the runtime adapter reaches actual fixed bytes and preserves owner failures without fallback
#[test]
fn source_dispatch_connects_fixed_and_dynamic_owners() {
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer::default();
    let sources = BrowserApplicationDocumentSources::new(&loaders, &ports, &renderer, EDITORIAL);
    let fixed = plan("/about");
    let url = "https://ferry.fyi/about";
    assert_eq!(
        sources.load_snapshot(request(&fixed, url), None),
        load_fixed_route_snapshot(request(&fixed, url), Some(EDITORIAL))
    );
    let today = plan("/today");
    assert_eq!(
        sources.load_snapshot(request(&today, "https://ferry.fyi/today"), None),
        Err(SnapshotLoadFailure::Unavailable)
    );
    // missing canonical ad binding rejects home before invoking a dynamic owner
    let home = plan("/");
    assert_eq!(
        sources.load_snapshot(request(&home, "https://ferry.fyi/"), None),
        Err(SnapshotLoadFailure::Integrity)
    );
    assert_eq!(*loaders.trace.lock().unwrap(), ["fixed", "today"]);
    assert!(ports.trace.lock().unwrap().is_empty());
    assert!(renderer.trace.lock().unwrap().is_empty());
}

/// preserve separate clocks, actual creative custody and the held renderer port
#[test]
fn source_ports_preserve_exact_ad_binding_and_renderer_identity() {
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer::default();
    let sources = BrowserApplicationDocumentSources::new(&loaders, &ports, &renderer, EDITORIAL);
    assert_eq!(sources.clock_millis(), CLOCK as i64);
    assert_eq!(sources.serving_clock_millis(), CLOCK as i64 + 1);
    assert!(sources.ad_serving_available());
    let state = sources
        .resolve_ad_serving_state("home", CLOCK as i64 + 1)
        .unwrap();
    assert_eq!(state.placement_key, "home");
    assert_eq!(state.fingerprint, "f".repeat(64));
    let creative = state.creative.unwrap();
    assert_eq!(creative.placement_key, "home");
    assert_eq!(creative.value.placement_key, "home");
    let correlation = sources.next_correlation_id();
    assert_eq!(
        sources.render(&correlation, b"fixture"),
        Ok(RenderReply::RenderFailed)
    );
    assert_eq!(
        *ports.trace.lock().unwrap(),
        [format!("ad:home:{}", CLOCK + 1), "correlation".into()]
    );
    assert_eq!(*renderer.trace.lock().unwrap(), ["render:fixture:1:7"]);
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
use crate::http::{
    buffered_response_writer::tests::production_security_suffix, http_security::HttpSecurityPolicy,
};
use crate::{
    http::{
        browser_navigation::{BrowserDeadlineSignal, BrowserNavigationError},
        browser_ssr_response::MarkerSources,
        buffered_response_writer::{
            BufferedHeaderName as Name, BufferedHeaderValue as Value,
            tests::{Event, Sink},
        },
        probe_web_ingress::tests::fixture_browser_navigation,
    },
    ssr::{
        canonical_resolver::CanonicalTerminalRow,
        render_request::{PreparedRenderTemplate, RenderOrigin},
    },
};
use std::{
    cell::{Cell, RefCell},
    future::{Future, ready},
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
};

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
use crate::http::{
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    freshness::Freshness,
    http_ingress_root_application::{
        HttpIngressResponseContext, HttpIngressRootOutcome, execute_http_ingress_root,
    },
    http_ingress_root_execution::{WebHttpBodyPreparation, prepare_bound_http_web},
    ingress_dispatch::IngressRequest,
    probe_web_ingress::tests::{
        Assets as StaticAssets, Browser as StaticBrowser, Policy as StaticPolicy,
        fixture_static_request, no_codec,
    },
};
#[cfg(ferry_renderer_linux_fixture)]
use crate::ssr::supervisor::{
    EXPECTED_OPERATION_MANIFEST_VERSION, ProvisionalRendererLaunch, restart::RendererAvailability,
};
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
use crate::ssr::{
    snapshot_home::{HomeAnnouncement, HomeNotices, HomeTerminalLocation, HomeTerminalSummary},
    snapshot_home_loader::{
        HomeCollectionView, HomeSnapshotServices, HomeSourceReadFailure, load_home_route_snapshot,
    },
};
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(ferry_renderer_linux_fixture)]
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type FixtureWork<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

#[cfg(ferry_renderer_linux_fixture)]
const NODE: &str = "/home/ubuntu/n/bin/node";
#[cfg(ferry_renderer_linux_fixture)]
const APPLICATION_RENDER_TEMPLATE: &str =
    "<!doctype html><html><head></head><body><div id=\"root\">fallback</div></body></html>";
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
const HOME_TERMINALS: &[HomeTerminalSummary<'static>] = &[HomeTerminalSummary {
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
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
const HOME_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[HomeAnnouncement {
        body: "Isolated sailing notice body",
        id: "isolated-notice",
        title: "Isolated sailing notice",
    }],
    maintenance_enabled: false,
    maintenance_message: "",
};

#[derive(Default)]
struct Turns<'a> {
    retained: RefCell<Option<FixtureWork<'a>>>,
    starts: Cell<usize>,
    arms: Cell<usize>,
    clears: Cell<usize>,
    expire: bool,
    reject: bool,
}

impl<'a> BrowserNavigationTasks<'a> for Turns<'a> {
    /// accept one fixture task and either run it now or retain it beyond the waiter
    fn start(
        &self,
        work: impl Future<Output = ()> + Send + 'a,
    ) -> Result<(), BrowserNavigationError> {
        self.starts.set(self.starts.get() + 1);
        // a rejected task never admits document work
        if self.reject {
            return Err(BrowserNavigationError);
        }
        // retain work on deadline tests without letting the HTTP waiter poll it
        if self.expire {
            assert!(self.retained.borrow_mut().replace(Box::pin(work)).is_none());
        } else {
            settle(work);
        }
        Ok(())
    }
}
impl BrowserNavigationTimer for Turns<'_> {
    type Registration = ();
    /// fire the deterministic virtual deadline only when selected by the fixture
    fn arm_unreferenced(
        &self,
        after: u64,
        signal: BrowserDeadlineSignal,
    ) -> Result<(), BrowserNavigationError> {
        assert_eq!(after, 15_000);
        self.arms.set(self.arms.get() + 1);
        // the deadline is independent of the retained worker
        if self.expire {
            assert!(signal.fire());
        }
        Ok(())
    }
    /// observe one cleanup of the exact fixture timer
    fn clear(&self, _: ()) {
        self.clears.set(self.clears.get() + 1);
    }
}

#[derive(Default)]
struct Terminals;
impl CanonicalTerminalStore for Terminals {
    type Error = ();
    /// return an inert empty collection for routes that require canonical lookup
    fn load_terminals(
        &mut self,
    ) -> impl Future<Output = Result<Vec<CanonicalTerminalRow>, ()>> + Send {
        ready(Ok(Vec::new()))
    }
}

/// poll a fixture whose task and timer ports settle synchronously
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}

/// bind the exact effective origin used by the real ingress fixture
fn input(pathname: &str) -> BrowserNavigationInput<'_> {
    BrowserNavigationInput {
        url: ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname,
            raw_search: "",
        },
        effective_origin: "http://ferry.fyi",
        ssr_enabled: true,
    }
}

/// retain a private query canary only at sealed ingress before canonical admission
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn built_home_input() -> BrowserNavigationInput<'static> {
    BrowserNavigationInput {
        url: ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/",
            raw_search: "?token=private-request-canary",
        },
        effective_origin: "https://ferry.fyi",
        ssr_enabled: true,
    }
}

/// carry one immutable request head through root and body preparation into static custody
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn prepare_root_web_static<'request>(
    method: &'request str,
    target: &'request str,
    context: HttpIngressResponseContext<'request>,
    sink: &mut Sink,
) -> crate::http::probe_web_ingress::BoundWebStatic<'request> {
    let outcome = execute_http_ingress_root(
        IngressRequest {
            production: true,
            transport: PeerTransport::Direct { tls: true },
            method,
            target,
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        },
        context,
        &HttpSecurityPolicy::default(),
        &ReadinessCoordinator::new(),
        Instant::now(),
        sink,
    )
    .expect("root web ingress");
    // only the original web fallback may proceed into global body preparation
    let HttpIngressRootOutcome::Web(body) = outcome else {
        panic!("fixture request did not retain web body ownership");
    };
    assert_eq!(body.context().accept, context.accept);
    assert_eq!(
        body.context().freshness.if_none_match,
        context.freshness.if_none_match
    );
    let metadata = BodyMeta {
        has_body: false,
        application_json: false,
        charset: None,
        declared: DeclaredLength::Absent,
        coding: ContentCoding::Identity,
    };
    // bodyless identity input reaches static without constructing a codec
    let WebHttpBodyPreparation::Static(web) = prepare_bound_http_web(
        body,
        |ingress| {
            assert_eq!(ingress.request().target, target);
            metadata
        },
        no_codec,
    ) else {
        panic!("fixture request did not retain static ownership");
    };
    assert_eq!(web.context().accept, context.accept);
    assert_eq!(
        web.context().freshness.if_none_match,
        context.freshness.if_none_match
    );
    web
}

/// build a release-bound test cache with an inert template
fn document_cache(template: &PreparedRenderTemplate) -> BrowserDocumentCache<'_> {
    BrowserDocumentCache::new(
        RenderOrigin::from_normalized("http://ferry.fyi").unwrap(),
        template,
        Default::default(),
    )
}

/// bind the built home fixture to the same trusted TLS origin as root ingress
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn built_home_document_cache(template: &PreparedRenderTemplate) -> BrowserDocumentCache<'_> {
    BrowserDocumentCache::new(
        RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
        template,
        Default::default(),
    )
}

/// launch only the reviewed pure renderer artifact through the bounded fixture supervisor
#[cfg(ferry_renderer_linux_fixture)]
fn application_renderer_launch(root: &Path) -> ProvisionalRendererLaunch {
    application_renderer_launch_with_artifact(
        root,
        root.join("server/ssr/renderer/testRendererArtifact.ts"),
        "p8-browser-application-fixture",
    )
}

/// bind one explicit renderer artifact to the same isolated framed process entry
#[cfg(ferry_renderer_linux_fixture)]
fn application_renderer_launch_with_artifact(
    root: &Path,
    artifact: PathBuf,
    build_identity: &str,
) -> ProvisionalRendererLaunch {
    ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            root.join("scripts/register-esbuild.js").into_os_string(),
            OsString::from("ssr/renderer/testProcessEntry.ts"),
            artifact.into_os_string(),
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

/// accept only the checker-owned absolute built AppRoot artifact path
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn built_application_renderer_launch(root: &Path) -> ProvisionalRendererLaunch {
    let artifact = PathBuf::from(
        std::env::var_os("FERRY_ISOLATED_APP_RENDERER_ARTIFACT")
            .expect("isolated AppRoot renderer artifact path"),
    );
    assert_eq!(
        artifact.file_name().and_then(|value| value.to_str()),
        Some("entry-server.mjs"),
        "isolated AppRoot renderer artifact name"
    );
    let built_directory = artifact.parent().expect("built renderer directory");
    assert_eq!(
        built_directory.file_name().and_then(|value| value.to_str()),
        Some("built-renderer"),
        "isolated AppRoot renderer build directory"
    );
    let scratch = built_directory
        .parent()
        .expect("renderer scratch directory");
    assert_eq!(
        scratch.parent(),
        Some(Path::new("/dev/shm")),
        "isolated AppRoot renderer scratch parent"
    );
    let scratch_name = scratch
        .file_name()
        .and_then(|value| value.to_str())
        .expect("renderer scratch identifier");
    let scratch_suffix = scratch_name
        .strip_prefix("ferry-app-renderer-")
        .expect("renderer scratch prefix");
    // permit only the bounded temporary-directory alphabet after the fixed prefix
    assert!(
        !scratch_suffix.is_empty()
            && scratch_suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'),
        "isolated AppRoot renderer scratch identifier"
    );
    let metadata = std::fs::symlink_metadata(&artifact).expect("built renderer metadata");
    assert!(
        metadata.file_type().is_file() && !metadata.file_type().is_symlink(),
        "isolated AppRoot renderer must be a regular non-symlink"
    );
    // an unchanged chmod distinguishes a kernel read-only mount from mode bits alone
    let permission_error = std::fs::set_permissions(&artifact, metadata.permissions())
        .expect_err("isolated AppRoot renderer mount must reject chmod");
    assert_eq!(
        permission_error.kind(),
        std::io::ErrorKind::ReadOnlyFilesystem,
        "isolated AppRoot renderer mount must be kernel read-only"
    );
    assert_eq!(
        std::fs::canonicalize(&artifact).expect("canonical built renderer path"),
        artifact,
        "isolated AppRoot renderer path must be canonical"
    );
    application_renderer_launch_with_artifact(
        root,
        artifact,
        "p8-built-browser-application-fixture",
    )
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct BuiltHomeAdState {
    collections_available: bool,
    creative: Option<AdCampaignCreative>,
    fingerprint: String,
    rotate_after_render: Option<AdCampaignCreative>,
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct BuiltHomeFixture {
    correlation: AtomicUsize,
    inputs: Mutex<Vec<Vec<u8>>>,
    state: Mutex<BuiltHomeAdState>,
    trace: Mutex<Vec<&'static str>>,
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl BuiltHomeFixture {
    /// retain only effect kinds for exact cache-transition assertions
    fn record(&self, effect: &'static str) {
        self.trace.lock().unwrap().push(effect);
    }

    /// transfer one completed navigation trace without retaining old events
    fn take_trace(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.trace.lock().unwrap())
    }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct BuiltHomeLoaders<'a>(&'a BuiltHomeFixture);

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl HomeSnapshotServices for BuiltHomeLoaders<'_> {
    type Collections = HomeCollectionView<'static>;

    /// return the stable typed terminal and notice projection when authorized
    fn read_home_collections(&self) -> Result<Self::Collections, HomeSourceReadFailure> {
        self.0.record("collections");
        // source failure must occur before feature or renderer effects
        if !self.0.state.lock().unwrap().collections_available {
            return Err(HomeSourceReadFailure);
        }
        Ok(HomeCollectionView {
            terminals: HOME_TERMINALS,
            notices: HOME_NOTICES,
        })
    }

    /// return one stable public feature after collection success
    fn read_home_leaderboards_enabled(&self) -> Result<bool, HomeSourceReadFailure> {
        self.0.record("features");
        Ok(true)
    }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl PendingPublicSnapshotLoaders for BuiltHomeLoaders<'_> {
    /// keep unrelated fixed routing outside this focused dynamic fixture
    fn load_fixed(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<FixedEditorial<'_>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// compose the selected home route through the real typed loader
    fn load_home(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.0.record("load");
        load_home_route_snapshot(request, ad, self)
    }

    /// reject unrelated today ownership in the focused fixture
    fn load_today(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated leaderboard ownership in the focused fixture
    fn load_leaderboard(
        &self,
        _: SnapshotLoad<'_>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated camera ownership in the focused fixture
    fn load_camera(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated schedule ownership in the focused fixture
    fn load_schedule(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated map ownership in the focused fixture
    fn load_map(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated fare ownership in the focused fixture
    fn load_fare(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated alert ownership in the focused fixture
    fn load_alert(&self, _: SnapshotLoad<'_>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }

    /// reject unrelated terminal ownership in the focused fixture
    fn load_terminal_details(
        &self,
        _: SnapshotLoad<'_>,
        _: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        Err(SnapshotLoadFailure::Unavailable)
    }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct BuiltHomePorts<'a>(&'a BuiltHomeFixture);

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl BrowserApplicationDocumentPorts for BuiltHomePorts<'_> {
    /// keep every content attempt within one reviewed refresh window
    fn content_clock_millis(&self) -> i64 {
        CLOCK as i64
    }

    /// retain a separately sampled authoritative ad-serving instant
    fn serving_clock_millis(&self) -> i64 {
        CLOCK as i64 + 100
    }

    /// authoritative null and selected creative states are both available
    fn ad_serving_available(&self) -> bool {
        true
    }

    /// return the current authorized creative and exact cache fingerprint
    fn resolve_public_ad(
        &self,
        placement_key: &str,
        now_millis: i64,
    ) -> Result<PublicAdServingState, AdServingReadError> {
        assert_eq!(placement_key, "home");
        assert_eq!(now_millis, CLOCK as i64 + 100);
        self.0.record("ad");
        let state = self.0.state.lock().unwrap();
        Ok(PublicAdServingState {
            creative: state.creative.clone(),
            fingerprint: state.fingerprint.clone(),
            placement_key: placement_key.into(),
        })
    }

    /// allocate a fresh transport identity only for a real fill attempt
    fn next_correlation_id(&self) -> String {
        self.0.record("correlation");
        let value = self.0.correlation.fetch_add(1, Ordering::Relaxed);
        format!("built-home:{value}")
    }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct BuiltHomeRenderer<'a> {
    child: SharedProvisionalRenderer,
    fixture: &'a BuiltHomeFixture,
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl BrowserApplicationRenderer for BuiltHomeRenderer<'_> {
    /// exchange one real AppRoot frame and then expose any configured revocation
    fn render_document(
        &self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.fixture.record("render");
        self.fixture.inputs.lock().unwrap().push(input.to_vec());
        let response = self.child.render(correlation_id, input);
        let mut state = self.fixture.state.lock().unwrap();
        // the post-render serving check must observe replacement authority
        if let Some(creative) = state.rotate_after_render.take() {
            state.fingerprint = "d".repeat(64);
            state.creative = Some(creative);
        }
        response
    }
}

/// create one exact authorized creative without a live campaign owner
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn built_home_creative(campaign_id: &str, headline: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Isolated advertiser".into(),
        body: "Isolated campaign body".into(),
        campaign_id: campaign_id.into(),
        headline: headline.into(),
        placement_key: "home".into(),
        target_url: "https://ferry.fyi/about".into(),
    }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct SampledApplicationRenderer {
    child: SharedProvisionalRenderer,
    exchange_ns: Mutex<Vec<u64>>,
    input: Mutex<Option<Vec<u8>>>,
    reply_json_bytes: Mutex<Option<usize>>,
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl SampledApplicationRenderer {
    /// retain fixture observations separately from the timed shared exchange
    fn new(child: SharedProvisionalRenderer) -> Self {
        Self {
            child,
            exchange_ns: Mutex::new(Vec::new()),
            input: Mutex::new(None),
            reply_json_bytes: Mutex::new(None),
        }
    }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
impl BrowserApplicationRenderer for SampledApplicationRenderer {
    /// time only the already validated shared renderer call
    fn render_document(
        &self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        let mut captured_input = self.input.lock().unwrap();
        // every sample must exchange the identical Rust-produced renderer input
        if let Some(expected) = captured_input.as_deref() {
            assert_eq!(input, expected, "renderer input changed across samples");
        } else {
            *captured_input = Some(input.to_vec());
        }
        drop(captured_input);

        let started = Instant::now();
        let reply = self.child.render(correlation_id, input);
        let elapsed = u64::try_from(started.elapsed().as_nanos())
            .expect("renderer exchange duration fits u64 nanoseconds");
        // sampled requests must all return the exact framed JSON result class
        let Ok(RenderReply::ResultJson(bytes)) = &reply else {
            panic!("sampled renderer exchange did not return result JSON");
        };
        let mut reply_json_bytes = self.reply_json_bytes.lock().unwrap();
        // reply frame payload size is stable across the controlled scenario
        if let Some(expected) = *reply_json_bytes {
            assert_eq!(bytes.len(), expected, "renderer reply size changed");
        } else {
            *reply_json_bytes = Some(bytes.len());
        }
        drop(reply_json_bytes);
        self.exchange_ns.lock().unwrap().push(elapsed);
        reply
    }
}

/// encode the existing public HTTP parity digest without treating it as custody proof
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn fixture_html_sha1(input: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut output = String::with_capacity(40);
    // encode every digest byte in its canonical lowercase form
    for byte in crate::http::http_entity_digest::legacy_entity_tag_digest(input) {
        write!(output, "{byte:02x}").unwrap();
    }
    output
}

/// prepare the same four marker classes the existing sender requires
fn markers() -> PreparedSsrMarkers<'static> {
    PreparedSsrMarkers::prepare(MarkerSources {
        callback: "callback",
        disabled: "disabled",
        failure: "failure",
        private: "private",
    })
}

/// attach response-only data without granting it to retained tasks
fn output<'a, S>(
    markers: &'a PreparedSsrMarkers<'a>,
    sink: &'a mut S,
) -> BrowserApplicationResponse<'a, S> {
    BrowserApplicationResponse { markers, sink }
}

#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
struct BuiltHomeResponse {
    body: Option<Vec<u8>>,
    etag: Option<String>,
    retry_after: Option<String>,
    status: u16,
}

/// execute one sealed home request and retain only its public response fields
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn execute_built_home(
    app: &BrowserApplicationDocuments<
        '_,
        BuiltHomeLoaders<'_>,
        BuiltHomePorts<'_>,
        BuiltHomeRenderer<'_>,
    >,
    marker: &PreparedSsrMarkers<'_>,
    if_none_match: Option<&str>,
) -> BuiltHomeResponse {
    let context = HttpIngressResponseContext {
        accept: Some("text/html"),
        freshness: Freshness {
            if_none_match,
            ..Freshness::default()
        },
    };
    let mut root_sink = Sink::default();
    let web = prepare_root_web_static(
        "GET",
        "/?token=private-request-canary",
        context,
        &mut root_sink,
    );
    assert!(production_security_suffix(&root_sink.events, true).is_empty());
    let mut policy = StaticPolicy;
    let mut assets = StaticAssets;
    let mut browser = StaticBrowser;
    let mut terminals = Terminals;
    let turns = Turns::default();
    let mut sink = Sink::default();
    let outcome = settle(app.execute_web_static(
        web,
        fixture_static_request("GET", "/?token=private-request-canary"),
        WebDocumentStaticPorts {
            llms_override_path: None,
            policy: &mut policy,
            assets: Some(&mut assets),
            browser: &mut browser,
        },
        WebDocumentNavigation {
            tasks: &turns,
            timer: &turns,
            input: built_home_input(),
            terminals: &mut terminals,
        },
        BrowserApplicationResponse {
            markers: marker,
            sink: &mut sink,
        },
    ));
    let WebDocumentExecution::Browser { outcome, context } = outcome else {
        panic!("home fixture must pass static precedence into browser ownership");
    };
    assert_eq!(context.accept, Some("text/html"));
    assert_eq!(context.freshness.if_none_match, if_none_match);
    assert!(matches!(outcome, BrowserApplicationOutcome::Written));
    let status = sink
        .events
        .iter()
        .find_map(|event| match event {
            Event::Status(value) => Some(*value),
            _ => None,
        })
        .expect("home response status");
    let etag = sink.events.iter().find_map(|event| match event {
        Event::Set(Name::Etag, value) => Some(value.clone()),
        _ => None,
    });
    let retry_after = sink.events.iter().find_map(|event| match event {
        Event::Set(Name::RetryAfter, value) => Some(value.clone()),
        _ => None,
    });
    let body = sink
        .events
        .iter()
        .find_map(|event| match event {
            Event::End(value) => Some(value),
            _ => None,
        })
        .cloned()
        .flatten();
    BuiltHomeResponse {
        body,
        etag,
        retry_after,
        status,
    }
}

/// execute one uncached sealed About request through the sampled real renderer
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
fn execute_sampled_about(
    app: &BrowserApplicationDocuments<'_, Loaders, Ports, SampledApplicationRenderer>,
    marker: &PreparedSsrMarkers<'_>,
) -> Vec<u8> {
    let mut terminals = Terminals;
    let turns = Turns::default();
    let mut sink = Sink::default();
    let outcome = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &turns,
        &turns,
        input("/about"),
        &mut terminals,
        output(marker, &mut sink),
    ));
    assert!(matches!(outcome, BrowserApplicationOutcome::Written));
    assert!(sink.events.contains(&Event::Status(200)));
    // preserve the exact body emitted by this completed application exchange
    let Some(Event::End(Some(body))) = sink.events.last() else {
        panic!("sampled AppRoot GET must finish with its document body");
    };
    assert!(
        body.windows(26)
            .any(|value| value == b"ferry schedule and tracker")
    );
    assert!(
        body.windows(17)
            .any(|value| value == b"\"routeId\":\"about\"")
    );
    body.clone()
}

/// verify actual fixed source rendering, strong cache reuse, and HEAD output
#[test]
fn application_navigation_renders_once_and_reuses_head_cache() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer {
        render_success: true,
        ..Renderer::default()
    };
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let marker = markers();
    // exercise independent requests through their own sealed ingress and response ports
    for method in ["GET", "HEAD"] {
        let mut terminals = Terminals;
        let turns = Turns::default();
        let mut sink = Sink::default();
        let outcome = settle(app.execute(
            fixture_browser_navigation(method, "/about"),
            &turns,
            &turns,
            input("/about"),
            &mut terminals,
            output(&marker, &mut sink),
        ));
        assert!(matches!(outcome, BrowserApplicationOutcome::Written));
        assert!(sink.events.contains(&Event::Status(200)));
        assert_eq!(
            sink.events.last(),
            Some(&Event::End(
                (method == "GET").then(|| b"<main>fixture</main>".to_vec())
            ))
        );
        assert_eq!(
            (turns.starts.get(), turns.arms.get(), turns.clears.get()),
            (1, 1, 1)
        );
    }
    assert_eq!(cache.sizes().static_entries, 1);
    assert_eq!(*loaders.trace.lock().unwrap(), ["fixed"]);
    assert_eq!(*ports.trace.lock().unwrap(), ["correlation"]);
    let trace = renderer.trace.lock().unwrap();
    assert_eq!(trace.len(), 1);
    assert!(trace[0].starts_with("render:fixture:1:"));
}

// prove sealed application ingress reaches one shared real renderer and reuses its cached document
#[cfg(ferry_renderer_linux_fixture)]
#[test]
fn application_navigation_uses_shared_node_renderer() {
    let root = std::env::current_dir().expect("resolve repository root");
    let template = PreparedRenderTemplate::prepare(APPLICATION_RENDER_TEMPLATE).unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = SharedProvisionalRenderer::new(application_renderer_launch(&root));
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let marker = markers();

    let mut cold_terminals = Terminals;
    let cold_turns = Turns::default();
    let mut cold_sink = Sink::default();
    let cold = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &cold_turns,
        &cold_turns,
        input("/about"),
        &mut cold_terminals,
        output(&marker, &mut cold_sink),
    ));
    assert!(matches!(cold, BrowserApplicationOutcome::Written));
    assert!(cold_sink.events.contains(&Event::Status(503)));
    assert_eq!(
        cold_sink.events.last(),
        Some(&Event::End(Some(b"failure".to_vec())))
    );
    assert_eq!(cache.sizes().static_entries, 0);
    assert_eq!(renderer.try_availability(), Ok(RendererAvailability::Cold));

    assert_eq!(
        renderer.poll_startup().expect("start pure Node renderer"),
        RendererAvailability::Ready
    );
    let mut get_terminals = Terminals;
    let get_turns = Turns::default();
    let mut get_sink = Sink::default();
    let get = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &get_turns,
        &get_turns,
        input("/about"),
        &mut get_terminals,
        output(&marker, &mut get_sink),
    ));
    assert!(matches!(get, BrowserApplicationOutcome::Written));
    assert!(get_sink.events.contains(&Event::Status(200)));
    // retain the exact sink body produced after the sealed application exchange
    let Some(Event::End(Some(body))) = get_sink.events.last() else {
        panic!("real renderer GET must finish with its document body");
    };
    let html = std::str::from_utf8(body).expect("real renderer returns utf8 html");
    assert!(html.contains("Rendered /about"));
    assert!(html.contains("ferry-fyi-public-ssr-snapshot"));
    assert!(html.contains(r#""routeId":"about""#));
    assert!(html.contains(r#""contentRevision":"fixture-revision""#));
    assert_eq!(cache.sizes().static_entries, 1);
    let trace_after_get = ports.trace.lock().unwrap().clone();
    assert_eq!(
        trace_after_get
            .iter()
            .filter(|entry| entry.as_str() == "correlation")
            .count(),
        2
    );

    let mut head_terminals = Terminals;
    let head_turns = Turns::default();
    let mut head_sink = Sink::default();
    let head = settle(app.execute(
        fixture_browser_navigation("HEAD", "/about"),
        &head_turns,
        &head_turns,
        input("/about"),
        &mut head_terminals,
        output(&marker, &mut head_sink),
    ));
    assert!(matches!(head, BrowserApplicationOutcome::Written));
    assert!(head_sink.events.contains(&Event::Status(200)));
    assert_eq!(head_sink.events.last(), Some(&Event::End(None)));
    assert_eq!(*ports.trace.lock().unwrap(), trace_after_get);
    assert_eq!(*loaders.trace.lock().unwrap(), ["fixed", "fixed"]);

    renderer
        .shutdown()
        .expect("shutdown shared application renderer");
    assert_eq!(
        renderer.try_availability(),
        Ok(RendererAvailability::Closed)
    );
}

// prove the freshly built AppRoot artifact renders stable About content from the Rust seed
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
#[test]
fn application_navigation_uses_built_app_renderer() {
    let root = std::env::current_dir().expect("resolve repository root");
    let template = PreparedRenderTemplate::prepare(APPLICATION_RENDER_TEMPLATE).unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = SharedProvisionalRenderer::new(built_application_renderer_launch(&root));
    assert_eq!(
        renderer
            .poll_startup()
            .expect("start built AppRoot renderer"),
        RendererAvailability::Ready
    );
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let marker = markers();
    let mut terminals = Terminals;
    let turns = Turns::default();
    let mut sink = Sink::default();
    let outcome = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &turns,
        &turns,
        input("/about"),
        &mut terminals,
        output(&marker, &mut sink),
    ));
    assert!(matches!(outcome, BrowserApplicationOutcome::Written));
    assert!(sink.events.contains(&Event::Status(200)));
    // retain the exact built AppRoot body after the sealed application exchange
    let Some(Event::End(Some(body))) = sink.events.last() else {
        panic!("built AppRoot GET must finish with its document body");
    };
    let html = std::str::from_utf8(body).expect("built AppRoot returns utf8 html");
    assert!(html.contains("A ferry schedule and tracker for the greater Seattle area."));
    assert!(html.contains("Ballydídean Farm Sanctuary"));
    assert!(html.contains("ferry-fyi-public-ssr-snapshot"));
    assert!(html.contains(r#""canonicalPath":"/about""#));
    assert!(html.contains(r#""routeId":"about""#));
    assert!(html.contains(r#""contentRevision":"fixture-revision""#));
    assert_eq!(cache.sizes().static_entries, 1);
    assert_eq!(*loaders.trace.lock().unwrap(), ["fixed"]);
    assert_eq!(*ports.trace.lock().unwrap(), ["correlation"]);

    renderer
        .shutdown()
        .expect("shutdown built AppRoot renderer");
    assert_eq!(
        renderer.try_availability(),
        Ok(RendererAvailability::Closed)
    );
}

// prove composed root and static precedence never admits document work for the index terminal
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
#[test]
fn application_web_document_handoff_preserves_static_precedence() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer::default();
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let root_context = HttpIngressResponseContext {
        accept: Some("application/xhtml+xml"),
        freshness: Freshness {
            if_none_match: Some("\"root-static-etag\""),
            ..Freshness::default()
        },
    };
    let mut root_sink = Sink::default();
    let web = prepare_root_web_static("GET", "/index.html", root_context, &mut root_sink);
    assert!(production_security_suffix(&root_sink.events, true).is_empty());
    let mut policy = StaticPolicy;
    let mut assets = StaticAssets;
    let mut browser = StaticBrowser;
    let mut terminals = Terminals;
    let turns = Turns::default();
    let marker = markers();
    let mut browser_sink = Sink::default();
    let selected = settle(app.execute_web_static(
        web,
        fixture_static_request("GET", "/index.html"),
        WebDocumentStaticPorts {
            llms_override_path: None,
            policy: &mut policy,
            assets: Some(&mut assets),
            browser: &mut browser,
        },
        WebDocumentNavigation {
            tasks: &turns,
            timer: &turns,
            input: input("/index.html"),
            terminals: &mut terminals,
        },
        BrowserApplicationResponse {
            markers: &marker,
            sink: &mut browser_sink,
        },
    ));
    let WebDocumentExecution::Static { dispatch, context } = selected else {
        panic!("index terminal must remain with static ownership");
    };
    assert_eq!(context.accept, root_context.accept);
    assert_eq!(
        context.freshness.if_none_match,
        root_context.freshness.if_none_match
    );
    assert!(production_security_suffix(&root_sink.events, true).is_empty());
    assert!(browser_sink.events.is_empty());
    assert_eq!(turns.starts.get(), 0);
    assert_eq!(turns.arms.get(), 0);
    assert!(loaders.trace.lock().unwrap().is_empty());
    assert!(ports.trace.lock().unwrap().is_empty());
    assert!(renderer.trace.lock().unwrap().is_empty());

    assert_eq!(
        dispatch.compression_route(),
        crate::http::static_compression_policy::CompressionRoute::IndexRedirect
    );
    let mut static_sink = Sink::default();
    assert!(dispatch.write_terminal(&mut static_sink).unwrap().is_none());
    assert_eq!(static_sink.events.first(), Some(&Event::Status(301)));
    assert!(
        static_sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Set(Name::StrictTransportSecurity, _)))
    );
    assert!(
        !static_sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Set(Name::ContentType, _)))
    );
    assert_eq!(
        static_sink.events.last(),
        Some(&Event::End(Some(Vec::new())))
    );
    assert_eq!(
        static_sink
            .events
            .iter()
            .filter(|event| matches!(event, Event::End(_)))
            .count(),
        1
    );

    let asset_root_context = HttpIngressResponseContext {
        accept: Some("text/html"),
        freshness: Freshness {
            if_none_match: Some("*"),
            ..Freshness::default()
        },
    };
    let mut asset_root_sink = Sink::default();
    let asset_web =
        prepare_root_web_static("GET", "/asset.js", asset_root_context, &mut asset_root_sink);
    let mut asset_policy = StaticPolicy;
    let mut asset_store = StaticAssets;
    let mut asset_browser = StaticBrowser;
    let mut asset_terminals = Terminals;
    let asset_turns = Turns::default();
    let mut asset_browser_sink = Sink::default();
    let asset_selected = settle(app.execute_web_static(
        asset_web,
        fixture_static_request("GET", "/asset.js"),
        WebDocumentStaticPorts {
            llms_override_path: None,
            policy: &mut asset_policy,
            assets: Some(&mut asset_store),
            browser: &mut asset_browser,
        },
        WebDocumentNavigation {
            tasks: &asset_turns,
            timer: &asset_turns,
            input: input("/asset.js"),
            terminals: &mut asset_terminals,
        },
        BrowserApplicationResponse {
            markers: &marker,
            sink: &mut asset_browser_sink,
        },
    ));
    let WebDocumentExecution::Static {
        dispatch: asset_dispatch,
        context: returned_asset_context,
    } = asset_selected
    else {
        panic!("published asset must remain with static ownership");
    };
    assert_eq!(
        returned_asset_context.freshness.if_none_match,
        asset_root_context.freshness.if_none_match
    );
    assert!(production_security_suffix(&asset_root_sink.events, true).is_empty());
    assert!(asset_browser_sink.events.is_empty());
    assert_eq!(asset_turns.starts.get(), 0);
    assert_eq!(asset_turns.arms.get(), 0);
    assert!(loaders.trace.lock().unwrap().is_empty());
    assert!(ports.trace.lock().unwrap().is_empty());
    assert!(renderer.trace.lock().unwrap().is_empty());
    assert_eq!(
        asset_dispatch.compression_route(),
        crate::http::static_compression_policy::CompressionRoute::Middleware
    );

    let mut asset_static_sink = Sink::default();
    assert!(
        asset_dispatch
            .write_terminal(&mut asset_static_sink)
            .unwrap()
            .is_none()
    );
    assert_eq!(asset_static_sink.events.first(), Some(&Event::Status(304)));
    assert!(
        !asset_static_sink
            .events
            .iter()
            .any(|event| matches!(event, Event::File(..)))
    );
    assert_eq!(asset_static_sink.events.last(), Some(&Event::End(None)));
    assert_eq!(
        asset_static_sink
            .events
            .iter()
            .filter(|event| matches!(event, Event::End(_)))
            .count(),
        1
    );
}

// prove the built home path preserves dynamic ad authority across cache transitions
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
#[test]
fn application_navigation_uses_built_home_renderer() {
    let root = std::env::current_dir().expect("resolve repository root");
    let template = PreparedRenderTemplate::prepare(APPLICATION_RENDER_TEMPLATE).unwrap();
    let cache = built_home_document_cache(&template);
    let fixture = BuiltHomeFixture {
        correlation: AtomicUsize::new(0),
        inputs: Mutex::new(Vec::new()),
        state: Mutex::new(BuiltHomeAdState {
            collections_available: true,
            creative: None,
            fingerprint: "a".repeat(64),
            rotate_after_render: None,
        }),
        trace: Mutex::new(Vec::new()),
    };
    let loaders = BuiltHomeLoaders(&fixture);
    let ports = BuiltHomePorts(&fixture);
    let renderer = BuiltHomeRenderer {
        child: SharedProvisionalRenderer::new(built_application_renderer_launch(&root)),
        fixture: &fixture,
    };
    assert_eq!(
        renderer
            .child
            .poll_startup()
            .expect("start built home renderer"),
        RendererAvailability::Ready
    );
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let marker = markers();
    let complete_trace = [
        "ad",
        "correlation",
        "load",
        "collections",
        "features",
        "render",
        "ad",
    ];

    let null_ad = execute_built_home(&app, &marker, None);
    assert_eq!(null_ad.status, 200);
    assert_eq!(null_ad.retry_after, None);
    let null_etag = null_ad.etag.expect("authoritative null home etag");
    let null_body = null_ad.body.expect("authoritative null home body");
    let null_html = std::str::from_utf8(&null_body).expect("authoritative null home utf8");
    let null_seed = null_html
        .find("ferry-fyi-public-ssr-snapshot")
        .expect("authoritative null home seed");
    assert!(null_html[..null_seed].contains("Terminal locations"));
    assert!(!null_html[..null_seed].contains("data-ad-slot=\"home\""));
    assert!(null_html.contains("Isolated Clinton"));
    assert!(null_html.contains("47.97624533311"));
    assert!(null_html.contains("Isolated sailing notice"));
    assert!(null_html.contains(r#""creative":null,"placementKey":"home""#));
    assert!(null_html.contains(r#""leaderboardsEnabled":true"#));
    assert!(!null_html.contains("private-request-canary"));
    assert_eq!(fixture.take_trace(), complete_trace);
    assert_eq!(cache.sizes().dynamic, 1);
    assert_eq!(fixture.inputs.lock().unwrap().len(), 1);

    let warm = execute_built_home(&app, &marker, Some(&null_etag));
    assert_eq!(warm.status, 304);
    assert_eq!(warm.etag.as_deref(), Some(null_etag.as_str()));
    assert!(warm.body.is_none());
    assert_eq!(fixture.take_trace(), ["ad"]);
    assert_eq!(fixture.inputs.lock().unwrap().len(), 1);

    // select a new creative whose required public collections fail
    {
        let mut state = fixture.state.lock().unwrap();
        state.fingerprint = "b".repeat(64);
        state.creative = Some(built_home_creative(
            "isolated-campaign",
            "New authorized home creative",
        ));
        state.collections_available = false;
    }
    let failed = execute_built_home(&app, &marker, None);
    assert_eq!(failed.status, 503);
    assert_eq!(failed.retry_after.as_deref(), Some("30"));
    assert_eq!(failed.body.as_deref(), Some(&b"failure"[..]));
    assert_eq!(
        fixture.take_trace(),
        ["ad", "correlation", "load", "collections"]
    );
    assert_eq!(fixture.inputs.lock().unwrap().len(), 1);

    fixture.state.lock().unwrap().collections_available = true;
    let changed = execute_built_home(&app, &marker, Some(&null_etag));
    assert_eq!(changed.status, 200);
    let changed_etag = changed.etag.expect("changed home etag");
    assert_ne!(changed_etag, null_etag);
    let changed_body = changed.body.expect("changed home body");
    let changed_html = std::str::from_utf8(&changed_body).expect("changed home utf8");
    let changed_seed = changed_html
        .find("ferry-fyi-public-ssr-snapshot")
        .expect("changed home seed");
    let changed_markup = &changed_html[..changed_seed];
    assert!(changed_markup.contains("data-ad-slot=\"home\""));
    assert!(changed_markup.contains("data-ad-campaign=\"isolated-campaign\""));
    assert!(changed_markup.contains("New authorized home creative"));
    assert!(changed_markup.contains(">Advertisement<"));
    assert!(changed_html[changed_seed..].contains(r#""campaignId":"isolated-campaign""#));
    assert!(!changed_html.contains("private-request-canary"));
    assert_eq!(fixture.take_trace(), complete_trace);
    assert_eq!(cache.sizes().dynamic, 1);
    assert_eq!(fixture.inputs.lock().unwrap().len(), 2);

    // revoke one selected creative immediately after its renderer exchange
    {
        let mut state = fixture.state.lock().unwrap();
        state.fingerprint = "c".repeat(64);
        state.creative = Some(built_home_creative(
            "revoked-campaign",
            "Revoked during render",
        ));
        state.rotate_after_render = Some(built_home_creative(
            "replacement-campaign",
            "Replacement home ad",
        ));
    }
    let rotated = execute_built_home(&app, &marker, None);
    assert_eq!(rotated.status, 200);
    let rotated_etag = rotated.etag.expect("replacement home etag");
    assert_ne!(rotated_etag, changed_etag);
    let rotated_body = rotated.body.expect("replacement home body");
    let rotated_html = std::str::from_utf8(&rotated_body).expect("replacement home utf8");
    let rotated_seed = rotated_html
        .find("ferry-fyi-public-ssr-snapshot")
        .expect("replacement home seed");
    let rotated_markup = &rotated_html[..rotated_seed];
    assert!(rotated_markup.contains("data-ad-slot=\"home\""));
    assert!(rotated_markup.contains("data-ad-campaign=\"replacement-campaign\""));
    assert!(rotated_markup.contains("Replacement home ad"));
    assert!(rotated_markup.contains(">Advertisement<"));
    assert!(!rotated_html.contains("Revoked during render"));
    assert!(!rotated_html.contains("revoked-campaign"));
    assert!(!rotated_html.contains("private-request-canary"));
    assert_eq!(fixture.take_trace(), complete_trace.repeat(2));
    assert_eq!(cache.sizes().dynamic, 1);
    assert_eq!(fixture.inputs.lock().unwrap().len(), 4);

    let inputs = fixture.inputs.lock().unwrap();
    // every actual renderer request must use the canonical query-free home URL
    for input in inputs.iter() {
        let text = std::str::from_utf8(input).expect("home renderer input utf8");
        assert!(text.contains(r#""requestUrl":"https://ferry.fyi/""#));
        assert!(!text.contains("private-request-canary"));
    }
    drop(inputs);

    renderer
        .child
        .shutdown()
        .expect("shutdown built home renderer");
    assert_eq!(
        renderer.child.try_availability(),
        Ok(RendererAvailability::Closed)
    );
}

// sample the isolated built bridge without admitting cache reuse or parallel exchanges
#[cfg(all(ferry_renderer_linux_fixture, ferry_built_renderer_fixture))]
#[test]
fn application_navigation_samples_built_renderer_bridge() {
    const WARMUPS: usize = 12;
    const SAMPLES: usize = 64;

    let root = std::env::current_dir().expect("resolve repository root");
    let template = PreparedRenderTemplate::prepare(APPLICATION_RENDER_TEMPLATE).unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = SampledApplicationRenderer::new(SharedProvisionalRenderer::new(
        built_application_renderer_launch(&root),
    ));
    let ready_started = Instant::now();
    assert_eq!(
        renderer
            .child
            .poll_startup()
            .expect("start sampled AppRoot renderer"),
        RendererAvailability::Ready
    );
    let ready_ns = u64::try_from(ready_started.elapsed().as_nanos())
        .expect("renderer ready duration fits u64 nanoseconds");
    let app =
        BrowserApplicationDocuments::new(&cache, false, &loaders, &ports, &renderer, EDITORIAL);
    let marker = markers();

    let first_html = execute_sampled_about(&app, &marker);
    // warm the same child and built AppRoot code without retaining these samples
    for _ in 0..WARMUPS {
        assert_eq!(execute_sampled_about(&app, &marker), first_html);
    }
    // measure the requested serial application exchanges after warmup
    for _ in 0..SAMPLES {
        assert_eq!(execute_sampled_about(&app, &marker), first_html);
    }
    assert_eq!(cache.sizes().static_entries, 0);
    assert_eq!(loaders.trace.lock().unwrap().len(), 1 + WARMUPS + SAMPLES);
    assert_eq!(ports.trace.lock().unwrap().len(), 1 + WARMUPS + SAMPLES);

    let exchange_ns = renderer.exchange_ns.lock().unwrap().clone();
    assert_eq!(exchange_ns.len(), 1 + WARMUPS + SAMPLES);
    let first_exchange_ns = exchange_ns[0];
    let measured_exchange_ns = &exchange_ns[1 + WARMUPS..];
    assert_eq!(measured_exchange_ns.len(), SAMPLES);
    let input = renderer
        .input
        .lock()
        .unwrap()
        .clone()
        .expect("captured renderer input");
    let input_text = std::str::from_utf8(&input).expect("renderer input is utf8 JSON");
    assert!(
        !input_text.contains('\r') && !input_text.contains('\n'),
        "renderer input must remain one literal line"
    );
    let reply_json_bytes =
        (*renderer.reply_json_bytes.lock().unwrap()).expect("captured renderer reply size");
    let html_sha1 = fixture_html_sha1(&first_html);
    let measured_json = measured_exchange_ns
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(",");

    renderer
        .child
        .shutdown()
        .expect("shutdown sampled AppRoot renderer");
    assert_eq!(
        renderer.child.try_availability(),
        Ok(RendererAvailability::Closed)
    );

    println!("\nFERRY_RENDERER_BRIDGE_INPUT {input_text}");
    println!(
        "FERRY_RENDERER_BRIDGE_SAMPLE {{\"ready_ns\":{ready_ns},\"first_exchange_ns\":{first_exchange_ns},\"exchange_ns\":[{measured_json}],\"input_bytes\":{},\"reply_json_bytes\":{reply_json_bytes},\"html_bytes\":{},\"html_sha1\":\"{html_sha1}\"}}",
        input.len(),
        first_html.len()
    );
}

/// verify sealed input mismatch cannot reach a task, timer, cache or writer
#[test]
fn application_navigation_mismatch_preserves_original_custody() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer::default();
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let mut terminals = Terminals;
    let turns = Turns::default();
    let marker = markers();
    let mut sink = Sink::default();
    let result = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &turns,
        &turns,
        input("/callback"),
        &mut terminals,
        output(&marker, &mut sink),
    ));
    let BrowserApplicationOutcome::Mismatch(original) = result else {
        panic!("unmatched ingress must be preserved");
    };
    assert_eq!(original.ingress().request().target, "/about");
    assert!(sink.events.is_empty());
    assert_eq!(turns.starts.get(), 0);
    assert_eq!(turns.arms.get(), 0);
    assert!(ports.trace.lock().unwrap().is_empty());
    assert!(renderer.trace.lock().unwrap().is_empty());
}

/// verify task rejection forwards the original ingress without touching the output
#[test]
fn application_navigation_rejection_preserves_outer_response_owner() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer::default();
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let mut terminals = Terminals;
    let turns = Turns {
        reject: true,
        ..Turns::default()
    };
    let marker = markers();
    let mut sink = Sink::default();
    let result = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &turns,
        &turns,
        input("/about"),
        &mut terminals,
        output(&marker, &mut sink),
    ));
    let BrowserApplicationOutcome::Forward {
        ingress,
        context,
        failure,
        headers: _,
    } = result
    else {
        panic!("rejected work belongs to the outer response owner");
    };
    assert_eq!(failure, BrowserSsrFailure::RuntimeRejected);
    assert_eq!(ingress.request().target, "/about");
    assert_eq!(context.accept, Some("text/html"));
    assert_eq!(turns.arms.get(), 0);
    assert!(sink.events.is_empty());
    assert!(ports.trace.lock().unwrap().is_empty());
    assert!(renderer.trace.lock().unwrap().is_empty());
    assert!(loaders.trace.lock().unwrap().is_empty());
}

/// verify the retained application work survives a response deadline without replay
#[test]
fn application_navigation_deadline_retains_actual_cache_fill() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer {
        render_success: true,
        ..Renderer::default()
    };
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let mut terminals = Terminals;
    let turns = Turns {
        expire: true,
        ..Turns::default()
    };
    let marker = markers();
    let mut sink = Sink::default();
    let result = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &turns,
        &turns,
        input("/about"),
        &mut terminals,
        output(&marker, &mut sink),
    ));
    assert!(matches!(result, BrowserApplicationOutcome::Written));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(b"failure".to_vec())))
    );
    assert_eq!(cache.sizes().static_entries, 0);
    let retained = turns.retained.borrow_mut().take().expect("retained task");
    settle(retained);
    assert_eq!(cache.sizes().static_entries, 1);
    assert_eq!(*loaders.trace.lock().unwrap(), ["fixed"]);
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, Event::End(_)))
            .count(),
        1
    );
}

/// verify actual dynamic ad-owner dispatch fails through the existing bounded retry response
#[test]
fn application_navigation_ad_owner_outage_and_redirect() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer::default();
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let marker = markers();
    {
        let mut terminals = Terminals;
        let turns = Turns::default();
        let mut sink = Sink::default();
        let result = settle(app.execute(
            fixture_browser_navigation("GET", "/"),
            &turns,
            &turns,
            input("/"),
            &mut terminals,
            output(&marker, &mut sink),
        ));
        assert!(matches!(result, BrowserApplicationOutcome::Written));
        assert!(sink.events.contains(&Event::Status(503)));
        assert_eq!(
            sink.events.last(),
            Some(&Event::End(Some(b"failure".to_vec())))
        );
        assert_eq!(*loaders.trace.lock().unwrap(), ["home"]);
        assert!(
            ports
                .trace
                .lock()
                .unwrap()
                .iter()
                .any(|entry| entry.starts_with("ad:"))
        );
        assert!(renderer.trace.lock().unwrap().is_empty());
    }
    {
        let mut terminals = Terminals;
        let turns = Turns::default();
        let mut sink = Sink::default();
        let result = settle(app.execute(
            fixture_browser_navigation("GET", "/forecasting-explained"),
            &turns,
            &turns,
            input("/forecasting-explained"),
            &mut terminals,
            output(&marker, &mut sink),
        ));
        assert!(matches!(result, BrowserApplicationOutcome::Written));
        assert!(sink.events.contains(&Event::Status(301)));
        assert!(sink.events.iter().any(
            |event| matches!(event, Event::Set(Name::Location, value) if value.starts_with('/'))
        ));
        assert_eq!(*loaders.trace.lock().unwrap(), ["home"]);
    }
}

#[derive(Default)]
struct RefuseSink {
    attempts: usize,
}
impl BufferedResponseSink for RefuseSink {
    type Error = ();
    /// refuse the first response status without allowing any replay
    fn status(&mut self, _: u16) -> Result<(), ()> {
        self.attempts += 1;
        Err(())
    }
    /// no header may follow status refusal
    fn set(&mut self, _: Name, _: Value<'_>) -> Result<(), ()> {
        panic!("unexpected header")
    }
    /// no append may follow status refusal
    fn append(&mut self, _: Name, _: Value<'_>) -> Result<(), ()> {
        panic!("unexpected append")
    }
    /// no variance may follow status refusal
    fn vary(&mut self, _: &str) -> Result<(), ()> {
        panic!("unexpected vary")
    }
    /// no removal may follow status refusal
    fn remove(&mut self, _: Name) -> Result<(), ()> {
        panic!("unexpected remove")
    }
    /// no body may follow status refusal
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), ()> {
        panic!("unexpected end")
    }
}

/// verify sink refusal does not expose a completed response or rerender
#[test]
fn application_navigation_sink_refusal_cannot_replay_settled_owner() {
    let template = PreparedRenderTemplate::prepare("<html></html>").unwrap();
    let cache = document_cache(&template);
    let loaders = Loaders::default();
    let ports = Ports::default();
    let renderer = Renderer {
        render_success: true,
        ..Renderer::default()
    };
    let app =
        BrowserApplicationDocuments::new(&cache, true, &loaders, &ports, &renderer, EDITORIAL);
    let mut terminals = Terminals;
    let turns = Turns::default();
    let marker = markers();
    let mut sink = RefuseSink::default();
    let result = settle(app.execute(
        fixture_browser_navigation("GET", "/about"),
        &turns,
        &turns,
        input("/about"),
        &mut terminals,
        output(&marker, &mut sink),
    ));
    assert!(matches!(result, BrowserApplicationOutcome::SinkRefused(())));
    assert_eq!(sink.attempts, 1);
    assert_eq!(*loaders.trace.lock().unwrap(), ["fixed"]);
}
