//! Execute exact public forecasts against bounded PostgreSQL and Nager owners.

use super::{
    forecast_compute_fixture, forecast_holiday_https,
    postgres::{Pool, ReadinessDatabase},
    terminal_actor, terminal_dock_sql, wsf_bulletin_sql, wsf_https, wsf_schedule_sql,
    wsf_short_sql,
};
use ferry_application::jobs::{
    forecast_capacity_reporting::CapacityReportingGate,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_sample_weight::ForecastWeightTerminalLocation,
    forecast_local_calendar::{ForecastLocalCalendarAuthority, ForecastServerLocalZone},
    forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    forecast_postgres_environment_rows::{
        ForecastPostgresTideRow, ForecastPostgresWeatherRow, ForecastPostgresWeatherRuleRow,
    },
    forecast_postgres_exact_admission::{
        ExactPostgresForecastControls, ExactPostgresForecastResult, ExactPostgresForecastWork,
        execute_exact_postgres_forecast_work,
    },
    forecast_postgres_optional_rows::{
        ForecastPostgresCalibrationRow, ForecastPostgresCountRow, ForecastPostgresDemandRow,
        ForecastPostgresRangeRow,
    },
    forecast_postgres_query::{
        ForecastPostgresBind, ForecastPostgresQuery, ForecastPostgresQueryKind,
    },
    forecast_postgres_read_adapter::{
        ForecastPostgresCompletion, ForecastPostgresDriverError, ForecastPostgresQueryRows,
        ForecastPostgresReadTransport, ForecastPostgresWaiting,
    },
    forecast_schedule_read_prepare::{ForecastTerminalCache, OptionalForecastReadDiagnostic},
    forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
    forecast_source_profile::ForecastSourceRefreshYield,
    forecast_worker_postgres_reads::{ForecastPostgresWorkerError, ForecastPostgresWorkerPorts},
};
use ferry_application::{
    api::{
        ordinary_api_dispatch::{OrdinaryRuntimeEnvironment, resolve_ordinary_api},
        wsf_ordinary_dispatch::{
            WsfDatedScheduleRoute, WsfOrdinaryDispatch, WsfOrdinaryDispatchInput, WsfOrdinaryRoute,
            dispatch_wsf_ordinary,
        },
    },
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
    },
};
use rustls::RootCertStore;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    task::JoinSet,
    time::{Instant, sleep, timeout},
};
use tokio_postgres::{Row, types::ToSql};

const QUERY_LIMIT: Duration = Duration::from_secs(4);
const FORECAST_CONNECTIONS: usize = 8;

/// Collapse physical database failures without retaining query text or row values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Admission,
    Driver,
    Projection,
    Timeout,
}

pub(super) type WorkerError =
    ForecastPostgresWorkerError<DatabaseError, ForecastPacificCalendarError, DatabaseError>;
pub(super) type WorkerResult = ExactPostgresForecastResult<WorkerError>;

/// Retain production controls and the bounded effect owners shared by public forecast calls.
pub(super) struct Runtime {
    admitted: Arc<AtomicBool>,
    capacity_gate: CapacityReportingGate,
    demand_mode: ForecastScheduleDemandShockMode,
    holidays: forecast_holiday_https::Transport,
    pool: Arc<Pool>,
    retired: AtomicBool,
}

