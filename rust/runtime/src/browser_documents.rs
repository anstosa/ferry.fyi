//! Connect retained renderer work to the admitted browser document owners.

use super::{
    InvalidOutput, Output, browser_terminal_documents, content_sql, feature_sql,
    leaderboard_documents,
    renderer_actor::RendererActor,
    terminal_actor::{HomeTerminalRow, TerminalActor},
};
use ferry_application::{
    api::{
        public_content_read::{PublicContent, read_public_content},
        public_feature_read::read_public_leaderboards_enabled,
    },
    http::{
        browser_document_runtime::{
            BrowserDocumentCache, BrowserDocumentRuntime, BrowserDocumentSources,
        },
        browser_navigation::{
            BrowserDeadlineSignal, BrowserNavigationError, BrowserNavigationInput,
            BrowserNavigationTasks, BrowserNavigationTimer, run_browser_document,
        },
        browser_ssr_response::PreparedSsrMarkers,
        probe_web_ingress::{BoundBrowserNavigation, BrowserExecution, BrowserWriteOutcome},
    },
    ssr::{
        document_cache::DocumentCacheOptions,
        document_cache_fill::{
            AdServingCreative, AdServingReadError, AdServingState, EffectiveAdServingBinding,
        },
        document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
        render_request::{PreparedRenderTemplate, RenderOrigin},
        route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route},
        snapshot_fixed_loader::load_fixed_route_snapshot,
        snapshot_fixed_routes::FixedEditorial,
        snapshot_home::{HomeAddress, HomeTerminalLocation, HomeTerminalSummary},
        snapshot_home_loader::{
            HomeCollectionIntegrityFailure, HomeCollectionRead, HomeCollectionView,
            HomeSnapshotServices, HomeSourceReadFailure, load_home_route_snapshot,
        },
        snapshot_identity::RouteKind,
        snapshot_json::AdCampaignCreative,
        snapshot_notice_reads::SnapshotNoticesRead,
        supervisor::{RenderReply, SupervisorError},
    },
};
use std::{
    future::Future,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::Semaphore,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};

const HOST: &str = "ferry.fyi";
const STATUS_HOST: &str = "howmanyboats.today";
const HOME_SOURCE_TIMEOUT: Duration = Duration::from_secs(4);

/// Retain only the real runtime owners required by a dynamic home fill.
pub(super) struct HomeStores {
    terminals: Arc<TerminalActor>,
    content: Arc<content_sql::Database>,
    features: Arc<feature_sql::Database>,
    ads: Option<super::public_ads_sql::Database>,
    camera_frames: Option<Arc<super::camera_line_read::CameraLineRead>>,
    fares: Option<super::fare_http::Snapshot>,
}

impl HomeStores {
    /// Bind the exact read owners used by the Home snapshot, including cache-safe ad serving.
    pub(super) const fn new(
        terminals: Arc<TerminalActor>,
        content: Arc<content_sql::Database>,
        features: Arc<feature_sql::Database>,
        ads: Option<super::public_ads_sql::Database>,
        camera_frames: Option<Arc<super::camera_line_read::CameraLineRead>>,
        fares: Option<super::fare_http::Snapshot>,
    ) -> Self {
        Self {
            terminals,
            content,
            features,
            ads,
            camera_frames,
            fares,
        }
    }
}

pub(super) struct Browser {
    hostname: &'static str,
    origin: &'static str,
    cache: BrowserDocumentCache<'static>,
    status_origin: &'static str,
    status_cache: BrowserDocumentCache<'static>,
    markers: PreparedSsrMarkers<'static>,
    editorial: EditorialRelease,
    renderer: RendererActor,
    home: Option<HomeStores>,
    leaderboards: Option<leaderboard_documents::Stores>,
    correlation: AtomicU64,
    admission: Arc<Semaphore>,
    tasks: Mutex<JoinSet<()>>,
}

/// Keep public editorial release metadata separate from renderer artifact identity.
pub(super) struct EditorialRelease {
    pub version: String,
    pub published_at: Option<String>,
}

