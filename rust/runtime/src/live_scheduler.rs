//! Run the explicitly covered environment-forecast canary under physical ownership.

use super::{
    account_http, ad_exposure_cleanup_sql,
    bulletin_publication::BulletinPublication,
    camera_line_runtime, capacity_retention_sql, demand_event_runtime, fare_http,
    fixture_https::{Authority, HttpsClient},
    forecast_runtime, google_monitoring, native_sql, noaa_tide_https, open_meteo_https,
    openai_camera_runtime,
    operation_lease_sql::{OperationLeaseAcquisition, OperationLeaseStore},
    owner_lock::{OwnerLockKey, PhysicalOwnerLock, PhysicalOwnerSession},
    postgres::{Pool, ReadinessDatabase},
    push_runtime,
    scheduler_work_queue::{Jobs, MailJob},
    terminal_actor::TerminalActor,
    tide_forecast_sql, weather_forecast_sql, wsf_https, wsf_live,
    wsf_notification_observation::TransitionState,
    wsf_notification_port::WsfNotificationPort,
    wsf_notification_runner::{BatchIngress, Runner},
    wsf_seed_input::WsfSeedInput,
};
use ferry_application::{
    api::admin_operations_route::AdminOperationName,
    jobs::{
        admin_operation::{LeaseOutcome, LeaseToken, OperationStatus},
        admin_operation_run::AdminOperationRun,
        noaa_tide_provider::{NoaaTideRequestInput, build_noaa_tide_request},
        open_meteo_weather::{
            OpenMeteoEndpoint, OpenMeteoPacificOffsetGuess, OpenMeteoRequestInput,
            build_open_meteo_request,
        },
        ownership::{SchedulerOwnership, SchedulerState},
        scheduler_owner_control::SchedulerOwnerLockObservation,
        tide_forecast_refresh::{
            TideForecastDateRange, TideForecastFailureReason, TideForecastRefreshEffects,
            TideForecastRefreshOptions, TideForecastRefreshProgress, TideForecastRefreshStart,
            TideForecastRefreshState, TideForecastStationToken, TideForecastUpsertPolicy,
            TideForecastWrite, TideForecastWriteToken, start_tide_forecast_refresh,
        },
        weather_forecast_refresh::{
            WeatherForecastDateRange, WeatherForecastFailureReason, WeatherForecastFetchToken,
            WeatherForecastRefreshEffects, WeatherForecastRefreshOptions,
            WeatherForecastRefreshProgress, WeatherForecastRefreshStart,
            WeatherForecastRefreshState, WeatherForecastTerminal, WeatherForecastUpsertPolicy,
            WeatherForecastWrite, WeatherForecastWriteToken, start_weather_forecast_refresh,
        },
        wsf_sailing_lifecycle_notifications::WsfSailingLifecycleBaseUrl,
        wsf_terminal_refresh::WsfTerminalCoordinatePresence,
    },
    ssr::pacific_projection,
};
#[path = "live_scheduler_notification_fixture.rs"]
mod notification_fixture;
pub(super) use notification_fixture::{launch_notification_flow_fixture, verify_disposable_wsf_notifications};

use futures_util::future::{Either, join_all, select};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::RootCertStore;
use std::{
    cell::{Cell, RefCell},
    net::SocketAddr,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, timeout},
};

const OWNER_KEY_NAMESPACE: i32 = i32::from_be_bytes(*b"FFYI");
const OWNER_KEY_NAME: i32 = 3;
const OWNER_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER_RETRY: Duration = Duration::from_secs(5);
const QUARANTINE_POLL: Duration = Duration::from_secs(1);
const DRAIN_LIMIT: Duration = Duration::from_secs(20);
const REQUEST_QUEUE_LIMIT: usize = 32;
const TICKET_MAIL_CADENCE: Duration = Duration::from_secs(3);
const TAKEOVER_QUARANTINE: Duration = Duration::from_secs(30);
const ENVIRONMENT_CADENCE: Duration = Duration::from_secs(60 * 60);
const WSF_METADATA_CADENCE: Duration = Duration::from_secs(5 * 60);
const STARTUP_MAINTENANCE_DELAY: Duration = Duration::from_secs(60);
const SUPPORTER_CADENCE: Duration = Duration::from_secs(60);
const PROVIDER_TIMEOUT_MS: u64 = 10_000;
const FORECAST_DAYS: i64 = 16;
const LANE: &str = "covered-jobs-v9";
const QUARANTINE_ACK: &str = "acknowledged";
const NODE_DISABLED: &str = "false";

/// List only the production effects this explicitly partial lane is allowed to own.
pub(super) const COVERED_JOBS: [&str; 24] = [
    "tide-forecast-refresh",
    "weather-forecast-refresh",
    "wsf-vessel-metadata-refresh",
    "wsf-route-metadata-refresh",
    "wsf-terminal-metadata-refresh",
    "wsf-camera-refresh",
    "wsf-vessel-status-refresh",
    "wsf-capacity-refresh",
    "wsf-short-notifying-refresh",
    "forecast-estimate-refresh",
    "clear-wsf-memory-cache",
    "wsf-daily-refresh",
    "fare-catalog-refresh",
    "supporter-entitlement-reconcile",
    "schedule-refresh",
    "supporter-provider-action-window-cleanup",
    "automatic-leaderboard-cleanup",
    "capacity-observation-retention",
    "openai-camera-line-detection-refresh",
    "camera-line-detection-refresh",
    "ad-exposure-cleanup",
    "push-queue-submit",
    "google-routes-usage-export",
    "demand-events-refresh",
];

pub(super) const DEVELOPMENT_JOBS: &[&str] = &[
    "wsf-refresh",
    "wsf-long-refresh",
    "wsf-short-refresh",
    "schedule-refresh",
    "wsf-daily-refresh",
    "forecast-estimate-refresh",
    "weather-forecast-refresh",
    "tide-forecast-refresh",
    "camera-line-detection-refresh",
];

/// Reject every implicit, general, or partially acknowledged scheduler activation.
pub(super) struct LiveSchedulerConfig {
    alerts: bool,
    cadence: Duration,
    development: bool,
    mail_fixture_only: bool,
    notification_fixture: Option<Arc<NotificationFixture>>,
    idle_poll: Duration,
    noaa_application: String,
    quarantine: Duration,
    wsf_cadence: Duration,
}

struct NotificationFixture {
    reject_terminal_settlement: AtomicBool,
    short_completions: AtomicU64,
}

impl LiveSchedulerConfig {
    /// Parse the exact production canary gate without accepting truthy aliases.
    pub(super) fn production(
        lane: Option<&str>,
        quarantine: Option<&str>,
        run_scheduler: Option<&str>,
        noaa_application: Option<&str>,
    ) -> Result<Self, LiveSchedulerError> {
        // any changed roster or missing operator acknowledgement stays passive
        if lane != Some(LANE)
            || quarantine != Some(QUARANTINE_ACK)
            || run_scheduler != Some(NODE_DISABLED)
        {
            return Err(LiveSchedulerError::ActivationGate);
        }
        let noaa_application = noaa_application.unwrap_or("ferry_fyi");
        // the typed NOAA request owner applies the final URL-level validation
        if noaa_application.is_empty()
            || noaa_application.len() > 128
            || noaa_application.contains(['\r', '\n'])
        {
            return Err(LiveSchedulerError::Configuration);
        }
        Ok(Self {
            alerts: true,
            cadence: ENVIRONMENT_CADENCE,
            development: false,
            mail_fixture_only: false,
            notification_fixture: None,
            idle_poll: QUARANTINE_POLL,
            noaa_application: noaa_application.to_owned(),
            quarantine: TAKEOVER_QUARANTINE,
            wsf_cadence: WSF_METADATA_CADENCE,
        })
    }

    /// Construct the same lane with no elapsed quarantine only for isolated verification.
    pub(super) fn disposable() -> Self {
        Self {
            alerts: false,
            cadence: Duration::from_secs(60),
            development: false,
            mail_fixture_only: false,
            notification_fixture: None,
            idle_poll: Duration::from_millis(50),
            noaa_application: "ferry_fyi/test".to_owned(),
            quarantine: Duration::ZERO,
            wsf_cadence: WSF_METADATA_CADENCE,
        }
    }

    /// Keep only development data refreshes and retain physical ownership quarantine.
    fn development() -> Self {
        Self {
            alerts: false,
            cadence: ENVIRONMENT_CADENCE,
            development: true,
            mail_fixture_only: false,
            notification_fixture: None,
            idle_poll: QUARANTINE_POLL,
            noaa_application: "ferry_fyi_dev".to_owned(),
            quarantine: TAKEOVER_QUARANTINE,
            wsf_cadence: WSF_METADATA_CADENCE,
        }
    }

    /// Refuse paid, notifying and maintenance operations before any lease or effect starts.
    const fn permits_operation(&self, operation: AdminOperationName) -> bool {
        !self.development
            || matches!(
                operation,
                AdminOperationName::WsfRefresh
                    | AdminOperationName::WsfLongRefresh
                    | AdminOperationName::WsfShortRefresh
                    | AdminOperationName::ScheduleRefresh
                    | AdminOperationName::WsfDailyRefresh
                    | AdminOperationName::TideForecastRefresh
                    | AdminOperationName::WeatherForecastRefresh
                    | AdminOperationName::CameraLineDetectionRefresh
            )
    }

    /// Accelerate the same recurring short path only in the marked SQL fixture.
    fn next_short_delay(&self) -> Result<Duration, LiveSchedulerError> {
        // production cadence remains aligned to the next full local minute
        if self.notification_fixture.is_some() {
            return Ok(Duration::from_millis(240));
        }
        duration_to_next_wall(Duration::from_secs(60))
    }

    /// Pick the notification-free startup identity in development.
    const fn wsf_startup(&self) -> AdminOperationName {
        if self.development {
            AdminOperationName::WsfRefresh
        } else {
            AdminOperationName::WsfNotifyingRefresh
        }
    }

    /// Pick the notification-free minute refresh in development.
    const fn wsf_short(&self) -> AdminOperationName {
        if self.development {
            AdminOperationName::WsfShortRefresh
        } else {
            AdminOperationName::WsfShortNotifyingRefresh
        }
    }

    /// Return the complete implemented roster rather than implying general scheduler support.
    pub(super) const fn covered_jobs(&self) -> [&'static str; 24] {
        COVERED_JOBS
    }
}

/// Preserve fail-closed lifecycle categories without credentials, provider payloads or SQL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LiveSchedulerError {
    ActivationGate,
    Configuration,
    Database,
    NotificationDeferred,
    Ownership,
    Provider,
    Runtime,
    Verification,
}

/// Expose only the canary's admission state, never HTTP readiness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(super) enum LiveSchedulerPhase {
    Passive = 0,
    WaitingForOwner = 1,
    Quarantined = 2,
    Active = 3,
    Lost = 4,
    Draining = 5,
    Stopped = 6,
    Failed = 7,
}

/// Snapshot countable production scheduler outcomes without relabeling partial coverage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct LiveSchedulerEvidence {
    pub(super) phase: LiveSchedulerPhase,
    pub(super) acquired_operations: u64,
    pub(super) busy_operations: u64,
    pub(super) completed_operations: u64,
    pub(super) failed_operations: u64,
    pub(super) lost_owner_operations: u64,
    pub(super) unknown_write_operations: u64,
}

#[derive(Default)]
struct Evidence {
    phase: AtomicU8,
    acquired_operations: AtomicU64,
    busy_operations: AtomicU64,
    completed_operations: AtomicU64,
    failed_operations: AtomicU64,
    lost_owner_operations: AtomicU64,
    unknown_write_operations: AtomicU64,
}

impl Evidence {
    /// Publish one scheduler-only phase without affecting web readiness.
    fn set_phase(&self, phase: LiveSchedulerPhase) {
        self.phase.store(phase as u8, Ordering::Release);
    }

    /// Read one stable diagnostic snapshot from monotonic counters.
    fn snapshot(&self) -> LiveSchedulerEvidence {
        let phase = match self.phase.load(Ordering::Acquire) {
            0 => LiveSchedulerPhase::Passive,
            1 => LiveSchedulerPhase::WaitingForOwner,
            2 => LiveSchedulerPhase::Quarantined,
            3 => LiveSchedulerPhase::Active,
            4 => LiveSchedulerPhase::Lost,
            5 => LiveSchedulerPhase::Draining,
            6 => LiveSchedulerPhase::Stopped,
            _ => LiveSchedulerPhase::Failed,
        };
        LiveSchedulerEvidence {
            phase,
            acquired_operations: self.acquired_operations.load(Ordering::Relaxed),
            busy_operations: self.busy_operations.load(Ordering::Relaxed),
            completed_operations: self.completed_operations.load(Ordering::Relaxed),
            failed_operations: self.failed_operations.load(Ordering::Relaxed),
            lost_owner_operations: self.lost_owner_operations.load(Ordering::Relaxed),
            unknown_write_operations: self.unknown_write_operations.load(Ordering::Relaxed),
        }
    }
}

/// Retain shutdown and task custody for the complete live scheduler lifetime.
pub(super) struct LiveSchedulerHandle {
    admissions: Arc<EffectAdmissions>,
    evidence: Arc<Evidence>,
    forecast: Option<Arc<forecast_runtime::Runtime>>,
    shutdown: watch::Sender<bool>,
    requests: OperationRequests,
    worker: Option<SchedulerWorker>,
}

/// Read-only proof that the exact scheduler has observed and admits its owner.
pub(super) struct MailAdmission {
    admissions: Arc<EffectAdmissions>,
    evidence: Arc<Evidence>,
}

impl MailAdmission {
    /// Close mail admission before startup and on observed lost or draining ownership.
    pub(super) fn ready(&self) -> bool {
        self.evidence.snapshot().phase == LiveSchedulerPhase::Active
            && !self.admissions.stopped.load(Ordering::Acquire)
    }
}

#[cfg(test)]
#[test]
/// Only an active scheduler whose admission is still open can receive dev mail.
fn development_mail_admission_tracks_scheduler_ownership() {
    let gate = MailAdmission {
        admissions: Arc::new(EffectAdmissions::new()),
        evidence: Arc::new(Evidence::default()),
    };
    assert!(!gate.ready());
    gate.evidence.set_phase(LiveSchedulerPhase::Active);
    assert!(gate.ready());
    gate.evidence.set_phase(LiveSchedulerPhase::Lost);
    assert!(!gate.ready());
    gate.evidence.set_phase(LiveSchedulerPhase::Active);
    gate.admissions.stop();
    assert!(!gate.ready());
}

/// Cloneable, passive-safe ingress for exact administrator operation requests.
#[derive(Clone)]
pub(super) struct OperationRequests {
    evidence: Arc<Evidence>,
    sender: mpsc::Sender<OperationRequest>,
}

struct OperationRequest {
    operation: OperationRequestKind,
    reply: oneshot::Sender<Result<bool, LiveSchedulerError>>,
}

#[derive(Clone, Copy)]
enum OperationRequestKind {
    Admin(AdminOperationName),
    RefreshBulletins,
    RefreshVessels,
}

impl OperationRequests {
    /// Report only operation implementations this scheduler can execute end to end.
    pub(super) const fn supports(operation: AdminOperationName) -> bool {
        matches!(
            operation,
            AdminOperationName::CameraLineDetectionRefresh
                | AdminOperationName::CapacityObservationRetention
                | AdminOperationName::ClearWsfMemoryCache
                | AdminOperationName::DemandEventsRefresh
                | AdminOperationName::FareCatalogRefresh
                | AdminOperationName::GoogleRoutesUsageExport
                | AdminOperationName::LeaderboardRebuild
                | AdminOperationName::OpenaiCameraLineDetectionRefresh
                | AdminOperationName::ScheduleRefresh
                | AdminOperationName::SupporterEntitlementReconcile
                | AdminOperationName::SupporterProviderActionWindowCleanup
                | AdminOperationName::TideForecastRefresh
                | AdminOperationName::WeatherForecastRefresh
                | AdminOperationName::WsfDailyRefresh
                | AdminOperationName::WsfLongRefresh
                | AdminOperationName::WsfRefresh
                | AdminOperationName::WsfShortRefresh
        )
    }

