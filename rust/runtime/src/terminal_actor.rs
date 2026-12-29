//! Keep the live terminal model graph on a single process-local cache lane.

use super::{
    forecast_runtime, historical_schedule, historical_schedule_sql,
    notification_http::TripHint,
    notification_sql::Crossing,
    terminal_dock_sql, wsf_bulletin_sql, wsf_https, wsf_json, wsf_live,
    wsf_notification_observation::{self, QualifiedTransitions, ShortObservation, TransitionState},
    wsf_schedule_live, wsf_schedule_sql,
    wsf_seed_catalog::SeedCatalog,
    wsf_seed_input::WsfSeedInput,
    wsf_seed_models::{LiveTerminalRefresh, WsfSeedModels},
    wsf_short_sql,
};
use ferry_application::{
    api::{
        current_schedule::CurrentServiceDate,
        ordinary_cached_schedule_post_application::CachedSchedulePostCommand,
        ordinary_cached_wsf::{TerminalWsfReadPorts, WsfTerminalReadCommand, WsfVesselReadCommand},
        public_schedule_route_wire::PublicScheduleRouteErrorPort,
        public_schedule_route_wire::PublicScheduleWireResponse,
        public_schedule_service::PublicScheduleService,
        vessel_refresh::LocalVesselRefreshEffects,
        wsf_ordinary_dispatch::{WsfCurrentScheduleRoute, WsfDatedScheduleRoute},
        wsf_public_route_wire::{WsfPublicRouteStatusPort, WsfPublicWireResponse},
        wsf_public_routes::read_wsf_vessel_snapshot_route,
        wsf_public_schedule_read::WsfPublicScheduleActiveEffects,
        wsf_vessel_refresh_actual::WsfVesselRefreshActor,
    },
    contract::{Vessel, WsfStatus},
    http::{
        api_policy::{ChallengeHint, ErrorHints},
        static_sitemap_policy::{SeoPlace, SitemapTerminal, SitemapVessel},
    },
    jobs::{
        forecast_estimate_async_custody::{ForecastEstimateAsyncClock, ForecastEstimateAsyncState},
        forecast_historical_sample_weight::ForecastWeightTerminalLocation,
        forecast_live_crossing::ForecastLiveCrossing,
        forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
        forecast_postgres_exact_admission::{
            ExactPostgresForecastAdmission, ExactPostgresForecastOwner,
            admit_exact_postgres_forecast_for_sources, finish_exact_postgres_forecast,
        },
        forecast_public_background_refresh::PublicForecastWorkerStart,
        forecast_public_named_zone::ReviewedPublicForecastNamedZones,
        forecast_public_readiness::is_public_service_date_future,
        forecast_public_request::PublicForecastTimerPort,
        forecast_public_wait::PublicForecastTimeout,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
            ForecastWorkerRawRouteId,
        },
        openai_camera_round::OpenaiCameraRoundDeparture,
        public_schedule_live_refresh::PublicLiveScheduleWork,
        wsf_bulletin_notifications::WsfBulletinNotification,
        wsf_capacity_async_cache::{WsfCapacityAsyncCache, WsfCapacityAsyncCachePort},
        wsf_capacity_projected_timing::{
            WsfCapacityProjectedTimingClock, wsf_capacity_projected_departure,
        },
        wsf_capacity_provider::WsfCapacityProvider,
        wsf_capacity_refresh_async::{WsfCapacityRefreshAsyncResult, refresh_wsf_capacity_async},
        wsf_capacity_schedule_cache::WsfCapacityScheduleReceiptPort,
        wsf_corrected_departure_cache_sql::WsfCorrectedDepartureCacheSql,
        wsf_job_json_async_provider::WsfJobJsonAsyncClient,
        wsf_job_json_provider::WsfJobJsonProvider,
        wsf_json_provider::{WsfJsonEnvironment, WsfJsonStatus, WsfJsonTimeout},
        wsf_normal_route_daily_actual::{
            WsfNormalRouteDailyAuthority, WsfNormalRouteDailyProvider,
            WsfNormalRouteDailyRejection, refresh_wsf_normal_route_daily_actual,
        },
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
        wsf_sailing_lifecycle_notifications::WsfSailingLifecycleBaseUrl,
        wsf_schedule_pair_refresh::wsf_schedule_key,
        wsf_schedule_refresh::WsfSchedulePair,
        wsf_seed::{WsfSeedState, initialize_wsf_seed},
        wsf_terminal_refresh::{WsfTerminalCoordinatePresence, WsfTerminalRefreshCommit, WsfTerminalRefreshResult},
        wsf_vessel_model_cache::WsfVesselModelCache,
        wsf_vessel_status_async::{WsfVesselStatusAsync, WsfVesselStatusAsyncResult},
        wsf_vessel_status_cache_effects::{WsfVesselStatusCacheEffects, WsfVesselStatusClock},
        wsf_vessel_status_provider::WsfVesselLocationsProvider,
    },
    persistence::{
        leaderboard_vessel_snapshot_sql::LeaderboardVesselSnapshotSql,
        wsf_terminal_docks_sql::load_wsf_terminal_docks,
    },
    ssr::{
        snapshot_leaderboard_live_directories::{
            capture_live_leaderboard_terminals, capture_live_leaderboard_vessels,
        },
        snapshot_leaderboard_loader::{LeaderboardTerminalsRead, LeaderboardVesselsRead},
    },
};
use futures_util::future::{Either, select};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    cmp::Ordering as CmpOrdering,
    convert::Infallible,
    io,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::LocalSet,
    time::{sleep, timeout},
};

const QUEUE_CAPACITY: usize = 8;
const BOOT_TIMEOUT: Duration = Duration::from_secs(4);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(6);
const LIVE_STATUS_UNKNOWN: u8 = 0;
const LIVE_STATUS_ONLINE: u8 = 1;
const LIVE_STATUS_OFFLINE: u8 = 2;

struct Read {
    command: WsfTerminalReadCommand,
    reply: oneshot::Sender<WsfPublicWireResponse>,
}