impl Runtime {
    /// Resolve source configuration once and retain no ambient environment reads in workers.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
        demand_mode: Option<&str>,
        capacity_gate: Option<&str>,
    ) -> io::Result<Arc<Self>> {
        let holidays = forecast_holiday_https::Transport::production(roots)?;
        Ok(Self::with_transport(
            database,
            holidays,
            resolve_demand_mode(demand_mode),
            resolve_capacity_gate(capacity_gate),
        ))
    }

    /// Bind already-authorized transport and controls to one initially passive generation.
    pub(super) fn with_transport(
        database: &ReadinessDatabase,
        holidays: forecast_holiday_https::Transport,
        demand_mode: ForecastScheduleDemandShockMode,
        capacity_gate: CapacityReportingGate,
    ) -> Arc<Self> {
        Arc::new(Self {
            admitted: Arc::new(AtomicBool::new(false)),
            capacity_gate,
            demand_mode,
            holidays,
            pool: Arc::new(database.pool(FORECAST_CONNECTIONS)),
            retired: AtomicBool::new(false),
        })
    }

    /// Open physical reads only after the scheduler has completed owner quarantine.
    pub(super) fn activate_admission(&self) -> bool {
        // a retired generation can never be reopened by a late owner transition
        if self.retired.load(Ordering::Acquire) {
            return false;
        }
        self.admitted.store(true, Ordering::Release);
        // serialize a concurrent terminal stop after the optimistic activation store
        if self.retired.load(Ordering::Acquire) {
            self.admitted.store(false, Ordering::Release);
            return false;
        }
        true
    }

    /// Report whether a newly selected public cache hit may launch physical reads.
    pub(super) fn is_admitted(&self) -> bool {
        self.admitted.load(Ordering::Acquire)
    }

    /// Share the owner-revoked gate with one directed foreground provider operation.
    pub(super) fn admission_fence(&self) -> Option<Arc<AtomicBool>> {
        self.is_admitted().then(|| Arc::clone(&self.admitted))
    }

    /// Execute one move-only exact worker and return its unchanged completion identity.
    pub(super) async fn run(
        &self,
        work: ExactPostgresForecastWork,
        terminals: Vec<(String, ForecastWeightTerminalLocation)>,
    ) -> WorkerResult {
        self.run_at(work, terminals, now_milliseconds()).await
    }

    /// Apply the same worker to a receipt-bound clock for deterministic comparisons.
    pub(super) async fn run_at(
        &self,
        work: ExactPostgresForecastWork,
        terminals: Vec<(String, ForecastWeightTerminalLocation)>,
        now_milliseconds: f64,
    ) -> WorkerResult {
        let mut route_database = ForecastDatabase::new(Arc::clone(&self.pool), &self.admitted);
        let mut environment_database =
            ForecastDatabase::new(Arc::clone(&self.pool), &self.admitted);
        let mut holidays = self.holidays.clone();
        let mut pacific = ForecastPacificCalendar::new();
        let mut pow2 = Pow2;
        let mut terminals = TerminalLocations(terminals);
        execute_exact_postgres_forecast_work(
            work,
            ExactPostgresForecastControls {
                mode: self.demand_mode,
                gate: self.capacity_gate,
                now_milliseconds,
            },
            ForecastPostgresWorkerPorts {
                local_calendar: ForecastLocalCalendarAuthority::new(
                    ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
                ),
                yield_port: Yield,
                pacific_calendar: &mut pacific,
                pow2: &mut pow2,
                terminal_cache: &mut terminals,
                database: &mut route_database,
                holidays: &mut holidays,
                environment_database: &mut environment_database,
                diagnostic: |_: OptionalForecastReadDiagnostic| {},
            },
        )
        .await
    }

    /// Reject successor work before scheduler drain or physical-owner loss.
    pub(super) fn stop_admission(&self) {
        self.retired.store(true, Ordering::Release);
        self.admitted.store(false, Ordering::Release);
    }

    /// Close every idle PostgreSQL session after admitted workers have settled or failed.
    pub(super) async fn close(&self) {
        self.stop_admission();
        self.pool.close().await;
    }
}