/// Select one primary browser origin before opening the listener.
#[derive(Clone, Copy)]
pub(super) enum BrowserOrigin {
    PublicHttp,
    PublicHttps,
    DevelopmentHttps,
}

impl BrowserOrigin {
    /// Preserve exact host matching and a separate cache for the selected origin.
    const fn identity(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::PublicHttp => (HOST, "http://ferry.fyi", "http://howmanyboats.today"),
            Self::PublicHttps => (HOST, "https://ferry.fyi", "https://howmanyboats.today"),
            Self::DevelopmentHttps => (
                super::CAMERA_DEVELOPMENT_HOST,
                super::CAMERA_DEVELOPMENT_ORIGIN,
                "https://howmanyboats.today",
            ),
        }
    }
}

impl Browser {
    /// Bind one verified release, effective origin and optional home source owners.
    pub(super) fn new(
        template: PreparedRenderTemplate,
        markers: PreparedSsrMarkers<'static>,
        editorial: EditorialRelease,
        renderer: RendererActor,
        selected_origin: BrowserOrigin,
        home: Option<HomeStores>,
        leaderboards: Option<leaderboard_documents::Stores>,
    ) -> Arc<Self> {
        let (hostname, origin, status_origin) = selected_origin.identity();
        Arc::new(Self {
            hostname,
            origin,
            cache: BrowserDocumentCache::with_owned_template(
                RenderOrigin::from_normalized(origin).expect("fixed ferry origin"),
                template.clone(),
                DocumentCacheOptions::default(),
            ),
            status_origin,
            status_cache: BrowserDocumentCache::with_owned_template(
                RenderOrigin::from_normalized(status_origin).expect("fixed status origin"),
                template,
                DocumentCacheOptions::default(),
            ),
            markers,
            editorial,
            renderer,
            home,
            leaderboards,
            correlation: AtomicU64::new(1),
            admission: Arc::new(Semaphore::new(8)),
            tasks: Mutex::new(JoinSet::new()),
        })
    }

    /// Serve fixed routes and explicitly bound anonymous dynamic sources.
    pub(super) async fn write(
        self: &Arc<Self>,
        navigation: BoundBrowserNavigation<'_>,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let head = navigation.ingress().request();
        let (hostname, origin) = match head.hostname {
            // accept only the configured primary host for this listener
            Some(host) if host.eq_ignore_ascii_case(self.hostname) => (self.hostname, self.origin),
            Some(host) if host.eq_ignore_ascii_case(STATUS_HOST) => {
                (STATUS_HOST, self.status_origin)
            }
            _ => return Ok(false),
        };
        let (pathname, search) =
            head.target
                .split_once('?')
                .map_or((head.target, ""), |(path, _)| {
                    let search = &head.target[path.len()..];
                    (path, if search == "?" { "" } else { search })
                });
        let input = browser_input(hostname, origin, pathname, search);
        let resolver = self.home.is_some().then_some(StaticTerminalResolver);
        let supported = match_public_ssr_route(input.url, resolver).is_some_and(|matched| {
            (hostname == STATUS_HOST && pathname != "/")
                || matches!(matched.route.kind, RouteKind::Private | RouteKind::Redirect)
                || matches!(
                    matched.route.id,
                    "about"
                        | "data-sources"
                        | "forecasting"
                        | "install"
                        | "privacy"
                        | "support"
                        | "supporter"
                        | "terms"
                        | "tickets"
                        | "unknown-public-path"
                )
                || (matches!(matched.route.id, "home" | "mate-details") && self.home.is_some())
                || (browser_terminal_documents::supports(matched.route.id) && self.home.is_some())
                || (super::browser_fare_documents::supports(matched.route.id)
                    && self
                        .home
                        .as_ref()
                        .is_some_and(|stores| stores.fares.is_some()))
                || (is_leaderboard(matched.route.id) && self.leaderboards.is_some())
        });
        // dynamic routes remain unavailable unless their real source owners are installed
        if !supported {
            return Ok(false);
        }
        let path = pathname.to_owned();
        let query = search.to_owned();
        let browser = Arc::clone(self);
        let work = async move {
            // the synchronous snapshot/cache owner never blocks an async worker
            tokio::task::spawn_blocking(move || {
                let sources = RequestSources {
                    browser: browser.as_ref(),
                    runtime: tokio::runtime::Handle::current(),
                };
                let cache = if hostname == STATUS_HOST {
                    &browser.status_cache
                } else {
                    &browser.cache
                };
                let runtime = BrowserDocumentRuntime {
                    origin: cache.origin(),
                    cache,
                    cache_enabled: true,
                    sources: &sources,
                };
                let input = browser_input(hostname, origin, &path, &query);
                tokio::runtime::Handle::current().block_on(run_browser_document(
                    input,
                    &mut browser_terminal_documents::CanonicalDirectory(
                        browser
                            .home
                            .as_ref()
                            .map(|stores| Arc::clone(&stores.terminals)),
                    ),
                    &runtime,
                ))
            })
            .await
            .map_err(|_| BrowserNavigationError)
        };
        let BrowserExecution::Completed(result) = navigation
            .execute_document_work(self.as_ref(), &Timer, input, work)
            .await
        else {
            return Ok(false);
        };
        Ok(matches!(
            result.write(&self.markers, output)?,
            BrowserWriteOutcome::Written
        ))
    }