enum Command {
    Terminal(Read),
    Vessel(WsfVesselReadCommand, oneshot::Sender<WsfPublicWireResponse>),
    VesselRefreshSnapshot(oneshot::Sender<WsfPublicWireResponse>),
    Discovery(oneshot::Sender<Option<SitemapCacheView>>),
    Home(oneshot::Sender<Option<HomeTerminalCollection>>),
    BrowserTerminal(
        super::browser_terminal_documents::Request,
        oneshot::Sender<
            Result<
                ferry_application::ssr::document_render::LoadedPublicSnapshot,
                ferry_application::ssr::document_render::SnapshotLoadFailure,
            >,
        >,
    ),
    BrowserFare(
        super::browser_fare_documents::Request,
        oneshot::Sender<
            Result<
                ferry_application::ssr::document_render::LoadedPublicSnapshot,
                ferry_application::ssr::document_render::SnapshotLoadFailure,
            >,
        >,
    ),
    LeaderboardDirectory(Directory, oneshot::Sender<Option<Vec<DirectoryEntry>>>),
    History(
        WsfDatedScheduleRoute,
        oneshot::Sender<Option<PublicScheduleWireResponse>>,
    ),
    Current(
        WsfCurrentScheduleRoute,
        oneshot::Sender<Option<PublicScheduleWireResponse>>,
    ),
    CachedSchedule(
        CachedSchedulePostCommand,
        oneshot::Sender<Option<PublicScheduleWireResponse>>,
    ),
    NativeCrossingDurations(String, oneshot::Sender<Option<Vec<f64>>>),
    RecommendationSchedule(
        String,
        String,
        String,
        oneshot::Sender<Option<WsfPublicScheduleRecord>>,
    ),
    NotificationCrossing(TripHint, oneshot::Sender<Option<Crossing>>),
    CameraDepartures(oneshot::Sender<Option<Vec<OpenaiCameraRoundDeparture>>>),
    LiveSchedulePairs(oneshot::Sender<Option<Vec<WsfSchedulePair>>>),
    ApplyLiveVessels(
        wsf_live::WsfLiveVesselBatch,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    ApplyLiveCameras(
        wsf_live::WsfLiveCameraBatch,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    ApplyLiveRoutes(
        wsf_live::WsfLiveRouteBatch,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    ApplyLiveTerminals(
        wsf_live::WsfLiveTerminalBatch,
        Option<f64>,
        Arc<AtomicBool>,
        oneshot::Sender<StagedTerminals>,
    ),
    CommitLiveTerminals(WsfTerminalRefreshCommit, oneshot::Sender<()>),
    ApplyLiveSchedules(
        wsf_live::WsfLiveScheduleBatch,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    FinishPublicSchedule(
        Result<wsf_live::WsfLiveScheduleBatch, wsf_live::WsfLiveRefreshResult>,
        Arc<AtomicBool>,
        PublicLiveScheduleWork,
    ),
    FinishScheduledForecast(forecast_runtime::WorkerResult),
    ApplyLiveShort(
        wsf_https::Transport,
        String,
        Arc<AtomicBool>,
        Option<(WsfSailingLifecycleBaseUrl, TransitionState)>,
        oneshot::Sender<StagedShort>,
    ),
    ApplyLiveVesselStatus(
        wsf_https::Transport,
        String,
        Arc<AtomicBool>,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    ApplyLiveDaily(
        wsf_https::Transport,
        String,
        Arc<AtomicBool>,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    ClearLiveSchedules(
        Arc<AtomicBool>,
        oneshot::Sender<wsf_live::WsfLiveRefreshResult>,
    ),
    InstallForecast(Arc<forecast_runtime::Runtime>, wsf_https::Transport, String),
    LiveWsfLost,
}

/// Return cache outcome, inert candidates and the unpublished refresh receipt.
pub(super) struct StagedTerminals {
    pub(super) result: wsf_live::WsfLiveRefreshResult,
    pub(super) notifications: Vec<(String, WsfBulletinNotification)>,
    pub(super) commit: Option<WsfTerminalRefreshCommit>,
}

/// Return short cache custody and captured observations together.
pub(super) struct StagedShort {
    pub(super) result: wsf_live::WsfLiveRefreshResult,
    pub(super) observations: Option<ShortObservation>,
}

/// Retain the exact foreground compute and directed WSF provider owners on the actor lane.
#[derive(Clone)]
struct LiveForecast {
    access_code: String,
    runtime: Arc<forecast_runtime::Runtime>,
    transport: wsf_https::Transport,
}

/// Select only the directory the admitted public route requires.
pub(super) enum Directory {
    Terminals,
    Vessels,
}

/// Transfer stable record labels without copying model pointers across threads.
pub(super) struct DirectoryEntry {
    pub id: String,
    pub name: String,
    pub key: String,
}

impl DirectoryEntry {
    /// Copy one already projected public directory record.
    fn new(id: &str, name: &str, key: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            key: key.to_owned(),
        }
    }
}

/// Retain both ordered Model.getAll projections from the exact same actor turn.
pub(super) struct SitemapCacheView {
    pub terminals: Vec<SitemapTerminal>,
    pub vessels: Vec<SitemapVessel>,
}

/// Carry the exact owned address fields consumed by the home snapshot.
pub(super) struct HomeTerminalAddress {
    pub city: Option<String>,
    pub line1: Option<String>,
    pub line2: Option<String>,
    pub state: Option<String>,
    pub zip: Option<String>,
}

/// Carry one actor-owned terminal projection across the cache thread boundary.
pub(super) struct HomeTerminalRow {
    pub abbreviation: String,
    pub address: HomeTerminalAddress,
    pub id: String,
    pub latitude: f64,
    pub link: Option<String>,
    pub longitude: f64,
    pub name: String,
}

/// Preserve projection failure separately from actor or SQL availability.
pub(super) struct HomeTerminalCollection {
    pub terminals: Result<Vec<HomeTerminalRow>, ()>,
}

struct HomeTerminalSource {
    abbreviation: String,
    address: HomeTerminalAddress,
    id: String,
    latitude: WsfTerminalCoordinatePresence,
    link: Option<String>,
    longitude: WsfTerminalCoordinatePresence,
    name: String,
}

pub(super) struct TerminalActor {
    reads: mpsc::Sender<Command>,
    history_enabled: bool,
    live_status: Arc<AtomicU8>,
    published: Arc<AtomicBool>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    worker: Mutex<Option<CacheWorker>>,
}

struct CacheWorker {
    thread: thread::JoinHandle<()>,
    finished: oneshot::Receiver<()>,
}

#[derive(Default)]
struct LiveWsfReadiness {
    cameras: bool,
    capacity: bool,
    routes: bool,
    schedules: bool,
    short_vessels: bool,
    terminals: bool,
    vessels: bool,
}

impl LiveWsfReadiness {
    /// Publish online only after every independently refreshed core source is current.
    fn publish(&self, status: &AtomicU8) {
        if self.cameras
            && self.capacity
            && self.routes
            && self.schedules
            && self.short_vessels
            && self.terminals
            && self.vessels
        {
            status.store(LIVE_STATUS_ONLINE, Ordering::Release);
        } else if status.load(Ordering::Acquire) != LIVE_STATUS_UNKNOWN {
            status.store(LIVE_STATUS_OFFLINE, Ordering::Release);
        }
    }
}

// clear the published cache state even if the owner panics
struct Publication<'a>(&'a AtomicBool);

impl Drop for Publication<'_> {
    /// Withdraw publication before giving up the cache.
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl TerminalActor {
    /// Start the checked-in seed once on the thread that will own all its model identities.
    pub(super) async fn start(
        docks: Arc<terminal_dock_sql::Database>,
        bulletins: wsf_bulletin_sql::Database,
        schedule_crossings: Arc<wsf_schedule_sql::Database>,
        short_persistence: wsf_short_sql::Database,
        history: Option<Arc<historical_schedule_sql::Database>>,
        passive_deployment: bool,
    ) -> io::Result<Self> {
        let (reads, incoming) = mpsc::channel(QUEUE_CAPACITY);
        let (ready, startup) = oneshot::channel();
        let (stop, shutdown) = oneshot::channel();
        let (finished, exited) = oneshot::channel();
        let published = Arc::new(AtomicBool::new(false));
        let worker_publication = Arc::clone(&published);
        let live_status = Arc::new(AtomicU8::new(LIVE_STATUS_UNKNOWN));
        let worker_live_status = Arc::clone(&live_status);
        let history_enabled = history.is_some();
        let internal = reads.clone();
        // signal normal exit only after dropping the private runtime
        let worker = thread::Builder::new()
            .name("ferry-terminal-cache".into())
            .spawn(move || {
                run(
                    docks,
                    bulletins,
                    schedule_crossings,
                    short_persistence,
                    history,
                    passive_deployment,
                    internal,
                    incoming,
                    shutdown,
                    ready,
                    &worker_publication,
                    &worker_live_status,
                );
                let _ = finished.send(());
            })?;
        let actor = Self {
            reads,
            history_enabled,
            live_status,
            published,
            stop: Mutex::new(Some(stop)),
            worker: Mutex::new(Some(CacheWorker {
                thread: worker,
                finished: exited,
            })),
        };
        match timeout(BOOT_TIMEOUT, startup).await {
            Ok(Ok(Ok(()))) => Ok(actor),
            _ => {
                actor.close().await?;
                Err(io::Error::other("terminal seed could not be loaded"))
            }
        }
    }

    /// Report live seed publication rather than the actor handle's presence.
    pub(super) fn is_ready(&self) -> bool {
        self.published.load(Ordering::Acquire)
    }

    /// Admit the dated read only when the physical history source is configured.
    pub(super) const fn history_enabled(&self) -> bool {
        self.history_enabled
    }

    /// Return only a fully published live-source state, never seed or partial metadata health.
    pub(super) fn live_status(&self) -> Option<WsfStatus> {
        match self.live_status.load(Ordering::Acquire) {
            LIVE_STATUS_ONLINE => Some(WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }),
            LIVE_STATUS_OFFLINE => Some(WsfStatus {
                core_ready: Some(true),
                offline: true,
                warming: Some(false),
            }),
            _ => None,
        }
    }

    /// Submit only one admitted HTTP read without transporting the request head.
    pub(super) async fn read(
        &self,
        command: WsfTerminalReadCommand,
    ) -> Option<WsfPublicWireResponse> {
        let (reply, result) = oneshot::channel();
        self.reads
            .try_send(Command::Terminal(Read { command, reply }))
            .ok()?;
        result.await.ok()
    }

    /// Use the actual vessel cache without requiring a terminal dock query.
    pub(super) async fn read_vessel(
        &self,
        command: WsfVesselReadCommand,
    ) -> Option<WsfPublicWireResponse> {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::Vessel(command, reply)).ok()?;
        received.await.ok()
    }

    /// Read the coherent fleet snapshot after a request-triggered refresh settles.
    pub(super) async fn read_vessel_refresh_snapshot(&self) -> Option<WsfPublicWireResponse> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::VesselRefreshSnapshot(reply))
            .ok()?;
        received.await.ok()
    }

    /// Project only current public names, slugs and mates for the sitemap owner.
    pub(super) async fn sitemap(&self) -> Option<SitemapCacheView> {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::Discovery(reply)).ok()?;
        received.await.ok().flatten()
    }

    /// Read one ordered home directory from the live actor publication.
    pub(super) async fn home(&self) -> Option<HomeTerminalCollection> {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::Home(reply)).ok()?;
        received.await.ok().flatten()
    }

    /// Retain one already-admitted directional document on the model-owning lane.
    pub(super) async fn browser_terminal_document(
        &self,
        request: super::browser_terminal_documents::Request,
    ) -> Result<
        ferry_application::ssr::document_render::LoadedPublicSnapshot,
        ferry_application::ssr::document_render::SnapshotLoadFailure,
    > {
        use ferry_application::ssr::document_render::SnapshotLoadFailure::Unavailable;
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::BrowserTerminal(request, reply))
            .map_err(|_| Unavailable)?;
        received.await.map_err(|_| Unavailable)?
    }

    /// Hold one directionally admitted fare publication on the cache lane.
    pub(super) async fn browser_fare_document(
        &self,
        request: super::browser_fare_documents::Request,
    ) -> Result<
        ferry_application::ssr::document_render::LoadedPublicSnapshot,
        ferry_application::ssr::document_render::SnapshotLoadFailure,
    > {
        use ferry_application::ssr::document_render::SnapshotLoadFailure::Unavailable;
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::BrowserFare(request, reply))
            .map_err(|_| Unavailable)?;
        received.await.map_err(|_| Unavailable)?
    }

    /// Transfer current labels without acquiring dock, projection, or provider reads.
    pub(super) async fn leaderboard_directory(
        &self,
        directory: Directory,
    ) -> Option<Vec<DirectoryEntry>> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::LeaderboardDirectory(directory, reply))
            .ok()?;
        received.await.ok().flatten()
    }

    /// Transfer only the sealed dated route to the cache and database owner.
    pub(super) async fn history(
        &self,
        command: WsfDatedScheduleRoute,
    ) -> Option<PublicScheduleWireResponse> {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::History(command, reply)).ok()?;
        received.await.ok().flatten()
    }

    /// Read one current route from the actor-owned refreshed schedule cache.
    pub(super) async fn current(
        &self,
        route: WsfCurrentScheduleRoute,
    ) -> Option<PublicScheduleWireResponse> {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::Current(route, reply)).ok()?;
        received.await.ok().flatten()
    }

    /// Read the retained actual cache without any historical or provider capability.
    pub(super) async fn cached_schedule(
        &self,
        command: CachedSchedulePostCommand,
    ) -> Option<PublicScheduleWireResponse> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::CachedSchedule(command, reply))
            .ok()?;
        received.await.ok().flatten()
    }

    /// Copy route crossing times while preserving an available empty route set.
    pub(super) async fn native_crossing_durations(&self, terminal_id: &str) -> Option<Vec<f64>> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::NativeCrossingDurations(
                terminal_id.to_owned(),
                reply,
            ))
            .ok()?;
        received.await.ok().flatten()
    }

    /// Snapshot one exact directed schedule while preserving unavailable versus not-found.
    pub(super) async fn recommendation_schedule(
        &self,
        departure: &str,
        arrival: &str,
        date: &str,
    ) -> Option<Option<WsfPublicScheduleRecord>> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::RecommendationSchedule(
                departure.to_owned(),
                arrival.to_owned(),
                date.to_owned(),
                reply,
            ))
            .ok()?;
        received.await.ok()
    }

    /// resolve a public crossing on the actor that owns live status
    pub(super) async fn notification_crossing(&self, hint: TripHint) -> Option<Crossing> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::NotificationCrossing(hint, reply))
            .ok()?;
        tokio::time::timeout(Duration::from_secs(2), received)
            .await
            .ok()?
            .ok()?
    }

    /// Project every retained current and carry-over sailing with the canonical delay authority.
    pub(super) async fn camera_departures(&self) -> Option<Vec<OpenaiCameraRoundDeparture>> {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::CameraDepartures(reply)).ok()?;
        received.await.ok().flatten()
    }

    /// Copy the current source-ordered directed schedule pair roster.
    pub(super) async fn live_schedule_pairs(&self) -> Option<Vec<WsfSchedulePair>> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::LiveSchedulePairs(reply))
            .ok()?;
        received.await.ok().flatten()
    }

    /// Apply one settled live vessel batch without provider I/O on the cache actor.
    pub(super) async fn apply_live_vessels(
        &self,
        batch: wsf_live::WsfLiveVesselBatch,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveVessels(batch, reply))
            .ok()?;
        received.await.ok()
    }

    /// Apply one settled live camera document on the camera-cache owner.
    pub(super) async fn apply_live_cameras(
        &self,
        batch: wsf_live::WsfLiveCameraBatch,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveCameras(batch, reply))
            .ok()?;
        received.await.ok()
    }

    /// Apply one fully settled route generation without provider I/O on the cache actor.
    pub(super) async fn apply_live_routes(
        &self,
        batch: wsf_live::WsfLiveRouteBatch,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveRoutes(batch, reply))
            .ok()?;
        received.await.ok()
    }

    /// Apply one settled terminal generation with serial real bulletin persistence.
    pub(super) async fn apply_live_terminals(
        &self,
        batch: wsf_live::WsfLiveTerminalBatch,
        startup_time_seconds: Option<f64>,
        fence: Arc<AtomicBool>,
    ) -> Option<StagedTerminals> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveTerminals(batch, startup_time_seconds, fence, reply))
            .ok()?;
        received.await.ok()
    }

    /// Promote the actor cursor only after the scheduler settles and hands off.
    pub(super) async fn commit_live_terminals(&self, commit: WsfTerminalRefreshCommit) -> bool {
        let (reply, received) = oneshot::channel();
        self.reads.try_send(Command::CommitLiveTerminals(commit, reply)).is_ok()
            && received.await.is_ok()
    }

    /// Install the active production forecast reader before scheduler admission opens.
    pub(super) fn install_forecast(
        &self,
        runtime: Arc<forecast_runtime::Runtime>,
        transport: wsf_https::Transport,
        access_code: String,
    ) -> bool {
        self.reads
            .try_send(Command::InstallForecast(runtime, transport, access_code))
            .is_ok()
    }

    /// Apply one settled daily schedule generation with physical crossing reads.
    pub(super) async fn apply_live_schedules(
        &self,
        batch: wsf_live::WsfLiveScheduleBatch,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveSchedules(batch, reply))
            .ok()?;
        received.await.ok()
    }

    /// Run the exact vessel-status and capacity actors on their cache-owning thread.
    pub(super) async fn apply_live_short(
        &self,
        transport: wsf_https::Transport,
        access_code: String,
        fence: Arc<AtomicBool>,
        transition_state: Option<(WsfSailingLifecycleBaseUrl, TransitionState)>,
    ) -> Option<StagedShort> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveShort(
                transport,
                access_code,
                fence,
                transition_state,
                reply,
            ))
            .ok()?;
        received.await.ok()
    }

    /// Run only the request-triggered vessel-status effect on the existing cache owner.
    pub(super) async fn apply_live_vessel_status(
        &self,
        transport: wsf_https::Transport,
        access_code: String,
        fence: Arc<AtomicBool>,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveVesselStatus(
                transport,
                access_code,
                fence,
                reply,
            ))
            .ok()?;
        received.await.ok()
    }

    /// Run the daily route-vessel inference on the cache and provider owner thread.
    pub(super) async fn apply_live_daily(
        &self,
        transport: wsf_https::Transport,
        access_code: String,
        fence: Arc<AtomicBool>,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ApplyLiveDaily(
                transport,
                access_code,
                fence,
                reply,
            ))
            .ok()?;
        received.await.ok()
    }

    /// Purge only the rebuildable schedule cache under the current operation fence.
    pub(super) async fn clear_live_schedules(
        &self,
        fence: Arc<AtomicBool>,
    ) -> Option<wsf_live::WsfLiveRefreshResult> {
        let (reply, received) = oneshot::channel();
        self.reads
            .try_send(Command::ClearLiveSchedules(fence, reply))
            .ok()?;
        received.await.ok()
    }

    /// Withdraw live WSF publication after the scheduler loses physical custody.
    pub(super) fn mark_live_wsf_lost(&self) {
        let _ = self.reads.try_send(Command::LiveWsfLost);
    }

    /// Stop new cache work, retire the physical dock reader, and join the sole cache thread.
    pub(super) async fn close(&self) -> io::Result<()> {
        // close admission while the worker drains its current read
        self.published.store(false, Ordering::Release);
        if let Some(stop) = self.stop.lock().expect("terminal stop").take() {
            let _ = stop.send(());
        }
        let worker = self.worker.lock().expect("terminal worker").take();
        // never enqueue an unabortable join on the web runtime
        if let Some(worker) = worker {
            retire(worker, CLOSE_TIMEOUT).await?;
        }
        Ok(())
    }
}