/// Prove the active worker against marked PostgreSQL and a pinned loopback holiday source.
pub(super) async fn verify_disposable(
    database: &ReadinessDatabase,
    holidays: forecast_holiday_https::Transport,
    wsf: wsf_https::Transport,
) -> io::Result<()> {
    database.verify_fixture().await?;
    let runtime = Runtime::with_transport(
        database,
        holidays,
        ForecastScheduleDemandShockMode::Off,
        CapacityReportingGate::On,
    );
    if !runtime.activate_admission() {
        return Err(io::Error::other("forecast fixture admission failed"));
    }
    let mut fixture = forecast_compute_fixture::PhysicalPostgresFixture::new()?;
    let work = fixture.take_work()?;
    let result = runtime
        .run(
            work,
            vec![
                (
                    "5".to_owned(),
                    ForecastWeightTerminalLocation {
                        latitude: 47.6,
                        longitude: -122.5,
                    },
                ),
                (
                    "14".to_owned(),
                    ForecastWeightTerminalLocation {
                        latitude: 47.9,
                        longitude: -122.3,
                    },
                ),
            ],
        )
        .await;
    fixture.finish(result)?;
    let actor = Arc::new(
        terminal_actor::TerminalActor::start(
            terminal_dock_sql::Database::new(database),
            wsf_bulletin_sql::Database::new(database),
            wsf_schedule_sql::Database::new(database),
            wsf_short_sql::Database::new(database),
            None,
            false,
        )
        .await?,
    );
    if !actor.install_forecast(Arc::clone(&runtime), wsf, "fixture-key".to_owned()) {
        actor.close().await?;
        runtime.close().await;
        return Err(io::Error::other("active schedule fixture install failed"));
    }
    let active_result = verify_active_schedule(&actor).await;
    actor.close().await?;
    runtime.close().await;
    active_result
}

/// Exercise an exact future GET miss while proving the actor accepts unrelated reads.
async fn verify_active_schedule(actor: &terminal_actor::TerminalActor) -> io::Result<()> {
    let now_seconds = now_milliseconds() / 1_000.0;
    let date = ForecastPacificCalendar::project_service_date(now_seconds + 86_400.0)
        .map_err(|_| io::Error::other("active schedule fixture date failed"))?
        .ok_or_else(|| io::Error::other("active schedule fixture date failed"))?;
    let first = actor.history(dated_route(&date)?);
    let responsiveness = async {
        timeout(
            Duration::from_millis(150),
            actor.native_crossing_durations("1"),
        )
        .await
        .ok()
        .flatten()
        .ok_or_else(|| io::Error::other("active schedule actor blocked"))
    };
    let (first, responsive) = futures_util::future::join(first, responsiveness).await;
    responsive?;
    let first = first.ok_or_else(|| io::Error::other("active schedule first read failed"))?;
    if !matches!(first.metadata.status, 200 | 503) {
        return Err(io::Error::other("active schedule first status failed"));
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let response = actor
            .history(dated_route(&date)?)
            .await
            .ok_or_else(|| io::Error::other("active schedule reread failed"))?;
        let body = response.representation();
        // the seeded fresh capacity report must combine with PostgreSQL history
        if response.metadata.status == 200
            && body
                .windows(b"\"source\":\"blended\"".len())
                .any(|value| value == b"\"source\":\"blended\"")
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "active schedule forecast did not publish: status={} body={}",
                response.metadata.status,
                String::from_utf8_lossy(&body)
            )));
        }
        sleep(Duration::from_millis(50)).await;
    }
}

/// Resolve the exact canonical dated GET route through the ordinary ingress table.
fn dated_route(date: &str) -> io::Result<WsfDatedScheduleRoute> {
    let target = format!("/api/schedule/1/10/{date}");
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method: "GET",
        target: &target,
        authority: Some("ferry.fyi"),
        hostname: None,
    });
    let resolution = resolve_ordinary_api(&ingress, OrdinaryRuntimeEnvironment::Development);
    match dispatch_wsf_ordinary(&resolution, WsfOrdinaryDispatchInput::default()) {
        WsfOrdinaryDispatch::Route(WsfOrdinaryRoute::DatedSchedule(route)) => Ok(route),
        _ => Err(io::Error::other("active schedule route dispatch failed")),
    }
}

