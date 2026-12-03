//! Open-Meteo forecast refresh admission, terminal fanout, and publication.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

pub const WEATHER_FORECAST_DAYS: u8 = 16;
pub const WEATHER_FORECAST_DEFAULT_TTL_HOURS: f64 = 3.0;
pub const WEATHER_FORECAST_NESTED_CADENCE_MS: i64 = 60 * 60 * 1_000;
pub const WEATHER_FORECAST_REGISTRY_LEASE_MS: i64 = 15 * 60 * 1_000;

static NEXT_WEATHER_FORECAST_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Preserve the exact conflict and replacement columns used by bulk upsert.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherForecastUpsertPolicy {
    pub conflict_fields: &'static [&'static str],
    pub update_on_duplicate: &'static [&'static str],
}

pub const WEATHER_FORECAST_UPSERT_POLICY: WeatherForecastUpsertPolicy =
    WeatherForecastUpsertPolicy {
        conflict_fields: &["terminalId", "forecastFor", "provider"],
        update_on_duplicate: &[
            "cloudCoverPercent",
            "fetchedAt",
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

/// Carry one current terminal and the coordinates sent to Open-Meteo.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherForecastTerminal {
    pub id: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// Carry one normalized Open-Meteo hourly forecast.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherForecastRecord {
    pub cloud_cover_percent: Option<f64>,
    pub latitude: f64,
    pub longitude: f64,
    pub precipitation_mm: Option<f64>,
    pub provider: String,
    pub temperature_c: Option<f64>,
    pub time: i64,
    pub timezone: Option<String>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// Carry the exact terminal-specific forecast bulk-upsert row.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherForecastWrite {
    pub cloud_cover_percent: Option<f64>,
    pub fetched_at: f64,
    pub forecast_for: i64,
    pub latitude: f64,
    pub longitude: f64,
    pub precipitation_mm: Option<f64>,
    pub provider: String,
    pub temperature_c: Option<f64>,
    pub terminal_id: String,
    pub timezone: Option<String>,
    pub wind_gust_kmh: Option<f64>,
    pub wind_speed_kmh: Option<f64>,
}

/// Dedupe provider hours with first-key order and last-record value semantics.
pub fn weather_forecast_writes(
    terminal_id: &str,
    fetched_at: f64,
    records: Vec<WeatherForecastRecord>,
) -> Vec<WeatherForecastWrite> {
    let mut key_indexes = HashMap::<(i64, String), usize>::new();
    let mut unique_records = Vec::<WeatherForecastRecord>::new();
    // JavaScript Map replacement changes the value without moving the key
    for record in records {
        let key = (record.time, record.provider.clone());
        if let Some(record_index) = key_indexes.get(&key).copied() {
            unique_records[record_index] = record;
            continue;
        }
        key_indexes.insert(key, unique_records.len());
        unique_records.push(record);
    }
    unique_records
        .into_iter()
        .map(|record| WeatherForecastWrite {
            cloud_cover_percent: record.cloud_cover_percent,
            fetched_at,
            forecast_for: record.time,
            latitude: record.latitude,
            longitude: record.longitude,
            precipitation_mm: record.precipitation_mm,
            provider: record.provider,
            temperature_c: record.temperature_c,
            terminal_id: terminal_id.to_owned(),
            timezone: record.timezone,
            wind_gust_kmh: record.wind_gust_kmh,
            wind_speed_kmh: record.wind_speed_kmh,
        })
        .collect()
}

/// Provide the inclusive Pacific date range requested from Open-Meteo.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeatherForecastDateRange {
    pub end_date: String,
    pub start_date: String,
}

/// Preserve caller-controlled force and TTL inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherForecastRefreshOptions {
    pub force: bool,
    pub ttl_hours: f64,
}

impl Default for WeatherForecastRefreshOptions {
    /// Match the unforced three-hour source defaults.
    fn default() -> Self {
        Self {
            force: false,
            ttl_hours: WEATHER_FORECAST_DEFAULT_TTL_HOURS,
        }
    }
}

/// Fence one process-local refresh generation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WeatherForecastRefreshGeneration(u64);

/// Fence one provider callback to a terminal.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WeatherForecastFetchToken {
    generation: WeatherForecastRefreshGeneration,
    sequence: u64,
}

/// Fence one store callback to a terminal.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WeatherForecastWriteToken {
    generation: WeatherForecastRefreshGeneration,
    sequence: u64,
}

/// Describe the only two terminal results that can wake an exact-generation follower.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WeatherForecastCompletionOutcome {
    Completed(WeatherForecastRefreshReport),
    Abandoned,
}

/// Prove the core terminal barrier completed or its exact owner explicitly abandoned it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherForecastCompletionReceipt {
    generation: WeatherForecastRefreshGeneration,
    outcome: WeatherForecastCompletionOutcome,
}