/// Detach on timeout so a stuck thread cannot pin runtime shutdown.
async fn retire(worker: CacheWorker, budget: Duration) -> io::Result<()> {
    match timeout(budget, worker.finished).await {
        Ok(Ok(())) => worker
            .thread
            .join()
            .map_err(|_| io::Error::other("terminal cache thread failed")),
        Ok(Err(_)) => Err(io::Error::other("terminal cache thread failed")),
        Err(_) => Err(io::Error::other("terminal cache retirement unconfirmed")),
    }
}

/// Bind the non-Send model identities and PostgreSQL drivers to one private runtime.
fn run(
    docks: Arc<terminal_dock_sql::Database>,
    mut bulletins: wsf_bulletin_sql::Database,
    schedule_crossings: Arc<wsf_schedule_sql::Database>,
    short_persistence: wsf_short_sql::Database,
    history: Option<Arc<historical_schedule_sql::Database>>,
    passive_deployment: bool,
    internal: mpsc::Sender<Command>,
    mut incoming: mpsc::Receiver<Command>,
    mut shutdown: oneshot::Receiver<()>,
    ready: oneshot::Sender<io::Result<()>>,
    published: &AtomicBool,
    live_status: &AtomicU8,
) {
    let booted = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| boot().map(|models| (runtime, models)));
    let (runtime, mut models) = match booted {
        Ok(booted) => booted,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut effects = docks.effects();
    let mut vessels = WsfVesselModelCache::new();
    let mut vessel_state =
        ferry_application::jobs::wsf_vessel_metadata_refresh::WsfVesselMetadataState::new();
    let mut terminal_state =
        ferry_application::jobs::wsf_terminal_refresh::WsfTerminalRefreshState::new();
    let schedules = WsfPublicScheduleCache::default();
    let mut schedule_transport = schedule_crossings.transport();
    let schedule_reads = Rc::new(PublicScheduleService::default());
    let mut short_provider = WsfJobJsonProvider::new();
    let mut vessel_status = WsfVesselStatusAsync::new();
    let mut qualified_notifications = QualifiedTransitions::default();
    let mut forecast: Option<LiveForecast> = None;
    let mut scheduled_forecast = ForecastEstimateAsyncState::new();
    let mut scheduled_forecast_owner: Option<ExactPostgresForecastOwner> = None;
    let mut seed_flags = WsfJsonStatus::new();
    seed_flags.set_core_ready(true);
    let mut status = SeededStatus {
        flags: seed_flags,
        passive_deployment,
    };
    let mut live_readiness = LiveWsfReadiness::default();
    let publication = Publication(published);
    published.store(true, Ordering::Release);
    // reject startup if no parent remains to own shutdown and join
    if ready.send(Ok(())).is_err() {
        return;
    }
    LocalSet::new().block_on(&runtime, async {
        loop {
            let read = match select(&mut shutdown, std::pin::pin!(incoming.recv())).await {
                Either::Left(_) => break,
                Either::Right((read, _)) => read,
            };
            let Some(command) = read else {
                break;
            };
            let Read { command, reply } = match command {
                Command::Terminal(read) => read,
                Command::Vessel(command, reply) => {
                    let _ = reply.send(command.execute(&vessels.read_view(), &mut status));
                    continue;
                }
                Command::VesselRefreshSnapshot(reply) => {
                    let _ = reply.send(read_wsf_vessel_snapshot_route(
                        &vessels.read_view(),
                        &mut status,
                    ));
                    continue;
                }
                Command::Discovery(reply) => {
                    let _ = reply.send(sitemap(&mut models, &vessels));
                    continue;
                }
                Command::Home(reply) => {
                    // a canceled snapshot cannot start a new dock scan
                    if reply.is_closed() {
                        continue;
                    }
                    let _ = reply.send(home(&mut models, &mut effects).await);
                    continue;
                }
                Command::BrowserTerminal(request, reply) => {
                    // don't start a dock query for a document whose observer was retired
                    if reply.is_closed() {
                        continue;
                    }
                    let docks = load_wsf_terminal_docks(&mut effects).await.unwrap_or_default();
                    if !reply.is_closed() {
                        let outcome = match models.ready_models() {
                            Some(models) => request.project(
                                models, &docks, &schedule_reads, &schedules, vessels.read_view(),
                                status.wsf_status(), history.as_ref(),
                            ).await,
                            None => Err(ferry_application::ssr::document_render::SnapshotLoadFailure::Unavailable),
                        };
                        let _ = reply.send(outcome);
                    }
                    continue;
                }
                Command::BrowserFare(request, reply) => {
                    // skip a retired fare document before opening the shared dock query
                    if reply.is_closed() {
                        continue;
                    }
                    let docks = load_wsf_terminal_docks(&mut effects).await.unwrap_or_default();
                    if !reply.is_closed() {
                        let result = models.ready_models().ok_or(
                            ferry_application::ssr::document_render::SnapshotLoadFailure::Unavailable,
                        ).and_then(|models| request.project(models, &docks));
                        let _ = reply.send(result);
                    }
                    continue;
                }
                Command::LeaderboardDirectory(directory, reply) => {
                    // a canceled query no longer owns a read
                    if !reply.is_closed() {
                        let _ = reply.send(leaderboard_directory(directory, &mut models, &vessels));
                    }
                    continue;
                }
                Command::History(command, reply) => {
                    // a dropped waiter never opens a new historical read
                    if reply.is_closed() {
                        continue;
                    }
                    let now = epoch_millis() as f64;
                    let service_date = ForecastPacificCalendar::project_service_date(now / 1_000.0)
                        .ok()
                        .flatten();
                    let active = forecast
                        .as_ref()
                        .filter(|forecast| forecast.runtime.is_admitted());
                    // keep warm current-day reads fast and send cold reads to the live owner
                    if let Some(response) = historical_schedule::dated_current(
                        command.input(),
                        &schedule_reads,
                        &schedules,
                        status.wsf_status(),
                        service_date.as_deref(),
                        active.is_some(),
                    ) {
                        let _ = reply.send(Some(response));
                        continue;
                    }
                    let active = active
                        .filter(|_| {
                            // exclude completed service days from provider work
                            dated_schedule_can_refresh(
                                command.input().date,
                                service_date.as_deref(),
                                now,
                            )
                        })
                        .cloned();
                    // a local detached waiter keeps the model actor responsive during its budget
                    if let Some(active) = active {
                        let schedule_reads = Rc::clone(&schedule_reads);
                        let schedules = schedules.clone();
                        let current_status = status.wsf_status();
                        let terminals = forecast_terminal_locations(&models);
                        let internal = internal.clone();
                        tokio::task::spawn_local(async move {
                            let result = historical_schedule::dated_active(
                                command,
                                &schedule_reads,
                                &schedules,
                                current_status,
                                ActiveForecastEffects {
                                    access_code: active.access_code,
                                    internal: internal.clone(),
                                    runtime: active.runtime,
                                    service: Rc::clone(&schedule_reads),
                                    terminals,
                                    transport: active.transport,
                                },
                            )
                            .await;
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    let result = match &history {
                        Some(database) => {
                            historical_schedule::read(
                                command,
                                &schedule_reads,
                                &schedules,
                                &vessels.read_view(),
                                status.wsf_status(),
                                &mut database.effects(),
                            )
                            .await
                        }
                        None => None,
                    };
                    let _ = reply.send(result);
                    continue;
                }
                Command::Current(route, reply) => {
                    let active = forecast
                        .as_ref()
                        .filter(|forecast| forecast.runtime.is_admitted())
                        .cloned();
                    let current_status = status.wsf_status();
                    // detach the bounded waiter so unrelated actor commands continue immediately
                    if let Some(active) = active {
                        let schedule_reads = Rc::clone(&schedule_reads);
                        let schedules = schedules.clone();
                        let terminals = forecast_terminal_locations(&models);
                        let internal = internal.clone();
                        tokio::task::spawn_local(async move {
                            let result = historical_schedule::current_active(
                                route,
                                &schedule_reads,
                                &schedules,
                                current_status,
                                ActiveForecastEffects {
                                    access_code: active.access_code,
                                    internal: internal.clone(),
                                    runtime: active.runtime,
                                    service: Rc::clone(&schedule_reads),
                                    terminals,
                                    transport: active.transport,
                                },
                            )
                            .await;
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    let result = historical_schedule::current(
                        route,
                        &schedule_reads,
                        &schedules,
                        current_status,
                    );
                    let _ = reply.send(result);
                    continue;
                }
                Command::CachedSchedule(command, reply) => {
                    let _ = reply.send(historical_schedule::cached_post(
                        command,
                        &schedule_reads,
                        &schedules,
                        status.wsf_status(),
                    ));
                    continue;
                }
                Command::NativeCrossingDurations(terminal_id, reply) => {
                    // an available actor returns Some(empty) when no current route matches
                    let _ = reply.send(Some(models.crossing_durations(&terminal_id)));
                    continue;
                }
                Command::RecommendationSchedule(departure, arrival, date, reply) => {
                    // clone only the requested publication from the actor-owned cache
                    let schedule = schedules
                        .get(&wsf_schedule_key(&departure, &arrival, &date))
                        .map(|schedule| schedule.snapshot().as_ref().clone());
                    let _ = reply.send(schedule);
                    continue;
                }
                Command::NotificationCrossing(hint, reply) => {
                    // consult one coherent vessel and schedule publication
                    let _ = reply.send(notification_crossing(&vessels, &schedules, hint));
                    continue;
                }
                Command::CameraDepartures(reply) => {
                    // one actor turn observes a coherent set of schedule publications
                    let _ = reply.send(camera_departures(&schedules));
                    continue;
                }
                Command::LiveSchedulePairs(reply) => {
                    // an available empty roster remains distinct from actor unavailability
                    let _ = reply.send(Some(models.schedule_pairs()));
                    continue;
                }
                Command::ApplyLiveVessels(batch, reply) => {
                    // settled batches keep all provider latency outside public cache reads
                    let (result, provider_status) =
                        wsf_live::apply_vessels(&mut vessel_state, &mut vessels, batch);
                    status.flags = provider_status;
                    status.flags.set_core_ready(true);
                    status.flags.set_warming(false);
                    // only a current successful provider generation clears passive status
                    status.passive_deployment = !matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    );
                    live_readiness.vessels = !status.passive_deployment;
                    live_readiness.publish(live_status);
                    let _ = reply.send(result);
                    continue;
                }
                Command::ApplyLiveCameras(batch, reply) => {
                    // the actor applies provider and configured cameras before terminal refresh
                    let (provider_status, response) = batch.into_parts();
                    let applied = models.apply_live_cameras(response);
                    let result = match applied {
                        Ok((entries, true)) => wsf_live::WsfLiveRefreshResult::Applied {
                            entries,
                            changed: true,
                            offline: provider_status.offline(),
                        },
                        Ok((entries, false)) => wsf_live::WsfLiveRefreshResult::Applied {
                            entries,
                            changed: false,
                            offline: true,
                        },
                        Err(()) => wsf_live::WsfLiveRefreshResult::Failed,
                    };
                    live_readiness.cameras = matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    );
                    live_readiness.publish(live_status);
                    let _ = reply.send(result);
                    continue;
                }
                Command::ApplyLiveRoutes(batch, reply) => {
                    // route cache work remains synchronous and bounded to one actor turn
                    let (result, provider_status) =
                        wsf_live::apply_routes(models.live_route_cache(), batch);
                    status.flags = provider_status;
                    status.flags.set_core_ready(true);
                    status.flags.set_warming(false);
                    // only a current successful provider generation clears passive status
                    status.passive_deployment = !matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    );
                    live_readiness.routes = !status.passive_deployment;
                    live_readiness.publish(live_status);
                    let _ = reply.send(result);
                    continue;
                }
                Command::ApplyLiveTerminals(batch, startup_time_seconds, fence, reply) => {
                    let (flush, provider_status, terminals) = batch.into_parts();
                    // apply public cache and bulletin SQL without admitting any send
                    let LiveTerminalRefresh { notifications, result: applied } = models
                        .apply_live_terminals(
                            &terminal_state,
                            flush,
                            terminals,
                            &mut bulletins,
                            startup_time_seconds,
                            &fence,
                        )
                        .await;
                    let (result, commit) = match applied {
                        Ok((WsfTerminalRefreshResult::Refreshed {
                            cached_terminals,
                            refreshed_terminals,
                        }, commit)) => (wsf_live::WsfLiveRefreshResult::Applied {
                            entries: cached_terminals,
                            changed: refreshed_terminals > 0,
                            offline: provider_status.offline(),
                        }, commit),
                        Ok((WsfTerminalRefreshResult::SkippedUnchanged
                            | WsfTerminalRefreshResult::SkippedNoTerminals, None
                        )) => (wsf_live::WsfLiveRefreshResult::Applied {
                            entries: models.ready_models().map_or(0, |ready| ready.terminals.len()),
                            changed: false,
                            offline: provider_status.offline(),
                        }, None),
                        _ => (wsf_live::WsfLiveRefreshResult::Failed, None),
                    };
                    status.flags = provider_status;
                    status.flags.set_core_ready(true);
                    status.flags.set_warming(false);
                    status.passive_deployment = !matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    );
                    live_readiness.terminals = !status.passive_deployment;
                    live_readiness.publish(live_status);
                    let _ = reply.send(StagedTerminals { result, notifications, commit });
                    continue;
                }
                Command::CommitLiveTerminals(commit, reply) => {
                    commit.commit(&mut terminal_state);
                    let _ = reply.send(());
                    continue;
                }
                Command::ApplyLiveSchedules(batch, reply) => {
                    // provider documents are settled; only bounded SQL remains on this actor turn
                    let result = wsf_schedule_live::apply(
                        &schedules,
                        &models,
                        &vessels,
                        &mut schedule_transport,
                        batch,
                    )
                    .await;
                    live_readiness.schedules = matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    );
                    live_readiness.publish(live_status);
                    let _ = reply.send(result);
                    continue;
                }
                Command::FinishPublicSchedule(result, fence, work) => {
                    // a revoked generation may settle its waiter but cannot publish cache state
                    if let Ok(batch) = result
                        && fence.load(Ordering::Acquire)
                    {
                        let _ = wsf_schedule_live::apply_fenced(
                            &schedules,
                            &models,
                            &vessels,
                            &mut schedule_transport,
                            batch,
                            &fence,
                        )
                        .await;
                    }
                    let _ = schedule_reads.finish_live_refresh(work);
                    continue;
                }
                Command::FinishScheduledForecast(result) => {
                    let Some(owner) = scheduled_forecast_owner.take() else {
                        continue;
                    };
                    // a crossed completion retains the exact owner and keeps overlap fail closed
                    if let Err(rejected) =
                        finish_exact_postgres_forecast(&mut scheduled_forecast, owner, result)
                    {
                        scheduled_forecast_owner = Some(rejected.owner);
                        eprintln!("scheduled forecast completion identity rejected");
                    }
                    continue;
                }
                Command::ApplyLiveShort(
                    mut transport,
                    access_code,
                    fence,
                    transition_state,
                    reply,
                ) => {
                    // provider and physical writes share the same monitored operation fence
                    let (result, vessel_online, capacity_online) = apply_live_short(
                        &mut short_provider,
                        &mut vessel_status,
                        &mut transport,
                        &access_code,
                        Arc::clone(&fence),
                        &short_persistence,
                        &mut models,
                        &mut vessels,
                        &schedules,
                    )
                    .await;
                    // successful capacity starts best-effort estimates before notification effects
                    if matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    ) && fence.load(Ordering::Acquire)
                    {
                        if let Some(forecast) = &forecast {
                            start_scheduled_forecast(
                                forecast,
                                &schedules,
                                &models,
                                &mut scheduled_forecast,
                                &mut scheduled_forecast_owner,
                                &internal,
                            );
                        }
                    }
                    // capture source evidence without recipient SQL or transport
                    let mut observations = None;
                    if matches!(
                        result,
                        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. }
                    ) && fence.load(Ordering::Acquire)
                        && let Some((base_url, transitions)) = transition_state
                    {
                        observations = Some(wsf_notification_observation::capture(
                            &models, &vessels, &schedules, &base_url, transitions,
                            &mut qualified_notifications
                        ));
                    }
                    live_readiness.short_vessels = vessel_online;
                    live_readiness.capacity = capacity_online;
                    live_readiness.publish(live_status);
                    let _ = reply.send(StagedShort { result, observations });
                    continue;
                }
                Command::ApplyLiveVesselStatus(mut transport, access_code, fence, reply) => {
                    // the public POST shares the exact status actor without starting capacity work
                    let (result, _) = apply_live_vessel_status(
                        &mut short_provider,
                        &mut vessel_status,
                        &mut transport,
                        &access_code,
                        fence,
                        &short_persistence,
                        &mut models,
                        &mut vessels,
                        &schedules,
                    )
                    .await;
                    let _ = reply.send(result);
                    continue;
                }
                Command::ApplyLiveDaily(mut transport, access_code, fence, reply) => {
                    // provider, cache, and physical model writes share one monitored fence
                    let result = apply_live_daily(
                        &mut short_provider,
                        &mut transport,
                        &access_code,
                        Arc::clone(&fence),
                        &short_persistence,
                        &mut models,
                        &vessels,
                    )
                    .await;
                    let _ = reply.send(result);
                    continue;
                }
                Command::ClearLiveSchedules(fence, reply) => {
                    // no cache mutation begins after operation or owner revocation
                    let result = if fence.load(Ordering::Acquire) {
                        let entries = schedules.ordered_handles().len();
                        schedules.purge();
                        live_readiness.schedules = false;
                        live_readiness.publish(live_status);
                        wsf_live::WsfLiveRefreshResult::Applied {
                            entries,
                            changed: entries > 0,
                            offline: false,
                        }
                    } else {
                        wsf_live::WsfLiveRefreshResult::Revoked
                    };
                    let _ = reply.send(result);
                    continue;
                }
                Command::InstallForecast(runtime, transport, access_code) => {
                    // a duplicate install cannot replace a running forecast effect owner
                    if forecast.is_none() {
                        forecast = Some(LiveForecast {
                            access_code,
                            runtime,
                            transport,
                        });
                    }
                    continue;
                }
                Command::LiveWsfLost => {
                    // foreground forecasts share the same production-owner activation lifetime
                    if let Some(runtime) = forecast.take() {
                        runtime.runtime.stop_admission();
                    }
                    // cache values remain visible only with an explicit offline source status
                    status.passive_deployment = true;
                    status.flags.set_warming(false);
                    // an unproved partial source remains unknown rather than becoming core-ready
                    if live_status.load(Ordering::Acquire) != LIVE_STATUS_UNKNOWN {
                        live_status.store(LIVE_STATUS_OFFLINE, Ordering::Release);
                    }
                    continue;
                }
            };
            // an observer that dropped before queue admission cannot start a new scan
            if reply.is_closed() {
                continue;
            }
            let Some(cache) = models.ready_models() else {
                break;
            };
            let response = command
                .execute(
                    TerminalWsfReadPorts {
                        terminals: cache.terminals,
                        docks: &mut effects,
                        warn: &mut |_| {
                            eprintln!("terminal dock overrides unavailable; using WSF locations")
                        },
                        bulletin_authority: cache.bulletin_authority,
                    },
                    &mut status,
                )
                .await;
            let _ = reply.send(response);
        }
        incoming.close();
        drop(publication);
        docks.close().await;
        bulletins.close().await;
        schedule_crossings.close().await;
        short_persistence.close().await;
        // close drivers on the runtime that originally owned these sessions
        if let Some(history) = history {
            history.close().await;
        }
    });
}