/// Resolve the production demand candidate with Node's production shadow fallback.
fn resolve_demand_mode(value: Option<&str>) -> ForecastScheduleDemandShockMode {
    match value {
        Some("off") => ForecastScheduleDemandShockMode::Off,
        Some("on") => ForecastScheduleDemandShockMode::On,
        Some("shadow") | None => ForecastScheduleDemandShockMode::Shadow,
        Some(_) => {
            eprintln!("FORECAST_DEMAND_SHOCK_MODE is invalid; using shadow");
            ForecastScheduleDemandShockMode::Shadow
        }
    }
}

/// Resolve the capacity-report classifier with Node's enabled fallback.
fn resolve_capacity_gate(value: Option<&str>) -> CapacityReportingGate {
    match value {
        Some("off") => CapacityReportingGate::Off,
        Some("on") | None => CapacityReportingGate::On,
        Some(_) => {
            eprintln!("FORECAST_CAPACITY_REPORTING_GATE is invalid; using on");
            CapacityReportingGate::On
        }
    }
}

/// Sample one worker clock without narrowing epoch milliseconds to an integer.
fn now_milliseconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(f64::NAN, |duration| duration.as_secs_f64() * 1_000.0)
}

struct Yield;

impl ForecastSourceRefreshYield for Yield {
    /// Preserve the source's route and slot event-loop yield points.
    async fn yield_refresh(&mut self) {
        tokio::task::yield_now().await;
    }
}

struct Pow2;

impl ForecastDemandShockPow2Port for Pow2 {
    /// Use the host's binary exponent primitive selected by the typed algorithm.
    fn pow2(&mut self, exponent: f64) -> f64 {
        exponent.exp2()
    }
}

struct TerminalLocations(Vec<(String, ForecastWeightTerminalLocation)>);

impl ForecastTerminalCache for TerminalLocations {
    type Terminal = ForecastWeightTerminalLocation;

    /// Return the first exact terminal ID from one actor-coherent coordinate snapshot.
    fn get_by_index(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
        self.0
            .iter()
            .find_map(|(id, location)| (id == terminal_id).then_some(*location))
    }
}

type QueryResult = Result<ForecastPostgresQueryRows, ForecastPostgresDriverError<DatabaseError>>;

struct CompletedQuery {
    id: u64,
    kind: ForecastPostgresQueryKind,
    result: QueryResult,
}

/// Name one independently running physical query without exposing its task handle.
pub(super) struct PendingQuery(u64);

struct ForecastDatabase<'a> {
    admitted: &'a AtomicBool,
    completed: BTreeMap<u64, CompletedQuery>,
    next_id: u64,
    pool: Arc<Pool>,
    retained: BTreeSet<u64>,
    running: JoinSet<CompletedQuery>,
}

impl<'a> ForecastDatabase<'a> {
    /// Bind a dispatcher to one shared bounded pool and scheduler admission flag.
    fn new(pool: Arc<Pool>, admitted: &'a AtomicBool) -> Self {
        Self {
            admitted,
            completed: BTreeMap::new(),
            next_id: 0,
            pool,
            retained: BTreeSet::new(),
            running: JoinSet::new(),
        }
    }

    /// Return a buffered completion only when it belongs to the current wait group.
    fn take_waiting(
        &mut self,
        waiting: &[ForecastPostgresWaiting<'_, PendingQuery>],
    ) -> Option<ForecastPostgresCompletion<DatabaseError>> {
        let id = waiting.iter().find_map(|entry| {
            self.completed
                .contains_key(&entry.handle.0)
                .then_some(entry.handle.0)
        })?;
        let completed = self.completed.remove(&id)?;
        Some(ForecastPostgresCompletion {
            kind: completed.kind,
            result: completed.result,
        })
    }
}

impl ForecastPostgresReadTransport for ForecastDatabase<'_> {
    type Pending = PendingQuery;
    type Error = DatabaseError;