impl WeatherForecastCompletionReceipt {
    /// Return the exact shared generation that produced this sealed receipt.
    pub const fn generation(self) -> WeatherForecastRefreshGeneration {
        self.generation
    }

    /// Return completed report or explicit owner abandonment without exposing construction.
    pub const fn outcome(self) -> WeatherForecastCompletionOutcome {
        self.outcome
    }
}

/// Track the successful TTL marker and single in-flight refresh.
pub struct WeatherForecastRefreshState {
    active_generation: Option<WeatherForecastRefreshGeneration>,
    last_refresh_at: Option<f64>,
}

impl WeatherForecastRefreshState {
    /// Construct the module-level null marker and empty in-flight guard.
    pub const fn new() -> Self {
        Self {
            active_generation: None,
            last_refresh_at: None,
        }
    }

    /// Expose the last all-terminals-successful refresh time.
    pub const fn last_refresh_at(&self) -> Option<f64> {
        self.last_refresh_at
    }

    /// Report whether a refresh promise currently owns the process-local guard.
    pub const fn is_in_flight(&self) -> bool {
        self.active_generation.is_some()
    }

    /// Release only the exact generation that owns the guard.
    fn release(&mut self, generation: WeatherForecastRefreshGeneration) -> bool {
        // stale completions cannot clear a replacement refresh owner
        if self.active_generation != Some(generation) {
            return false;
        }
        self.active_generation = None;
        true
    }

    /// Confirm that only this state currently owns the supplied process-unique generation.
    fn owns(&self, generation: WeatherForecastRefreshGeneration) -> bool {
        self.active_generation == Some(generation)
    }
}

/// Allocate one process-unique generation without wrapping into stale callback identity.
fn next_weather_forecast_generation() -> WeatherForecastRefreshGeneration {
    let generation = NEXT_WEATHER_FORECAST_GENERATION
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("weather forecast refresh generation space exhausted");
    WeatherForecastRefreshGeneration(generation)
}

impl Default for WeatherForecastRefreshState {
    /// Preserve the same first generation as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Keep Pacific clock, terminal cache, provider, writes, and telemetry injectable.
pub trait WeatherForecastRefreshEffects {
    type Error;

    /// Read local Pacific epoch seconds for TTL and `fetchedAt`.
    fn now_epoch_seconds(&mut self) -> f64;

    /// Format the inclusive 16-day Pacific provider range.
    fn forecast_date_range(
        &mut self,
        now_epoch_seconds: f64,
        forecast_days: u8,
    ) -> WeatherForecastDateRange;

    /// Snapshot current terminals in cache enumeration order.
    fn terminals(&mut self) -> Vec<WeatherForecastTerminal>;

    /// Initiate one Open-Meteo request without awaiting it.
    fn start_terminal_fetch(
        &mut self,
        terminal: &WeatherForecastTerminal,
        date_range: &WeatherForecastDateRange,
        token: WeatherForecastFetchToken,
    );

    /// Initiate one terminal forecast bulk upsert without awaiting it.
    fn start_terminal_write(
        &mut self,
        terminal_id: &str,
        records: Vec<WeatherForecastWrite>,
        policy: WeatherForecastUpsertPolicy,
        token: WeatherForecastWriteToken,
    );

    /// Record fixed terminal success telemetry after its write fulfills.
    fn report_terminal_success(&mut self, terminal_id: &str, provider_hours: usize);

    /// Record fixed terminal failure telemetry without provider error contents.
    fn report_terminal_failure(&mut self, terminal_id: &str, reason: WeatherForecastFailureReason);
}

/// Reduce provider, payload, and write failures to fixed telemetry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WeatherForecastFailureReason {
    Provider,
    EmptyPayload,
    Store,
}

/// Return joined admission, TTL skip, empty completion, or active terminal work.
pub enum WeatherForecastRefreshStart {
    Joined {
        generation: WeatherForecastRefreshGeneration,
    },
    Skipped(WeatherForecastRefreshReport),
    Completed(WeatherForecastRefreshReport),
    Running(RunningWeatherForecastRefresh),
}

/// Preserve public refresh counts and TTL skip state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WeatherForecastRefreshReport {
    pub records_written: usize,
    pub skipped: bool,
}

#[derive(Clone, Copy, Debug)]
enum WeatherTerminalStage {
    Fetching,
    Writing {
        provider_hours: usize,
        record_count: usize,
        token: WeatherForecastWriteToken,
    },
    Terminal {
        records_written: usize,
        succeeded: bool,
    },
}

#[derive(Debug)]
struct WeatherTerminalWork {
    stage: WeatherTerminalStage,
    terminal: WeatherForecastTerminal,
}

