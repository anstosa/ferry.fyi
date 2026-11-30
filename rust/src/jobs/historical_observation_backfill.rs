//! source-only tide and weather historical backfill orchestration

use std::{collections::HashMap, future::Future};

use super::{
    forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
    forecast_local_calendar::{
        ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
    },
    forecast_public_iso_syntax::public_iso_unix_day,
    forecast_public_readiness::{ForecastPublicReadinessError, resolve_public_pacific_wall_millis},
    noaa_tide_provider::{NOAA_TIDE_PROVIDER, NoaaTideRecord},
    open_meteo_weather::{OPEN_METEO_PROVIDER, OpenMeteoWeatherRecord},
    tide_forecast_refresh::{group_tide_forecast_targets, tide_forecast_targets},
    wsf_seed::{WsfSeedEffects, WsfSeedError, WsfSeedState, hydrate_wsf_seed, initialize_wsf_seed},
    wsf_terminal_model_cache::WsfTerminalModelCacheRead,
    wsf_terminal_refresh::WsfTerminalCoordinatePresence,
};

const DAY_MILLIS: i64 = 86_400_000;
const HOUR_MILLIS: i64 = 3_600_000;
const PACIFIC_STANDARD_OFFSET_MILLIS: i64 = -8 * HOUR_MILLIS;
pub const DEFAULT_TIDE_BACKFILL_CHUNK_DAYS: u32 = 365;
pub const DEFAULT_WEATHER_BACKFILL_CHUNK_DAYS: u32 = 14;

/// Preserve the exact tide observation conflict and replacement fields.
pub const TIDE_OBSERVATION_UPSERT_POLICY: HistoricalObservationUpsertPolicy =
    HistoricalObservationUpsertPolicy {
        conflict_fields: &["terminalId", "observedAt", "provider"],
        update_on_duplicate: &["datum", "stationId", "timezone", "waterLevelM", "updatedAt"],
    };

/// Preserve the exact weather observation conflict and replacement fields.
pub const WEATHER_OBSERVATION_UPSERT_POLICY: HistoricalObservationUpsertPolicy =
    HistoricalObservationUpsertPolicy {
        conflict_fields: &["terminalId", "observedAt", "provider"],
        update_on_duplicate: &[
            "cloudCoverPercent",
            "latitude",
            "longitude",
            "precipitationMm",
            "temperatureC",
            "timezone",
            "windGustKmh",
            "windSpeedKmh",
            "updatedAt",
        ],
    };

/// Describe one held bulk-upsert policy without selecting a database driver.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoricalObservationUpsertPolicy {
    pub conflict_fields: &'static [&'static str],
    pub update_on_duplicate: &'static [&'static str],
}

/// Identify the exact range read that failed before any provider work starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalBackfillRangeRead {
    OldestCrossing,
    NewestCrossing,
}

/// Reject unsupported dates and chunk values instead of entering a nonadvancing loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HistoricalBackfillCalendarError {
    Arithmetic,
    CalendarEvidence(ForecastCalendarEvidenceError),
    InvalidChunkDays(f64),
    InvalidDate,
    Readiness(ForecastPublicReadinessError),
}

impl From<ForecastCalendarEvidenceError> for HistoricalBackfillCalendarError {
    /// Retain the reviewed Pacific projection failure.
    fn from(error: ForecastCalendarEvidenceError) -> Self {
        Self::CalendarEvidence(error)
    }
}

impl From<ForecastPublicReadinessError> for HistoricalBackfillCalendarError {
    /// Retain the reviewed Pacific wall-clock resolution failure.
    fn from(error: ForecastPublicReadinessError) -> Self {
        Self::Readiness(error)
    }
}

/// Keep held-effect, calendar, and terminal-directory failures distinct.
#[derive(Debug, PartialEq)]
pub enum HistoricalBackfillError<E> {
    Calendar(HistoricalBackfillCalendarError),
    Effect {
        stage: HistoricalBackfillEffectStage,
        source: E,
    },
    InvalidWeatherTarget {
        terminal_id: String,
    },
}

impl<E> From<HistoricalBackfillCalendarError> for HistoricalBackfillError<E> {
    /// Lift one calendar refusal without changing its evidence.
    fn from(error: HistoricalBackfillCalendarError) -> Self {
        Self::Calendar(error)
    }
}

/// Name each ordered held-effect boundary used by the source pipelines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalBackfillEffectStage {
    CountTideCoverage,
    CountWeatherCoverage,
    FetchTides,
    FetchWeather,
    OldestCrossing,
    NewestCrossing,
    UpsertTides,
    UpsertWeather,
}

/// Carry one Pacific calendar chunk and its exact DST-aware coverage bounds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoricalBackfillDateChunk {
    pub end_date: String,
    pub end_exclusive_seconds: i64,
    pub expected_hours: u32,
    pub start_date: String,
    pub start_seconds: i64,
}

/// Own all date splitting and coverage math through reviewed Pacific evidence.
#[derive(Clone, Copy, Debug)]
pub struct HistoricalBackfillPacificCalendar {
    projection: ForecastLocalCalendarAuthority,
}

impl Default for HistoricalBackfillPacificCalendar {
    /// Select the reviewed America/Los_Angeles transition authority.
    fn default() -> Self {
        Self {
            projection: ForecastLocalCalendarAuthority::new(
                ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
            ),
        }
    }
}