    /// Queue one exact request only while the physical-owner scheduler is active.
    pub(super) async fn run(
        &self,
        operation: AdminOperationName,
    ) -> Result<bool, LiveSchedulerError> {
        if !Self::supports(operation)
            || self.evidence.snapshot().phase != LiveSchedulerPhase::Active
        {
            return Err(LiveSchedulerError::Verification);
        }
        let (reply, result) = oneshot::channel();
        self.sender
            .try_send(OperationRequest {
                operation: OperationRequestKind::Admin(operation),
                reply,
            })
            .map_err(|_| LiveSchedulerError::Runtime)?;
        result.await.map_err(|_| LiveSchedulerError::Runtime)?
    }

    /// Run only the forced terminal/bulletin refresh behind the active WSF owner and lease.
    pub(super) async fn refresh_bulletins(&self) -> Result<(), LiveSchedulerError> {
        self.run_public_wsf(OperationRequestKind::RefreshBulletins)
            .await
    }

    /// Run only the vessel-location refresh behind the active WSF owner and lease.
    pub(super) async fn refresh_vessels(&self) -> Result<(), LiveSchedulerError> {
        self.run_public_wsf(OperationRequestKind::RefreshVessels)
            .await
    }

    /// Queue one public refresh phase without granting generic administrator operation access.
    async fn run_public_wsf(
        &self,
        operation: OperationRequestKind,
    ) -> Result<(), LiveSchedulerError> {
        if self.evidence.snapshot().phase != LiveSchedulerPhase::Active {
            return Err(LiveSchedulerError::Verification);
        }
        let (reply, result) = oneshot::channel();
        self.sender
            .try_send(OperationRequest { operation, reply })
            .map_err(|_| LiveSchedulerError::Runtime)?;
        let definitive = result.await.map_err(|_| LiveSchedulerError::Runtime)??;
        if definitive && self.evidence.snapshot().phase == LiveSchedulerPhase::Active {
            Ok(())
        } else {
            Err(LiveSchedulerError::Verification)
        }
    }
}

struct EffectAdmissions {
    active: Mutex<Vec<Weak<AtomicBool>>>,
    stopped: AtomicBool,
    render_cancelled: watch::Sender<bool>,
}

impl EffectAdmissions {
    /// Construct an open registry before the scheduler thread can admit work.
    fn new() -> Self {
        Self {
            active: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            render_cancelled: watch::channel(false).0,
        }
    }

    /// Register one operation-local fence unless shutdown has already closed admission.
    fn admit(&self) -> Option<Arc<AtomicBool>> {
        // avoid the mutex on the common post-shutdown rejection path
        if self.stopped.load(Ordering::Acquire) {
            return None;
        }
        let mut active = self.active.lock().expect("scheduler effect admissions");
        active.retain(|fence| fence.strong_count() > 0);
        // serialize registration against stop so no late fence escapes revocation
        if self.stopped.load(Ordering::Acquire) {
            return None;
        }
        let fence = Arc::new(AtomicBool::new(true));
        active.push(Arc::downgrade(&fence));
        Some(fence)
    }

    /// Revoke every handed cooperative effect and permanently reject successors.
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let mut active = self.active.lock().expect("scheduler effect admissions");
        // revoke all still-live provider or SQL continuation fences synchronously
        for fence in active.drain(..).filter_map(|fence| fence.upgrade()) {
            fence.store(false, Ordering::Release);
        }
        // wake an in-flight render even if its private transport is stalled
        self.render_cancelled.send_replace(true);
    }
}

struct SchedulerWorker {
    finished: oneshot::Receiver<Result<(), LiveSchedulerError>>,
    thread: JoinHandle<()>,
}

impl LiveSchedulerHandle {
    /// Clone the narrow administrator request ingress without transferring scheduler custody.
    pub(super) fn operation_requests(&self) -> OperationRequests {
        self.requests.clone()
    }

    /// Read canary evidence without treating it as web or full-roster readiness.
    pub(super) fn snapshot(&self) -> LiveSchedulerEvidence {
        self.evidence.snapshot()
    }

    /// Clone only read access to the shared scheduler mail admission status.
    pub(super) fn mail_admission(&self) -> MailAdmission {
        MailAdmission {
            admissions: Arc::clone(&self.admissions),
            evidence: Arc::clone(&self.evidence),
        }
    }

    /// Signal the scheduler effect gate before the surrounding HTTP drain begins.
    pub(super) fn stop_admission(&self) {
        self.admissions.stop();
        // foreground forecasts must close before the surrounding HTTP drain begins
        if let Some(forecast) = &self.forecast {
            forecast.stop_admission();
        }
        // preserve an already observed loss or failure for the terminal alert
        if !matches!(
            self.evidence.snapshot().phase,
            LiveSchedulerPhase::Lost | LiveSchedulerPhase::Failed
        ) {
            self.evidence.set_phase(LiveSchedulerPhase::Draining);
        }
        let _ = self.shutdown.send(true);
    }

    /// Close admission, drain handed effects, release the lock and join the exact task.
    pub(super) async fn shutdown(mut self) -> Result<LiveSchedulerEvidence, LiveSchedulerError> {
        self.stop_admission();
        let worker = self.worker.take().ok_or(LiveSchedulerError::Runtime)?;
        let result = worker
            .finished
            .await
            .map_err(|_| LiveSchedulerError::Runtime)?;
        worker
            .thread
            .join()
            .map_err(|_| LiveSchedulerError::Runtime)?;
        result?;
        Ok(self.evidence.snapshot())
    }
}

impl Drop for LiveSchedulerHandle {
    /// Never leave a live scheduler admitting new work after its owner handle disappears.
    fn drop(&mut self) {
        self.admissions.stop();
        // dropping scheduler custody permanently retires the same forecast generation
        if let Some(forecast) = &self.forecast {
            forecast.stop_admission();
        }
        let _ = self.shutdown.send(true);
    }
}

struct Runtime {
    accounts: Option<Arc<account_http::Database>>,
    ad_exposure_cleanup: ad_exposure_cleanup_sql::Database,
    admissions: Arc<EffectAdmissions>,
    capacity_retention: capacity_retention_sql::Database,
    camera_line: Option<Arc<camera_line_runtime::Runtime>>,
    config: LiveSchedulerConfig,
    demand_events: Option<Arc<demand_event_runtime::Runtime>>,
    environment_requested: Cell<bool>,
    evidence: Arc<Evidence>,
    fares: Option<Arc<fare_http::Effects>>,
    forecast: Option<Arc<forecast_runtime::Runtime>>,
    google_monitoring: Option<Arc<google_monitoring::Runtime>>,
    leases: RefCell<OperationLeaseStore>,
    lock: RefCell<PhysicalOwnerLock>,
    leaderboard_cleanup: native_sql::CleanupDatabase,
    leaderboard_rebuild: Arc<Pool>,
    noaa: HttpsClient,
    openai_camera: Option<CameraRuntime>,
    open_meteo: HttpsClient,
    tide_state: tokio::sync::Mutex<TideForecastRefreshState>,
    tide_store: tide_forecast_sql::Database,
    weather_state: tokio::sync::Mutex<WeatherForecastRefreshState>,
    weather_store: weather_forecast_sql::Database,
    terminals: Vec<WeatherForecastTerminal>,
    wsf: Option<tokio::sync::Mutex<WsfRuntime>>,
    ticket_email: Option<(
        Arc<super::ticket_email::Runtime>,
        super::feature_auth::FeatureAuth,
    )>,
}

struct WsfRuntime {
    actor: Arc<TerminalActor>,
    bulletins: Arc<BulletinPublication>,
    notifications: Option<NotificationWork>,
    provider: wsf_live::WsfLiveProvider,
    short_access_code: String,
    short_transport: wsf_https::Transport,
}

struct NotificationWork {
    base_url: WsfSailingLifecycleBaseUrl,
    startup_time_seconds: f64,
    push: Arc<push_runtime::Runtime>,
    ingress: BatchIngress,
    runner: Option<Runner>,
    transitions: TransitionState,
}

impl NotificationWork {
    /// Capture finite queue admission and the separate public stage lane.
    fn new(
        database: &ReadinessDatabase,
        push: Arc<push_runtime::Runtime>,
        base_url: WsfSailingLifecycleBaseUrl,
        startup_time_seconds: f64,
    ) -> Self {
        let port = WsfNotificationPort::new(database, Arc::clone(&push));
        let (ingress, runner) = Runner::new(port, Arc::clone(&push));
        Self {
            base_url,
            startup_time_seconds,
            push,
            ingress,
            runner: Some(runner),
            transitions: TransitionState::default(),
        }
    }
}

struct CameraRuntime {
    actor: Arc<TerminalActor>,
    pipeline: Arc<openai_camera_runtime::Runtime>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum OperationWork {
    Standard,
    WsfBulletins,
    WsfVessels,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WsfOperationPlan {
    Bulletins,
    Composite { send_notifications: bool },
    Metadata,
    Short { send_notifications: bool },
    Vessels,
}

/// Select one exact WSF body while leaving the shared lease normalization unchanged.
const fn wsf_operation_plan(
    operation: AdminOperationName,
    work: OperationWork,
) -> Option<WsfOperationPlan> {
    match (operation, work) {
        (AdminOperationName::WsfRefresh, OperationWork::WsfBulletins) => {
            Some(WsfOperationPlan::Bulletins)
        }
        (AdminOperationName::WsfRefresh, OperationWork::WsfVessels) => {
            Some(WsfOperationPlan::Vessels)
        }
        (AdminOperationName::WsfLongRefresh, OperationWork::Standard) => {
            Some(WsfOperationPlan::Metadata)
        }
        (AdminOperationName::WsfShortRefresh, OperationWork::Standard) => {
            Some(WsfOperationPlan::Short {
                send_notifications: false,
            })
        }
        (AdminOperationName::WsfShortNotifyingRefresh, OperationWork::Standard) => {
            Some(WsfOperationPlan::Short {
                send_notifications: true,
            })
        }
        (AdminOperationName::WsfRefresh, OperationWork::Standard) => {
            Some(WsfOperationPlan::Composite {
                send_notifications: false,
            })
        }
        (AdminOperationName::WsfNotifyingRefresh, OperationWork::Standard) => {
            Some(WsfOperationPlan::Composite {
                send_notifications: true,
            })
        }
        _ => None,
    }
}

struct OperationWorkResult {
    acquired: bool,
    definitive_success: bool,
}

/// Launch the independently gated canary without changing the surrounding server readiness.
pub(super) fn launch(
    database: &ReadinessDatabase,
    roots: RootCertStore,
    config: LiveSchedulerConfig,
    actor: Arc<TerminalActor>,
    wsdot_access_code: String,
    fares: Option<Arc<fare_http::Effects>>,
    accounts: Option<Arc<account_http::Database>>,
    camera_line: Option<Arc<camera_line_runtime::Runtime>>,
    push: Arc<push_runtime::Runtime>,
    bulletins: Arc<BulletinPublication>,
    ticket_email: Option<(
        Arc<super::ticket_email::Runtime>,
        super::feature_auth::FeatureAuth,
    )>,
) -> Result<LiveSchedulerHandle, LiveSchedulerError> {
    // active WSF notification ownership must never start on the inert default provider
    if config.development || !push.provider_enabled() {
        return Err(LiveSchedulerError::Configuration);
    }
    let base_url = push.base_url().ok_or(LiveSchedulerError::Configuration)?;
    let notification_base = WsfSailingLifecycleBaseUrl::new(&base_url)
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let startup_time_seconds = system_now_millis()? as f64 / 1_000.0;
    let notifications = NotificationWork::new(database, push, notification_base, startup_time_seconds);
    let demand_mode = std::env::var("FORECAST_DEMAND_SHOCK_MODE").ok();
    let capacity_gate = std::env::var("FORECAST_CAPACITY_REPORTING_GATE").ok();
    let forecast = forecast_runtime::Runtime::production(
        database,
        roots.clone(),
        demand_mode.as_deref(),
        capacity_gate.as_deref(),
    )
    .map_err(|_| LiveSchedulerError::Configuration)?;
    let demand_events = Some(
        demand_event_runtime::Runtime::production(database, roots.clone())
            .map_err(|_| LiveSchedulerError::Configuration)?,
    );
    let google_monitoring = google_monitoring::Runtime::production(database, roots.clone())
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let openai_camera = openai_camera_runtime::Runtime::production(database, roots.clone())
        .map_err(|_| LiveSchedulerError::Configuration)?
        .map(|pipeline| CameraRuntime {
            actor: Arc::clone(&actor),
            pipeline: Arc::new(pipeline),
        });
    let noaa = noaa_tide_https::production_client(roots.clone())?;
    let open_meteo = open_meteo_https::production_client(roots.clone())?;
    let transport =
        wsf_https::Transport::production(roots).map_err(|_| LiveSchedulerError::Provider)?;
    let short_transport = transport.clone();
    let short_access_code = wsdot_access_code.clone();
    // the actor sees both foreground owners before the scheduler opens their shared gate
    if !actor.install_forecast(
        Arc::clone(&forecast),
        short_transport.clone(),
        short_access_code.clone(),
    ) {
        forecast.stop_admission();
        return Err(LiveSchedulerError::Runtime);
    }
    let provider = wsf_live::WsfLiveProvider::new(transport, wsdot_access_code)
        .map_err(|()| LiveSchedulerError::Configuration)?;
    launch_with_clients(
        database,
        noaa,
        open_meteo,
        Some(WsfRuntime {
            actor,
            bulletins,
            notifications: Some(notifications),
            provider,
            short_access_code,
            short_transport,
        }),
        fares,
        accounts,
        camera_line,
        openai_camera,
        google_monitoring,
        demand_events,
        Some(forecast),
        ticket_email,
        config,
    )
}

/// Start live development refreshes without constructing notification or paid provider owners.
pub(super) async fn launch_development(
    database: &ReadinessDatabase,
    roots: RootCertStore,
    actor: Arc<TerminalActor>,
    wsdot_access_code: String,
    camera_line: Option<Arc<camera_line_runtime::Runtime>>,
    bulletins: Arc<BulletinPublication>,
    ticket_email: Option<(Arc<super::ticket_email::Runtime>, super::feature_auth::FeatureAuth)>,
) -> Result<LiveSchedulerHandle, LiveSchedulerError> {
    database
        .verify_development_database()
        .await
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let forecast = forecast_runtime::Runtime::production(database, roots.clone(), None, None)
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let noaa = noaa_tide_https::production_client(roots.clone())?;
    let open_meteo = open_meteo_https::production_client(roots.clone())?;
    let short_transport =
        wsf_https::Transport::production(roots).map_err(|_| LiveSchedulerError::Provider)?;
    let provider =
        wsf_live::WsfLiveProvider::new(short_transport.clone(), wsdot_access_code.clone())
            .map_err(|()| LiveSchedulerError::Configuration)?;
    // forecasts are admitted only after this development owner activates
    if !actor.install_forecast(
        Arc::clone(&forecast),
        short_transport.clone(),
        wsdot_access_code.clone(),
    ) {
        return Err(LiveSchedulerError::Runtime);
    }
    launch_with_clients(
        database,
        noaa,
        open_meteo,
        Some(WsfRuntime {
            actor,
            bulletins,
            notifications: None,
            provider,
            short_access_code: wsdot_access_code,
            short_transport,
        }),
        None,
        None,
        camera_line,
        None,
        None,
        None,
        Some(forecast),
        ticket_email,
        LiveSchedulerConfig::development(),
    )
}

/// Compose already authority-pinned clients into the shared production scheduler runtime.
fn launch_with_clients(
    database: &ReadinessDatabase,
    noaa: HttpsClient,
    open_meteo: HttpsClient,
    wsf: Option<WsfRuntime>,
    fares: Option<Arc<fare_http::Effects>>,
    accounts: Option<Arc<account_http::Database>>,
    camera_line: Option<Arc<camera_line_runtime::Runtime>>,
    openai_camera: Option<CameraRuntime>,
    google_monitoring: Option<Arc<google_monitoring::Runtime>>,
    demand_events: Option<Arc<demand_event_runtime::Runtime>>,
    forecast: Option<Arc<forecast_runtime::Runtime>>,
    ticket_email: Option<(
        Arc<super::ticket_email::Runtime>,
        super::feature_auth::FeatureAuth,
    )>,
    config: LiveSchedulerConfig,
) -> Result<LiveSchedulerHandle, LiveSchedulerError> {
    let key = OwnerLockKey::new(OWNER_KEY_NAMESPACE, OWNER_KEY_NAME)
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let lock = PhysicalOwnerLock::start(database, key, OWNER_COMMAND_TIMEOUT)
        .map_err(|_| LiveSchedulerError::Ownership)?;
    let leases =
        OperationLeaseStore::start_live(database).map_err(|_| LiveSchedulerError::Database)?;
    let terminals = bundled_terminals()?;
    let evidence = Arc::new(Evidence::default());
    evidence.set_phase(LiveSchedulerPhase::Passive);
    let admissions = Arc::new(EffectAdmissions::new());
    let (shutdown, receiver) = watch::channel(false);
    let (operation_sender, operation_requests) = mpsc::channel(REQUEST_QUEUE_LIMIT);
    let requests = OperationRequests {
        evidence: Arc::clone(&evidence),
        sender: operation_sender,
    };
    let runtime = Runtime {
        accounts,
        ad_exposure_cleanup: ad_exposure_cleanup_sql::Database::new(database),
        admissions: Arc::clone(&admissions),
        capacity_retention: capacity_retention_sql::Database::new(database),
        camera_line,
        config,
        demand_events,
        environment_requested: Cell::new(false),
        evidence: Arc::clone(&evidence),
        fares,
        forecast: forecast.clone(),
        google_monitoring,
        leases: RefCell::new(leases),
        leaderboard_cleanup: native_sql::CleanupDatabase::new(database),
        leaderboard_rebuild: Arc::new(database.pool(1)),
        lock: RefCell::new(lock),
        noaa,
        openai_camera,
        open_meteo,
        tide_state: tokio::sync::Mutex::new(TideForecastRefreshState::new()),
        tide_store: tide_forecast_sql::Database::new(database),
        weather_state: tokio::sync::Mutex::new(WeatherForecastRefreshState::new()),
        weather_store: weather_forecast_sql::Database::new(database),
        terminals,
        wsf: wsf.map(tokio::sync::Mutex::new),
        ticket_email,
    };
    let (finished, completion) = oneshot::channel();
    let thread = thread::Builder::new()
        .name("ferry-live-scheduler".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| LiveSchedulerError::Runtime)
                .and_then(|executor| executor.block_on(runtime.run(receiver, operation_requests)));
            let _ = finished.send(result);
        })
        .map_err(|_| LiveSchedulerError::Runtime)?;
    Ok(LiveSchedulerHandle {
        admissions,
        evidence,
        forecast,
        requests,
        shutdown,
        worker: Some(SchedulerWorker {
            finished: completion,
            thread,
        }),
    })
}