/// Report callback progress through the outer Promise-all barrier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WeatherForecastRefreshProgress {
    Ignored,
    Running,
    Completed(WeatherForecastRefreshReport),
}

/// Own parallel terminal promises and their provider-to-store transitions.
pub struct RunningWeatherForecastRefresh {
    completed: bool,
    completion_receipt: Option<WeatherForecastCompletionReceipt>,
    fetched_at: f64,
    fetch_tokens: HashMap<WeatherForecastFetchToken, usize>,
    generation: WeatherForecastRefreshGeneration,
    next_write_token: u64,
    terminals: Vec<WeatherTerminalWork>,
    write_tokens: HashMap<WeatherForecastWriteToken, usize>,
}

impl RunningWeatherForecastRefresh {
    /// Return the exact process-local generation owned by this terminal barrier.
    pub const fn generation(&self) -> WeatherForecastRefreshGeneration {
        self.generation
    }

    /// Return proof only after this exact running barrier publishes its terminal report.
    pub const fn completion_receipt(&self) -> Option<WeatherForecastCompletionReceipt> {
        self.completion_receipt
    }

    /// Accept one provider result and start its terminal write for nonempty data.
    pub fn complete_fetch<E: WeatherForecastRefreshEffects>(
        &mut self,
        token: WeatherForecastFetchToken,
        outcome: Result<Vec<WeatherForecastRecord>, E::Error>,
        state: &mut WeatherForecastRefreshState,
        effects: &mut E,
    ) -> WeatherForecastRefreshProgress {
        // callbacks cannot mutate tokens, telemetry, writes, or TTL through a foreign state
        if !state.owns(self.generation) {
            return WeatherForecastRefreshProgress::Ignored;
        }
        let Some(terminal_index) = self.fetch_tokens.remove(&token) else {
            return WeatherForecastRefreshProgress::Ignored;
        };
        let terminal = &mut self.terminals[terminal_index];
        // only the exact fetching token may cross into persistence
        if !matches!(terminal.stage, WeatherTerminalStage::Fetching) {
            return WeatherForecastRefreshProgress::Ignored;
        }
        let records = match outcome {
            Ok(records) => records,
            Err(_) => {
                effects.report_terminal_failure(
                    &terminal.terminal.id,
                    WeatherForecastFailureReason::Provider,
                );
                terminal.stage = WeatherTerminalStage::Terminal {
                    records_written: 0,
                    succeeded: false,
                };
                return self.finish_if_ready(state);
            }
        };
        // empty provider payloads are isolated failures and start no store write
        if records.is_empty() {
            effects.report_terminal_failure(
                &terminal.terminal.id,
                WeatherForecastFailureReason::EmptyPayload,
            );
            terminal.stage = WeatherTerminalStage::Terminal {
                records_written: 0,
                succeeded: false,
            };
            return self.finish_if_ready(state);
        }
        let provider_hours = records.len();
        let writes = weather_forecast_writes(&terminal.terminal.id, self.fetched_at, records);
        let record_count = writes.len();
        let write_token = WeatherForecastWriteToken {
            generation: self.generation,
            sequence: self.next_write_token,
        };
        self.next_write_token = self
            .next_write_token
            .checked_add(1)
            .expect("weather forecast write token space exhausted");
        self.write_tokens.insert(write_token, terminal_index);
        effects.start_terminal_write(
            &terminal.terminal.id,
            writes,
            WEATHER_FORECAST_UPSERT_POLICY,
            write_token,
        );
        terminal.stage = WeatherTerminalStage::Writing {
            provider_hours,
            record_count,
            token: write_token,
        };
        WeatherForecastRefreshProgress::Running
    }

    /// Accept one terminal store result and isolate either outcome.
    pub fn complete_write<E: WeatherForecastRefreshEffects>(
        &mut self,
        token: WeatherForecastWriteToken,
        outcome: Result<(), E::Error>,
        state: &mut WeatherForecastRefreshState,
        effects: &mut E,
    ) -> WeatherForecastRefreshProgress {
        // callbacks cannot mutate tokens, telemetry, writes, or TTL through a foreign state
        if !state.owns(self.generation) {
            return WeatherForecastRefreshProgress::Ignored;
        }
        let Some(terminal_index) = self.write_tokens.remove(&token) else {
            return WeatherForecastRefreshProgress::Ignored;
        };
        let terminal = &mut self.terminals[terminal_index];
        let WeatherTerminalStage::Writing {
            provider_hours,
            record_count,
            token: expected_token,
        } = terminal.stage
        else {
            return WeatherForecastRefreshProgress::Ignored;
        };
        // a mismatched callback cannot publish or fail this terminal
        if expected_token != token {
            return WeatherForecastRefreshProgress::Ignored;
        }
        // persistence failure resolves only this terminal as failed
        if outcome.is_err() {
            effects.report_terminal_failure(
                &terminal.terminal.id,
                WeatherForecastFailureReason::Store,
            );
            terminal.stage = WeatherTerminalStage::Terminal {
                records_written: 0,
                succeeded: false,
            };
            return self.finish_if_ready(state);
        }
        effects.report_terminal_success(&terminal.terminal.id, provider_hours);
        terminal.stage = WeatherTerminalStage::Terminal {
            records_written: record_count,
            succeeded: true,
        };
        self.finish_if_ready(state)
    }