impl HistoricalBackfillPacificCalendar {
    /// Split one source range into inclusive local-date chunks.
    pub fn date_chunks(
        &mut self,
        start_seconds: f64,
        end_seconds: f64,
        chunk_days: f64,
    ) -> Result<Vec<HistoricalBackfillDateChunk>, HistoricalBackfillCalendarError> {
        let chunk_days = validated_chunk_days(chunk_days)?;
        let start = self.local_date(start_seconds)?;
        let end = self.local_date(end_seconds)?;
        let mut cursor_day = public_iso_unix_day(start);
        let final_day = public_iso_unix_day(end);
        let mut chunks = Vec::new();
        // preserve the source's inclusive cursor loop in Pacific local dates
        while cursor_day <= final_day {
            let requested_end = cursor_day
                .checked_add(i64::from(chunk_days) - 1)
                .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
            let chunk_end_day = requested_end.min(final_day);
            let next_day = chunk_end_day
                .checked_add(1)
                .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
            // a positive integer chunk must move the cursor strictly forward
            if next_day <= cursor_day {
                return Err(HistoricalBackfillCalendarError::InvalidChunkDays(
                    f64::from(chunk_days),
                ));
            }
            let start_date = date_from_epoch_day(cursor_day)?;
            let end_date = date_from_epoch_day(chunk_end_day)?;
            let start_millis = pacific_midnight_millis(start_date)?;
            let end_exclusive_millis = pacific_midnight_millis(date_from_epoch_day(next_day)?)?;
            let duration = end_exclusive_millis
                .checked_sub(start_millis)
                .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
            // midnight bounds must retain a whole positive number of source hours
            if duration <= 0 || duration % HOUR_MILLIS != 0 {
                return Err(HistoricalBackfillCalendarError::InvalidDate);
            }
            let expected_hours = u32::try_from(duration / HOUR_MILLIS)
                .map_err(|_| HistoricalBackfillCalendarError::Arithmetic)?;
            chunks.push(HistoricalBackfillDateChunk {
                end_date: format_iso_date(end_date),
                end_exclusive_seconds: end_exclusive_millis / 1_000,
                expected_hours,
                start_date: format_iso_date(start_date),
                start_seconds: start_millis / 1_000,
            });
            cursor_day = next_day;
        }
        Ok(chunks)
    }

    /// Project one source epoch second to its reviewed Pacific civil date.
    fn local_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<ForecastLocalDate, HistoricalBackfillCalendarError> {
        self.projection
            .project_local_millis(epoch_seconds * 1_000.0)?
            .map(|calendar| calendar.date())
            .ok_or(HistoricalBackfillCalendarError::InvalidDate)
    }
}

/// Read the crossing range without granting the planner database access.
pub trait HistoricalBackfillRangePort {
    type Error;

    /// Return the source `Crossing.min("departureTime")` result.
    fn oldest_crossing_departure_seconds(&mut self) -> Result<Option<f64>, Self::Error>;

    /// Return the source `Crossing.max("departureTime")` result.
    fn newest_crossing_departure_seconds(&mut self) -> Result<Option<f64>, Self::Error>;
}

/// Describe one exact tide coverage count query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TideCoverageCountIntent<'a> {
    pub end_exclusive_seconds: i64,
    pub provider: &'static str,
    pub start_seconds: i64,
    pub terminal_id: &'a str,
}

/// Describe one exact NOAA historical request after coverage proves it necessary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TideBackfillFetchIntent<'a> {
    pub end_date: &'a str,
    pub start_date: &'a str,
    pub station_id: &'a str,
}

/// Hold one duplicate-free terminal write without selecting persistence.
#[derive(Debug)]
pub struct TideBackfillUpsertIntent<'a> {
    pub policy: HistoricalObservationUpsertPolicy,
    pub records: &'a [NoaaTideRecord],
    pub terminal_id: &'a str,
}

/// Expose only the count, provider, and upsert effects used by tide backfill.
pub trait TideHistoricalBackfillPort: HistoricalBackfillRangePort {
    /// Count distinct provider hours inside the exact half-open chunk.
    fn count_existing_tide_hours(
        &mut self,
        intent: TideCoverageCountIntent<'_>,
    ) -> Result<u64, Self::Error>;

    /// Fetch one station chunk through the already-owned NOAA DTO.
    fn fetch_tides(
        &mut self,
        intent: TideBackfillFetchIntent<'_>,
    ) -> Result<Vec<NoaaTideRecord>, Self::Error>;

    /// Apply one held bulk-upsert intent.
    fn upsert_tides(&mut self, intent: TideBackfillUpsertIntent<'_>) -> Result<(), Self::Error>;

    /// Observe source logging criteria without selecting a logger.
    fn observe_tide_trace(&mut self, trace: TideBackfillTrace);
}

/// Preserve one source report chunk in station-first order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TideBackfillReportChunk {
    pub end_date: String,
    pub start_date: String,
    pub station_id: String,
    pub terminal_ids: Vec<String>,
}

/// Preserve the exact public tide backfill report fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TideBackfillReport {
    pub chunks: Vec<TideBackfillReportChunk>,
    pub dry_run: bool,
    pub records_written: u64,
    pub skipped_chunks: u64,
}