    /// Start one bounded query on an independent pool lease.
    fn start_forecast_query(&mut self, query: ForecastPostgresQuery) -> Self::Pending {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let pool = Arc::clone(&self.pool);
        let admitted = self.admitted.load(Ordering::Acquire);
        self.running.spawn(async move {
            let kind = query.kind;
            let result = if admitted {
                execute_query(&pool, query).await
            } else {
                Err(ForecastPostgresDriverError {
                    source: DatabaseError::Admission,
                    parent_sqlstate: None,
                })
            };
            CompletedQuery { id, kind, result }
        });
        PendingQuery(id)
    }

    /// Deliver the first current-group completion and buffer unrelated retained siblings.
    async fn observe_forecast_turn<'a>(
        &'a mut self,
        waiting: &'a [ForecastPostgresWaiting<'a, Self::Pending>],
    ) -> Vec<ForecastPostgresCompletion<Self::Error>> {
        // an already-settled sibling wins before another task observation
        if let Some(completed) = self.take_waiting(waiting) {
            return vec![completed];
        }
        loop {
            let Some(joined) = self.running.join_next().await else {
                return Vec::new();
            };
            let completed = match joined {
                Ok(completed) => completed,
                Err(_) => {
                    let Some(first) = waiting.first() else {
                        return Vec::new();
                    };
                    return vec![ForecastPostgresCompletion {
                        kind: first.kind,
                        result: Err(ForecastPostgresDriverError {
                            source: DatabaseError::Driver,
                            parent_sqlstate: None,
                        }),
                    }];
                }
            };
            // a retained sibling remains buffered for its original listener
            if waiting.iter().any(|entry| entry.handle.0 == completed.id) {
                return vec![ForecastPostgresCompletion {
                    kind: completed.kind,
                    result: completed.result,
                }];
            }
            self.completed.insert(completed.id, completed);
        }
    }

    /// Retain an undelivered listener until its original dispatcher is dropped.
    fn retain_forecast_query(&mut self, _kind: ForecastPostgresQueryKind, pending: Self::Pending) {
        self.retained.insert(pending.0);
    }
}

/// Execute one static typed query and decode only the row shape named by its plan.
async fn execute_query(pool: &Pool, query: ForecastPostgresQuery) -> QueryResult {
    let Some(lease) = pool.checkout().await else {
        return driver(DatabaseError::Driver, None);
    };
    let parameters = query
        .binds
        .iter()
        .map(|bind| match bind {
            ForecastPostgresBind::Int4(value) => value as &(dyn ToSql + Sync),
            ForecastPostgresBind::Int4Array(value) => value as &(dyn ToSql + Sync),
            ForecastPostgresBind::Text(value) => value as &(dyn ToSql + Sync),
        })
        .collect::<Vec<_>>();
    let rows = match timeout(QUERY_LIMIT, lease.client().query(query.sql, &parameters)).await {
        Ok(Ok(rows)) => rows,
        Ok(Err(error)) => {
            let code = error.code().map(|state| state.code().to_owned());
            return driver(DatabaseError::Driver, code);
        }
        Err(_) => return driver(DatabaseError::Timeout, None),
    };
    let decoded = decode_rows(query.kind, rows).map_err(|source| ForecastPostgresDriverError {
        source,
        parent_sqlstate: None,
    });
    // only a completely received and decoded response returns its physical session
    if decoded.is_ok() {
        pool.release(lease);
    }
    decoded
}

/// Construct one driver result without revealing SQL or endpoint diagnostics.
fn driver(source: DatabaseError, parent_sqlstate: Option<String>) -> QueryResult {
    Err(ForecastPostgresDriverError {
        source,
        parent_sqlstate,
    })
}