    /// Release only this generation and retain every already-handed callback token.
    pub fn abandon(
        self,
        state: &mut WeatherForecastRefreshState,
    ) -> AbandonedWeatherForecastRefresh {
        let released = state.release(self.generation);
        AbandonedWeatherForecastRefresh {
            completion_receipt: released.then_some(WeatherForecastCompletionReceipt {
                generation: self.generation,
                outcome: WeatherForecastCompletionOutcome::Abandoned,
            }),
            fetch_tokens: self.fetch_tokens.into_keys().collect(),
            generation: self.generation,
            write_tokens: self.write_tokens.into_keys().collect(),
        }
    }

    /// Complete the outer terminal barrier and advance TTL only on total success.
    fn finish_if_ready(
        &mut self,
        state: &mut WeatherForecastRefreshState,
    ) -> WeatherForecastRefreshProgress {
        // only the state owning this process-unique generation may publish its report or TTL
        if !state.owns(self.generation) {
            return WeatherForecastRefreshProgress::Ignored;
        }
        // Promise.all remains pending while any provider or store promise is active
        if self
            .terminals
            .iter()
            .any(|terminal| !matches!(terminal.stage, WeatherTerminalStage::Terminal { .. }))
        {
            return WeatherForecastRefreshProgress::Running;
        }
        // stale callbacks cannot publish a second outer result
        if self.completed {
            return WeatherForecastRefreshProgress::Ignored;
        }
        self.completed = true;
        let mut records_written = 0;
        let mut all_terminals_succeeded = !self.terminals.is_empty();
        // aggregate all isolated terminal results after the outer barrier settles
        for terminal in &self.terminals {
            let WeatherTerminalStage::Terminal {
                records_written: terminal_records,
                succeeded,
            } = terminal.stage
            else {
                unreachable!("checked terminal weather state");
            };
            records_written += terminal_records;
            all_terminals_succeeded &= succeeded;
        }
        // only a nonempty all-successful refresh advances the three-hour TTL marker
        if all_terminals_succeeded {
            state.last_refresh_at = Some(self.fetched_at);
        }
        state.release(self.generation);
        let report = WeatherForecastRefreshReport {
            records_written,
            skipped: false,
        };
        self.completion_receipt = Some(WeatherForecastCompletionReceipt {
            generation: self.generation,
            outcome: WeatherForecastCompletionOutcome::Completed(report),
        });
        WeatherForecastRefreshProgress::Completed(report)
    }
}

/// Retain callback join custody after authority loss without starting successor effects.
pub struct AbandonedWeatherForecastRefresh {
    completion_receipt: Option<WeatherForecastCompletionReceipt>,
    fetch_tokens: HashSet<WeatherForecastFetchToken>,
    generation: WeatherForecastRefreshGeneration,
    write_tokens: HashSet<WeatherForecastWriteToken>,
}

impl AbandonedWeatherForecastRefresh {
    /// Return sealed proof that the exact shared generation was explicitly abandoned.
    pub const fn completion_receipt(&self) -> Option<WeatherForecastCompletionReceipt> {
        self.completion_receipt
    }

    /// Return the exact released generation whose callbacks remain observable.
    pub const fn generation(&self) -> WeatherForecastRefreshGeneration {
        self.generation
    }

    /// Report whether every already-handed provider and store callback has settled.
    pub fn is_settled(&self) -> bool {
        self.fetch_tokens.is_empty() && self.write_tokens.is_empty()
    }

    /// Report the count of provider callbacks still owned by the abandoned generation.
    pub fn pending_fetches(&self) -> usize {
        self.fetch_tokens.len()
    }

    /// Report the count of store callbacks still owned by the abandoned generation.
    pub fn pending_writes(&self) -> usize {
        self.write_tokens.len()
    }

    /// Join one exact provider callback without interpreting it or starting a store write.
    pub fn observe_fetch(&mut self, token: WeatherForecastFetchToken) -> bool {
        self.fetch_tokens.remove(&token)
    }

    /// Join one exact store callback without publishing terminal success or telemetry.
    pub fn observe_write(&mut self, token: WeatherForecastWriteToken) -> bool {
        self.write_tokens.remove(&token)
    }
}