/// Retain the two source tide log decisions as inert observations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TideBackfillTrace {
    Complete {
        end_date: String,
        fetched_hours: usize,
        start_date: String,
        station_id: String,
        terminal_ids: Vec<String>,
    },
    Skipped {
        end_date: String,
        start_date: String,
        station_id: String,
        terminal_ids: Vec<String>,
    },
}

/// Supply optional source controls without selecting argv or process ownership.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TideBackfillInput {
    pub chunk_days: Option<f64>,
    pub dry_run: bool,
}

/// Run the source tide backfill through held serial effects.
pub fn backfill_tide_observations<B, C, R, P>(
    terminals: &WsfTerminalModelCacheRead<B, C, R>,
    input: TideBackfillInput,
    port: &mut P,
) -> Result<TideBackfillReport, HistoricalBackfillError<P::Error>>
where
    P: TideHistoricalBackfillPort,
{
    let Some((start_seconds, end_seconds)) = crossing_range(port)? else {
        return Ok(TideBackfillReport {
            chunks: Vec::new(),
            dry_run: input.dry_run,
            records_written: 0,
            skipped_chunks: 0,
        });
    };
    let terminal_ids = terminals
        .ordered_handles()
        .into_iter()
        .map(|terminal| terminal.id().to_owned())
        .collect();
    let station_groups = group_tide_forecast_targets(tide_forecast_targets(terminal_ids));
    let mut calendar = HistoricalBackfillPacificCalendar::default();
    let date_chunks = calendar.date_chunks(
        start_seconds,
        end_seconds,
        input
            .chunk_days
            .unwrap_or(f64::from(DEFAULT_TIDE_BACKFILL_CHUNK_DAYS)),
    )?;
    let mut report = TideBackfillReport {
        chunks: Vec::new(),
        dry_run: input.dry_run,
        records_written: 0,
        skipped_chunks: 0,
    };
    // the source owns station groups before date chunks
    for group in station_groups {
        // every station replays the same local-date chunk order
        for chunk in &date_chunks {
            report.chunks.push(TideBackfillReportChunk {
                end_date: chunk.end_date.clone(),
                start_date: chunk.start_date.clone(),
                station_id: group.station_id.clone(),
                terminal_ids: group.terminal_ids.clone(),
            });
            // dry-run reports plans without count, provider, log, or write effects
            if input.dry_run {
                continue;
            }
            let mut missing_terminal_ids = Vec::new();
            // coverage checks remain serial in terminal order
            for terminal_id in &group.terminal_ids {
                let existing_hours = port
                    .count_existing_tide_hours(TideCoverageCountIntent {
                        end_exclusive_seconds: chunk.end_exclusive_seconds,
                        provider: NOAA_TIDE_PROVIDER,
                        start_seconds: chunk.start_seconds,
                        terminal_id,
                    })
                    .map_err(|source| HistoricalBackfillError::Effect {
                        stage: HistoricalBackfillEffectStage::CountTideCoverage,
                        source,
                    })?;
                // only incomplete terminal coverage causes a provider fetch and write
                if existing_hours < u64::from(chunk.expected_hours) {
                    missing_terminal_ids.push(terminal_id.clone());
                }
            }
            // a complete station chunk increments the exact skipped criterion
            if missing_terminal_ids.is_empty() {
                report.skipped_chunks += 1;
                port.observe_tide_trace(TideBackfillTrace::Skipped {
                    end_date: chunk.end_date.clone(),
                    start_date: chunk.start_date.clone(),
                    station_id: group.station_id.clone(),
                    terminal_ids: group.terminal_ids.clone(),
                });
                continue;
            }
            let fetched = port
                .fetch_tides(TideBackfillFetchIntent {
                    end_date: &chunk.end_date,
                    start_date: &chunk.start_date,
                    station_id: &group.station_id,
                })
                .map_err(|source| HistoricalBackfillError::Effect {
                    stage: HistoricalBackfillEffectStage::FetchTides,
                    source,
                })?;
            let fetched_hours = fetched.len();
            // each missing terminal receives the same station records in source order
            for terminal_id in &missing_terminal_ids {
                let unique = dedupe_tide_records(fetched.clone());
                // an empty provider response performs no bulk write
                if !unique.is_empty() {
                    port.upsert_tides(TideBackfillUpsertIntent {
                        policy: TIDE_OBSERVATION_UPSERT_POLICY,
                        records: &unique,
                        terminal_id,
                    })
                    .map_err(|source| HistoricalBackfillError::Effect {
                        stage: HistoricalBackfillEffectStage::UpsertTides,
                        source,
                    })?;
                }
                report.records_written = report
                    .records_written
                    .checked_add(unique.len() as u64)
                    .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
            }
            port.observe_tide_trace(TideBackfillTrace::Complete {
                end_date: chunk.end_date.clone(),
                fetched_hours,
                start_date: chunk.start_date.clone(),
                station_id: group.station_id.clone(),
                terminal_ids: missing_terminal_ids,
            });
        }
    }
    Ok(report)
}

/// Describe one exact weather coverage count query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherCoverageCountIntent<'a> {
    pub end_exclusive_seconds: i64,
    pub provider: &'static str,
    pub require_wind_gust: bool,
    pub start_seconds: i64,
    pub terminal_id: &'a str,
}