/// Decode the exact selected result shape from named PostgreSQL columns.
fn decode_rows(
    kind: ForecastPostgresQueryKind,
    rows: Vec<Row>,
) -> Result<ForecastPostgresQueryRows, DatabaseError> {
    match kind {
        ForecastPostgresQueryKind::HistoricalCrossings => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresCrossingRow {
                    id: field(&row, "id")?,
                    arrival_id: field(&row, "arrivalId")?,
                    departure_delta: field(&row, "departureDelta")?,
                    departure_id: field(&row, "departureId")?,
                    departure_time: field(&row, "departureTime")?,
                    drive_up_capacity: field(&row, "driveUpCapacity")?,
                    capacity_report_updated_at: field(&row, "capacityReportUpdatedAt")?,
                    capacity_reporting_started_at: field(&row, "capacityReportingStartedAt")?,
                    has_drive_up: field(&row, "hasDriveUp")?,
                    has_reservations: field(&row, "hasReservations")?,
                    is_cancelled: field(&row, "isCancelled")?,
                    reservable_capacity: field(&row, "reservableCapacity")?,
                    total_capacity: field(&row, "totalCapacity")?,
                    vessel_id: field(&row, "vesselId")?,
                    vessel_name: field(&row, "vesselName")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::Crossings),
        ForecastPostgresQueryKind::HistoryCount => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresCountRow {
                    count: field(&row, "count")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::Count),
        ForecastPostgresQueryKind::HistoryMinimum => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresRangeRow {
                    value: field(&row, "min")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::Range),
        ForecastPostgresQueryKind::HistoryMaximum => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresRangeRow {
                    value: field(&row, "max")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::Range),
        ForecastPostgresQueryKind::DemandEvents => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresDemandRow {
                    ends_at: field(&row, "endsAt")?,
                    event_type: field(&row, "eventType")?,
                    pressure: field(&row, "pressure")?,
                    starts_at: field(&row, "startsAt")?,
                    title: field(&row, "title")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::DemandEvents),
        ForecastPostgresQueryKind::Calibrations => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresCalibrationRow {
                    daypart: field(&row, "daypart")?,
                    full_bias: field(&row, "fullBias")?,
                    year: field(&row, "year")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::Calibrations),
        ForecastPostgresQueryKind::WeatherForecasts => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresWeatherRow {
                    cloud_cover_percent: field(&row, "cloudCoverPercent")?,
                    forecast_for: field(&row, "forecastFor")?,
                    precipitation_mm: field(&row, "precipitationMm")?,
                    temperature_c: field(&row, "temperatureC")?,
                    wind_gust_kmh: field(&row, "windGustKmh")?,
                    wind_speed_kmh: field(&row, "windSpeedKmh")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::WeatherForecasts),
        ForecastPostgresQueryKind::WeatherRules => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresWeatherRuleRow {
                    adjustment_spaces: field(&row, "adjustmentSpaces")?,
                    capacity_type: field(&row, "capacityType")?,
                    is_enabled: field(&row, "isEnabled")?,
                    max_adjustment_spaces: field(&row, "maxAdjustmentSpaces")?,
                    sample_size: field(&row, "sampleSize")?,
                    weather_bucket: field(&row, "weatherBucket")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::WeatherRules),
        ForecastPostgresQueryKind::TideForecasts => rows
            .into_iter()
            .map(|row| {
                Ok(ForecastPostgresTideRow {
                    forecast_for: field(&row, "forecastFor")?,
                    station_id: field(&row, "stationId")?,
                    water_level_m: field(&row, "waterLevelM")?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map(ForecastPostgresQueryRows::TideForecasts),
    }
}

/// Read one named typed column without retaining the driver's decoding error.
fn field<'a, T>(row: &'a Row, name: &'static str) -> Result<T, DatabaseError>
where
    T: tokio_postgres::types::FromSql<'a>,
{
    row.try_get(name).map_err(|_| DatabaseError::Projection)
}