struct ScheduledForecastClock;

impl ForecastEstimateAsyncClock for ScheduledForecastClock {
    /// Sample the source wall clock only after empty and overlap guards pass.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        epoch_millis()
    }
}

struct ScheduledForecastPrivateCrossings;

impl ForecastWorkerPrivateCrossingPort for ScheduledForecastPrivateCrossings {
    /// Preserve canonical route identity when an older schedule lacks owned row metadata.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Text(identity.crossing.arrival_id.clone()),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Absent,
            departure_id: ForecastWorkerRawRouteId::Text(identity.crossing.departure_id.clone()),
        }
    }
}

/// Admit one global five-minute estimate generation after successful short capacity application.
fn start_scheduled_forecast(
    forecast: &LiveForecast,
    schedules: &WsfPublicScheduleCache,
    models: &WsfSeedModels,
    state: &mut ForecastEstimateAsyncState,
    owner: &mut Option<ExactPostgresForecastOwner>,
    internal: &mpsc::Sender<Command>,
) {
    // a retained owner is the authoritative overlap guard even after invariant rejection
    if owner.is_some() {
        return;
    }
    let live = schedules.ordered_handles();
    let admission = admit_exact_postgres_forecast_for_sources(
        state,
        &live,
        &mut ScheduledForecastClock,
        &mut ScheduledForecastPrivateCrossings,
    );
    let ExactPostgresForecastAdmission::Held {
        work,
        owner: held,
        exit_receipt: _exit_receipt,
    } = admission
    else {
        return;
    };
    // exact admission guarantees no earlier owner can be replaced here
    *owner = Some(held);
    let runtime = Arc::clone(&forecast.runtime);
    let terminals = forecast_terminal_locations(models);
    let internal = internal.clone();
    tokio::task::spawn_local(async move {
        let completion = runtime.run(work, terminals).await;
        let _ = internal
            .send(Command::FinishScheduledForecast(completion))
            .await;
    });
}