/// Describe one exact Open-Meteo archive request after coverage proves it necessary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherBackfillFetchIntent<'a> {
    pub end_date: &'a str,
    pub latitude: f64,
    pub longitude: f64,
    pub start_date: &'a str,
}

/// Hold one duplicate-free weather write without selecting persistence.
#[derive(Debug)]
pub struct WeatherBackfillUpsertIntent<'a> {
    pub policy: HistoricalObservationUpsertPolicy,
    pub records: &'a [OpenMeteoWeatherRecord],
    pub terminal_id: &'a str,
}

/// Expose only the count, provider, and upsert effects used by weather backfill.
pub trait WeatherHistoricalBackfillPort: HistoricalBackfillRangePort {
    /// Count distinct gust-bearing provider hours inside the exact half-open chunk.
    fn count_existing_weather_hours(
        &mut self,
        intent: WeatherCoverageCountIntent<'_>,
    ) -> Result<u64, Self::Error>;

    /// Fetch one terminal chunk through the already-owned Open-Meteo DTO.
    fn fetch_weather(
        &mut self,
        intent: WeatherBackfillFetchIntent<'_>,
    ) -> Result<Vec<OpenMeteoWeatherRecord>, Self::Error>;

    /// Apply one held bulk-upsert intent.
    fn upsert_weather(
        &mut self,
        intent: WeatherBackfillUpsertIntent<'_>,
    ) -> Result<(), Self::Error>;

    /// Observe source logging criteria without selecting a logger.
    fn observe_weather_trace(&mut self, trace: WeatherBackfillTrace);
}

/// Carry one terminal location read from the existing model-cache owner.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherBackfillTarget {
    pub latitude: f64,
    pub longitude: f64,
    pub terminal_id: String,
}

/// Preserve one source report chunk in terminal-first order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeatherBackfillReportChunk {
    pub end_date: String,
    pub estimated_call_cost: u32,
    pub start_date: String,
    pub terminal_id: String,
}

/// Preserve the exact public weather backfill report fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeatherBackfillReport {
    pub chunks: Vec<WeatherBackfillReportChunk>,
    pub dry_run: bool,
    pub records_written: u64,
    pub skipped_chunks: u64,
}

/// Retain the two source weather log decisions as inert observations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WeatherBackfillTrace {
    Complete {
        end_date: String,
        fetched_hours: usize,
        start_date: String,
        terminal_id: String,
    },
    Skipped {
        end_date: String,
        start_date: String,
        terminal_id: String,
    },
}

/// Supply optional source controls without selecting argv or process ownership.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherBackfillInput {
    pub chunk_days: Option<f64>,
    pub dry_run: bool,
}

/// Run the source weather backfill through held serial effects.
pub fn backfill_weather_observations<B, C, R, P>(
    terminals: &WsfTerminalModelCacheRead<B, C, R>,
    input: WeatherBackfillInput,
    port: &mut P,
) -> Result<WeatherBackfillReport, HistoricalBackfillError<P::Error>>
where
    P: WeatherHistoricalBackfillPort,
{
    let Some((start_seconds, end_seconds)) = crossing_range(port)? else {
        return Ok(WeatherBackfillReport {
            chunks: Vec::new(),
            dry_run: input.dry_run,
            records_written: 0,
            skipped_chunks: 0,
        });
    };
    let targets = weather_targets(terminals)?;
    let mut calendar = HistoricalBackfillPacificCalendar::default();
    let date_chunks = calendar.date_chunks(
        start_seconds,
        end_seconds,
        input
            .chunk_days
            .unwrap_or(f64::from(DEFAULT_WEATHER_BACKFILL_CHUNK_DAYS)),
    )?;
    let mut report = WeatherBackfillReport {
        chunks: Vec::new(),
        dry_run: input.dry_run,
        records_written: 0,
        skipped_chunks: 0,
    };
    // the source owns terminal targets before date chunks
    for target in targets {
        // every terminal replays the same local-date chunk order
        for chunk in &date_chunks {
            report.chunks.push(WeatherBackfillReportChunk {
                end_date: chunk.end_date.clone(),
                estimated_call_cost: estimate_open_meteo_call_cost(chunk),
                start_date: chunk.start_date.clone(),
                terminal_id: target.terminal_id.clone(),
            });
            // dry-run reports plans without count, provider, log, or write effects
            if input.dry_run {
                continue;
            }
            let existing_hours = port
                .count_existing_weather_hours(WeatherCoverageCountIntent {
                    end_exclusive_seconds: chunk.end_exclusive_seconds,
                    provider: OPEN_METEO_PROVIDER,
                    require_wind_gust: true,
                    start_seconds: chunk.start_seconds,
                    terminal_id: &target.terminal_id,
                })
                .map_err(|source| HistoricalBackfillError::Effect {
                    stage: HistoricalBackfillEffectStage::CountWeatherCoverage,
                    source,
                })?;
            // complete gust coverage is the source's only skip criterion
            if existing_hours >= u64::from(chunk.expected_hours) {
                report.skipped_chunks += 1;
                port.observe_weather_trace(WeatherBackfillTrace::Skipped {
                    end_date: chunk.end_date.clone(),
                    start_date: chunk.start_date.clone(),
                    terminal_id: target.terminal_id.clone(),
                });
                continue;
            }
            let fetched = port
                .fetch_weather(WeatherBackfillFetchIntent {
                    end_date: &chunk.end_date,
                    latitude: target.latitude,
                    longitude: target.longitude,
                    start_date: &chunk.start_date,
                })
                .map_err(|source| HistoricalBackfillError::Effect {
                    stage: HistoricalBackfillEffectStage::FetchWeather,
                    source,
                })?;
            let fetched_hours = fetched.len();
            let unique = dedupe_weather_records(fetched);
            // an empty provider response performs no bulk write
            if !unique.is_empty() {
                port.upsert_weather(WeatherBackfillUpsertIntent {
                    policy: WEATHER_OBSERVATION_UPSERT_POLICY,
                    records: &unique,
                    terminal_id: &target.terminal_id,
                })
                .map_err(|source| HistoricalBackfillError::Effect {
                    stage: HistoricalBackfillEffectStage::UpsertWeather,
                    source,
                })?;
            }
            report.records_written = report
                .records_written
                .checked_add(unique.len() as u64)
                .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
            port.observe_weather_trace(WeatherBackfillTrace::Complete {
                end_date: chunk.end_date.clone(),
                fetched_hours,
                start_date: chunk.start_date.clone(),
                terminal_id: target.terminal_id.clone(),
            });
        }
    }
    Ok(report)
}