    /// Stop document admission before settling bounded retained work and the child.
    pub(super) async fn close(&self) -> io::Result<()> {
        self.admission.close();
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("browser tasks"));
        if timeout(Duration::from_secs(6), async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.shutdown().await;
        }
        self.renderer
            .close()
            .await
            .map_err(|_| io::Error::other("renderer cleanup unconfirmed"))
    }
}

/// Select only leaderboard routes whose loader has physical source custody.
fn is_leaderboard(route: &str) -> bool {
    matches!(
        route,
        "leaderboards" | "leaderboards-terminal" | "leaderboards-vessel"
    )
}

/// Separate the retained owned work from request metadata used for ingress matching.
fn browser_input<'a>(
    hostname: &'static str,
    origin: &'a str,
    path: &'a str,
    query: &'a str,
) -> BrowserNavigationInput<'a> {
    BrowserNavigationInput {
        url: ParsedPublicUrl {
            hostname,
            pathname: path,
            raw_search: query,
        },
        effective_origin: origin,
        ssr_enabled: true,
    }
}

impl BrowserNavigationTasks<'static> for Browser {
    /// Admit at most eight independently retained document tasks.
    fn start(
        &self,
        work: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), BrowserNavigationError> {
        let permit = Arc::clone(&self.admission)
            .try_acquire_owned()
            .map_err(|_| BrowserNavigationError)?;
        let mut tasks = self.tasks.lock().expect("browser tasks");
        // completed document work does not accumulate across HTTP requests
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let _permit = permit;
            work.await;
        });
        Ok(())
    }
}

struct Timer;

impl BrowserNavigationTimer for Timer {
    type Registration = JoinHandle<()>;

    /// Arm an independent response timer without authority over the documents.
    fn arm_unreferenced(
        &self,
        after_millis: u64,
        deadline: BrowserDeadlineSignal,
    ) -> Result<Self::Registration, BrowserNavigationError> {
        Ok(tokio::spawn(async move {
            sleep(Duration::from_millis(after_millis)).await;
            deadline.fire();
        }))
    }

    /// Retire the timer when the HTTP observer settles or disconnects.
    fn clear(&self, registration: Self::Registration) {
        registration.abort();
    }
}

struct RequestSources<'a> {
    browser: &'a Browser,
    runtime: tokio::runtime::Handle,
}

struct HomeCollections {
    terminals: Result<Vec<HomeTerminalRow>, ()>,
    content: PublicContent,
}