/// Start or join the process-local weather forecast refresh.
pub fn start_weather_forecast_refresh<E: WeatherForecastRefreshEffects>(
    state: &mut WeatherForecastRefreshState,
    options: WeatherForecastRefreshOptions,
    effects: &mut E,
) -> WeatherForecastRefreshStart {
    // overlapping callers await the same source promise and initiate no new effects
    if let Some(generation) = state.active_generation {
        return WeatherForecastRefreshStart::Joined { generation };
    }
    let generation = next_weather_forecast_generation();
    state.active_generation = Some(generation);
    let now = effects.now_epoch_seconds();
    let should_skip = !options.force
        && state
            .last_refresh_at
            .is_some_and(|last_refresh| (now - last_refresh) / 3_600.0 < options.ttl_hours);
    // unforced work inside the TTL performs no date, terminal, provider, or store effects
    if should_skip {
        state.release(generation);
        return WeatherForecastRefreshStart::Skipped(WeatherForecastRefreshReport {
            records_written: 0,
            skipped: true,
        });
    }
    let date_range = effects.forecast_date_range(now, WEATHER_FORECAST_DAYS);
    let terminal_inputs = effects.terminals();
    // an empty terminal Promise.all resolves without advancing the TTL marker
    if terminal_inputs.is_empty() {
        state.release(generation);
        return WeatherForecastRefreshStart::Completed(WeatherForecastRefreshReport {
            records_written: 0,
            skipped: false,
        });
    }
    let mut terminals = Vec::with_capacity(terminal_inputs.len());
    let mut fetch_tokens = HashMap::with_capacity(terminal_inputs.len());
    // provider fetch promises start in terminal cache enumeration order
    for (terminal_index, terminal) in terminal_inputs.into_iter().enumerate() {
        let token = WeatherForecastFetchToken {
            generation,
            sequence: (terminal_index as u64) + 1,
        };
        effects.start_terminal_fetch(&terminal, &date_range, token);
        fetch_tokens.insert(token, terminal_index);
        terminals.push(WeatherTerminalWork {
            stage: WeatherTerminalStage::Fetching,
            terminal,
        });
    }
    WeatherForecastRefreshStart::Running(RunningWeatherForecastRefresh {
        completed: false,
        completion_receipt: None,
        fetched_at: now,
        fetch_tokens,
        generation,
        next_write_token: 1,
        terminals,
        write_tokens: HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CONTRACT_SOURCE: &str = include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_SOURCE: &str = include_str!("../../../server/lib/weather/updateForecasts.ts");

    // prove complete weather fields and Map-style last-value dedupe reach persistence
    #[test]
    fn write_projection_dedupes_hours_and_preserves_all_weather_fields() {
        let writes = weather_forecast_writes(
            "1",
            100.0,
            vec![record(10, 12.0), record(11, 13.0), record(10, 14.0)],
        );
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].forecast_for, 10);
        assert_eq!(writes[0].temperature_c, Some(14.0));
        assert_eq!(writes[0].cloud_cover_percent, Some(80.0));
        assert_eq!(writes[0].wind_gust_kmh, Some(32.0));
        assert_eq!(writes[1].forecast_for, 11);
        assert_eq!(writes[0].terminal_id, "1");
        assert_eq!(
            WEATHER_FORECAST_UPSERT_POLICY.conflict_fields,
            ["terminalId", "forecastFor", "provider"]
        );
        assert!(NODE_SOURCE.contains("recordsByKey.set"));
        assert!(NODE_SOURCE.contains("windGustKmh: record.windGustKmh"));
    }

    // prove every terminal fetch starts before callbacks and success advances TTL
    #[test]
    fn all_terminal_success_counts_unique_writes_and_advances_ttl() {
        let mut state = WeatherForecastRefreshState::new();
        let mut effects = Effects::new(vec![terminal("1"), terminal("2")]);
        let WeatherForecastRefreshStart::Running(mut running) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("terminals must start");
        };
        assert_eq!(effects.fetches.len(), 2);
        assert!(running.completion_receipt().is_none());
        let fetch_tokens = effects.fetch_tokens();
        assert_eq!(
            running.complete_fetch(
                fetch_tokens[1],
                Ok::<_, &'static str>(vec![record(10, 12.0)]),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Running
        );
        assert_eq!(
            running.complete_fetch(
                fetch_tokens[0],
                Ok::<_, &'static str>(vec![record(10, 12.0), record(10, 14.0)]),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Running
        );
        let write_tokens = effects.write_tokens();
        assert_eq!(
            running.complete_write(
                write_tokens[0],
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Running
        );
        assert_eq!(
            running.complete_write(
                write_tokens[1],
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Completed(WeatherForecastRefreshReport {
                records_written: 2,
                skipped: false,
            })
        );
        assert_eq!(state.last_refresh_at(), Some(1_800_000_000.0));
        assert!(!state.is_in_flight());
        assert_eq!(effects.successes.len(), 2);
        assert!(matches!(
            running
                .completion_receipt()
                .map(|receipt| receipt.outcome()),
            Some(WeatherForecastCompletionOutcome::Completed(
                WeatherForecastRefreshReport {
                    records_written: 2,
                    skipped: false,
                }
            ))
        ));
    }

    // prove one provider failure preserves other writes but leaves the run retryable
    #[test]
    fn provider_failure_is_isolated_and_prevents_ttl_advancement() {
        let mut state = WeatherForecastRefreshState::new();
        let mut effects = Effects::new(vec![terminal("1"), terminal("2")]);
        let WeatherForecastRefreshStart::Running(mut running) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("terminals must start");
        };
        let fetch_tokens = effects.fetch_tokens();
        assert_eq!(
            running.complete_fetch::<Effects>(
                fetch_tokens[0],
                Err("provider failed"),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Running
        );
        running.complete_fetch(
            fetch_tokens[1],
            Ok::<_, &'static str>(vec![record(10, 12.0)]),
            &mut state,
            &mut effects,
        );
        let write_token = effects.write_tokens()[0];
        assert_eq!(
            running.complete_write(
                write_token,
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Completed(WeatherForecastRefreshReport {
                records_written: 1,
                skipped: false,
            })
        );
        assert_eq!(state.last_refresh_at(), None);
        assert_eq!(
            effects.failures,
            vec![("1".to_owned(), WeatherForecastFailureReason::Provider)]
        );
    }

    // prove empty and store failures are isolated terminal failures with no marker
    #[test]
    fn empty_and_store_failures_complete_without_advancing_ttl() {
        let mut state = WeatherForecastRefreshState::new();
        let mut effects = Effects::new(vec![terminal("1"), terminal("2")]);
        let WeatherForecastRefreshStart::Running(mut running) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("terminals must start");
        };
        let fetch_tokens = effects.fetch_tokens();
        assert_eq!(
            running.complete_fetch(
                fetch_tokens[0],
                Ok::<_, &'static str>(Vec::new()),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Running
        );
        running.complete_fetch(
            fetch_tokens[1],
            Ok::<_, &'static str>(vec![record(10, 12.0)]),
            &mut state,
            &mut effects,
        );
        let write_token = effects.write_tokens()[0];
        assert_eq!(
            running.complete_write(write_token, Err("store failed"), &mut state, &mut effects,),
            WeatherForecastRefreshProgress::Completed(WeatherForecastRefreshReport {
                records_written: 0,
                skipped: false,
            })
        );
        assert_eq!(state.last_refresh_at(), None);
        assert_eq!(effects.failures.len(), 2);
    }

    // prove overlap precedes clock reads while TTL skip and force preserve source order
    #[test]
    fn overlap_ttl_and_force_guards_match_source_order() {
        let mut state = WeatherForecastRefreshState::new();
        let mut effects = Effects::new(vec![terminal("1")]);
        let WeatherForecastRefreshStart::Running(mut running) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("first refresh must start");
        };
        assert!(matches!(
            start_weather_forecast_refresh(
                &mut state,
                WeatherForecastRefreshOptions {
                    force: true,
                    ttl_hours: 3.0,
                },
                &mut effects,
            ),
            WeatherForecastRefreshStart::Joined { .. }
        ));
        assert_eq!(effects.clock_reads, 1);
        let fetch_token = effects.fetch_tokens()[0];
        running.complete_fetch(
            fetch_token,
            Ok::<_, &'static str>(vec![record(10, 12.0)]),
            &mut state,
            &mut effects,
        );
        let write_token = effects.write_tokens()[0];
        running.complete_write(
            write_token,
            Ok::<_, &'static str>(()),
            &mut state,
            &mut effects,
        );

        effects.now = 1_800_003_600.0;
        assert!(matches!(
            start_weather_forecast_refresh(
                &mut state,
                WeatherForecastRefreshOptions::default(),
                &mut effects,
            ),
            WeatherForecastRefreshStart::Skipped(WeatherForecastRefreshReport {
                records_written: 0,
                skipped: true,
            })
        ));
        let prior_fetches = effects.fetches.len();
        assert!(matches!(
            start_weather_forecast_refresh(
                &mut state,
                WeatherForecastRefreshOptions {
                    force: true,
                    ttl_hours: 3.0,
                },
                &mut effects,
            ),
            WeatherForecastRefreshStart::Running(_)
        ));
        assert_eq!(effects.fetches.len(), prior_fetches + 1);
        assert!(NODE_SOURCE.contains("if (inFlightRefresh)"));
        assert!(ADMIN_SOURCE.contains("await updateWeatherForecasts({ force: true });"));
    }

    // prove reused token counters cannot cross process-local refresh generations
    #[test]
    fn callback_tokens_bind_their_refresh_generation() {
        let mut state = WeatherForecastRefreshState::new();
        let mut effects = Effects::new(vec![terminal("1")]);
        let WeatherForecastRefreshStart::Running(first) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("first weather generation must start");
        };
        let first_generation = first.generation();
        let first_fetch = effects.fetch_tokens()[0];
        let abandoned = first.abandon(&mut state);
        assert_eq!(abandoned.generation(), first_generation);
        assert_eq!(
            abandoned
                .completion_receipt()
                .map(WeatherForecastCompletionReceipt::outcome),
            Some(WeatherForecastCompletionOutcome::Abandoned)
        );

        let WeatherForecastRefreshStart::Running(mut second) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions {
                force: true,
                ttl_hours: WEATHER_FORECAST_DEFAULT_TTL_HOURS,
            },
            &mut effects,
        ) else {
            panic!("replacement weather generation must start");
        };
        assert_ne!(second.generation(), first_generation);
        let second_fetch = effects.fetch_tokens()[1];
        assert_ne!(second_fetch, first_fetch);
        let prior_writes = effects.writes.len();
        assert_eq!(
            second.complete_fetch(
                first_fetch,
                Ok::<_, &'static str>(vec![record(10, 12.0)]),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Ignored
        );
        assert_eq!(effects.writes.len(), prior_writes);
    }

    // prove separate state instances cannot alias generation or publish through each other
    #[test]
    fn foreign_state_rejects_callback_effects_and_ttl_publication() {
        let mut first_state = WeatherForecastRefreshState::new();
        let mut first_effects = Effects::new(vec![terminal("1")]);
        let WeatherForecastRefreshStart::Running(mut first) = start_weather_forecast_refresh(
            &mut first_state,
            WeatherForecastRefreshOptions::default(),
            &mut first_effects,
        ) else {
            panic!("first independent state must start");
        };
        let mut second_state = WeatherForecastRefreshState::new();
        let mut second_effects = Effects::new(vec![terminal("1")]);
        let WeatherForecastRefreshStart::Running(second) = start_weather_forecast_refresh(
            &mut second_state,
            WeatherForecastRefreshOptions::default(),
            &mut second_effects,
        ) else {
            panic!("second independent state must start");
        };
        assert_ne!(first.generation(), second.generation());
        let first_fetch = first_effects.fetch_tokens()[0];
        let prior_writes = first_effects.writes.len();
        assert_eq!(
            first.complete_fetch(
                first_fetch,
                Ok::<_, &'static str>(vec![record(10, 12.0)]),
                &mut second_state,
                &mut first_effects,
            ),
            WeatherForecastRefreshProgress::Ignored
        );
        assert_eq!(first_effects.writes.len(), prior_writes);
        assert_eq!(first_state.last_refresh_at(), None);
        assert_eq!(second_state.last_refresh_at(), None);
        assert!(first_state.is_in_flight());
        assert!(second_state.is_in_flight());
    }

    // prove abandon releases only its generation while retaining handed callback joins
    #[test]
    fn abandon_tracks_fetch_and_write_callbacks_without_successor_effects() {
        let mut state = WeatherForecastRefreshState::new();
        let mut effects = Effects::new(vec![terminal("1"), terminal("2")]);
        let WeatherForecastRefreshStart::Running(mut running) = start_weather_forecast_refresh(
            &mut state,
            WeatherForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("weather generation must start");
        };
        let fetch_tokens = effects.fetch_tokens();
        assert_eq!(
            running.complete_fetch(
                fetch_tokens[0],
                Ok::<_, &'static str>(vec![record(10, 12.0)]),
                &mut state,
                &mut effects,
            ),
            WeatherForecastRefreshProgress::Running
        );
        let write_token = effects.write_tokens()[0];
        let prior_writes = effects.writes.len();
        let mut abandoned = running.abandon(&mut state);
        assert!(!state.is_in_flight());
        assert_eq!(abandoned.pending_fetches(), 1);
        assert_eq!(abandoned.pending_writes(), 1);
        assert!(abandoned.observe_fetch(fetch_tokens[1]));
        assert!(!abandoned.observe_fetch(fetch_tokens[1]));
        assert!(abandoned.observe_write(write_token));
        assert!(abandoned.is_settled());
        assert_eq!(effects.writes.len(), prior_writes);
        assert_eq!(state.last_refresh_at(), None);
    }

    // prove nested cadence and manual lease contracts remain unchanged
    #[test]
    fn metadata_matches_nested_and_admin_operation_contracts() {
        assert_eq!(WEATHER_FORECAST_DAYS, 16);
        assert_eq!(WEATHER_FORECAST_DEFAULT_TTL_HOURS, 3.0);
        assert_eq!(WEATHER_FORECAST_NESTED_CADENCE_MS, 3_600_000);
        assert_eq!(WEATHER_FORECAST_REGISTRY_LEASE_MS, 900_000);
        assert!(CONTRACT_SOURCE.contains("id: \"job.weather-forecast-refresh\""));
        assert!(
            CONTRACT_SOURCE
                .contains("nested best-effort refresh uses a process-local overlap/rate guard")
        );
        assert!(
            CONTRACT_SOURCE
                .contains("after each short WSF refresh finally block when one hour elapsed")
        );
    }

    struct Effects {
        clock_reads: usize,
        failures: Vec<(String, WeatherForecastFailureReason)>,
        fetches: Vec<(
            WeatherForecastTerminal,
            WeatherForecastDateRange,
            WeatherForecastFetchToken,
        )>,
        now: f64,
        successes: Vec<(String, usize)>,
        terminals: Vec<WeatherForecastTerminal>,
        writes: Vec<(String, Vec<WeatherForecastWrite>, WeatherForecastWriteToken)>,
    }

    impl Effects {
        /// Construct one terminal-cache and clock fixture.
        fn new(terminals: Vec<WeatherForecastTerminal>) -> Self {
            Self {
                clock_reads: 0,
                failures: Vec::new(),
                fetches: Vec::new(),
                now: 1_800_000_000.0,
                successes: Vec::new(),
                terminals,
                writes: Vec::new(),
            }
        }

        /// Snapshot provider tokens in initiation order.
        fn fetch_tokens(&self) -> Vec<WeatherForecastFetchToken> {
            self.fetches.iter().map(|fetch| fetch.2).collect()
        }

        /// Snapshot store tokens in initiation order.
        fn write_tokens(&self) -> Vec<WeatherForecastWriteToken> {
            self.writes.iter().map(|write| write.2).collect()
        }
    }

    impl WeatherForecastRefreshEffects for Effects {
        type Error = &'static str;

        /// Return the configured Pacific clock.
        fn now_epoch_seconds(&mut self) -> f64 {
            self.clock_reads += 1;
            self.now
        }

        /// Return a fixed inclusive 16-day provider range.
        fn forecast_date_range(
            &mut self,
            _now_epoch_seconds: f64,
            forecast_days: u8,
        ) -> WeatherForecastDateRange {
            assert_eq!(forecast_days, 16);
            WeatherForecastDateRange {
                end_date: "2027-01-29".to_owned(),
                start_date: "2027-01-14".to_owned(),
            }
        }

        /// Return current terminals without a model import.
        fn terminals(&mut self) -> Vec<WeatherForecastTerminal> {
            self.terminals.clone()
        }

        /// Capture one Open-Meteo request without network access.
        fn start_terminal_fetch(
            &mut self,
            terminal: &WeatherForecastTerminal,
            date_range: &WeatherForecastDateRange,
            token: WeatherForecastFetchToken,
        ) {
            self.fetches
                .push((terminal.clone(), date_range.clone(), token));
        }

        /// Capture one forecast upsert without database access.
        fn start_terminal_write(
            &mut self,
            terminal_id: &str,
            records: Vec<WeatherForecastWrite>,
            policy: WeatherForecastUpsertPolicy,
            token: WeatherForecastWriteToken,
        ) {
            assert_eq!(policy, WEATHER_FORECAST_UPSERT_POLICY);
            self.writes.push((terminal_id.to_owned(), records, token));
        }

        /// Capture fixed terminal success telemetry.
        fn report_terminal_success(&mut self, terminal_id: &str, provider_hours: usize) {
            self.successes
                .push((terminal_id.to_owned(), provider_hours));
        }

        /// Capture fixed terminal failure telemetry.
        fn report_terminal_failure(
            &mut self,
            terminal_id: &str,
            reason: WeatherForecastFailureReason,
        ) {
            self.failures.push((terminal_id.to_owned(), reason));
        }
    }

    /// Construct one normalized Open-Meteo record fixture.
    fn record(time: i64, temperature_c: f64) -> WeatherForecastRecord {
        WeatherForecastRecord {
            cloud_cover_percent: Some(80.0),
            latitude: 47.6,
            longitude: -122.3,
            precipitation_mm: Some(1.0),
            provider: "open-meteo".to_owned(),
            temperature_c: Some(temperature_c),
            time,
            timezone: Some("America/Los_Angeles".to_owned()),
            wind_gust_kmh: Some(32.0),
            wind_speed_kmh: Some(20.0),
        }
    }

    /// Construct one terminal coordinate fixture.
    fn terminal(id: &str) -> WeatherForecastTerminal {
        WeatherForecastTerminal {
            id: id.to_owned(),
            latitude: 47.6,
            longitude: -122.3,
        }
    }
}