/// Select the direct script's exact seed and database-close controls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalBackfillDirectScriptKind {
    Tides,
    Weather,
}

/// Name the source seed entrypoint without running it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalBackfillSeedIntent {
    HydrateWsfSeed,
    InitializeWsfSeed,
}

/// Name whether database close belongs to the script's finally path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalBackfillDatabaseCloseIntent {
    Finally,
    None,
}

/// Hold direct-script controls without process, filesystem, database, or network effects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HistoricalBackfillDirectScriptPlan {
    pub chunk_days: Option<f64>,
    pub close_database: HistoricalBackfillDatabaseCloseIntent,
    pub dry_run: bool,
    pub initialize_database: bool,
    pub kind: HistoricalBackfillDirectScriptKind,
    pub seed: HistoricalBackfillSeedIntent,
}

/// Parse the tide script controls and preserve its finally-close behavior.
pub fn plan_tide_backfill_script(
    argv: &[String],
) -> Result<HistoricalBackfillDirectScriptPlan, HistoricalBackfillCalendarError> {
    let dry_run = argv.iter().any(|argument| argument == "--dry-run");
    let chunk_days = argv
        .iter()
        .find_map(|argument| argument.strip_prefix("--chunk-days="))
        .map(parse_chunk_days_argument)
        .transpose()?;
    Ok(HistoricalBackfillDirectScriptPlan {
        chunk_days,
        close_database: HistoricalBackfillDatabaseCloseIntent::Finally,
        dry_run,
        initialize_database: true,
        kind: HistoricalBackfillDirectScriptKind::Tides,
        seed: HistoricalBackfillSeedIntent::HydrateWsfSeed,
    })
}

/// Parse the weather script controls and preserve its no-close behavior.
pub fn plan_weather_backfill_script(argv: &[String]) -> HistoricalBackfillDirectScriptPlan {
    HistoricalBackfillDirectScriptPlan {
        chunk_days: None,
        close_database: HistoricalBackfillDatabaseCloseIntent::None,
        dry_run: argv.iter().any(|argument| argument == "--dry-run"),
        initialize_database: true,
        kind: HistoricalBackfillDirectScriptKind::Weather,
        seed: HistoricalBackfillSeedIntent::InitializeWsfSeed,
    }
}

/// Read both source extrema before applying JavaScript truthiness.
fn crossing_range<P: HistoricalBackfillRangePort>(
    port: &mut P,
) -> Result<Option<(f64, f64)>, HistoricalBackfillError<P::Error>> {
    let oldest = port.oldest_crossing_departure_seconds().map_err(|source| {
        HistoricalBackfillError::Effect {
            stage: HistoricalBackfillEffectStage::OldestCrossing,
            source,
        }
    })?;
    let newest = port.newest_crossing_departure_seconds().map_err(|source| {
        HistoricalBackfillError::Effect {
            stage: HistoricalBackfillEffectStage::NewestCrossing,
            source,
        }
    })?;
    let (Some(oldest), Some(newest)) = (oldest, newest) else {
        return Ok(None);
    };
    // JavaScript treats zero and NaN as missing extrema
    if oldest == 0.0 || oldest.is_nan() || newest == 0.0 || newest.is_nan() {
        return Ok(None);
    }
    Ok(Some((oldest, newest)))
}

/// Collect weather targets from the actual cache's JavaScript own-key order.
fn weather_targets<B, C, R, E>(
    terminals: &WsfTerminalModelCacheRead<B, C, R>,
) -> Result<Vec<WeatherBackfillTarget>, HistoricalBackfillError<E>> {
    terminals
        .ordered_handles()
        .into_iter()
        .map(|terminal| {
            let terminal_id = terminal.id().to_owned();
            let publication = terminal.publication();
            let (
                WsfTerminalCoordinatePresence::Value(latitude),
                WsfTerminalCoordinatePresence::Value(longitude),
            ) = (publication.record.latitude, publication.record.longitude)
            else {
                return Err(HistoricalBackfillError::InvalidWeatherTarget { terminal_id });
            };
            // provider requests must not receive a coordinate URL cannot represent safely
            if !latitude.is_finite() || !longitude.is_finite() {
                return Err(HistoricalBackfillError::InvalidWeatherTarget { terminal_id });
            }
            Ok(WeatherBackfillTarget {
                latitude,
                longitude,
                terminal_id,
            })
        })
        .collect()
}