/// Hold the exact public forecast worker capabilities on the terminal actor's local executor.
struct ActiveForecastEffects {
    access_code: String,
    internal: mpsc::Sender<Command>,
    runtime: Arc<forecast_runtime::Runtime>,
    service: Rc<PublicScheduleService>,
    terminals: Vec<(String, ForecastWeightTerminalLocation)>,
    transport: wsf_https::Transport,
}

impl PublicForecastTimerPort for ActiveForecastEffects {
    type Handle = tokio::task::JoinHandle<()>;

    /// Start one request-local eight-hundred-millisecond observation without cancelling work.
    fn start_public_forecast_timer(
        &mut self,
        delay_milliseconds: u64,
        notify: PublicForecastTimeout,
    ) -> Self::Handle {
        tokio::task::spawn_local(async move {
            sleep(Duration::from_millis(delay_milliseconds)).await;
            notify.report_elapsed();
        })
    }
}

impl ForecastWorkerPrivateCrossingPort for ActiveForecastEffects {
    /// Preserve canonical route identities if an older cache revision lacks private slot custody.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Text(identity.crossing.arrival_id.clone()),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Absent,
            departure_id: ForecastWorkerRawRouteId::Text(identity.crossing.departure_id.clone()),
        }
    }
}

impl WsfPublicScheduleActiveEffects for ActiveForecastEffects {
    /// Fetch one exact missing direction while the shared public-service claim coalesces joiners.
    fn launch_live_refresh(
        &mut self,
        raw: ferry_application::api::public_schedule_service::PublicScheduleRefreshInput,
        work: PublicLiveScheduleWork,
    ) {
        let Some(fence) = self.runtime.admission_fence() else {
            let _ = self.service.finish_live_refresh(work);
            return;
        };
        let access_code = self.access_code.clone();
        let internal = self.internal.clone();
        let transport = self.transport.clone();
        tokio::task::spawn_local(async move {
            let result = match wsf_live::WsfLiveProvider::new(transport, access_code) {
                Ok(mut provider) => {
                    provider
                        .fetch_schedules(
                            &raw.date,
                            vec![WsfSchedulePair {
                                mate_id: raw.arriving_id,
                                terminal_id: raw.departing_id,
                            }],
                            Arc::clone(&fence),
                        )
                        .await
                }
                Err(()) => Err(wsf_live::WsfLiveRefreshResult::Failed),
            };
            let _ = internal
                .send(Command::FinishPublicSchedule(result, fence, work))
                .await;
        });
    }

    /// Execute one exact worker and reconcile it through the service's retained generation.
    fn launch_schedule_forecast(&mut self, worker: PublicForecastWorkerStart) {
        let runtime = Arc::clone(&self.runtime);
        let service = Rc::clone(&self.service);
        let terminals = self.terminals.clone();
        tokio::task::spawn_local(async move {
            let completion = runtime.run(worker.work, terminals).await;
            let _ = service.finish_forecast(&worker.job, completion);
        });
    }
}

impl PublicScheduleRouteErrorPort<Infallible> for ActiveForecastEffects {
    /// Preserve the ordinary internal error policy without exposing forecast internals.
    fn schedule_error_hints<'a>(
        &self,
        _error: &'a ferry_application::api::public_schedule_service::PublicScheduleServiceError<
            Infallible,
        >,
    ) -> ErrorHints<'a> {
        ErrorHints {
            status: None,
            status_code: None,
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: ChallengeHint::Nullish,
        }
    }
}

/// Allow current and future dates without starting provider work for completed history.
fn dated_schedule_can_refresh(date: &str, current_service_date: Option<&str>, now: f64) -> bool {
    // compare canonical dates against the 03:00 Pacific service-day boundary
    if let (Some(date), Some(current)) = (CurrentServiceDate::new(date), current_service_date) {
        return date.as_str() >= current;
    }
    is_public_service_date_future(date, now, &mut ReviewedPublicForecastNamedZones).unwrap_or(false)
}

/// Freeze terminal geometry once so detached compute never touches non-Send cache identities.
fn forecast_terminal_locations(
    models: &WsfSeedModels,
) -> Vec<(String, ForecastWeightTerminalLocation)> {
    models
        .terminal_cache()
        .read_view()
        .ordered_handles()
        .into_iter()
        .map(|terminal| {
            let publication = terminal.publication();
            (
                terminal.id().to_owned(),
                ForecastWeightTerminalLocation {
                    latitude: publication.record.latitude.js_arithmetic_number(),
                    longitude: publication.record.longitude.js_arithmetic_number(),
                },
            )
        })
        .collect()
}

/// Run one source-ordered short refresh and report each independent readiness authority.
#[expect(
    clippy::too_many_arguments,
    reason = "the short actor keeps provider, cache, and persistence owners explicit"
)]
async fn apply_live_short(
    provider: &mut WsfJobJsonProvider,
    vessel_status: &mut WsfVesselStatusAsync,
    transport: &mut wsf_https::Transport,
    access_code: &str,
    fence: Arc<AtomicBool>,
    persistence: &wsf_short_sql::Database,
    models: &mut WsfSeedModels,
    vessels: &mut WsfVesselModelCache,
    schedules: &WsfPublicScheduleCache,
) -> (wsf_live::WsfLiveRefreshResult, bool, bool) {
    let mut parser = wsf_json::Parser;
    let mut transport = wsf_live::FencedTransport::new(transport, Arc::clone(&fence));
    let client = WsfJobJsonAsyncClient::new(provider, &mut transport, &mut parser);
    let timeout = WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None);
    let mut source = WsfVesselLocationsProvider::new(&client, access_code, timeout);
    let mut correction_transport = persistence.corrections(Arc::clone(&fence));
    let mut correction_barrier = wsf_short_sql::CorrectionBarrier;
    let mut corrections =
        WsfCorrectedDepartureCacheSql::new(&mut correction_transport, &mut correction_barrier);
    let mut clock = ShortClock;
    let mut cache = WsfVesselStatusCacheEffects::new(
        vessels,
        schedules,
        models.terminal_cache(),
        &mut corrections,
        &mut clock,
    );
    let snapshot_transport = persistence.snapshots(Arc::clone(&fence));
    let mut snapshots = LeaderboardVesselSnapshotSql::new(snapshot_transport);
    let vessel_online = match vessel_status
        .update(&mut source, &mut cache, &mut snapshots)
        .await
    {
        Ok(WsfVesselStatusAsyncResult::Refreshed {
            provider_status, ..
        }) => !provider_status.offline(),
        Ok(WsfVesselStatusAsyncResult::SkippedNoResponse { .. }) => {
            eprintln!("WSF vessel locations unavailable");
            false
        }
        Err(error) => {
            eprintln!(
                "WSF vessel locations failed at {:?}",
                error.telemetry().phase
            );
            false
        }
    };
    // do not start capacity after revocation while vessel work was draining
    if !fence.load(Ordering::Acquire) {
        return (wsf_live::WsfLiveRefreshResult::Revoked, false, false);
    }
    let (capacity_online, affected) = {
        let mut source = WsfCapacityProvider::new(&client, access_code, timeout);
        let mut port = LiveCapacityPort::new(vessels);
        let mut cache = WsfCapacityAsyncCache::new(schedules, &mut port);
        let mut capacity = persistence.capacity(Arc::clone(&fence));
        match refresh_wsf_capacity_async(&mut source, &mut cache, &mut capacity).await {
            Ok(WsfCapacityRefreshAsyncResult::Refreshed {
                affected_schedules,
                provider_status,
                ..
            }) => (!provider_status.offline(), affected_schedules.len()),
            Ok(WsfCapacityRefreshAsyncResult::SkippedNoResponse { .. }) => {
                eprintln!("WSF sailing capacity unavailable");
                (false, 0)
            }
            Err(error) => {
                eprintln!("WSF sailing capacity failed at {:?}", error.phase);
                (false, 0)
            }
        }
    };
    // a post-write lost owner makes the full short generation unknown
    if !fence.load(Ordering::Acquire) {
        return (wsf_live::WsfLiveRefreshResult::Revoked, false, false);
    }
    let result = if vessel_online && capacity_online {
        wsf_live::WsfLiveRefreshResult::Applied {
            entries: affected,
            changed: affected > 0,
            offline: false,
        }
    } else {
        wsf_live::WsfLiveRefreshResult::Failed
    };
    (result, vessel_online, capacity_online)
}