impl HomeCollectionRead for HomeCollections {
    /// Lend narrow home values only for the canonical loader callback.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(HomeCollectionView<'_>) -> T,
    ) -> Result<T, HomeCollectionIntegrityFailure> {
        let terminals = self
            .terminals
            .as_ref()
            .map_err(|_| HomeCollectionIntegrityFailure)?
            .iter()
            .map(home_terminal_summary)
            .collect::<Vec<_>>();
        Ok(self.content.with_notices(|notices| {
            use_values(HomeCollectionView {
                terminals: &terminals,
                notices,
            })
        }))
    }
}

impl HomeSnapshotServices for RequestSources<'_> {
    type Collections = HomeCollections;

    /// Start the terminal actor and public-content SQL owners in parallel.
    fn read_home_collections(&self) -> Result<Self::Collections, HomeSourceReadFailure> {
        let stores = self.browser.home.as_ref().ok_or(HomeSourceReadFailure)?;
        let terminals = Arc::clone(&stores.terminals);
        let content = Arc::clone(&stores.content);
        let (send, receive) = mpsc::sync_channel(1);
        let _read = self.runtime.spawn(async move {
            let content_read = async move {
                let mut effects = content.effects();
                read_public_content(&mut effects).await
            };
            let (terminals, content) =
                futures_util::future::join(terminals.home(), content_read).await;
            let result = terminals
                .map(|terminals| terminals.terminals)
                .zip(content.ok())
                .map(|(terminals, content)| HomeCollections { terminals, content })
                .ok_or(HomeSourceReadFailure);
            let _ = send.send(result);
        });
        receive
            .recv_timeout(HOME_SOURCE_TIMEOUT)
            .map_err(|_| HomeSourceReadFailure)?
    }

    /// Resolve the real public leaderboard flag only after both collections settle.
    fn read_home_leaderboards_enabled(&self) -> Result<bool, HomeSourceReadFailure> {
        let stores = self.browser.home.as_ref().ok_or(HomeSourceReadFailure)?;
        let features = Arc::clone(&stores.features);
        let (send, receive) = mpsc::sync_channel(1);
        let _read = self.runtime.spawn(async move {
            let mut effects = features.effects();
            let result = read_public_leaderboards_enabled(&mut effects)
                .await
                .map_err(|_| HomeSourceReadFailure);
            let _ = send.send(result);
        });
        receive
            .recv_timeout(HOME_SOURCE_TIMEOUT)
            .map_err(|_| HomeSourceReadFailure)?
    }
}