/// Retain first-key order while the final duplicate record wins.
fn dedupe_tide_records(records: Vec<NoaaTideRecord>) -> Vec<NoaaTideRecord> {
    let mut indexes = HashMap::new();
    let mut unique = Vec::new();
    // JavaScript Map.set replaces an existing value without moving its key
    for record in records {
        let key = (JavaScriptNumberKey::new(record.time), record.provider);
        // replace only the prior value for this exact interpolated source key
        if let Some(index) = indexes.get(&key).copied() {
            unique[index] = record;
        } else {
            indexes.insert(key, unique.len());
            unique.push(record);
        }
    }
    unique
}

/// Retain first-key order while the final duplicate weather record wins.
fn dedupe_weather_records(records: Vec<OpenMeteoWeatherRecord>) -> Vec<OpenMeteoWeatherRecord> {
    let mut indexes = HashMap::new();
    let mut unique = Vec::new();
    // JavaScript Map.set replaces an existing value without moving its key
    for record in records {
        let key = (JavaScriptNumberKey::new(record.time), record.provider);
        // replace only the prior value for this exact interpolated source key
        if let Some(index) = indexes.get(&key).copied() {
            unique[index] = record;
        } else {
            indexes.insert(key, unique.len());
            unique.push(record);
        }
    }
    unique
}

/// Match number interpolation equality for finite values, signed zero, and NaN.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum JavaScriptNumberKey {
    NaN,
    Number(u64),
    Zero,
}

impl JavaScriptNumberKey {
    /// Normalize the source number before using it in an interpolated Map key.
    fn new(value: f64) -> Self {
        // every JavaScript NaN stringifies to the same key
        if value.is_nan() {
            return Self::NaN;
        }
        // JavaScript string interpolation does not distinguish signed zero
        if value == 0.0 {
            return Self::Zero;
        }
        Self::Number(value.to_bits())
    }
}

/// Validate the chunk step before the source loop can fail to advance.
fn validated_chunk_days(value: f64) -> Result<u32, HistoricalBackfillCalendarError> {
    // only positive integral days preserve inclusive date chunks and strict progress
    if !value.is_finite() || value <= 0.0 || value.fract() != 0.0 || value > f64::from(u32::MAX) {
        return Err(HistoricalBackfillCalendarError::InvalidChunkDays(value));
    }
    Ok(value as u32)
}

/// Resolve one reviewed Pacific local midnight without consulting host timezone state.
fn pacific_midnight_millis(
    date: ForecastLocalDate,
) -> Result<i64, HistoricalBackfillCalendarError> {
    let wall_millis = public_iso_unix_day(date)
        .checked_mul(DAY_MILLIS)
        .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
    let resolved = resolve_public_pacific_wall_millis(wall_millis, PACIFIC_STANDARD_OFFSET_MILLIS)?
        .ok_or(HistoricalBackfillCalendarError::InvalidDate)?;
    // midnight must resolve back to the exact requested wall date
    if resolved
        .utc_millis
        .checked_add(resolved.pacific_offset_millis)
        != Some(wall_millis)
    {
        return Err(HistoricalBackfillCalendarError::InvalidDate);
    }
    Ok(resolved.utc_millis)
}

/// Convert one Unix day scalar back into a checked Gregorian date.
fn date_from_epoch_day(
    epoch_day: i64,
) -> Result<ForecastLocalDate, HistoricalBackfillCalendarError> {
    let shifted = epoch_day
        .checked_add(719_468)
        .ok_or(HistoricalBackfillCalendarError::Arithmetic)?;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_piece = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_piece + 2) / 5 + 1;
    let month = month_piece + if month_piece < 10 { 3 } else { -9 };
    // January and February belong to the following civil year
    if month <= 2 {
        year += 1;
    }
    let year = i32::try_from(year).map_err(|_| HistoricalBackfillCalendarError::InvalidDate)?;
    let month = u8::try_from(month).map_err(|_| HistoricalBackfillCalendarError::InvalidDate)?;
    let day = u8::try_from(day).map_err(|_| HistoricalBackfillCalendarError::InvalidDate)?;
    ForecastLocalDate::new(year, month, day).ok_or(HistoricalBackfillCalendarError::InvalidDate)
}