/// Run the exact public vessel-status actor without coupling it to capacity refresh work.
#[expect(
    clippy::too_many_arguments,
    reason = "the vessel actor keeps provider, cache, and persistence owners explicit"
)]
async fn apply_live_vessel_status(
    provider: &mut WsfJobJsonProvider,
    vessel_status: &mut WsfVesselStatusAsync,
    transport: &mut wsf_https::Transport,
    access_code: &str,
    fence: Arc<AtomicBool>,
    persistence: &wsf_short_sql::Database,
    models: &mut WsfSeedModels,
    vessels: &mut WsfVesselModelCache,
    schedules: &WsfPublicScheduleCache,
) -> (wsf_live::WsfLiveRefreshResult, bool) {
    // a queued public request cannot initiate provider work after owner loss
    if !fence.load(Ordering::Acquire) {
        return (wsf_live::WsfLiveRefreshResult::Revoked, false);
    }
    let mut parser = wsf_json::Parser;
    let mut transport = wsf_live::FencedTransport::new(transport, Arc::clone(&fence));
    let client = WsfJobJsonAsyncClient::new(provider, &mut transport, &mut parser);
    let timeout = WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None);
    let mut source = WsfVesselLocationsProvider::new(&client, access_code, timeout);
    let mut correction_transport = persistence.corrections(Arc::clone(&fence));
    let mut correction_barrier = wsf_short_sql::CorrectionBarrier;
    let mut corrections =
        WsfCorrectedDepartureCacheSql::new(&mut correction_transport, &mut correction_barrier);
    let mut clock = ShortClock;
    let mut cache = WsfVesselStatusCacheEffects::new(
        vessels,
        schedules,
        models.terminal_cache(),
        &mut corrections,
        &mut clock,
    );
    let snapshot_transport = persistence.snapshots(Arc::clone(&fence));
    let mut snapshots = LeaderboardVesselSnapshotSql::new(snapshot_transport);
    let mut actor =
        WsfVesselRefreshActor::new(vessel_status, &mut source, &mut cache, &mut snapshots);
    let result = actor.update_vessel_status().await;
    // an effect that outlives its fence has an unknown terminal regardless of provider output
    if !fence.load(Ordering::Acquire) {
        return (wsf_live::WsfLiveRefreshResult::Revoked, false);
    }
    match result {
        Ok(()) => (
            wsf_live::WsfLiveRefreshResult::Applied {
                entries: vessels.read_view().ordered_handles().len(),
                changed: true,
                offline: false,
            },
            true,
        ),
        Err(_) => (wsf_live::WsfLiveRefreshResult::Failed, false),
    }
}

/// Run the complete daily normal-route source graph and settle every admitted survivor.
#[expect(
    clippy::too_many_arguments,
    reason = "the daily actor keeps provider, cache, and persistence owners explicit"
)]
async fn apply_live_daily(
    provider: &mut WsfJobJsonProvider,
    transport: &mut wsf_https::Transport,
    access_code: &str,
    fence: Arc<AtomicBool>,
    persistence: &wsf_short_sql::Database,
    models: &mut WsfSeedModels,
    vessels: &WsfVesselModelCache,
) -> wsf_live::WsfLiveRefreshResult {
    // a queued daily command cannot start provider or SQL work after revocation
    if !fence.load(Ordering::Acquire) {
        return wsf_live::WsfLiveRefreshResult::Revoked;
    }
    let Some(mut authority) = DailyAuthority::current() else {
        return wsf_live::WsfLiveRefreshResult::Failed;
    };
    let mut parser = wsf_json::Parser;
    let mut transport = wsf_live::FencedTransport::new(transport, Arc::clone(&fence));
    let client = WsfJobJsonAsyncClient::new(provider, &mut transport, &mut parser);
    let timeout = WsfJsonTimeout::for_environment(WsfJsonEnvironment::Production, None);
    let source = WsfNormalRouteDailyProvider::new(&client, access_code, timeout);
    let mut sql = persistence.normal_routes(Arc::clone(&fence));
    let result = refresh_wsf_normal_route_daily_actual(
        &source,
        models.live_route_cache(),
        vessels,
        &mut sql,
        &mut authority,
    )
    .await;
    // detached source updates remain part of this operation's physical custody
    if sql.settle_pending().await.is_err() {
        return wsf_live::WsfLiveRefreshResult::Failed;
    }
    match result {
        Ok(result)
            if fence.load(Ordering::Acquire)
                && !result.provider_status.offline()
                && result.fallbacks.is_empty() =>
        {
            wsf_live::WsfLiveRefreshResult::Applied {
                entries: result.summary.normal_assignments,
                changed: result.summary.processed_routes > 0,
                offline: false,
            }
        }
        Ok(_) | Err(WsfNormalRouteDailyRejection::Terminal { .. }) => {
            wsf_live::WsfLiveRefreshResult::Failed
        }
        Err(WsfNormalRouteDailyRejection::Draining { drain, .. }) => {
            // Promise-all rejection retains already-started workers until explicit settlement
            let _ = drain.settle().await;
            if fence.load(Ordering::Acquire) {
                wsf_live::WsfLiveRefreshResult::Failed
            } else {
                wsf_live::WsfLiveRefreshResult::Revoked
            }
        }
    }
}

struct DailyAuthority {
    day: u8,
    month: u8,
    year: i32,
}

impl DailyAuthority {
    /// Resolve today's Pacific calendar date through the reviewed 03:00 service-day authority.
    fn current() -> Option<Self> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs_f64();
        // shifting three hours maps every local time to its ordinary calendar date under 03:00
        let date = ForecastPacificCalendar::project_service_date(now + 3.0 * 60.0 * 60.0)
            .ok()
            .flatten()?;
        let mut fields = date.split('-');
        let year = fields.next()?.parse().ok()?;
        let month = fields.next()?.parse().ok()?;
        let day = fields.next()?.parse().ok()?;
        // an exact ISO date has no fourth component
        if fields.next().is_some() || !(1..=12).contains(&month) || day == 0 {
            return None;
        }
        Some(Self { day, month, year })
    }
}

impl WsfNormalRouteDailyAuthority for DailyAuthority {
    /// Add the source's bounded 28-day offset in Pacific calendar space.
    fn sample_date(&mut self, offset_days: usize) -> String {
        let (year, month, day) = add_calendar_days(self.year, self.month, self.day, offset_days);
        format!("{year:04}-{month:02}-{day:02}")
    }

    /// Match the source's rounded epoch-second calculation clock.
    fn calculated_at_seconds(&mut self) -> i64 {
        epoch_millis().saturating_add(500) / 1_000
    }

    /// Retain deterministic installed ASCII vessel-label ordering.
    fn compare_vessel_names(&self, left: &str, right: &str) -> CmpOrdering {
        left.cmp(right)
    }
}

/// Add a bounded positive offset to one validated Gregorian calendar date.
fn add_calendar_days(
    mut year: i32,
    mut month: u8,
    mut day: u8,
    offset_days: usize,
) -> (i32, u8, u8) {
    // the source window is only 28 days, so direct calendar stepping stays bounded
    for _ in 0..offset_days {
        day += 1;
        // roll only after consuming the current month's final date
        if day > calendar_month_days(year, month) {
            day = 1;
            month += 1;
            // December advances the civil year
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
    }
    (year, month, day)
}

/// Return the Gregorian month length for the daily inference sample window.
const fn calendar_month_days(year: i32, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

struct ShortClock;

impl WsfVesselStatusClock for ShortClock {
    /// Sample the receive wall clock at the exact vessel actor call site.
    fn now_ms(&mut self) -> i64 {
        epoch_millis()
    }
}

/// Distinguish a Pacific range failure from an invalid Luxon-style timestamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LiveCapacityPortError {
    InvalidServiceDate,
    Pacific(ForecastPacificCalendarError),
}

struct LiveCapacityPort<'a> {
    random: SystemRandom,
    vessels: &'a WsfVesselModelCache,
}

impl<'a> LiveCapacityPort<'a> {
    /// Bind capacity lookup to the actor's current long-and-short vessel cache.
    fn new(vessels: &'a WsfVesselModelCache) -> Self {
        Self {
            random: SystemRandom::new(),
            vessels,
        }
    }
}

impl WsfCapacityProjectedTimingClock for LiveCapacityPort<'_> {
    type Error = LiveCapacityPortError;
    type PacificServiceDate = String;

    /// Sample the source-compatible epoch-second wall clock.
    fn local_now_seconds(&mut self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |duration| duration.as_secs_f64())
    }

    /// Resolve only service dates covered by the reviewed Pacific authority.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        ForecastPacificCalendar::project_service_date(epoch_seconds)
            .map_err(LiveCapacityPortError::Pacific)?
            .ok_or(LiveCapacityPortError::InvalidServiceDate)
    }
}

impl WsfCapacityScheduleReceiptPort for LiveCapacityPort<'_> {
    /// Preserve absence when no retained private crossing observation exists.
    fn reporting_started_at(&mut self, _crossing: &ForecastLiveCrossing) -> Option<f64> {
        None
    }
}

impl WsfCapacityAsyncCachePort for LiveCapacityPort<'_> {
    type VesselHandle = Vessel;

    /// Sample the capacity receipt clock after provider settlement.
    fn now_ms(&mut self) -> i64 {
        epoch_millis()
    }

    /// Allocate one native UUID through the process entropy authority.
    fn next_uuid(&mut self) -> String {
        let mut bytes = [0_u8; 16];
        // system entropy failure is equivalent to the source randomUUID throwing
        assert!(
            self.random.fill(&mut bytes).is_ok(),
            "system UUID entropy failed"
        );
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        format_uuid(bytes)
    }

    /// Resolve only vessels already admitted by long metadata hydration.
    fn find_capacity_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::VesselHandle> {
        self.vessels
            .get(provider_vessel_id)
            .and_then(|vessel| vessel.public_vessel().ok())
    }

    /// Borrow the complete public vessel snapshot retained by this actor turn.
    fn capacity_vessel<'a>(&self, vessel: &'a Self::VesselHandle) -> &'a Vessel {
        vessel
    }
}