/// Prove both covered jobs and idle owner-loss detection against isolated physical fixtures.
pub(super) async fn verify_disposable(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> Result<LiveSchedulerEvidence, LiveSchedulerError> {
    database
        .verify_fixture()
        .await
        .map_err(|_| LiveSchedulerError::Configuration)?;
    let noaa = HttpsClient::new(endpoint, roots.clone(), Authority::NoaaCoops)
        .map_err(|_| LiveSchedulerError::Provider)?;
    let open_meteo = HttpsClient::new(endpoint, roots, Authority::OpenMeteoForecast)
        .map_err(|_| LiveSchedulerError::Provider)?;
    let scheduler = launch_with_clients(
        database,
        noaa,
        open_meteo,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        LiveSchedulerConfig::disposable(),
    )?;
    let completed = timeout(Duration::from_secs(15), async {
        loop {
            let evidence = scheduler.snapshot();
            // both typed effects must finish before the idle lock-loss probe starts
            if evidence.phase == LiveSchedulerPhase::Active && evidence.completed_operations == 2 {
                return true;
            }
            if matches!(
                evidence.phase,
                LiveSchedulerPhase::Lost | LiveSchedulerPhase::Failed
            ) {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or(false);
    if !completed {
        let _ = scheduler.shutdown().await;
        return Err(LiveSchedulerError::Verification);
    }
    if let Err(error) = terminate_disposable_owner(database).await {
        let _ = scheduler.shutdown().await;
        return Err(error);
    }
    let lost = timeout(Duration::from_secs(3), async {
        loop {
            let evidence = scheduler.snapshot();
            // idle polling must publish loss without waiting for the next hourly cadence
            if evidence.phase == LiveSchedulerPhase::Lost {
                return true;
            }
            if evidence.phase == LiveSchedulerPhase::Failed {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or(false);
    let final_evidence = scheduler.shutdown().await?;
    (lost
        && final_evidence.completed_operations == 2
        && final_evidence.phase == LiveSchedulerPhase::Lost)
        .then_some(final_evidence)
        .ok_or(LiveSchedulerError::Verification)
}

/// Exercise the actual mail lanes and physical lock against disposable ports only.
pub(super) async fn verify_disposable_mail_owner(
    database: &ReadinessDatabase,
    endpoint: SocketAddr,
    roots: RootCertStore,
    mail: Arc<super::ticket_email::Runtime>,
    auth: super::feature_auth::FeatureAuth,
) -> Result<(), LiveSchedulerError> {
    database
        .verify_fixture()
        .await
        .map_err(|_| LiveSchedulerError::Configuration)?;
    // construct only inert loopback provider ports and admit no unrelated scheduled jobs
    let noaa = HttpsClient::new(endpoint, roots.clone(), Authority::NoaaCoops)
        .map_err(|_| LiveSchedulerError::Provider)?;
    let open_meteo = HttpsClient::new(endpoint, roots, Authority::OpenMeteoForecast)
        .map_err(|_| LiveSchedulerError::Provider)?;
    let mut config = LiveSchedulerConfig::disposable();
    config.mail_fixture_only = true;
    let scheduler = launch_with_clients(
        database,
        noaa,
        open_meteo,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some((mail, auth)),
        config,
    )?;
    let lost = timeout(Duration::from_secs(24), async {
        // wait for the harness to terminate precisely the held advisory session
        loop {
            match scheduler.snapshot().phase {
                LiveSchedulerPhase::Lost => break true,
                LiveSchedulerPhase::Failed => break false,
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    })
    .await
    .unwrap_or(false);
    let evidence = scheduler.shutdown().await?;
    (lost && evidence.phase == LiveSchedulerPhase::Lost)
        .then_some(())
        .ok_or(LiveSchedulerError::Verification)
}

/// Terminate only the disposable backend holding this canary's exact advisory key.
async fn terminate_disposable_owner(
    database: &ReadinessDatabase,
) -> Result<(), LiveSchedulerError> {
    let pool = database.pool(1);
    let lease = pool.checkout().await.ok_or(LiveSchedulerError::Database)?;
    let rows = lease
        .client()
        .query(
            r#"SELECT pid FROM pg_catalog.pg_locks
WHERE locktype='advisory' AND granted
  AND classid=$1::integer::oid AND objid=$2::integer::oid AND objsubid=2"#,
            &[&OWNER_KEY_NAMESPACE, &OWNER_KEY_NAME],
        )
        .await
        .map_err(|_| LiveSchedulerError::Database)?;
    let [row] = rows.as_slice() else {
        return Err(LiveSchedulerError::Verification);
    };
    let backend_pid = row
        .try_get::<_, i32>(0)
        .map_err(|_| LiveSchedulerError::Database)?;
    let terminated = lease
        .client()
        .query_one(
            "SELECT pg_terminate_backend($1::integer, $2::bigint)",
            &[&backend_pid, &1_500_i64],
        )
        .await
        .map_err(|_| LiveSchedulerError::Database)?
        .try_get::<_, bool>(0)
        .map_err(|_| LiveSchedulerError::Database)?;
    pool.release(lease);
    pool.close().await;
    terminated
        .then_some(())
        .ok_or(LiveSchedulerError::Verification)
}

impl Runtime {
    /// Acquire, quarantine and run the exact covered cadence until shutdown or owner loss.
    async fn run(
        self,
        mut shutdown: watch::Receiver<bool>,
        mut requests: mpsc::Receiver<OperationRequest>,
    ) -> Result<(), LiveSchedulerError> {
        let result = self.run_inner(&mut shutdown, &mut requests).await;
        // no foreground read may outlive physical scheduler custody
        if let Some(forecast) = &self.forecast {
            forecast.stop_admission();
            forecast.close().await;
        }
        self.tide_store.close().await;
        self.weather_store.close().await;
        self.capacity_retention.close().await;
        self.ad_exposure_cleanup.close().await;
        self.leaderboard_cleanup.close().await;
        self.leaderboard_rebuild.close().await;
        if let Some(camera) = &self.openai_camera {
            camera.pipeline.close().await;
        }
        // close only the configured exporter datastore after every handed effect drains
        if let Some(google) = &self.google_monitoring {
            google.close().await;
        }
        // close demand-event SQL only after both provider branches have settled
        if let Some(demand) = &self.demand_events {
            demand.close().await;
        }
        let leases_closed = self.leases.into_inner().close().is_ok();
        // retain a failed or lost terminal instead of overwriting it with stopped
        if (!leases_closed || result.is_err())
            && self.evidence.snapshot().phase != LiveSchedulerPhase::Lost
        {
            self.evidence.set_phase(LiveSchedulerPhase::Failed);
            // emit one fixed readiness-independent production alert
            if self.config.alerts {
                eprintln!(r#"{{"component":"ferry_scheduler","phase":"failed"}}"#);
            }
        } else if result.is_ok()
            && !matches!(
                self.evidence.snapshot().phase,
                LiveSchedulerPhase::Lost | LiveSchedulerPhase::Failed
            )
        {
            self.evidence.set_phase(LiveSchedulerPhase::Stopped);
        }
        if leases_closed {
            result
        } else {
            Err(LiveSchedulerError::Database)
        }
    }

    /// Keep the physical owner session alive through quarantine, work and bounded drain.
    async fn run_inner(
        &self,
        shutdown: &mut watch::Receiver<bool>,
        requests: &mut mpsc::Receiver<OperationRequest>,
    ) -> Result<(), LiveSchedulerError> {
        let mut ownership = SchedulerOwnership::booting();
        ownership
            .mark_web_ready()
            .map_err(|_| LiveSchedulerError::Verification)?;
        let session = self.acquire_owner(shutdown).await?;
        let Some(session) = session else {
            self.evidence.set_phase(LiveSchedulerPhase::Draining);
            return Ok(());
        };
        let epoch = session.epoch();
        let activation = self.quarantine(session, shutdown).await;
        // shutdown during quarantine releases the exact unactivated physical session
        if matches!(activation, Ok(false)) {
            self.evidence.set_phase(LiveSchedulerPhase::Draining);
            self.lock
                .borrow_mut()
                .release_live(session)
                .map_err(|_| LiveSchedulerError::Ownership)?;
            return Ok(());
        }
        activation?;
        ownership
            .activate(epoch)
            .map_err(|_| LiveSchedulerError::Verification)?;
        // foreground PostgreSQL and holiday reads share this exact owner generation
        if self
            .forecast
            .as_ref()
            .is_some_and(|forecast| !forecast.activate_admission())
        {
            ownership
                .begin_draining(Some(epoch))
                .map_err(|_| LiveSchedulerError::Verification)?;
            self.evidence.set_phase(LiveSchedulerPhase::Draining);
            self.lock
                .borrow_mut()
                .release_live(session)
                .map_err(|_| LiveSchedulerError::Ownership)?;
            return Ok(());
        }
        self.evidence.set_phase(LiveSchedulerPhase::Active);
        // record the production owner only after all activation gates pass
        if self.config.alerts {
            eprintln!(r#"{{"component":"ferry_scheduler","phase":"active"}}"#);
        }
        // distinguish the development owner from a healthy but passive web listener
        if self.config.development {
            eprintln!("development scheduler active");
        }
        let ownership = RefCell::new(ownership);
        let stopping = shutdown.clone();
        let mut jobs = Jobs::new(self.config.alerts || self.config.development);
        // capture one dedicated notification job under the scheduler generation
        if let Some(wsf) = &self.wsf
            && let Some(worker) = wsf.lock().await.notifications.as_mut()
                .and_then(|work| work.runner.take())
        {
            let admitted = self.admissions.admit().ok_or(LiveSchedulerError::Ownership)?;
            jobs.notifications(worker.run(
                admitted,
                self.admissions.render_cancelled.subscribe(),
                self.config.alerts,
            ));
        }
        // keep task custody separate from wall-clock registration
        macro_rules! schedule {
            ($operation:expr) => {
                jobs.schedule(
                    $operation.as_str(),
                    self.run_operation($operation, session, &ownership, &stopping),
                )
            };
        }
        // the isolated provider verifier has no WSF owner to hand it the first trigger
        let mut next_fixture_environment =
            (self.wsf.is_none() && !self.config.mail_fixture_only).then(Instant::now);
        let mut last_environment_starts = [None, None];
        let mut next_wsf_startup = self.wsf.as_ref().map(|_| Instant::now());
        // the fixture advances short cadences and requests terminal generations explicitly
        let periodic_wsf = self.wsf.as_ref()
            .filter(|_| self.config.notification_fixture.is_none());
        let mut next_wsf_long = periodic_wsf
            .map(|_| {
                duration_to_next_wall(self.config.wsf_cadence).map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_wsf_short = self
            .wsf
            .as_ref()
            .map(|_| {
                self.config.next_short_delay().map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_schedule = periodic_wsf
            .map(|_| {
                duration_to_next_wall_offset(
                    Duration::from_secs(86_400),
                    (4 * 3_600 + 5 * 60) * 1_000,
                )
                .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_wsf_purge = periodic_wsf
            .filter(|_| !self.config.development)
            .map(|_| {
                duration_to_next_wall_offset(Duration::from_secs(86_400), 4 * 3_600 * 1_000)
                    .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_wsf_daily = periodic_wsf
            .map(|_| {
                duration_to_next_wall_offset(
                    Duration::from_secs(86_400),
                    (4 * 3_600 + 10 * 60) * 1_000,
                )
                .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_camera = if self.openai_camera.is_some() {
            Some(Instant::now() + duration_to_next_wall(WSF_METADATA_CADENCE)?)
        } else {
            None
        };
        let mut next_camera_line_startup = self
            .camera_line
            .as_ref()
            .map(|_| Instant::now() + STARTUP_MAINTENANCE_DELAY);
        let mut next_camera_line = if self.camera_line.is_some() {
            Some(
                Instant::now() + duration_to_next_wall_offset(Duration::from_secs(60), 30 * 1_000)?,
            )
        } else {
            None
        };
        let mut next_fare_startup = self
            .fares
            .as_ref()
            .map(|_| Instant::now() + STARTUP_MAINTENANCE_DELAY);
        let mut next_fare_hourly = if self.fares.is_some() {
            Some(
                Instant::now()
                    + duration_to_next_wall_offset(Duration::from_secs(3_600), 15 * 60 * 1_000)?,
            )
        } else {
            None
        };
        let mut next_fare_daily = if self.fares.is_some() {
            Some(Instant::now() + duration_to_next_pacific_time(5 * 60)?)
        } else {
            None
        };
        let mut next_supporter = if self.accounts.is_some() {
            Some(Instant::now() + duration_to_next_wall_offset(SUPPORTER_CADENCE, 20 * 1_000)?)
        } else {
            None
        };
        let mut next_supporter_cleanup = if self.accounts.is_some() {
            Some(
                Instant::now()
                    + duration_to_next_wall_offset(
                        Duration::from_secs(3_600),
                        (35 * 60 + 30) * 1_000,
                    )?,
            )
        } else {
            None
        };
        let retention = !self.config.development && !self.config.mail_fixture_only;
        let mut next_leaderboard_startup =
            retention.then(|| Instant::now() + STARTUP_MAINTENANCE_DELAY);
        let mut next_leaderboard_daily = retention
            .then(|| {
                duration_to_next_wall_offset(
                    Duration::from_secs(86_400),
                    (3 * 3_600 + 30 * 60) * 1_000,
                )
                .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_capacity_retention = retention
            .then(|| {
                duration_to_next_pacific_time(4 * 3_600 + 35 * 60)
                    .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_ad_exposure_cleanup = retention
            .then(|| {
                duration_to_next_wall_offset(Duration::from_secs(3_600), 45 * 60 * 1_000)
                    .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_demand_startup = self
            .demand_events
            .as_ref()
            .map(|_| Instant::now() + STARTUP_MAINTENANCE_DELAY);
        let mut next_demand_daily = self
            .demand_events
            .as_ref()
            .map(|_| {
                duration_to_next_wall_offset(
                    Duration::from_secs(86_400),
                    (4 * 3_600 + 20 * 60) * 1_000,
                )
                .map(|delay| Instant::now() + delay)
            })
            .transpose()?;
        let mut next_google = if self.google_monitoring.is_some() {
            Some(
                Instant::now()
                    + duration_to_next_wall_offset(Duration::from_secs(5 * 60), 15 * 1_000)?,
            )
        } else {
            None
        };
        let mut next_google_daily = self
            .google_monitoring
            .as_ref()
            .map(|_| duration_to_next_pacific_time(0).map(|delay| Instant::now() + delay))
            .transpose()?;
        let mut next_ticket_email = self.ticket_email.as_ref().map(|_| Instant::now());
        let outcome: Result<(), LiveSchedulerError> = async {
            loop {
                // every admission turn reobserves the same exact physical generation
                if *shutdown.borrow() || !self.observe_owner(session, &ownership)? {
                    break;
                }
                // independently coalesce mail lanes under the same physical owner
                if next_ticket_email.is_some_and(|deadline| Instant::now() >= deadline) {
                    jobs.schedule_mail(
                        MailJob::Maintenance,
                        self.run_ticket_email(session, &ownership, &stopping),
                    );
                    jobs.schedule_mail(
                        MailJob::Render,
                        self.run_ticket_email_render(session, &ownership, &stopping),
                    );
                    next_ticket_email = Some(Instant::now() + TICKET_MAIL_CADENCE);
                }
                // submit at most one camera round on each exact five-minute wall boundary
                if next_camera.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::OpenaiCameraLineDetectionRefresh);
                    next_camera =
                        Some(Instant::now() + duration_to_next_wall(WSF_METADATA_CADENCE)?);
                }
                // preserve the deferred one-minute classical detector warmup
                if next_camera_line_startup.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::CameraLineDetectionRefresh);
                    next_camera_line_startup = None;
                }
                // preserve every exact minute second-30 classical detector refresh
                if next_camera_line.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::CameraLineDetectionRefresh);
                    next_camera_line = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(Duration::from_secs(60), 30 * 1_000)?,
                    );
                }
                // startup owns one full refresh under the shared WSF lease
                if next_wsf_startup.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(self.config.wsf_startup());
                    next_wsf_startup = None;
                }
                // every exact five-minute wall boundary owns the logical long refresh identity
                if next_wsf_long.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::WsfLongRefresh);
                    next_wsf_long =
                        Some(Instant::now() + duration_to_next_wall(self.config.wsf_cadence)?);
                }
                // every exact minute boundary owns the selected short refresh identity
                if next_wsf_short.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(self.config.wsf_short());
                    next_wsf_short =
                        Some(Instant::now() + self.config.next_short_delay()?);
                }
                // the daily server-local 04:05 job owns one schedule generation
                if next_schedule.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::ScheduleRefresh);
                    next_schedule = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(86_400),
                                (4 * 3_600 + 5 * 60) * 1_000,
                            )?,
                    );
                }
                // purge only rebuildable schedules at exact server-local 04:00
                if next_wsf_purge.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::ClearWsfMemoryCache);
                    next_wsf_purge = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(86_400),
                                4 * 3_600 * 1_000,
                            )?,
                    );
                }
                // infer ordinary route vessels at exact server-local 04:10 after schedule refresh
                if next_wsf_daily.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::WsfDailyRefresh);
                    next_wsf_daily = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(86_400),
                                (4 * 3_600 + 10 * 60) * 1_000,
                            )?,
                    );
                }
                let now = Instant::now();
                let fixture_due = next_fixture_environment.is_some_and(|deadline| now >= deadline);
                // tide and weather start independently in the short refresh's finally path
                if self.environment_requested.replace(false) || fixture_due {
                    // retain the last accepted start, not the settlement time, for each owner
                    for (last, operation) in last_environment_starts.iter_mut().zip([
                        AdminOperationName::TideForecastRefresh,
                        AdminOperationName::WeatherForecastRefresh,
                    ]) {
                        if last.is_none_or(|prior| now - prior >= self.config.cadence)
                            && jobs.schedule(
                                operation.as_str(),
                                self.run_automatic_environment(
                                    operation, session, &ownership, &stopping,
                                ),
                            )
                        {
                            *last = Some(now);
                        }
                    }
                    if fixture_due {
                        next_fixture_environment = Some(now + self.config.cadence);
                    }
                }
                // preserve the source's one deferred startup fare warmup
                if next_fare_startup.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::FareCatalogRefresh);
                    next_fare_startup = None;
                }
                // preserve the source's hourly minute-15 fare refresh
                if next_fare_hourly.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::FareCatalogRefresh);
                    next_fare_hourly = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(3_600),
                                15 * 60 * 1_000,
                            )?,
                    );
                }
                // preserve the source's additional Pacific-midnight 00:05 warmup
                if next_fare_daily.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::FareCatalogRefresh);
                    next_fare_daily = Some(Instant::now() + duration_to_next_pacific_time(5 * 60)?);
                }
                // preserve the source's every-minute second-20 recovery callback
                if next_supporter.is_some_and(|deadline| Instant::now() >= deadline) {
                    jobs.schedule(
                        AdminOperationName::SupporterEntitlementReconcile.as_str(),
                        self.run_supporter_recovery(session, &ownership, &stopping),
                    );
                    next_supporter = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(SUPPORTER_CADENCE, 20 * 1_000)?,
                    );
                }
                // preserve the source's hourly minute-35 second-30 privacy-window cleanup
                if next_supporter_cleanup.is_some_and(|deadline| Instant::now() >= deadline) {
                    jobs.schedule(
                        AdminOperationName::SupporterProviderActionWindowCleanup.as_str(),
                        self.run_supporter_cleanup(session, &ownership, &stopping),
                    );
                    next_supporter_cleanup = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(3_600),
                                (35 * 60 + 30) * 1_000,
                            )?,
                    );
                }
                // deferred leaderboard cleanup remains independent of native HTTP credentials
                if next_leaderboard_startup.is_some_and(|deadline| Instant::now() >= deadline) {
                    jobs.schedule(
                        "automatic-leaderboard-cleanup",
                        self.run_leaderboard_cleanup(session, &ownership, &stopping),
                    );
                    next_leaderboard_startup = None;
                }
                // no production TZ override is installed, so server-local 03:30 is UTC
                if next_leaderboard_daily.is_some_and(|deadline| Instant::now() >= deadline) {
                    jobs.schedule(
                        "automatic-leaderboard-cleanup",
                        self.run_leaderboard_cleanup(session, &ownership, &stopping),
                    );
                    next_leaderboard_daily = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(86_400),
                                (3 * 3_600 + 30 * 60) * 1_000,
                            )?,
                    );
                }
                // preserve the source's Pacific 04:35 daily observation-retention boundary
                if next_capacity_retention.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::CapacityObservationRetention);
                    next_capacity_retention =
                        Some(Instant::now() + duration_to_next_pacific_time(4 * 3_600 + 35 * 60)?);
                }
                // preserve the source's hourly minute-45 expired exposure cleanup
                if next_ad_exposure_cleanup.is_some_and(|deadline| Instant::now() >= deadline) {
                    jobs.schedule(
                        "ad-exposure-cleanup",
                        self.run_ad_exposure_cleanup(session, &ownership, &stopping),
                    );
                    next_ad_exposure_cleanup = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(3_600),
                                45 * 60 * 1_000,
                            )?,
                    );
                }
                // preserve the tracked one-minute deferred startup demand refresh
                if next_demand_startup.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::DemandEventsRefresh);
                    next_demand_startup = None;
                }
                // preserve the source's daily server-local 04:20 refresh
                if next_demand_daily.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::DemandEventsRefresh);
                    next_demand_daily = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(86_400),
                                (4 * 3_600 + 20 * 60) * 1_000,
                            )?,
                    );
                }
                // export current-month counters on every exact five-minute second-15 boundary
                if next_google.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::GoogleRoutesUsageExport);
                    next_google = Some(
                        Instant::now()
                            + duration_to_next_wall_offset(
                                Duration::from_secs(5 * 60),
                                15 * 1_000,
                            )?,
                    );
                }
                // repeat the same export at every exact Pacific midnight billing boundary
                if next_google_daily.is_some_and(|deadline| Instant::now() >= deadline) {
                    schedule!(AdminOperationName::GoogleRoutesUsageExport);
                    next_google_daily = Some(Instant::now() + duration_to_next_pacific_time(0)?);
                }
                let next_tick = [
                    next_fixture_environment,
                    next_wsf_startup,
                    next_wsf_long,
                    next_wsf_short,
                    next_schedule,
                    next_wsf_purge,
                    next_wsf_daily,
                    next_fare_startup,
                    next_fare_hourly,
                    next_fare_daily,
                    next_supporter,
                    next_supporter_cleanup,
                    next_leaderboard_startup,
                    next_leaderboard_daily,
                    next_capacity_retention,
                    next_camera,
                    next_ticket_email,
                    next_camera_line_startup,
                    next_camera_line,
                    next_ad_exposure_cleanup,
                    next_demand_startup,
                    next_demand_daily,
                    next_google,
                    next_google_daily,
                ]
                .into_iter()
                .flatten()
                .min()
                .ok_or(LiveSchedulerError::Verification)?;
                let remaining = next_tick.saturating_duration_since(Instant::now());
                let requester_open = jobs.admits_owner_request() && !requests.is_closed();
                let request = {
                    let pulse = Box::pin(wait_or_shutdown(
                        shutdown,
                        remaining.min(self.config.idle_poll),
                    ));
                    // physical lock observation stays periodic even during long provider calls
                    let activity = select(pulse, Box::pin(jobs.advance()));
                    let request = Box::pin(async {
                        if requester_open {
                            requests.recv().await
                        } else {
                            std::future::pending().await
                        }
                    });
                    match select(activity, request).await {
                        Either::Left(_) => None,
                        Either::Right((request, _)) => request,
                    }
                };
                // a queued request is not admitted until its own lease reobserves the owner
                if let Some(request) = request {
                    jobs.owner_request(self.run_requested(request, session, &ownership, &stopping));
                }
            }
            Ok(())
        }
        .await;
        self.admissions.stop();
        self.mark_draining(session, &ownership)?;
        // requests already sent to transports settle independently of future admission
        let drained = timeout(DRAIN_LIMIT, async {
            // each task finalizes its own lease receipt exactly once
            while jobs.len() != 0 {
                jobs.advance().await;
            }
        })
        .await
        .is_ok();
        // preserve unknown write/effect outcomes and quarantine rather than replaying them
        if !drained && self.config.alerts {
            eprintln!("ferry scheduler drain=unknown outstanding={}", jobs.len());
        }
        drop(jobs);
        // a lost database session already released its lock remotely
        if self.evidence.snapshot().phase != LiveSchedulerPhase::Lost {
            self.lock
                .borrow_mut()
                .release_live(session)
                .map_err(|_| LiveSchedulerError::Ownership)?;
        }
        outcome
    }

    /// Dispatch one sealed request through the same timed job pool and logical lease.
    async fn run_requested(
        &self,
        request: OperationRequest,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) {
        let result = match request.operation {
            OperationRequestKind::Admin(operation) => {
                self.run_admin_operation(operation, session, ownership, shutdown)
                    .await
            }
            OperationRequestKind::RefreshBulletins => {
                self.run_public_wsf_operation(
                    OperationWork::WsfBulletins,
                    session,
                    ownership,
                    shutdown,
                )
                .await
            }
            OperationRequestKind::RefreshVessels => {
                self.run_public_wsf_operation(
                    OperationWork::WsfVessels,
                    session,
                    ownership,
                    shutdown,
                )
                .await
            }
        };
        let _ = request.reply.send(result);
    }

    /// Poll for the one physical owner without admitting any provider work.
    async fn acquire_owner(
        &self,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<Option<PhysicalOwnerSession>, LiveSchedulerError> {
        self.evidence.set_phase(LiveSchedulerPhase::WaitingForOwner);
        loop {
            // stop a passive contender without touching another owner's lock
            if *shutdown.borrow() {
                return Ok(None);
            }
            if let Some(session) = self
                .lock
                .borrow_mut()
                .acquire_live()
                .map_err(|_| LiveSchedulerError::Ownership)?
            {
                return Ok(Some(session));
            }
            if wait_or_shutdown(shutdown, OWNER_RETRY).await {
                return Ok(None);
            }
        }
    }

    /// Require operator acknowledgement, elapsed drain and empty relevant lease rows.
    async fn quarantine(
        &self,
        session: PhysicalOwnerSession,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<bool, LiveSchedulerError> {
        self.evidence.set_phase(LiveSchedulerPhase::Quarantined);
        let not_before = Instant::now() + self.config.quarantine;
        loop {
            // shutdown never converts quarantine custody into active admission
            if *shutdown.borrow() {
                return Ok(false);
            }
            let held = self
                .lock
                .borrow_mut()
                .observe_live(session)
                .map_err(|_| LiveSchedulerError::Ownership)?;
            if held != SchedulerOwnerLockObservation::Held {
                self.evidence.set_phase(LiveSchedulerPhase::Lost);
                // emit one fixed readiness-independent production alert
                if self.config.alerts {
                    eprintln!(r#"{{"component":"ferry_scheduler","phase":"lost"}}"#);
                }
                return Err(LiveSchedulerError::Ownership);
            }
            let now = system_now_millis()?;
            let mut incumbent = false;
            // quarantine observes every registry lease, including shared logical WSF names
            for operation in AdminOperationName::ALL {
                incumbent |= self
                    .leases
                    .borrow_mut()
                    .incumbent(operation, now)
                    .map_err(|_| LiveSchedulerError::Database)?;
            }
            if !incumbent && Instant::now() >= not_before {
                return Ok(true);
            }
            if wait_or_shutdown(shutdown, QUARANTINE_POLL).await {
                return Ok(false);
            }
        }
    }

    /// Seal every pending cooperative continuation once a healthy owner starts draining.
    fn mark_draining(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
    ) -> Result<(), LiveSchedulerError> {
        let mut state = ownership.borrow_mut();
        // a lock loss must remain externally distinct from planned shutdown
        if state.state() == SchedulerState::SchedulerActive {
            state
                .begin_draining(Some(session.epoch()))
                .map_err(|_| LiveSchedulerError::Verification)?;
            self.evidence.set_phase(LiveSchedulerPhase::Draining);
        }
        self.admissions.stop();
        if let Some(forecast) = &self.forecast {
            forecast.stop_admission();
        }
        Ok(())
    }

    /// Reobserve the advisory lock and close the logical generation on loss.
    fn observe_owner(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
    ) -> Result<bool, LiveSchedulerError> {
        // sibling tasks cannot reopen the observation or transition after loss or drain
        if ownership.borrow().state() != SchedulerState::SchedulerActive {
            return Ok(false);
        }
        let observation = self.lock.borrow_mut().observe_live(session);
        if matches!(observation, Ok(SchedulerOwnerLockObservation::Held)) {
            return Ok(true);
        }
        ownership
            .borrow_mut()
            .lose_owner(session.epoch())
            .map_err(|_| LiveSchedulerError::Verification)?;
        self.evidence.set_phase(LiveSchedulerPhase::Lost);
        self.admissions.stop();
        // revoke foreground reads at the same observed physical owner boundary
        if let Some(forecast) = &self.forecast {
            forecast.stop_admission();
        }
        // emit one fixed readiness-independent production alert
        if self.config.alerts {
            eprintln!(r#"{{"component":"ferry_scheduler","phase":"lost"}}"#);
        }
        Ok(false)
    }

    /// Acquire one token-fenced operation and execute only its typed implementation.
    async fn run_operation(
        &self,
        operation: AdminOperationName,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        self.run_operation_work(
            operation,
            OperationWork::Standard,
            session,
            ownership,
            shutdown,
        )
        .await
        .map(|_| ())
    }

    /// Execute one admitted administrator request and report acquisition versus lease conflict.
    async fn run_admin_operation(
        &self,
        operation: AdminOperationName,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<bool, LiveSchedulerError> {
        if !OperationRequests::supports(operation) {
            return Err(LiveSchedulerError::Verification);
        }
        self.run_operation_work(
            operation,
            OperationWork::Standard,
            session,
            ownership,
            shutdown,
        )
        .await
        .map(|result| result.acquired)
    }

    /// Execute one exact public WSF phase without widening it to the metadata roster.
    async fn run_public_wsf_operation(
        &self,
        work: OperationWork,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<bool, LiveSchedulerError> {
        self.run_operation_work(
            AdminOperationName::WsfRefresh,
            work,
            session,
            ownership,
            shutdown,
        )
        .await
        .map(|result| result.acquired && result.definitive_success)
    }

    /// Acquire, run, and settle one explicitly selected token-fenced operation.
    async fn run_operation_work(
        &self,
        operation: AdminOperationName,
        work: OperationWork,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<OperationWorkResult, LiveSchedulerError> {
        // development never acquires leases for capabilities outside its fixed roster
        if !self.config.permits_operation(operation) {
            return Err(LiveSchedulerError::Verification);
        }
        // a scheduled task can be polled after another job already observed loss
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            return Err(LiveSchedulerError::Ownership);
        }
        let now = system_now_millis()?;
        let token = lease_token()?;
        let acquisition = self
            .leases
            .borrow_mut()
            .acquire(&ownership.borrow(), operation, now, token)
            .map_err(|_| LiveSchedulerError::Database)?;
        let OperationLeaseAcquisition::Acquired(mut run) = acquisition else {
            self.evidence
                .busy_operations
                .fetch_add(1, Ordering::Relaxed);
            return Ok(OperationWorkResult {
                acquired: false,
                definitive_success: false,
            });
        };
        self.evidence
            .acquired_operations
            .fetch_add(1, Ordering::Relaxed);
        let wsf_plan = wsf_operation_plan(operation, work);
        let outcome = match wsf_plan {
            Some(WsfOperationPlan::Bulletins) => {
                self.run_wsf_bulletins(session, ownership, shutdown, &mut run)
                    .await
            }
            Some(WsfOperationPlan::Composite { send_notifications }) => {
                self.run_wsf_composite(session, ownership, shutdown, &mut run, send_notifications)
                    .await
            }
            Some(WsfOperationPlan::Metadata) => {
                self.run_wsf_metadata(session, ownership, shutdown, &mut run)
                    .await
            }
            Some(WsfOperationPlan::Short { send_notifications }) => {
                self.run_wsf_short(session, ownership, shutdown, &mut run, send_notifications)
                    .await
            }
            Some(WsfOperationPlan::Vessels) => {
                self.run_wsf_vessels(session, ownership, shutdown, &mut run)
                    .await
            }
            None => match operation {
                AdminOperationName::CameraLineDetectionRefresh => {
                    self.run_camera_line(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::CapacityObservationRetention => {
                    self.run_capacity_retention(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::DemandEventsRefresh => {
                    self.run_demand_events(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::TideForecastRefresh => {
                    self.run_tide(session, ownership, shutdown, Some(&mut run))
                        .await
                }
                AdminOperationName::WeatherForecastRefresh => {
                    self.run_weather(session, ownership, shutdown, Some(&mut run))
                        .await
                }
                AdminOperationName::ClearWsfMemoryCache => {
                    self.run_clear_wsf_schedules(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::FareCatalogRefresh => {
                    self.run_fare_refresh(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::GoogleRoutesUsageExport => {
                    self.run_google_monitoring(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::LeaderboardRebuild => {
                    self.run_leaderboard_rebuild(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::SupporterEntitlementReconcile => {
                    self.run_supporter_recovery_leased(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::SupporterProviderActionWindowCleanup => {
                    self.run_supporter_cleanup_leased(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::ScheduleRefresh => {
                    self.run_wsf_schedules(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::WsfDailyRefresh => {
                    self.run_wsf_daily(session, ownership, shutdown, &mut run)
                        .await
                }
                AdminOperationName::OpenaiCameraLineDetectionRefresh => {
                    self.run_openai_camera(session, ownership, shutdown, &mut run)
                        .await
                }
                _ => Err(LiveSchedulerError::Verification),
            },
        };
        let lease_outcome = if outcome.is_ok() {
            LeaseOutcome::Succeeded
        } else {
            LeaseOutcome::Failed
        };
        run.stop_heartbeat();
        let finished = self
            .leases
            .borrow_mut()
            .finish(&mut run, system_now_millis()?, lease_outcome)
            .map_err(|_| LiveSchedulerError::Database)?;
        // a replacement token owns its row and makes this completion unknown but harmless
        if !finished.updated {
            self.evidence
                .failed_operations
                .fetch_add(1, Ordering::Relaxed);
            return Ok(OperationWorkResult {
                acquired: true,
                definitive_success: false,
            });
        }
        if finished.state.status
            == if outcome.is_ok() {
                OperationStatus::Succeeded
            } else {
                OperationStatus::Failed
            }
        {
            let counter = if outcome.is_ok() {
                &self.evidence.completed_operations
            } else {
                &self.evidence.failed_operations
            };
            counter.fetch_add(1, Ordering::Relaxed);
        }
        // owner loss remains a scheduler terminal even after its lease closes successfully
        if matches!(outcome, Err(LiveSchedulerError::Ownership)) {
            if self.evidence.snapshot().phase == LiveSchedulerPhase::Lost {
                self.evidence
                    .lost_owner_operations
                    .fetch_add(1, Ordering::Relaxed);
            }
            return Err(LiveSchedulerError::Ownership);
        }
        outcome.map(|_| OperationWorkResult {
            acquired: true,
            definitive_success: true,
        })
    }

    /// Recheck owner, shutdown and the operation token immediately before an effect family.
    fn effect_fence(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<bool, LiveSchedulerError> {
        // planned drain closes the logical owner before any successor effect is started
        if *shutdown.borrow() {
            self.mark_draining(session, ownership)?;
            return Ok(false);
        }
        // lost physical custody closes the scheduler generation
        if !self.observe_owner(session, ownership)? {
            return Ok(false);
        }
        if !self
            .leases
            .borrow_mut()
            .renew(&ownership.borrow(), run, system_now_millis()?)
            .map_err(|_| LiveSchedulerError::Database)?
        {
            return Ok(false);
        }
        Ok(run.start_new_effect(&ownership.borrow(), || ()).is_ok())
    }

    /// Reobserve ownership and the operation token after a handed write has drained.
    fn settle_write_fence(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<bool, LiveSchedulerError> {
        // a shutdown during persistence makes the committed write outcome unknown
        if *shutdown.borrow() {
            self.mark_draining(session, ownership)?;
            return Ok(false);
        }
        if !self.observe_owner(session, ownership)? {
            return Ok(false);
        }
        self.leases
            .borrow_mut()
            .renew(&ownership.borrow(), run, system_now_millis()?)
            .map_err(|_| LiveSchedulerError::Database)
    }

    /// Poll physical owner and operation lease while a cooperative effect remains in custody.
    async fn drive_leased_effect<F, T>(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
        admitted: &Arc<AtomicBool>,
        effect: F,
    ) -> Result<T, LiveSchedulerError>
    where
        F: std::future::Future<Output = T>,
    {
        let mut effect = Box::pin(effect);
        loop {
            let heartbeat = Box::pin(tokio::time::sleep(self.config.idle_poll));
            match select(effect, heartbeat).await {
                Either::Left((output, _)) => return Ok(output),
                Either::Right((_, pending)) => {
                    effect = pending;
                    // revoke cooperative successors before draining an uncurrent operation
                    if !self.effect_fence(session, ownership, shutdown, run)? {
                        admitted.store(false, Ordering::Release);
                        let _ = effect.await;
                        self.evidence
                            .unknown_write_operations
                            .fetch_add(1, Ordering::Relaxed);
                        return Err(LiveSchedulerError::Ownership);
                    }
                }
            }
        }
    }

    /// Poll the physical owner while a direct source callback drains without an admin lease.
    async fn drive_direct_effect<F, T>(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        admitted: Option<&Arc<AtomicBool>>,
        effect: F,
    ) -> Result<T, LiveSchedulerError>
    where
        F: std::future::Future<Output = T>,
    {
        let mut effect = Box::pin(effect);
        loop {
            let heartbeat = Box::pin(tokio::time::sleep(self.config.idle_poll));
            match select(effect, heartbeat).await {
                Either::Left((output, _)) => return Ok(output),
                Either::Right((_, pending)) => {
                    effect = pending;
                    // direct source callbacks stop successors on shutdown or physical loss
                    if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
                        // planned shutdown closes the logical generation before drain
                        if *shutdown.borrow()
                            && ownership.borrow().state() == SchedulerState::SchedulerActive
                        {
                            self.mark_draining(session, ownership)?;
                        }
                        if let Some(admitted) = admitted {
                            admitted.store(false, Ordering::Release);
                        }
                        let _ = effect.await;
                        self.evidence
                            .unknown_write_operations
                            .fetch_add(1, Ordering::Relaxed);
                        return Err(LiveSchedulerError::Ownership);
                    }
                }
            }
        }
    }

    /// Delete expired capacity observations under the named retention operation lease.
    async fn run_capacity_retention(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no retention transaction begins without the exact owner and operation token
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let store = self.capacity_retention.clone();
        let as_of_seconds = system_now_millis()?.div_euclid(1_000);
        let retained = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                store.run(as_of_seconds, Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // the committed batch sequence remains unknown until both fences reobserve it
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        retained
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Database)
    }

    /// Export current-month Google usage under the named operation and physical owner fences.
    async fn run_google_monitoring(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let exporter = Arc::clone(
            self.google_monitoring
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no aggregate read or remote metric write starts without both current fences
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let exported = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                exporter.run(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // a completed remote write stays unknown until owner and token are current again
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        exported.map_err(|_| LiveSchedulerError::Provider)
    }

    /// Refresh sports and school demand inputs under the dedicated operation lease.
    async fn run_demand_events(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let refresh = Arc::clone(
            self.demand_events
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // neither provider branch may start without current physical and logical custody
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let refreshed = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                refresh.run(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // any completed statement remains unknown until the owner and lease reobserve current
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        refreshed.map_err(|_| LiveSchedulerError::Provider)
    }

    /// Count retained nonempty-subject check-ins under the manual rebuild operation lease.
    async fn run_leaderboard_rebuild(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let pool = Arc::clone(&self.leaderboard_rebuild);
        let effect = async move {
            let deadline = Instant::now() + Duration::from_millis(PROVIDER_TIMEOUT_MS);
            let lease = pool.checkout().await.ok_or(LiveSchedulerError::Database)?;
            let row = lease
                .bounded(
                    deadline,
                    lease.client().query_one(
                        r#"SELECT count(*) FROM "LeaderboardCheckins" WHERE "subject" <> ''"#,
                        &[],
                    ),
                )
                .await
                .map_err(|_| LiveSchedulerError::Database)?;
            let _: i64 = row.try_get(0).map_err(|_| LiveSchedulerError::Database)?;
            pool.release(lease);
            Ok::<(), LiveSchedulerError>(())
        };
        let counted = self
            .drive_leased_effect(session, ownership, shutdown, run, &admitted, effect)
            .await?;
        admitted.store(false, Ordering::Release);
        if !self.effect_fence(session, ownership, shutdown, run)? {
            return Err(LiveSchedulerError::Ownership);
        }
        counted
    }

    /// Run one exact five-minute camera slot under its dedicated operation lease.
    async fn run_openai_camera(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let camera = self
            .openai_camera
            .as_ref()
            .ok_or(LiveSchedulerError::Verification)?;
        let pipeline = Arc::clone(&camera.pipeline);
        let actor = Arc::clone(&camera.actor);
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no source image, preprocessing, provider, or state write starts without both fences
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let completed = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                pipeline.run(Arc::clone(&admitted), move |handle| {
                    handle.block_on(actor.camera_departures())
                }),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // a committed slot remains unknown until the owner and exact token are current again
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        completed
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Provider)
    }

    /// Run the classical detector refresh under its exact operation lease and owner fence.
    async fn run_camera_line(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let runtime = Arc::clone(
            self.camera_line
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no source fetch, detector call, or cache publication starts without both fences
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let completed = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                runtime.run(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // a published cache generation remains unknown until both fences reobserve it
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        completed.map_err(|_| LiveSchedulerError::Ownership)
    }

    /// Warm physical fare catalogs under the dedicated operation lease and owner generation.
    async fn run_fare_refresh(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let effects = Arc::clone(
            self.fares
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no fare provider or SQL work begins without a fresh owner and token observation
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let refreshed = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                effects.refresh_catalogs(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // a completed fare batch remains unknown until both physical fences are reobserved
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        refreshed
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Provider)
    }

    /// Recover one bounded supporter batch under a manual registry lease.
    async fn run_supporter_recovery_leased(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let accounts = Arc::clone(
            self.accounts
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no provider or entitlement effect starts without the manual operation token
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let recovered = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                accounts.recover_pending(),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // committed reconciliation remains unknown until both owners reobserve current
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        recovered.map_err(|_| LiveSchedulerError::Database)
    }

    /// Delete expired supporter action windows under a manual registry lease.
    async fn run_supporter_cleanup_leased(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let accounts = Arc::clone(
            self.accounts
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no cleanup delete starts without the manual operation token
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let cleaned = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                accounts.cleanup_action_windows(),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // committed deletion remains unknown until both owners reobserve current
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        cleaned
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Database)
    }

    /// Recover one bounded RevenueCat/supporter batch at the exact source cadence.
    async fn run_supporter_recovery(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        let accounts = Arc::clone(
            self.accounts
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        // the direct source callback begins only while the physical owner remains current
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            return Err(LiveSchedulerError::Ownership);
        }
        let recovered = self
            .drive_direct_effect(
                session,
                ownership,
                shutdown,
                None,
                accounts.recover_pending(),
            )
            .await?;
        // every handed recovery must remain under the same physical owner at completion
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        recovered.map_err(|_| LiveSchedulerError::Database)
    }

    /// Delete one bounded expired supporter action-window batch under its own lease.
    async fn run_supporter_cleanup(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        let accounts = Arc::clone(
            self.accounts
                .as_ref()
                .ok_or(LiveSchedulerError::Verification)?,
        );
        // the fixed cleanup SQL begins only while the physical owner remains current
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            return Err(LiveSchedulerError::Ownership);
        }
        let cleaned = self
            .drive_direct_effect(
                session,
                ownership,
                shutdown,
                None,
                accounts.cleanup_action_windows(),
            )
            .await?;
        // a handed delete is claimable only while the physical owner remains current
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        cleaned
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Database)
    }

    /// Run credential-independent leaderboard retention under physical owner custody.
    async fn run_leaderboard_cleanup(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        // keep retention unavailable even if a future timer admits it
        if self.config.development {
            return Err(LiveSchedulerError::Verification);
        }
        // shutdown closes cleanup admission before its first physical transaction
        if *shutdown.borrow() {
            self.mark_draining(session, ownership)?;
            return Err(LiveSchedulerError::Ownership);
        }
        // this source job has no registry row, so the dedicated physical lock is its fence
        if !self.observe_owner(session, ownership)? {
            return Err(LiveSchedulerError::Ownership);
        }
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        let cleanup = self.leaderboard_cleanup.clone();
        let cleaned = self
            .drive_direct_effect(
                session,
                ownership,
                shutdown,
                Some(&admitted),
                cleanup.run(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // shutdown or owner loss after commit makes the aggregate outcome unknown
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        cleaned
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Database)
    }

    /// Delete expired ad exposures under the physical owner and cooperative fence.
    async fn run_ad_exposure_cleanup(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        // keep deletion unavailable even if a future timer admits it
        if self.config.development {
            return Err(LiveSchedulerError::Verification);
        }
        // the direct source callback has no admin registry row
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            return Err(LiveSchedulerError::Ownership);
        }
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        let cleanup = self.ad_exposure_cleanup.clone();
        let cleaned = self
            .drive_direct_effect(
                session,
                ownership,
                shutdown,
                Some(&admitted),
                cleanup.run(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        // an owner lost after an autocommit batch makes the aggregate result unknown
        if *shutdown.borrow() || !self.observe_owner(session, ownership)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        cleaned
            .map(|_| ())
            .map_err(|_| LiveSchedulerError::Database)
    }

    /// admit only background mail reconciliation under the scheduler's physical owner
    async fn run_ticket_email(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        let (runtime, auth) = self
            .ticket_email
            .as_ref()
            .ok_or(LiveSchedulerError::Configuration)?;
        // development must have its own non-delivering runtime and physical owner
        if (self.config.development && !runtime.development_worker())
            || *shutdown.borrow()
            || !self.observe_owner(session, ownership)?
        {
            return Err(LiveSchedulerError::Ownership);
        }
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        let result = self
            .drive_direct_effect(
                session,
                ownership,
                shutdown,
                Some(&admitted),
                runtime.tick(auth, &admitted),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        result.map_err(|_| LiveSchedulerError::Provider)
    }

    /// Hold one cancellable render attempt under the existing physical owner.
    async fn run_ticket_email_render(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        let (runtime, _) = self
            .ticket_email
            .as_ref()
            .ok_or(LiveSchedulerError::Configuration)?;
        // use the same development and observed physical-owner admission as maintenance
        if (self.config.development && !runtime.development_worker())
            || *shutdown.borrow()
            || !self.observe_owner(session, ownership)?
        {
            return Err(LiveSchedulerError::Ownership);
        }
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        let result = cancellable_mail_render(
            &admitted,
            self.admissions.render_cancelled.subscribe(),
            self.config.idle_poll,
            || {
                // shutdown never waits for the renderer on the generic provider drain
                if *shutdown.borrow() {
                    return Ok(false);
                }
                self.observe_owner(session, ownership)
            },
            runtime.render_tick(&admitted),
        )
        .await;
        admitted.store(false, Ordering::Release);
        result?.map_err(|_| LiveSchedulerError::Provider)
    }

    /// Run the exact long, short, and schedule sequence under one shared WSF lease.
    async fn run_wsf_composite(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
        send_notifications: bool,
    ) -> Result<(), LiveSchedulerError> {
        let metadata = self.run_wsf_metadata(session, ownership, shutdown, run).await;
        // terminal backpressure cannot suppress the independent short phase stage
        if !matches!(metadata, Ok(()) | Err(LiveSchedulerError::NotificationDeferred)) {
            return metadata;
        }
        self.run_wsf_short(session, ownership, shutdown, run, send_notifications)
            .await?;
        self.run_wsf_schedules(session, ownership, shutdown, run).await?;
        metadata
    }

    /// Run vessel status and capacity under the shared WSF physical and token fences.
    async fn run_wsf_short(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
        send_notifications: bool,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        // the provider's flush state remains private to the current shared-lease work
        let mut wsf = wsf.lock().await;
        let outcome = self
            .run_wsf_short_inner(&mut wsf, session, ownership, shutdown, run, send_notifications)
            .await;
        // the source finally path requests weather and tides even when short data failed
        if !*shutdown.borrow() && ownership.borrow().state() == SchedulerState::SchedulerActive
            && self.config.notification_fixture.is_none()
        {
            self.environment_requested.set(true);
        }
        // count completed source staging independently of any queued transport
        if outcome.is_ok() && send_notifications
            && let Some(fixture) = &self.config.notification_fixture
        {
            fixture.short_completions.fetch_add(1, Ordering::Release);
        }
        outcome
    }

    /// Monitor owner and lease state while the actor owns provider, SQL, and cache custody.
    async fn run_wsf_short_inner(
        &self,
        wsf: &mut WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
        send_notifications: bool,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no provider or physical short-refresh write starts without both fences
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let transitions = wsf.notifications.as_ref().filter(|_| send_notifications)
            .map(|work| (work.base_url.clone(), work.transitions.clone()));
        let result = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                wsf.actor.apply_live_short(
                    wsf.short_transport.clone(),
                    wsf.short_access_code.clone(),
                    Arc::clone(&admitted),
                    transitions,
                ),
            )
            .await?;
        let result = result.ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(result.result)?;
        // post-commit cache publication is claimable only under both current fences
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        // public staging holds no sender or recipient locks
        if let Some(observed) = result.observations
            && let Some(work) = &mut wsf.notifications
        {
            let staged = self.drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                work.push.deliveries().stage(
                    &observed.phases, &observed.vessels, &observed.cancelled, &admitted,
                ),
            ).await?;
            staged.map_err(|_| LiveSchedulerError::Database)?;
            // legacy transition markers advance only with the bounded handoff
            if self.settle_write_fence(session, ownership, shutdown, run)? {
                let legacy = observed.legacy.ok_or(LiveSchedulerError::NotificationDeferred)
                    .and_then(|candidates| work.ingress.commit_legacy(candidates, &admitted));
                match legacy {
                    Ok(()) => work.transitions = observed.transitions,
                    Err(LiveSchedulerError::NotificationDeferred) => {
                        // fixed diagnostics omit rule and destination identities
                        if self.config.alerts {
                            eprintln!("ferry scheduler job=push-queue-submit outcome=short-batch-deferred");
                        }
                    },
                    Err(error) => return Err(error),
                }
            } else {
                return Err(LiveSchedulerError::Ownership);
            }
        }
        admitted.store(false, Ordering::Release);
        Ok(())
    }

    /// Run daily route-vessel inference through the shared WSF operation lease.
    async fn run_wsf_daily(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        // the provider's flush state remains private to the current shared-lease work
        let wsf = wsf.lock().await;
        self.run_wsf_daily_inner(&wsf, session, ownership, shutdown, run)
            .await
    }

    /// Monitor owner and token state while the actor owns provider, cache, and SQL work.
    async fn run_wsf_daily_inner(
        &self,
        wsf: &WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // daily provider and physical assignment work requires both current fences
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let result = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                wsf.actor.apply_live_daily(
                    wsf.short_transport.clone(),
                    wsf.short_access_code.clone(),
                    Arc::clone(&admitted),
                ),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        require_online_wsf_result(result.ok_or(LiveSchedulerError::Runtime)?)?;
        // inferred cache and model writes remain unknown until both fences reobserve them
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        Ok(())
    }

    /// Clear only actor-owned schedule publications under the dedicated operation lease.
    async fn run_clear_wsf_schedules(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        let actor = Arc::clone(&wsf.lock().await.actor);
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // no schedule publication is withdrawn without both current fences
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            return Err(LiveSchedulerError::Ownership);
        }
        let result = self
            .drive_leased_effect(
                session,
                ownership,
                shutdown,
                run,
                &admitted,
                actor.clear_live_schedules(Arc::clone(&admitted)),
            )
            .await?;
        admitted.store(false, Ordering::Release);
        require_online_wsf_result(result.ok_or(LiveSchedulerError::Runtime)?)?;
        // the cache purge remains unknown until owner and token are current again
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        Ok(())
    }

    /// Refresh every current directed schedule through provider and physical crossing owners.
    async fn run_wsf_schedules(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        // the provider's flush state remains private to the current shared-lease work
        let mut wsf = wsf.lock().await;
        self.run_wsf_schedules_inner(&mut wsf, session, ownership, shutdown, run)
            .await
    }

    /// Fence pair discovery, provider settlement, SQL/cache application and final receipt.
    async fn run_wsf_schedules_inner(
        &self,
        wsf: &mut WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        // pair discovery belongs to the current actor generation and operation token
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let pairs = wsf
            .actor
            .live_schedule_pairs()
            .await
            .ok_or(LiveSchedulerError::Runtime)?;
        let date = pacific_calendar()?.start_date;
        // no WSF request starts after pair discovery without a renewed fence
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let batch = wsf
            .provider
            .fetch_schedules(&date, pairs, Arc::clone(&admitted))
            .await
            .map_err(classify_wsf_refresh)?;
        let flush = batch.flush();
        // settled provider documents cannot enter SQL/cache application after revocation
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let schedules = wsf
            .actor
            .apply_live_schedules(batch)
            .await
            .ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(schedules)?;
        wsf.provider.commit_schedule_flush(flush);
        admitted.store(false, Ordering::Release);
        // publication success is claimable only after owner and shared lease reobservation
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        Ok(())
    }

    /// Run vessel then route metadata under one shared WSF lease and physical owner generation.
    async fn run_wsf_metadata(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        // the provider's flush state remains private to the current shared-lease work
        let mut wsf = wsf.lock().await;
        self.run_wsf_metadata_inner(&mut wsf, session, ownership, shutdown, run)
            .await
    }

    /// Keep provider custody outside the cache actor while fencing every handoff and mutation.
    async fn run_wsf_metadata_inner(
        &self,
        wsf: &mut WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let camera_batch = wsf
            .provider
            .fetch_cameras(Arc::clone(&admitted))
            .await
            .map_err(|result| report_wsf_stage("camera fetch", classify_wsf_refresh(result)))?;
        // camera identities must publish before the dependent terminal generation
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let cameras = wsf
            .actor
            .apply_live_cameras(camera_batch)
            .await
            .ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(cameras).map_err(|error| report_wsf_stage("camera", error))?;
        // reobserve both owners before starting the independent vessel source
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        let vessel_batch = wsf
            .provider
            .fetch_vessels(Arc::clone(&admitted))
            .await
            .map_err(|result| report_wsf_stage("vessel fetch", classify_wsf_refresh(result)))?;
        let vessel_flush = vessel_batch.flush();
        // no fetched generation crosses the actor boundary without a renewed owner and lease
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let vessel = wsf
            .actor
            .apply_live_vessels(vessel_batch)
            .await
            .ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(vessel).map_err(|error| report_wsf_stage("vessel", error))?;
        // provider-side suppression advances only after the actor accepted the generation
        wsf.provider.commit_vessel_flush(vessel_flush);
        // an unobservable post-apply owner makes the actor mutation outcome unknown
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        let service_date = pacific_calendar()?.start_date;
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let route_batch = wsf
            .provider
            .fetch_routes(&service_date, Arc::clone(&admitted), || {
                pacific_calendar()
                    .map(|calendar| calendar.start_date)
                    .map_err(|_| ())
            })
            .await
            .map_err(|result| report_wsf_stage("route fetch", classify_wsf_refresh(result)))?;
        // route application is a separate fenced effect after every request has drained
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let routes = wsf
            .actor
            .apply_live_routes(route_batch)
            .await
            .ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(routes).map_err(|error| report_wsf_stage("route", error))?;
        // the route mutation may be claimed only after physical and token reobservation
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let terminal_batch = wsf
            .provider
            .fetch_terminals(Arc::clone(&admitted))
            .await
            .map_err(|result| report_wsf_stage("terminal fetch", classify_wsf_refresh(result)))?;
        self.apply_wsf_terminal_generation(wsf, session, ownership, shutdown, run, admitted, terminal_batch)
            .await
            .map_err(|error| report_wsf_stage("terminal", error))
    }

    /// Run only the public vessel-status refresh behind the shared WSF physical lease.
    async fn run_wsf_vessels(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        // the provider's flush state remains private to the current shared-lease work
        let wsf = wsf.lock().await;
        self.run_wsf_vessels_inner(&wsf, session, ownership, shutdown, run)
            .await
    }

    /// Keep the status-only provider and cache mutation inside one definitive fence generation.
    async fn run_wsf_vessels_inner(
        &self,
        wsf: &WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let result = wsf
            .actor
            .apply_live_vessel_status(
                wsf.short_transport.clone(),
                wsf.short_access_code.clone(),
                Arc::clone(&admitted),
            )
            .await
            .ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(result)?;
        admitted.store(false, Ordering::Release);
        // publish request success only after physical and lease ownership are reobserved
        if !self.settle_write_fence(session, ownership, shutdown, run)? {
            wsf.actor.mark_live_wsf_lost();
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        Ok(())
    }

    /// Run only the public forced terminal/bulletin refresh behind the shared WSF lease.
    async fn run_wsf_bulletins(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let wsf = self.wsf.as_ref().ok_or(LiveSchedulerError::Verification)?;
        // the provider's flush state remains private to the current shared-lease work
        let mut wsf = wsf.lock().await;
        self.run_wsf_bulletins_inner(&mut wsf, session, ownership, shutdown, run)
            .await
    }

    /// Force one verbose terminal generation and publish freshness only after final reobservation.
    async fn run_wsf_bulletins_inner(
        &self,
        wsf: &mut WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
    ) -> Result<(), LiveSchedulerError> {
        let admitted = self
            .admissions
            .admit()
            .ok_or(LiveSchedulerError::Ownership)?;
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let terminal_batch = wsf
            .provider
            .fetch_terminals_forced(Arc::clone(&admitted))
            .await
            .map_err(classify_wsf_refresh)?;
        self.apply_wsf_terminal_generation(wsf, session, ownership, shutdown, run, admitted, terminal_batch)
            .await
    }

    /// Apply either terminal entry point through one reserved and settled handoff.
    #[expect(clippy::too_many_arguments, reason = "physical and logical fences remain explicit")]
    async fn apply_wsf_terminal_generation(
        &self,
        wsf: &mut WsfRuntime,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        run: &mut AdminOperationRun,
        admitted: Arc<AtomicBool>,
        batch: wsf_live::WsfLiveTerminalBatch,
    ) -> Result<(), LiveSchedulerError> {
        let flush = batch.flush();
        // unchanged generations cannot produce candidates or consume slots
        let reservation = wsf.notifications.as_ref().filter(|_| batch.has_generation())
            .map(|work| work.ingress.reserve()).transpose()?;
        let startup = reservation.as_ref().and_then(|_| {
            wsf.notifications.as_ref().map(|work| work.startup_time_seconds)
        });
        // no terminal cache or bulletin SQL mutation begins without both authorities
        if !self.effect_fence(session, ownership, shutdown, run)? {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            return Err(LiveSchedulerError::Ownership);
        }
        let applied = self.drive_leased_effect(
            session,
            ownership,
            shutdown,
            run,
            &admitted,
            wsf.actor.apply_live_terminals(batch, startup, Arc::clone(&admitted)),
        ).await?.ok_or(LiveSchedulerError::Runtime)?;
        require_online_wsf_result(applied.result)?;
        // failed settlement drops the inert batch and both tentative cursor promotions
        if !self.settle_write_fence(session, ownership, shutdown, run)?
            || self.config.notification_fixture.as_ref().is_some_and(|fixture| {
                fixture.reject_terminal_settlement.swap(false, Ordering::AcqRel)
            })
        {
            admitted.store(false, Ordering::Release);
            wsf.actor.mark_live_wsf_lost();
            self.evidence.unknown_write_operations.fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        // transfer and admit source-ordered work only under definitive refresh custody
        if let (Some(slot), Some(work)) = (reservation, &mut wsf.notifications) {
            work.ingress.commit_bulletins(
                slot, applied.notifications, work.startup_time_seconds, &admitted, SystemTime::now,
            )?;
        }
        // an ambiguous actor acknowledgement forces provider re-observation under admission dedupe
        if let Some(commit) = applied.commit {
            // failed actor handoff cannot promote the provider's suppression cursor
            if !wsf.actor.commit_live_terminals(commit).await {
                return Err(LiveSchedulerError::Runtime);
            }
            wsf.provider.commit_terminal_flush(flush);
        }
        admitted.store(false, Ordering::Release);
        wsf.bulletins.publish_now();
        Ok(())
    }

    /// Run one unforced short-refresh callback without creating administrator lease rows.
    async fn run_automatic_environment(
        &self,
        operation: AdminOperationName,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<(), LiveSchedulerError> {
        let result = match operation {
            AdminOperationName::TideForecastRefresh => {
                self.run_tide(session, ownership, shutdown, None).await
            }
            AdminOperationName::WeatherForecastRefresh => {
                self.run_weather(session, ownership, shutdown, None).await
            }
            _ => Err(LiveSchedulerError::Verification),
        };
        let count = if result.is_ok() {
            &self.evidence.completed_operations
        } else {
            &self.evidence.failed_operations
        };
        count.fetch_add(1, Ordering::Relaxed);
        result
    }

    /// Apply both fences for an owner command and only the physical fence for an automatic hook.
    fn environment_fence(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        operation: &mut Option<&mut AdminOperationRun>,
        after_write: bool,
    ) -> Result<bool, LiveSchedulerError> {
        match operation {
            Some(run) if after_write => self.settle_write_fence(session, ownership, shutdown, run),
            Some(run) => self.effect_fence(session, ownership, shutdown, run),
            None if *shutdown.borrow() => Ok(false),
            None => self.observe_owner(session, ownership),
        }
    }

    /// Run the source-equivalent tide state machine with provider and write fences.
    async fn run_tide(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        mut run: Option<&mut AdminOperationRun>,
    ) -> Result<(), LiveSchedulerError> {
        let mut state = self.tide_state.lock().await;
        let calendar = pacific_calendar()?;
        let mut effects = TideEffects::new(
            calendar,
            self.terminals
                .iter()
                .map(|entry| entry.id.clone())
                .collect(),
        );
        let started = start_tide_forecast_refresh(
            &mut state,
            TideForecastRefreshOptions {
                force: run.is_some(),
                ..TideForecastRefreshOptions::default()
            },
            &mut effects,
        );
        let TideForecastRefreshStart::Running(mut job) = started else {
            return match started {
                TideForecastRefreshStart::Skipped(_) | TideForecastRefreshStart::Completed(_) => {
                    Ok(())
                }
                TideForecastRefreshStart::Joined(_) | TideForecastRefreshStart::Running(_) => {
                    Err(LiveSchedulerError::Verification)
                }
            };
        };
        let requests = std::mem::take(&mut effects.requests);
        if !self.environment_fence(session, ownership, shutdown, &mut run, false)? {
            // retire every handed provider token without creating a write successor
            for request in requests {
                let _ = job.complete_station(request.token, Err(()), &mut state, &mut effects);
            }
            return Err(LiveSchedulerError::Ownership);
        }
        let client = &self.noaa;
        let application = &self.config.noaa_application;
        let provider_results = join_all(requests.into_iter().map(|request| async move {
            let built = build_noaa_tide_request(NoaaTideRequestInput {
                application,
                end_date: &request.range.end_date,
                start_date: &request.range.start_date,
                station_id: &request.station,
                timeout_ms: Some(PROVIDER_TIMEOUT_MS),
            });
            let result = match built {
                Ok(request_input) => noaa_tide_https::fetch_with_offset_guess(
                    client,
                    &request.station,
                    request_input,
                    request.offset_guess,
                )
                .await
                .map_err(|_| ()),
                Err(_) => Err(()),
            };
            (request.token, result)
        }))
        .await;
        let provider_current =
            self.environment_fence(session, ownership, shutdown, &mut run, false)?;
        let mut completed = false;
        // settled provider callbacks may mutate only pure state after authority loss
        for (token, result) in provider_results {
            let outcome = if provider_current { result } else { Err(()) };
            completed |= matches!(
                job.complete_station(token, outcome, &mut state, &mut effects),
                TideForecastRefreshProgress::Completed { .. }
            );
        }
        let writes = std::mem::take(&mut effects.writes);
        if writes.is_empty() {
            return if completed && provider_current {
                Ok(())
            } else {
                Err(LiveSchedulerError::Ownership)
            };
        }
        if !provider_current
            || !self.environment_fence(session, ownership, shutdown, &mut run, false)?
        {
            // no SQL is started after loss, but every pure callback token is retired
            for write in writes {
                let _ = job.complete_write(write.token, Err(()), &mut state, &mut effects);
            }
            return Err(LiveSchedulerError::Ownership);
        }
        let store = &self.tide_store;
        let write_results = join_all(writes.into_iter().map(|write| async move {
            let result = store
                .upsert(&write.terminal, &write.rows, write.policy)
                .await
                .map(|_| ())
                .map_err(|_| ());
            (write.token, result)
        }))
        .await;
        let still_current = self.environment_fence(session, ownership, shutdown, &mut run, true);
        // every already-started write is drained before its callback custody is released
        for (token, result) in write_results {
            completed |= matches!(
                job.complete_write(token, result, &mut state, &mut effects),
                TideForecastRefreshProgress::Completed { .. }
            );
        }
        // uncertain post-write lease observation cannot claim the write outcome
        let still_current = match still_current {
            Ok(still_current) => still_current,
            Err(error) => {
                self.evidence
                    .unknown_write_operations
                    .fetch_add(1, Ordering::Relaxed);
                return Err(error);
            }
        };
        if !still_current {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        completed
            .then_some(())
            .ok_or(LiveSchedulerError::Verification)
    }

    /// Run the source-equivalent weather state machine with provider and write fences.
    async fn run_weather(
        &self,
        session: PhysicalOwnerSession,
        ownership: &RefCell<SchedulerOwnership>,
        shutdown: &watch::Receiver<bool>,
        mut run: Option<&mut AdminOperationRun>,
    ) -> Result<(), LiveSchedulerError> {
        let mut state = self.weather_state.lock().await;
        let calendar = pacific_calendar()?;
        let mut effects = WeatherEffects::new(calendar, self.terminals.clone());
        let started = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions {
                force: run.is_some(),
                ..WeatherForecastRefreshOptions::default()
            },
            &mut effects,
        );
        let WeatherForecastRefreshStart::Running(mut job) = started else {
            return match started {
                WeatherForecastRefreshStart::Skipped(_)
                | WeatherForecastRefreshStart::Completed(_) => Ok(()),
                WeatherForecastRefreshStart::Joined { .. }
                | WeatherForecastRefreshStart::Running(_) => Err(LiveSchedulerError::Verification),
            };
        };
        let requests = std::mem::take(&mut effects.requests);
        if !self.environment_fence(session, ownership, shutdown, &mut run, false)? {
            // retire every handed provider token without creating a write successor
            for request in requests {
                let _ = job.complete_fetch(request.token, Err(()), &mut state, &mut effects);
            }
            return Err(LiveSchedulerError::Ownership);
        }
        let client = &self.open_meteo;
        let provider_results = join_all(requests.into_iter().map(|request| async move {
            let built = build_open_meteo_request(
                OpenMeteoEndpoint::Forecast,
                OpenMeteoRequestInput {
                    end_date: &request.range.end_date,
                    latitude: request.terminal.latitude,
                    longitude: request.terminal.longitude,
                    start_date: &request.range.start_date,
                    timeout_ms: Some(PROVIDER_TIMEOUT_MS),
                },
            );
            let result =
                open_meteo_https::fetch_with_offset_guess(client, built, request.offset_guess)
                    .await
                    .map_err(|_| ());
            (request.token, result)
        }))
        .await;
        let provider_current =
            self.environment_fence(session, ownership, shutdown, &mut run, false)?;
        let mut completed = false;
        // settled provider callbacks may mutate only pure state after authority loss
        for (token, result) in provider_results {
            let outcome = if provider_current { result } else { Err(()) };
            completed |= matches!(
                job.complete_fetch(token, outcome, &mut state, &mut effects),
                WeatherForecastRefreshProgress::Completed(_)
            );
        }
        let writes = std::mem::take(&mut effects.writes);
        if writes.is_empty() {
            return if completed && provider_current {
                Ok(())
            } else {
                Err(LiveSchedulerError::Ownership)
            };
        }
        if !provider_current
            || !self.environment_fence(session, ownership, shutdown, &mut run, false)?
        {
            // no SQL is started after loss, but every pure callback token is retired
            for write in writes {
                let _ = job.complete_write(write.token, Err(()), &mut state, &mut effects);
            }
            return Err(LiveSchedulerError::Ownership);
        }
        let store = &self.weather_store;
        let write_results = join_all(writes.into_iter().map(|write| async move {
            let result = store
                .upsert(&write.terminal, &write.rows, write.policy)
                .await
                .map(|_| ())
                .map_err(|_| ());
            (write.token, result)
        }))
        .await;
        let still_current = self.environment_fence(session, ownership, shutdown, &mut run, true);
        // every already-started write is drained before its callback custody is released
        for (token, result) in write_results {
            completed |= matches!(
                job.complete_write(token, result, &mut state, &mut effects),
                WeatherForecastRefreshProgress::Completed(_)
            );
        }
        // uncertain post-write lease observation cannot claim the write outcome
        let still_current = match still_current {
            Ok(still_current) => still_current,
            Err(error) => {
                self.evidence
                    .unknown_write_operations
                    .fetch_add(1, Ordering::Relaxed);
                return Err(error);
            }
        };
        if !still_current {
            self.evidence
                .unknown_write_operations
                .fetch_add(1, Ordering::Relaxed);
            return Err(LiveSchedulerError::Ownership);
        }
        completed
            .then_some(())
            .ok_or(LiveSchedulerError::Verification)
    }
}

#[derive(Clone)]
struct PacificCalendar {
    end_date: String,
    fetched_at: f64,
    offset_guess: OpenMeteoPacificOffsetGuess,
    start_date: String,
}

struct TideRequest {
    offset_guess: OpenMeteoPacificOffsetGuess,
    range: TideForecastDateRange,
    station: String,
    token: TideForecastStationToken,
}

struct TideWrite {
    policy: TideForecastUpsertPolicy,
    rows: Vec<TideForecastWrite>,
    terminal: String,
    token: TideForecastWriteToken,
}

struct TideEffects {
    calendar: PacificCalendar,
    requests: Vec<TideRequest>,
    terminals: Vec<String>,
    writes: Vec<TideWrite>,
}

impl TideEffects {
    /// Retain immutable live-clock and terminal inputs for one source generation.
    fn new(calendar: PacificCalendar, terminals: Vec<String>) -> Self {
        Self {
            calendar,
            requests: Vec::new(),
            terminals,
            writes: Vec::new(),
        }
    }
}

impl TideForecastRefreshEffects for TideEffects {
    type Error = ();

    /// Reuse the one Pacific instant sampled before starting this generation.
    fn now_epoch_seconds(&mut self) -> f64 {
        self.calendar.fetched_at
    }

    /// Return the exact inclusive sixteen-day production request range.
    fn forecast_date_range(&mut self, _: f64, days: u8) -> TideForecastDateRange {
        debug_assert_eq!(i64::from(days), FORECAST_DAYS);
        TideForecastDateRange {
            end_date: self.calendar.end_date.clone(),
            start_date: self.calendar.start_date.clone(),
        }
    }

    /// Preserve bundled WSF cache enumeration order for NOAA grouping.
    fn terminal_ids(&mut self) -> Vec<String> {
        self.terminals.clone()
    }

    /// Retain a typed provider request until the owner and lease fence is renewed.
    fn start_station_fetch(
        &mut self,
        station_id: &str,
        date_range: &TideForecastDateRange,
        token: TideForecastStationToken,
    ) {
        self.requests.push(TideRequest {
            offset_guess: self.calendar.offset_guess,
            range: date_range.clone(),
            station: station_id.to_owned(),
            token,
        });
    }

    /// Retain a typed store write until the owner and lease fence is renewed.
    fn start_terminal_write(
        &mut self,
        terminal_id: &str,
        rows: Vec<TideForecastWrite>,
        policy: TideForecastUpsertPolicy,
        token: TideForecastWriteToken,
    ) {
        self.writes.push(TideWrite {
            policy,
            rows,
            terminal: terminal_id.to_owned(),
            token,
        });
    }

    /// Keep provider success telemetry inside the fixed scheduler evidence boundary.
    fn report_station_success(&mut self, _: &str, _: &[String], _: usize) {}

    /// Keep provider failure details out of scheduler diagnostics.
    fn report_station_failure(&mut self, _: &str, _: &[String], _: TideForecastFailureReason) {}
}

struct WeatherRequest {
    offset_guess: OpenMeteoPacificOffsetGuess,
    range: WeatherForecastDateRange,
    terminal: WeatherForecastTerminal,
    token: WeatherForecastFetchToken,
}

struct WeatherWrite {
    policy: WeatherForecastUpsertPolicy,
    rows: Vec<WeatherForecastWrite>,
    terminal: String,
    token: WeatherForecastWriteToken,
}

struct WeatherEffects {
    calendar: PacificCalendar,
    requests: Vec<WeatherRequest>,
    terminals: Vec<WeatherForecastTerminal>,
    writes: Vec<WeatherWrite>,
}

impl WeatherEffects {
    /// Retain immutable live-clock and terminal inputs for one source generation.
    fn new(calendar: PacificCalendar, terminals: Vec<WeatherForecastTerminal>) -> Self {
        Self {
            calendar,
            requests: Vec::new(),
            terminals,
            writes: Vec::new(),
        }
    }
}

impl WeatherForecastRefreshEffects for WeatherEffects {
    type Error = ();

    /// Reuse the one Pacific instant sampled before starting this generation.
    fn now_epoch_seconds(&mut self) -> f64 {
        self.calendar.fetched_at
    }

    /// Return the exact inclusive sixteen-day production request range.
    fn forecast_date_range(&mut self, _: f64, days: u8) -> WeatherForecastDateRange {
        debug_assert_eq!(i64::from(days), FORECAST_DAYS);
        WeatherForecastDateRange {
            end_date: self.calendar.end_date.clone(),
            start_date: self.calendar.start_date.clone(),
        }
    }

    /// Preserve bundled WSF cache enumeration order and canonical coordinates.
    fn terminals(&mut self) -> Vec<WeatherForecastTerminal> {
        self.terminals.clone()
    }

    /// Retain a typed provider request until the owner and lease fence is renewed.
    fn start_terminal_fetch(
        &mut self,
        terminal: &WeatherForecastTerminal,
        date_range: &WeatherForecastDateRange,
        token: WeatherForecastFetchToken,
    ) {
        self.requests.push(WeatherRequest {
            offset_guess: self.calendar.offset_guess,
            range: date_range.clone(),
            terminal: terminal.clone(),
            token,
        });
    }

    /// Retain a typed store write until the owner and lease fence is renewed.
    fn start_terminal_write(
        &mut self,
        terminal_id: &str,
        rows: Vec<WeatherForecastWrite>,
        policy: WeatherForecastUpsertPolicy,
        token: WeatherForecastWriteToken,
    ) {
        self.writes.push(WeatherWrite {
            policy,
            rows,
            terminal: terminal_id.to_owned(),
            token,
        });
    }

    /// Keep provider success telemetry inside the fixed scheduler evidence boundary.
    fn report_terminal_success(&mut self, _: &str, _: usize) {}

    /// Keep provider failure details out of scheduler diagnostics.
    fn report_terminal_failure(&mut self, _: &str, _: WeatherForecastFailureReason) {}
}

/// Decode the checked-in WSF source that every process hydrates before scheduler selection.
fn bundled_terminals() -> Result<Vec<WeatherForecastTerminal>, LiveSchedulerError> {
    let records = WsfSeedInput::bundled().map_err(|_| LiveSchedulerError::Configuration)?;
    let mut terminals = Vec::new();
    // reject absent or null coordinates instead of silently omitting a production terminal
    for record in records.terminal_records() {
        let WsfTerminalCoordinatePresence::Value(latitude) = record.data.record.latitude else {
            return Err(LiveSchedulerError::Configuration);
        };
        let WsfTerminalCoordinatePresence::Value(longitude) = record.data.record.longitude else {
            return Err(LiveSchedulerError::Configuration);
        };
        if !latitude.is_finite() || !longitude.is_finite() {
            return Err(LiveSchedulerError::Configuration);
        }
        terminals.push(WeatherForecastTerminal {
            id: record.id,
            latitude,
            longitude,
        });
    }
    (!terminals.is_empty())
        .then_some(terminals)
        .ok_or(LiveSchedulerError::Configuration)
}

/// Sample one system instant and project its exact reviewed Pacific service dates.
fn pacific_calendar() -> Result<PacificCalendar, LiveSchedulerError> {
    let now_ms = system_now_millis()?;
    if !(pacific_projection::REVIEWED_START_MILLIS..pacific_projection::REVIEWED_END_MILLIS)
        .contains(&now_ms)
    {
        return Err(LiveSchedulerError::Configuration);
    }
    let utc_seconds = now_ms.div_euclid(1_000);
    let offset = pacific_projection::offset_at_utc(utc_seconds);
    let local_day = utc_seconds
        .checked_add(i64::from(offset))
        .ok_or(LiveSchedulerError::Configuration)?
        .div_euclid(86_400);
    let end_day = local_day
        .checked_add(FORECAST_DAYS - 1)
        .ok_or(LiveSchedulerError::Configuration)?;
    Ok(PacificCalendar {
        end_date: format_civil_day(end_day),
        fetched_at: now_ms as f64 / 1_000.0,
        offset_guess: if offset == -7 * 3_600 {
            OpenMeteoPacificOffsetGuess::Daylight
        } else {
            OpenMeteoPacificOffsetGuess::Standard
        },
        start_date: format_civil_day(local_day),
    })
}

/// Format one Unix day as the strict provider ISO date used by both Node sources.
fn format_civil_day(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Convert Unix epoch days to one proleptic Gregorian calendar date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Return the live wall clock in JavaScript-compatible signed milliseconds.
fn system_now_millis() -> Result<i64, LiveSchedulerError> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| LiveSchedulerError::Configuration)?;
    i64::try_from(duration.as_millis()).map_err(|_| LiveSchedulerError::Configuration)
}

/// Project one fixed duration onto the next strict wall-clock multiple.
fn duration_to_next_wall(cadence: Duration) -> Result<Duration, LiveSchedulerError> {
    let cadence_ms =
        i64::try_from(cadence.as_millis()).map_err(|_| LiveSchedulerError::Configuration)?;
    if cadence_ms <= 0 {
        return Err(LiveSchedulerError::Configuration);
    }
    let remainder = system_now_millis()?.rem_euclid(cadence_ms);
    let delay = if remainder == 0 {
        cadence_ms
    } else {
        cadence_ms - remainder
    };
    Ok(Duration::from_millis(
        u64::try_from(delay).map_err(|_| LiveSchedulerError::Configuration)?,
    ))
}

/// Project an offset within one cadence onto its next strict UTC wall boundary.
fn duration_to_next_wall_offset(
    cadence: Duration,
    offset_ms: i64,
) -> Result<Duration, LiveSchedulerError> {
    let cadence_ms =
        i64::try_from(cadence.as_millis()).map_err(|_| LiveSchedulerError::Configuration)?;
    // an offset outside the cadence cannot identify one unique callback boundary
    if cadence_ms <= 0 || !(0..cadence_ms).contains(&offset_ms) {
        return Err(LiveSchedulerError::Configuration);
    }
    let shifted = system_now_millis()?
        .checked_sub(offset_ms)
        .ok_or(LiveSchedulerError::Configuration)?;
    let remainder = shifted.rem_euclid(cadence_ms);
    let delay = if remainder == 0 {
        cadence_ms
    } else {
        cadence_ms - remainder
    };
    Ok(Duration::from_millis(
        u64::try_from(delay).map_err(|_| LiveSchedulerError::Configuration)?,
    ))
}

/// Resolve the next strict Pacific local time through the reviewed DST projection.
fn duration_to_next_pacific_time(
    seconds_after_midnight: i64,
) -> Result<Duration, LiveSchedulerError> {
    // the source schedule admits only one ordinary local time within a civil day
    if !(0..86_400).contains(&seconds_after_midnight) {
        return Err(LiveSchedulerError::Configuration);
    }
    let now_ms = system_now_millis()?;
    let now_seconds = now_ms.div_euclid(1_000);
    let offset = pacific_projection::offset_at_utc(now_seconds);
    let local_day = now_seconds
        .checked_add(i64::from(offset))
        .ok_or(LiveSchedulerError::Configuration)?
        .div_euclid(86_400);
    // today or tomorrow always contains the requested ordinary midnight-adjacent time
    for day in [local_day, local_day + 1] {
        let local_seconds = day
            .checked_mul(86_400)
            .and_then(|value| value.checked_add(seconds_after_midnight))
            .ok_or(LiveSchedulerError::Configuration)?;
        let first_utc = local_seconds
            .checked_sub(i64::from(offset))
            .ok_or(LiveSchedulerError::Configuration)?;
        let candidate_seconds = local_seconds
            .checked_sub(i64::from(pacific_projection::offset_at_utc(first_utc)))
            .ok_or(LiveSchedulerError::Configuration)?;
        let candidate_ms = candidate_seconds
            .checked_mul(1_000)
            .ok_or(LiveSchedulerError::Configuration)?;
        // strict comparison avoids immediately replaying a boundary already dispatched
        if candidate_ms > now_ms {
            return Ok(Duration::from_millis(
                u64::try_from(candidate_ms - now_ms)
                    .map_err(|_| LiveSchedulerError::Configuration)?,
            ));
        }
    }
    Err(LiveSchedulerError::Configuration)
}

/// Map a provider-side revocation separately from source or projection failure.
fn classify_wsf_refresh(result: wsf_live::WsfLiveRefreshResult) -> LiveSchedulerError {
    match result {
        wsf_live::WsfLiveRefreshResult::Revoked => LiveSchedulerError::Ownership,
        wsf_live::WsfLiveRefreshResult::Failed | wsf_live::WsfLiveRefreshResult::Applied { .. } => {
            LiveSchedulerError::Provider
        }
    }
}

/// Report only the fixed stage name and sanitized error kind.
fn report_wsf_stage(stage: &'static str, error: LiveSchedulerError) -> LiveSchedulerError {
    eprintln!("WSF metadata stage={stage} outcome={error:?}");
    error
}

/// Require an online applied cache generation before marking its shared lease successful.
fn require_online_wsf_result(
    result: wsf_live::WsfLiveRefreshResult,
) -> Result<(), LiveSchedulerError> {
    match result {
        wsf_live::WsfLiveRefreshResult::Applied { offline: false, .. } => Ok(()),
        wsf_live::WsfLiveRefreshResult::Revoked => Err(LiveSchedulerError::Ownership),
        wsf_live::WsfLiveRefreshResult::Applied { offline: true, .. }
        | wsf_live::WsfLiveRefreshResult::Failed => Err(LiveSchedulerError::Provider),
    }
}

/// Mint one cryptographically random opaque operation token without formatting secrets.
fn lease_token() -> Result<LeaseToken, LiveSchedulerError> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| LiveSchedulerError::Runtime)?;
    Ok(LeaseToken(bytes))
}

/// Wait one bounded interval and report shutdown or sender loss without macro support.
async fn wait_or_shutdown(receiver: &mut watch::Receiver<bool>, duration: Duration) -> bool {
    match timeout(duration, receiver.changed()).await {
        Err(_) => false,
        Ok(Ok(())) => *receiver.borrow(),
        Ok(Err(_)) => true,
    }
}

/// Cancel a render in custody without draining long private transport work.
async fn cancellable_mail_render<T>(
    admitted: &AtomicBool,
    mut cancelled: watch::Receiver<bool>,
    idle_poll: Duration,
    mut current_owner: impl FnMut() -> Result<bool, LiveSchedulerError>,
    render: impl std::future::Future<Output = T>,
) -> Result<T, LiveSchedulerError> {
    let mut work = Box::pin(render);
    // poll physical ownership even while the renderer has no socket activity
    let result = loop {
        // an already revoked slot must not poll a successor
        if *cancelled.borrow() || !admitted.load(Ordering::Acquire) {
            break Err(LiveSchedulerError::Ownership);
        }
        let heartbeat = Box::pin(wait_or_shutdown(&mut cancelled, idle_poll));
        // prioritize the explicit stop over additional render progress
        match select(heartbeat, work).await {
            Either::Left((stopped, pending)) => {
                work = pending;
                // dropping work also closes its private transport
                if stopped {
                    break Err(LiveSchedulerError::Ownership);
                }
                match current_owner() {
                    Ok(true) => {}
                    Ok(false) => break Err(LiveSchedulerError::Ownership),
                    Err(error) => break Err(error),
                }
            }
            Either::Right((output, _)) => {
                // a submitted commit is reconciled from durable state on retry
                return admitted
                    .load(Ordering::Acquire)
                    .then_some(output)
                    .ok_or(LiveSchedulerError::Ownership);
            }
        }
    };
    admitted.store(false, Ordering::Release);
    result
}

impl From<noaa_tide_https::NoaaTideHttpError> for LiveSchedulerError {
    /// Collapse provider construction diagnostics before they cross the scheduler boundary.
    fn from(_: noaa_tide_https::NoaaTideHttpError) -> Self {
        Self::Provider
    }
}

impl From<open_meteo_https::OpenMeteoHttpError> for LiveSchedulerError {
    /// Collapse provider construction diagnostics before they cross the scheduler boundary.
    fn from(_: open_meteo_https::OpenMeteoHttpError) -> Self {
        Self::Provider
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RenderLeaseProbe<'a>(&'a Cell<bool>);

    impl Drop for RenderLeaseProbe<'_> {
        /// Record cancellation of an in-flight render resource.
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    /// Stop and observed ownership loss cancel rather than drain a held render.
    #[test]
    fn held_mail_render_is_dropped_on_stop_or_owner_loss() {
        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        executor.block_on(async {
            // exercise an explicit scheduler stop and loss on heartbeat
            for stop in [true, false] {
                let admissions = EffectAdmissions::new();
                let admitted = admissions.admit().unwrap();
                let closed = Cell::new(false);
                let owns_lock = Cell::new(true);
                let (started, entered) = oneshot::channel();
                let operation = cancellable_mail_render(
                    &admitted,
                    admissions.render_cancelled.subscribe(),
                    // explicit stop must not wait for the next heartbeat
                    if stop {
                        Duration::from_secs(60)
                    } else {
                        Duration::from_millis(1)
                    },
                    || {
                        // observe the lost physical owner before granting more work
                        if !owns_lock.get() {
                            admissions.stop();
                        }
                        Ok(owns_lock.get())
                    },
                    async {
                        let _child = RenderLeaseProbe(&closed);
                        started.send(()).unwrap();
                        std::future::pending::<()>().await;
                    },
                );
                let request_stop = async {
                    entered.await.unwrap();
                    owns_lock.set(false);
                    // an explicit scheduler shutdown signals immediate cancellation
                    if stop {
                        admissions.stop();
                    }
                };
                let (outcome, ()) = timeout(
                    Duration::from_secs(1),
                    futures_util::future::join(operation, request_stop),
                )
                .await
                .unwrap();
                assert_eq!(outcome, Err(LiveSchedulerError::Ownership));
                assert!(closed.get());
                assert!(!admitted.load(Ordering::Acquire));
                assert!(admissions.admit().is_none());
            }
        });
    }

    /// Lock the exact canary gate and reject every partial or Node-active variant.
    #[test]
    fn production_gate_is_exact_and_roster_is_bounded() {
        let config = LiveSchedulerConfig::production(
            Some(LANE),
            Some(QUARANTINE_ACK),
            Some(NODE_DISABLED),
            None,
        )
        .expect("exact canary gate");
        assert_eq!(config.covered_jobs(), COVERED_JOBS);
        for candidate in [
            (None, Some(QUARANTINE_ACK), Some(NODE_DISABLED)),
            (Some(LANE), None, Some(NODE_DISABLED)),
            (Some(LANE), Some(QUARANTINE_ACK), Some("true")),
            (Some("full"), Some(QUARANTINE_ACK), Some(NODE_DISABLED)),
        ] {
            assert!(matches!(
                LiveSchedulerConfig::production(candidate.0, candidate.1, candidate.2, None),
                Err(LiveSchedulerError::ActivationGate)
            ));
        }
    }

    /// Lock the development allowlist and prove both WSF paths suppress notifications.
    #[test]
    fn development_roster_is_non_notifying_and_excludes_paid_and_cleanup_work() {
        let config = LiveSchedulerConfig::development();
        let mut allowed: Vec<_> = AdminOperationName::ALL
            .into_iter()
            .filter(|&operation| config.permits_operation(operation))
            .map(AdminOperationName::as_str)
            .collect();
        // scheduled capacity forecasts run inside the short WSF actor rather than an admin operation
        allowed.push("forecast-estimate-refresh");
        allowed.sort_unstable();
        let mut expected = DEVELOPMENT_JOBS.to_vec();
        expected.sort_unstable();
        assert_eq!(allowed, expected);
        assert_eq!(
            wsf_operation_plan(config.wsf_startup(), OperationWork::Standard),
            Some(WsfOperationPlan::Composite {
                send_notifications: false
            }),
        );
        assert_eq!(
            wsf_operation_plan(config.wsf_short(), OperationWork::Standard),
            Some(WsfOperationPlan::Short {
                send_notifications: false
            }),
        );
    }

    /// Keep the provider service-date formatter stable across epoch and leap boundaries.
    #[test]
    fn civil_date_projection_is_exact() {
        assert_eq!(format_civil_day(0), "1970-01-01");
        assert_eq!(format_civil_day(19_782), "2024-02-29");
        assert_eq!(format_civil_day(20_421), "2025-11-29");
    }
}