/// Format the four-digit ISO dates admitted by reviewed Pacific evidence.
fn format_iso_date(date: ForecastLocalDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// Match the source's calendar-day request cost formula.
fn estimate_open_meteo_call_cost(chunk: &HistoricalBackfillDateChunk) -> u32 {
    let start = parse_report_date_day(&chunk.start_date).expect("owned start date is valid");
    let end = parse_report_date_day(&chunk.end_date).expect("owned end date is valid");
    let days = u32::try_from(end - start + 1).expect("owned chunk day span is positive");
    days.div_ceil(DEFAULT_WEATHER_BACKFILL_CHUNK_DAYS).max(1)
}

/// Parse only the owned canonical ISO date used by report cost math.
fn parse_report_date_day(value: &str) -> Option<i64> {
    let mut parts = value.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u8>().ok()?;
    let day = parts.next()?.parse::<u8>().ok()?;
    // reject any unexpected fourth component
    if parts.next().is_some() {
        return None;
    }
    ForecastLocalDate::new(year, month, day).map(public_iso_unix_day)
}

/// Parse the source JavaScript Number without changing the missing-range guard order.
fn parse_chunk_days_argument(value: &str) -> Result<f64, HistoricalBackfillCalendarError> {
    js_string_number::coerce(value, value.len())
        .map_err(|_| HistoricalBackfillCalendarError::InvalidChunkDays(f64::NAN))
}

/// bind the exact seed owner and its live read view of the same terminal directory
pub struct HistoricalBackfillSeedContext<'a, E, B, C, R> {
    pub state: &'a mut WsfSeedState,
    pub effects: &'a mut E,
    pub terminals: &'a WsfTerminalModelCacheRead<B, C, R>,
}

/// retain the primary source failure before the script's catch/finally behavior
#[derive(Debug, PartialEq)]
pub enum HistoricalBackfillCommandFailure<L, S, P> {
    DatabaseReady(L),
    Seed(WsfSeedError<S>),
    Controls(HistoricalBackfillCalendarError),
    Backfill(HistoricalBackfillError<P>),
    Output(L),
}

/// retain the held script lifecycle and source-safe output effects
pub trait HistoricalBackfillCommandLifecycle<S, P> {
    type Error;

    /// await database startup before the source seed call
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>>;