/// Format one versioned UUID without retaining a second UUID package.
fn format_uuid(value: [u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        value[0],
        value[1],
        value[2],
        value[3],
        value[4],
        value[5],
        value[6],
        value[7],
        value[8],
        value[9],
        value[10],
        value[11],
        value[12],
        value[13],
        value[14],
        value[15]
    )
}

/// Sample a saturating positive epoch-millisecond wall clock.
fn epoch_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(i64::MAX)
}

struct CameraDepartureClock;

impl WsfCapacityProjectedTimingClock for CameraDepartureClock {
    type Error = ForecastPacificCalendarError;
    type PacificServiceDate = Option<String>;

    /// Observe the wall clock at each exact projection call site.
    fn local_now_seconds(&mut self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |duration| duration.as_secs_f64())
    }

    /// Use the reviewed Pacific 03:00 service-day authority shared by schedule reads.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        ForecastPacificCalendar::project_service_date(epoch_seconds)
    }
}

/// validate the public trip hint against an exact fresh underway crossing
fn notification_crossing(
    vessels: &WsfVesselModelCache,
    schedules: &WsfPublicScheduleCache,
    hint: TripHint,
) -> Option<Crossing> {
    notification_crossing_at(
        vessels,
        schedules,
        hint,
        super::production_http::unix_time_milliseconds().ok()?,
    )
}

/// resolve the exact directed slot against one observed wall clock
pub(super) fn notification_crossing_at(
    vessels: &WsfVesselModelCache,
    schedules: &WsfPublicScheduleCache,
    hint: TripHint,
    now: i64,
) -> Option<Crossing> {
    let publication = vessels.get(&hint.vessel_id)?.publication();
    let status = &publication.status;
    let upstream = status.raw_source_status?;
    let received = *status.status_updated_at.as_option()?;
    let departure_id = hint.departure_terminal_id.parse::<i64>().ok()?;
    let arrival_id = hint.arrival_terminal_id.parse::<i64>().ok()?;
    // require actual source and receipt freshness for this exact underway vessel
    if !upstream.in_service
        || !publication.metadata.in_service
        || publication.metadata.in_maintenance
        || status.is_at_dock.as_option() != Some(&false)
        || status.departing_terminal_id.as_option() != Some(&departure_id)
        || status.arriving_terminal_id.as_option() != Some(&arrival_id)
        || upstream.departed_seconds != hint.departed_at as f64
        || received > now
        || now.saturating_sub(received) > 180_000
        || upstream.observed_at_ms > now
        || now.saturating_sub(upstream.observed_at_ms) > 180_000
        || upstream.observed_at_ms < i64::try_from(hint.departed_at).ok()?.checked_mul(1_000)?
    {
        return None;
    }
    let scheduled = *status.scheduled_departure_time.as_option()?;
    // use the corrected slot identity from this status publication
    if !scheduled.is_finite()
        || scheduled.fract() != 0.0
        || !(1.0..=253_402_300_799.0).contains(&scheduled)
    {
        return None;
    }
    let date = ForecastPacificCalendar::project_service_date(scheduled).ok()??;
    notification_slot_matches(
        schedules, &hint.departure_terminal_id, &hint.arrival_terminal_id, &date,
        scheduled, &hint.vessel_id
    )?;
    Some(Crossing {
        service_date: date,
        departure: hint.departure_terminal_id,
        arrival: hint.arrival_terminal_id,
        vessel: hint.vessel_id,
        scheduled_seconds: scheduled as u64,
        departed_seconds: hint.departed_at,
        source_millis: upstream.observed_at_ms.try_into().ok()?
    })
}

/// confirm that captured vessel evidence still identifies one uncancelled directed slot
pub(super) fn notification_slot_matches(
    schedules: &WsfPublicScheduleCache,
    departure: &str,
    arrival: &str,
    date: &str,
    scheduled: f64,
    vessel: &str
) -> Option<()> {
    use ferry_application::jobs::wsf_schedule_pair_refresh::WsfScheduleSlotVessel;
    let schedule = schedules
        .get(&wsf_schedule_key(departure, arrival, date))?
        .snapshot();
    // reject a mismatched schedule key
    if schedule.date != date
        || schedule.terminal_id != departure
        || schedule.mate_id != arrival
    {
        return None;
    }
    let mut slots = schedule
        .slots
        .iter()
        .filter(|slot| slot.time == scheduled && slot.mate_id == arrival);
    let slot = slots.next()?;
    let vessel_id = match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.id,
        WsfScheduleSlotVessel::Fallback { id, .. } => id,
    };
    // the unique directed slot must be uncancelled and assigned to the detected vessel
    if slots.next().is_some()
        || super::wsf_notification_observation::notification_slot_cancelled(slot)
        || vessel_id != vessel
    {
        return None;
    }
    Some(())
}

/// Copy all cached schedule slots while retaining projection failures as unknown timestamps.
fn camera_departures(
    schedules: &WsfPublicScheduleCache,
) -> Option<Vec<OpenaiCameraRoundDeparture>> {
    let mut clock = CameraDepartureClock;
    let mut departures = Vec::new();
    // ordered handles include refreshed current schedules and delayed carry-over publications
    for schedule in schedules.ordered_handles() {
        let record = schedule.snapshot();
        // preserve provider slot order and every slot regardless of service eligibility
        for slot in &record.slots {
            let predicted_departure_at_ms =
                wsf_capacity_projected_departure(&record, slot, &mut clock)
                    .ok()
                    .and_then(projected_milliseconds);
            departures.push(OpenaiCameraRoundDeparture {
                allows_vehicles: slot.allows_vehicles,
                is_cancelled: slot
                    .crossing
                    .as_ref()
                    .is_some_and(|crossing| crossing.is_cancelled.is_truthy())
                    || slot.cancellation_reason.is_some(),
                predicted_departure_at_ms,
                terminal_id: record.terminal_id.clone(),
            });
        }
    }
    Some(departures)
}

/// Adapt Luxon-compatible seconds to the camera planner's integral millisecond clock.
fn projected_milliseconds(seconds: f64) -> Option<i64> {
    let milliseconds = seconds * 1_000.0;
    // invalid Luxon projections cannot make a terminal eligible for paid work
    if !milliseconds.is_finite() || milliseconds < i64::MIN as f64 || milliseconds > i64::MAX as f64
    {
        return None;
    }
    Some(milliseconds as i64)
}

/// Detach only canonical identity and labels from the narrowed cache directory owner.
fn leaderboard_directory(
    directory: Directory,
    models: &mut WsfSeedModels,
    vessels: &WsfVesselModelCache,
) -> Option<Vec<DirectoryEntry>> {
    match directory {
        Directory::Terminals => Some(
            capture_live_leaderboard_terminals(models.ready_models()?.terminals)
                .with_public_values(|entries| {
                    entries
                        .iter()
                        .map(|entry| DirectoryEntry::new(entry.id, entry.name, entry.source_key))
                        .collect()
                }),
        ),
        Directory::Vessels => Some(
            capture_live_leaderboard_vessels(&vessels.read_view()).with_public_values(|entries| {
                entries
                    .iter()
                    .map(|entry| DirectoryEntry::new(entry.id, entry.name, entry.source_key))
                    .collect()
            }),
        ),
    }
}

/// Capture current publications before loading optional coordinate overrides.
async fn home(
    models: &mut WsfSeedModels,
    effects: &mut terminal_dock_sql::Effects,
) -> Option<HomeTerminalCollection> {
    let terminals = models
        .ready_models()?
        .terminals
        .ordered_handles()
        .into_iter()
        .map(|terminal| {
            let publication = terminal.publication();
            let record = &publication.record;
            HomeTerminalSource {
                abbreviation: record.abbreviation.clone(),
                address: HomeTerminalAddress {
                    city: record.location_address.city.as_deref().map(str::to_owned),
                    line1: record
                        .location_address
                        .line_one
                        .as_deref()
                        .map(str::to_owned),
                    line2: record
                        .location_address
                        .line_two
                        .as_deref()
                        .map(str::to_owned),
                    state: record.location_address.state.as_deref().map(str::to_owned),
                    zip: record.location_address.zip.as_deref().map(str::to_owned),
                },
                id: record.id.clone(),
                latitude: record.latitude,
                link: record.location_link.as_deref().map(str::to_owned),
                longitude: record.longitude,
                name: record.name.clone(),
            }
        })
        .collect::<Vec<_>>();
    let docks = match load_wsf_terminal_docks(effects).await {
        Ok(docks) => docks,
        Err(_) => {
            eprintln!("terminal dock overrides unavailable; using WSF locations");
            Default::default()
        }
    };
    Some(HomeTerminalCollection {
        terminals: terminals
            .into_iter()
            .map(|terminal| {
                let coordinates = docks.get(&terminal.id).map_or_else(
                    || required_coordinates(terminal.latitude, terminal.longitude),
                    |dock| Some((dock.latitude, dock.longitude)),
                );
                let (latitude, longitude) = coordinates.ok_or(())?;
                Ok(HomeTerminalRow {
                    abbreviation: terminal.abbreviation,
                    address: terminal.address,
                    id: terminal.id,
                    latitude,
                    link: terminal.link,
                    longitude,
                    name: terminal.name,
                })
            })
            .collect(),
    })
}

/// Reject absent, null, or nonfinite source coordinates before snapshot loading.
fn required_coordinates(
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
) -> Option<(f64, f64)> {
    let (
        WsfTerminalCoordinatePresence::Value(latitude),
        WsfTerminalCoordinatePresence::Value(longitude),
    ) = (latitude, longitude)
    else {
        return None;
    };
    // home snapshots require both coordinates to be finite
    if !latitude.is_finite() || !longitude.is_finite() {
        return None;
    }
    Some((latitude, longitude))
}