impl BrowserDocumentSources for RequestSources<'_> {
    /// Snapshot attempts and completion sample their own actual local clock time.
    fn clock_millis(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .unwrap_or(-1)
    }

    /// Sample the local clock without granting any paid-serving authority.
    fn serving_clock_millis(&self) -> i64 {
        self.clock_millis()
    }

    /// Admit only canonical ad bindings when their read owner is ready.
    fn ad_serving_available(&self) -> bool {
        self.browser.home.is_some()
    }

    /// Read cache-safe creative metadata without issuing a token or recording an impression.
    fn resolve_ad_serving_state(
        &self,
        placement_key: &str,
        now: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError> {
        let stores = self
            .browser
            .home
            .as_ref()
            .ok_or(AdServingReadError::Loader)?;
        if let Some(ads) = stores.ads.clone() {
            use ferry_application::persistence::{
                ad_public_serving::get_public_ad_serving_state_at,
                ad_serving_task_bridge::AdServingTaskBridge,
            };
            let (send, receive) = mpsc::sync_channel(1);
            let key = placement_key.to_owned();
            let _read = self.runtime.spawn(async move {
                let mut owner = AdServingTaskBridge::new(ads);
                let state = get_public_ad_serving_state_at(&mut owner, &key, now).await;
                let _ = send.send(state);
            });
            let state = receive
                .recv_timeout(HOME_SOURCE_TIMEOUT)
                .map_err(|_| AdServingReadError::Loader)?
                .map_err(|_| AdServingReadError::Loader)?;
            return Ok(AdServingState {
                creative: state.creative.map(|value| AdServingCreative {
                    placement_key: state.placement_key.clone(),
                    value,
                }),
                fingerprint: state.fingerprint,
                placement_key: state.placement_key,
            });
        }
        // the explicit local no-ads fixture has no persistent ad adapter
        use sha2::{Digest, Sha256};
        let canonical = serde_json::to_vec(&serde_json::json!([
            placement_key,
            null,
            null,
            null,
            null,
            null,
            null
        ]))
        .map_err(|_| AdServingReadError::Loader)?;
        Ok(AdServingState {
            creative: None,
            fingerprint: super::openai_camera_prepare::lower_hash(&Sha256::digest(canonical)),
            placement_key: placement_key.to_owned(),
        })
    }

    /// Dispatch real dynamic source owners or retain the fixed release path.
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        // the route-specific loaders retain source ordering, validation and ad state
        if let DocumentLoad::Public(plan) = &request.selected {
            if plan.matched.route.id == "home" {
                return load_home_route_snapshot(request, ad, self);
            }
            if browser_terminal_documents::supports(plan.matched.route.id) {
                let stores = self
                    .browser
                    .home
                    .as_ref()
                    .ok_or(SnapshotLoadFailure::Unavailable)?;
                return browser_terminal_documents::Request::load(
                    request,
                    ad,
                    &self.runtime,
                    &stores.terminals,
                    &stores.content,
                    stores.camera_frames.clone(),
                );
            }
            if super::browser_fare_documents::supports(plan.matched.route.id) {
                let stores = self
                    .browser
                    .home
                    .as_ref()
                    .ok_or(SnapshotLoadFailure::Unavailable)?;
                let fares = stores
                    .fares
                    .clone()
                    .ok_or(SnapshotLoadFailure::Unavailable)?;
                return super::browser_fare_documents::Request::load(
                    request,
                    ad,
                    &self.runtime,
                    &stores.terminals,
                    &stores.content,
                    fares,
                );
            }
            if is_leaderboard(plan.matched.route.id) {
                // ranking routes have no selected advertisement
                if ad.is_some() {
                    return Err(SnapshotLoadFailure::Integrity);
                }
                let sources = self
                    .browser
                    .leaderboards
                    .as_ref()
                    .ok_or(SnapshotLoadFailure::Unavailable)?;
                return sources.load(&self.runtime, request);
            }
        }
        if ad.is_some() {
            return Err(SnapshotLoadFailure::Integrity);
        }
        let editorial =
            (!matches!(request.selected, DocumentLoad::NotFound(_))).then_some(FixedEditorial {
                content_revision: &self.browser.editorial.version,
                published_at: self.browser.editorial.published_at.as_deref(),
                version: &self.browser.editorial.version,
            });
        load_fixed_route_snapshot(request, editorial)
    }

    /// Allocate only generated ASCII correlation identifiers independent of requests.
    fn next_correlation_id(&self) -> String {
        format!(
            "document-{}",
            self.browser.correlation.fetch_add(1, Ordering::Relaxed)
        )
    }

    /// Forward only the existing canonical renderer request to its retained owner.
    fn render(&self, correlation: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        self.browser.renderer.render(correlation, input)
    }
}

/// Borrow one actor projection as the canonical public home terminal summary.
fn home_terminal_summary(terminal: &HomeTerminalRow) -> HomeTerminalSummary<'_> {
    HomeTerminalSummary {
        abbreviation: &terminal.abbreviation,
        id: &terminal.id,
        location: HomeTerminalLocation {
            address: Some(HomeAddress {
                city: terminal.address.city.as_deref(),
                line1: terminal.address.line1.as_deref(),
                line2: terminal.address.line2.as_deref(),
                state: terminal.address.state.as_deref(),
                zip: terminal.address.zip.as_deref(),
            }),
            latitude: terminal.latitude,
            link: terminal.link.as_deref(),
            longitude: terminal.longitude,
        },
        name: &terminal.name,
        source_key: &terminal.id,
    }
}