    /// write the exact pretty JSON report and console newline
    fn emit_report(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;

    /// report the primary source error and set the command exit status to one
    fn report_failure(
        &mut self,
        failure: &HistoricalBackfillCommandFailure<Self::Error, S, P>,
    ) -> Result<(), Self::Error>;

    /// await the exact tide-script finally close, independent of primary success
    fn close_database(&mut self) -> impl Future<Output = Result<(), Self::Error>>;
}

/// retain the value or the primary error already handled by the source catch
#[derive(Debug, PartialEq)]
pub enum HistoricalBackfillCommandOutcome<R, L, S, P> {
    Completed(R),
    ReportedFailure(HistoricalBackfillCommandFailure<L, S, P>),
}

/// retain a later catch or finally failure without losing the primary evidence
#[derive(Debug, PartialEq)]
pub enum HistoricalBackfillCommandTerminalError<L, S, P> {
    Report {
        primary: HistoricalBackfillCommandFailure<L, S, P>,
        source: L,
    },
    Close {
        primary: Option<HistoricalBackfillCommandFailure<L, S, P>>,
        report_failure: Option<L>,
        source: L,
    },
}

/// name each source command's terminal result without repeating its full error type
pub type HistoricalBackfillCommandResult<R, L, S, P> = Result<
    HistoricalBackfillCommandOutcome<R, L, S, P>,
    HistoricalBackfillCommandTerminalError<L, S, P>,
>;

/// settle source catch and tide-only finally, preserving late close precedence
async fn settle_backfill_command<R, L, S, P>(
    result: Result<R, HistoricalBackfillCommandFailure<L::Error, S, P>>,
    close: bool,
    lifecycle: &mut L,
) -> HistoricalBackfillCommandResult<R, L::Error, S, P>
where
    L: HistoricalBackfillCommandLifecycle<S, P>,
{
    let report_failure = match &result {
        Ok(_) => None,
        Err(primary) => lifecycle.report_failure(primary).err(),
    };
    // weather has no finally handler; tide must close even after a failed catch
    if close && let Err(source) = lifecycle.close_database().await {
        return Err(HistoricalBackfillCommandTerminalError::Close {
            primary: result.err(),
            report_failure,
            source,
        });
    }
    match (result, report_failure) {
        (Ok(report), _) => Ok(HistoricalBackfillCommandOutcome::Completed(report)),
        (Err(primary), None) => Ok(HistoricalBackfillCommandOutcome::ReportedFailure(primary)),
        (Err(primary), Some(source)) => {
            Err(HistoricalBackfillCommandTerminalError::Report { primary, source })
        }
    }
}

/// write one exact source report string field with canonical JSON scalar escaping
fn report_string(output: &mut Vec<u8>, prefix: &[u8], value: &str) {
    output.extend_from_slice(prefix);
    crate::ssr::snapshot_scalars::push_json_string(output, value);
}

/// finish the shared report shape without substituting values from a runtime cache
fn finish_report(
    output: &mut Vec<u8>,
    has_chunks: bool,
    dry_run: bool,
    records_written: u64,
    skipped_chunks: u64,
) {
    // an empty JSON array is kept on the same line as the property
    if has_chunks {
        output.extend_from_slice(b"\n  ");
    }
    output.extend_from_slice(format!("],\n  \"dryRun\": {dry_run},\n  \"recordsWritten\": {records_written},\n  \"skippedChunks\": {skipped_chunks}\n}}\n").as_bytes());
}

/// serialize the exact tide source report in station and property order
pub fn render_tide_backfill_report(report: &TideBackfillReport) -> Vec<u8> {
    let mut output = b"{\n  \"chunks\": [".to_vec();
    // preserve source chunk-array order and two-space JSON.stringify indentation
    for (index, chunk) in report.chunks.iter().enumerate() {
        if index != 0 {
            output.push(b',');
        }
        output.extend_from_slice(b"\n    {");
        report_string(&mut output, b"\n      \"endDate\": ", &chunk.end_date);
        report_string(&mut output, b",\n      \"startDate\": ", &chunk.start_date);
        report_string(&mut output, b",\n      \"stationId\": ", &chunk.station_id);
        output.extend_from_slice(b",\n      \"terminalIds\": [");
        // preserve each terminal separately in original source order
        for (index, terminal) in chunk.terminal_ids.iter().enumerate() {
            if index != 0 {
                output.push(b',');
            }
            report_string(&mut output, b"\n        ", terminal);
        }
        if !chunk.terminal_ids.is_empty() {
            output.extend_from_slice(b"\n      ");
        }
        output.extend_from_slice(b"]\n    }");
    }
    finish_report(
        &mut output,
        !report.chunks.is_empty(),
        report.dry_run,
        report.records_written,
        report.skipped_chunks,
    );
    output
}

/// serialize the exact weather source report in terminal and property order
pub fn render_weather_backfill_report(report: &WeatherBackfillReport) -> Vec<u8> {
    let mut output = b"{\n  \"chunks\": [".to_vec();
    // preserve source chunk-array order and the computed cost field position
    for (index, chunk) in report.chunks.iter().enumerate() {
        if index != 0 {
            output.push(b',');
        }
        output.extend_from_slice(b"\n    {");
        report_string(&mut output, b"\n      \"endDate\": ", &chunk.end_date);
        report_string(&mut output, b",\n      \"startDate\": ", &chunk.start_date);
        output.extend_from_slice(
            format!(
                ",\n      \"estimatedCallCost\": {}",
                chunk.estimated_call_cost
            )
            .as_bytes(),
        );
        report_string(
            &mut output,
            b",\n      \"terminalId\": ",
            &chunk.terminal_id,
        );
        output.extend_from_slice(b"\n    }");
    }
    finish_report(
        &mut output,
        !report.chunks.is_empty(),
        report.dry_run,
        report.records_written,
        report.skipped_chunks,
    );
    output
}

/// execute the direct tide script through the actual seed and backfill owners, then always close
pub async fn run_tide_backfill_command<E, B, C, R, P, L>(
    argv: &[String],
    seed: HistoricalBackfillSeedContext<'_, E, B, C, R>,
    backfill: &mut P,
    lifecycle: &mut L,
) -> HistoricalBackfillCommandResult<TideBackfillReport, L::Error, E::Error, P::Error>
where
    E: WsfSeedEffects,
    P: TideHistoricalBackfillPort,
    L: HistoricalBackfillCommandLifecycle<E::Error, P::Error>,
{
    let result = async {
        lifecycle
            .database_ready()
            .await
            .map_err(HistoricalBackfillCommandFailure::DatabaseReady)?;
        hydrate_wsf_seed(seed.state, seed.effects)
            .map_err(HistoricalBackfillCommandFailure::Seed)?;
        let controls =
            plan_tide_backfill_script(argv).map_err(HistoricalBackfillCommandFailure::Controls)?;
        let report = backfill_tide_observations(
            seed.terminals,
            TideBackfillInput {
                chunk_days: controls.chunk_days,
                dry_run: controls.dry_run,
            },
            backfill,
        )
        .map_err(HistoricalBackfillCommandFailure::Backfill)?;
        lifecycle
            .emit_report(&render_tide_backfill_report(&report))
            .map_err(HistoricalBackfillCommandFailure::Output)?;
        Ok(report)
    }
    .await;
    settle_backfill_command(result, true, lifecycle).await
}

/// execute the weather script's distinct initialization and no-finally policy
pub async fn run_weather_backfill_command<E, B, C, R, P, L>(
    argv: &[String],
    seed: HistoricalBackfillSeedContext<'_, E, B, C, R>,
    backfill: &mut P,
    lifecycle: &mut L,
) -> HistoricalBackfillCommandResult<WeatherBackfillReport, L::Error, E::Error, P::Error>
where
    E: WsfSeedEffects,
    P: WeatherHistoricalBackfillPort,
    L: HistoricalBackfillCommandLifecycle<E::Error, P::Error>,
{
    let result = async {
        lifecycle
            .database_ready()
            .await
            .map_err(HistoricalBackfillCommandFailure::DatabaseReady)?;
        initialize_wsf_seed(seed.state, seed.effects)
            .map_err(HistoricalBackfillCommandFailure::Seed)?;
        let controls = plan_weather_backfill_script(argv);
        let report = backfill_weather_observations(
            seed.terminals,
            WeatherBackfillInput {
                chunk_days: controls.chunk_days,
                dry_run: controls.dry_run,
            },
            backfill,
        )
        .map_err(HistoricalBackfillCommandFailure::Backfill)?;
        lifecycle
            .emit_report(&render_weather_backfill_report(&report))
            .map_err(HistoricalBackfillCommandFailure::Output)?;
        Ok(report)
    }
    .await;
    settle_backfill_command(result, false, lifecycle).await
}

#[cfg(test)]
#[path = "historical_observation_backfill_tests.rs"]
mod tests;