/// Sample the same actual ordered WSF caches that own public terminal and vessel data.
fn sitemap(models: &mut WsfSeedModels, vessels: &WsfVesselModelCache) -> Option<SitemapCacheView> {
    let terminals = models
        .ready_models()?
        .terminals
        .ordered_handles()
        .into_iter()
        .map(|terminal| {
            let published = terminal.publication();
            let payload = published.payload();
            let place = SeoPlace {
                id: payload.record.id.clone(),
                name: payload.record.name.clone(),
                slug: payload.static_data.as_ref()?.slug.clone(),
            };
            let mates = published
                .links
                .as_ref()?
                .mates
                .iter()
                .map(|mate| {
                    let payload = mate.publication();
                    Some(SeoPlace {
                        id: payload.record.id.clone(),
                        name: payload.record.name.clone(),
                        slug: payload.static_data.as_ref()?.slug.clone(),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(SitemapTerminal { place, mates })
        })
        .collect::<Option<Vec<_>>>()?;
    let vessels = vessels
        .ordered_handles()
        .into_iter()
        .map(|vessel| {
            let published = vessel.publication();
            SitemapVessel {
                id: published.metadata.id.clone(),
                name: published.metadata.name.clone(),
            }
        })
        .collect();
    Some(SitemapCacheView { terminals, vessels })
}

/// Publish core readiness only after the reviewed bundled seed and links finish.
fn boot() -> io::Result<WsfSeedModels> {
    let invalid = || io::Error::other("invalid bundled WSF model seed");
    let input = WsfSeedInput::bundled().map_err(|_| invalid())?;
    let catalog = SeedCatalog::bundled().map_err(|_| invalid())?;
    let provenance = format!("{} ({})", input.generated_from(), input.generated_at());
    let mut models = WsfSeedModels::new(input, catalog);
    initialize_wsf_seed(&mut WsfSeedState::new(), &mut models).map_err(|_| invalid())?;
    if !models.core_ready() {
        return Err(invalid());
    }
    let count = models.hydrated_terminal_count().ok_or_else(invalid)?;
    // preserve closed seed validation before allowing novel WSF text or camera titles
    models
        .ready_models()
        .ok_or_else(invalid)?
        .bulletin_authority
        .enable_live_provider();
    eprintln!("Hydrated WSF seed with {count} terminals: {provenance}");
    Ok(models)
}

struct SeededStatus {
    flags: WsfJsonStatus,
    passive_deployment: bool,
}

impl WsfPublicRouteStatusPort for SeededStatus {
    /// Sample status from the actor that has finished initializing the actual model graph.
    fn wsf_status(&mut self) -> WsfStatus {
        WsfStatus {
            core_ready: Some(self.flags.core_ready()),
            // a passive deployment has not observed a working upstream feed
            offline: self.passive_deployment || self.flags.offline(),
            warming: Some(self.flags.warming()),
        }
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::*;

    /// Keep live status unknown until both short authorities and every long source succeed.
    #[test]
    fn requires_complete_short_and_long_authority() {
        let status = AtomicU8::new(LIVE_STATUS_UNKNOWN);
        let mut readiness = LiveWsfReadiness {
            cameras: true,
            routes: true,
            schedules: true,
            terminals: true,
            vessels: true,
            ..LiveWsfReadiness::default()
        };
        readiness.publish(&status);
        assert_eq!(status.load(Ordering::Acquire), LIVE_STATUS_UNKNOWN);
        readiness.short_vessels = true;
        readiness.publish(&status);
        assert_eq!(status.load(Ordering::Acquire), LIVE_STATUS_UNKNOWN);
        readiness.capacity = true;
        readiness.publish(&status);
        assert_eq!(status.load(Ordering::Acquire), LIVE_STATUS_ONLINE);
        readiness.capacity = false;
        readiness.publish(&status);
        assert_eq!(status.load(Ordering::Acquire), LIVE_STATUS_OFFLINE);
    }

    /// Prove that a panic withdraws publication before the parent observes termination.
    #[test]
    fn unpublishes_a_panicking_owner() {
        let live = Arc::new(AtomicBool::new(true));
        let worker = Arc::clone(&live);
        let failed = thread::spawn(move || {
            let _published = Publication(&worker);
            panic!("isolated readiness fixture");
        });
        assert!(failed.join().is_err());
        assert!(!live.load(Ordering::Acquire));
    }

    /// Prove that a slow cache worker cannot retain custody of the outer Tokio runtime.
    #[test]
    fn times_out_without_enqueuing_an_unabortable_join() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (exited, finished) = oneshot::channel();
        let (cleaned, clean) = std::sync::mpsc::channel();
        let worker = CacheWorker {
            thread: thread::spawn(move || {
                let _ = wait.recv();
                let _ = exited.send(());
                let _ = cleaned.send(());
            }),
            finished,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("fixture runtime");
        let error = runtime
            .block_on(retire(worker, Duration::from_millis(5)))
            .expect_err("stalled worker");
        assert_eq!(error.to_string(), "terminal cache retirement unconfirmed");
        // shutdown must return while the worker's independent exit remains blocked
        drop(runtime);
        release.send(()).expect("fixture owns its release");
        clean
            .recv_timeout(Duration::from_secs(1))
            .expect("fixture worker stopped");
    }
}

#[cfg(test)]
mod notification_crossing_tests {
    use super::*;
    use ferry_application::{
        contract::{CancellationReason, MapPoint},
        jobs::{
            wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
            wsf_schedule_pair_refresh::{
                WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
                wsf_date_to_timestamp,
            },
            wsf_short_refresh_json::WsfOptionalNullable,
            wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
            wsf_vessel_status_projection::{
                WsfRawVesselSourceStatus, WsfVesselStatusInfo, WsfVesselStatusUpdate,
            },
        },
    };

    const NOW: i64 = 1_800_000_000_000;
    const DEPARTED: u64 = 1_799_999_971;
    const SCHEDULED: f64 = 1_799_999_940.0;

    /// construct a live vessel with distinct source and receipt clocks
    fn vessel_cache(source: i64, receipt: i64) -> WsfVesselModelCache {
        let mut cache = WsfVesselModelCache::new();
        let missing = WsfVesselMetadataNumber::Absent;
        let vessel = cache
            .get_or_create_metadata(VesselMetadataRecord {
                abbreviation: "CHI".into(),
                beam: String::new(),
                class_id: "6".into(),
                has_car_deck_restroom: true,
                has_elevator: true,
                has_galley: false,
                has_restroom: true,
                has_wifi: false,
                horsepower: missing,
                id: "74".into(),
                in_maintenance: false,
                in_service: true,
                info_ada: None,
                is_ada_accessible: true,
                length: String::new(),
                max_clearance: missing,
                name: "Chimacum".into(),
                passenger_capacity: missing,
                speed: missing,
                tall_vehicle_capacity: missing,
                vessel_watch_url: String::new(),
                vehicle_capacity: 144.0,
                weight: missing,
                year_built: missing,
                year_rebuilt: missing,
            })
            .unwrap()
            .vessel;
        let departed = wsf_date_to_timestamp("/Date(1799999970765-0800)/");
        cache
            .update_status(
                &vessel,
                WsfVesselStatusUpdate {
                    arriving_terminal_id: WsfOptionalNullable::Value(3),
                    departing_terminal_id: 7,
                    departed_time: WsfOptionalNullable::Value(departed),
                    departure_delta: WsfOptionalNullable::Absent,
                    scheduled_departure_time: SCHEDULED,
                    gps_delay: WsfOptionalNullable::Absent,
                    docked_time: WsfOptionalNullable::Absent,
                    estimated_arrival_time: SCHEDULED + 1_800.0,
                    heading: 100.0,
                    id: "74".into(),
                    is_at_dock: false,
                    location: MapPoint {
                        latitude: 47.6,
                        longitude: -122.5,
                    },
                    mmsi: WsfOptionalNullable::Absent,
                    speed: 15.0,
                    status_updated_at: receipt,
                    raw_source_status: Some(WsfRawVesselSourceStatus {
                        observed_at_ms: source,
                        departed_seconds: departed,
                        in_service: true,
                    }),
                    info: WsfVesselStatusInfo {
                        ada: WsfOptionalNullable::Absent,
                        crossing: WsfOptionalNullable::Absent,
                    },
                },
            )
            .unwrap();
        cache.save(&vessel).unwrap();
        cache
    }

    /// publish a directed slot with optional cancellation or ambiguity
    fn schedule_cache(date: String, cancelled: bool, duplicate: bool) -> WsfPublicScheduleCache {
        let cache = WsfPublicScheduleCache::default();
        let slot: WsfSchedulePairSlot<WsfOwnedScheduleCrossing, _> = WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: None,
            cancellation_reason: cancelled.then_some(
                ferry_application::jobs::wsf_schedule_pair_refresh::WsfScheduleCancellationReason::Tidal
            ),
            crossing: None,
            has_passed: false,
            mate_id: "3".into(),
            time: SCHEDULED,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "CHI".into(),
                id: "74".into(),
                name: "Chimacum".into(),
                speed: 15.0,
                tall_vehicle_capacity: 30.0,
                vehicle_capacity: 144.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: None,
            wuid: "synthetic".into(),
        };
        let slots = if duplicate {
            vec![slot.clone(), slot]
        } else {
            vec![slot]
        };
        cache.publish_owned(WsfSchedulePairData {
            key: wsf_schedule_key("7", "3", &date),
            date,
            forecast_source_updated_at: None,
            mate_id: "3".into(),
            slots,
            source_updated_at: NOW as f64,
            terminal_id: "7".into(),
            valid_range: None,
        });
        cache
    }

    /// map only a fresh exact departure and unique uncancelled sailing
    #[test]
    fn enrolls_only_the_fresh_directed_crossing() {
        let hint = || TripHint {
            vessel_id: "74".into(),
            departure_terminal_id: "7".into(),
            arrival_terminal_id: "3".into(),
            departed_at: DEPARTED,
        };
        let vessels = vessel_cache(NOW - 2_000, NOW - 1_000);
        let date = ForecastPacificCalendar::project_service_date(SCHEDULED)
            .unwrap()
            .unwrap();
        let schedules = schedule_cache(date.clone(), false, false);
        let accepted = notification_crossing_at(&vessels, &schedules, hint(), NOW).unwrap();
        assert_eq!(accepted.service_date, date);
        assert_eq!(accepted.departed_seconds, DEPARTED);
        assert_eq!(accepted.scheduled_seconds, SCHEDULED as u64);
        let stale = vessel_cache(NOW - 180_001, NOW - 1_000);
        let future = vessel_cache(NOW + 1, NOW - 1_000);
        let cancelled = schedule_cache(date.clone(), true, false);
        let ambiguous = schedule_cache(date, false, true);
        assert_eq!(
            cancelled.ordered_handles()[0].snapshot().slots[0].cancellation_reason,
            Some(CancellationReason::Tidal)
        );
        assert!(notification_crossing_at(&stale, &schedules, hint(), NOW).is_none());
        assert!(notification_crossing_at(&future, &schedules, hint(), NOW).is_none());
        assert!(notification_crossing_at(&vessels, &cancelled, hint(), NOW).is_none());
        assert!(notification_crossing_at(&vessels, &ambiguous, hint(), NOW).is_none());
        assert!(
            notification_crossing_at(
                &vessels,
                &schedules,
                TripHint {
                    departed_at: DEPARTED - 1,
                    ..hint()
                },
                NOW
            )
            .is_none()
        );
        assert!(
            notification_crossing_at(
                &vessels,
                &schedules,
                TripHint {
                    arrival_terminal_id: "5".into(),
                    ..hint()
                },
                NOW
            )
            .is_none()
        );
    }
}
