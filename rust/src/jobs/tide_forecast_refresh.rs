//! NOAA tide forecast refresh admission, station fanout, and terminal publication.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

pub const TIDE_FORECAST_DAYS: u8 = 16;
pub const TIDE_FORECAST_DEFAULT_TTL_HOURS: f64 = 3.0;
pub const TIDE_FORECAST_NESTED_CADENCE_MS: i64 = 60 * 60 * 1_000;
pub const TIDE_FORECAST_REGISTRY_LEASE_MS: i64 = 15 * 60 * 1_000;

/// Preserve the exact conflict and replacement columns used by bulk upsert.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TideForecastUpsertPolicy {
    pub conflict_fields: &'static [&'static str],
    pub update_on_duplicate: &'static [&'static str],
}

pub const TIDE_FORECAST_UPSERT_POLICY: TideForecastUpsertPolicy = TideForecastUpsertPolicy {
    conflict_fields: &["terminalId", "forecastFor", "provider"],
    update_on_duplicate: &[
        "datum",
        "fetchedAt",
        "stationId",
        "timezone",
        "waterLevelM",
        "updatedAt",
    ],
};

/// Map one cached terminal to its reviewed NOAA CO-OPS station.
pub fn tide_station_for_terminal(terminal_id: &str) -> Option<&'static str> {
    match terminal_id {
        "1" | "11" | "17" => Some("9444900"),
        "3" | "7" | "9" | "20" | "22" => Some("9447130"),
        "4" => Some("9445958"),
        "5" | "8" | "12" | "14" => Some("9447659"),
        "10" | "13" | "15" | "18" => Some("9449880"),
        "16" | "21" => Some("9446484"),
        _ => None,
    }
}

/// Pair one current terminal with its NOAA station.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TideForecastTarget {
    pub station_id: String,
    pub terminal_id: String,
}

/// Filter unmapped terminals while preserving cache enumeration order.
pub fn tide_forecast_targets(terminal_ids: Vec<String>) -> Vec<TideForecastTarget> {
    terminal_ids
        .into_iter()
        .filter_map(|terminal_id| {
            tide_station_for_terminal(&terminal_id).map(|station_id| TideForecastTarget {
                station_id: station_id.to_owned(),
                terminal_id,
            })
        })
        .collect()
}

/// Keep one station's targets in first-terminal encounter order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TideForecastStationGroup {
    pub station_id: String,
    pub terminal_ids: Vec<String>,
}

/// Reproduce JavaScript Map grouping and insertion order.
pub fn group_tide_forecast_targets(
    targets: Vec<TideForecastTarget>,
) -> Vec<TideForecastStationGroup> {
    let mut group_indexes = HashMap::<String, usize>::new();
    let mut groups = Vec::<TideForecastStationGroup>::new();
    // each first station encounter appends one group and later targets append in place
    for target in targets {
        if let Some(group_index) = group_indexes.get(&target.station_id).copied() {
            groups[group_index].terminal_ids.push(target.terminal_id);
            continue;
        }
        let group_index = groups.len();
        group_indexes.insert(target.station_id.clone(), group_index);
        groups.push(TideForecastStationGroup {
            station_id: target.station_id,
            terminal_ids: vec![target.terminal_id],
        });
    }
    groups
}

/// Carry one normalized NOAA hourly prediction.
#[derive(Clone, Debug, PartialEq)]
pub struct TideForecastRecord {
    pub datum: String,
    pub provider: String,
    pub station_id: String,
    pub time: i64,
    pub timezone: String,
    pub water_level_m: Option<f64>,
}

/// Carry the exact terminal-specific bulk-upsert projection.
#[derive(Clone, Debug, PartialEq)]
pub struct TideForecastWrite {
    pub datum: String,
    pub fetched_at: f64,
    pub forecast_for: i64,
    pub provider: String,
    pub station_id: String,
    pub terminal_id: String,
    pub timezone: String,
    pub water_level_m: Option<f64>,
}

/// Dedupe provider hours with first-key order and last-record value semantics.
pub fn tide_forecast_writes(
    terminal_id: &str,
    fetched_at: f64,
    records: Vec<TideForecastRecord>,
) -> Vec<TideForecastWrite> {
    let mut key_indexes = HashMap::<(i64, String), usize>::new();
    let mut unique_records = Vec::<TideForecastRecord>::new();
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
        .map(|record| TideForecastWrite {
            datum: record.datum,
            fetched_at,
            forecast_for: record.time,
            provider: record.provider,
            station_id: record.station_id,
            terminal_id: terminal_id.to_owned(),
            timezone: record.timezone,
            water_level_m: record.water_level_m,
        })
        .collect()
}

/// Provide the Pacific service dates requested from NOAA.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TideForecastDateRange {
    pub end_date: String,
    pub start_date: String,
}

/// Preserve caller-controlled force and TTL inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TideForecastRefreshOptions {
    pub force: bool,
    pub ttl_hours: f64,
}

impl Default for TideForecastRefreshOptions {
    /// Match the unforced three-hour source defaults.
    fn default() -> Self {
        Self {
            force: false,
            ttl_hours: TIDE_FORECAST_DEFAULT_TTL_HOURS,
        }
    }
}

/// Fence one process-local refresh generation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TideForecastRefreshGeneration {
    sequence: u64,
    state_id: u64,
}

/// Fence one provider callback to a station group.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TideForecastStationToken {
    generation: TideForecastRefreshGeneration,
    sequence: u64,
}

/// Fence one terminal write callback to its station barrier.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TideForecastWriteToken {
    generation: TideForecastRefreshGeneration,
    sequence: u64,
}

static NEXT_TIDE_FORECAST_STATE_ID: AtomicU64 = AtomicU64::new(1);

/// Track the successful TTL marker and single in-flight refresh.
pub struct TideForecastRefreshState {
    active_generation: Option<TideForecastRefreshGeneration>,
    last_refresh_at: Option<f64>,
    next_generation: u64,
    state_id: u64,
}

impl TideForecastRefreshState {
    /// Construct the module-level null marker and empty in-flight guard.
    pub fn new() -> Self {
        let state_id = next_tide_forecast_state_id(&NEXT_TIDE_FORECAST_STATE_ID);
        Self {
            active_generation: None,
            last_refresh_at: None,
            next_generation: 1,
            state_id,
        }
    }

    /// Expose the last all-stations-successful refresh time.
    pub const fn last_refresh_at(&self) -> Option<f64> {
        self.last_refresh_at
    }

    /// Report whether a refresh promise currently owns the process-local guard.
    pub const fn is_in_flight(&self) -> bool {
        self.active_generation.is_some()
    }

    /// Release only the exact refresh generation that owns the guard.
    fn release(&mut self, generation: TideForecastRefreshGeneration) -> bool {
        // stale completions cannot clear a replacement refresh owner
        if self.active_generation != Some(generation) {
            return false;
        }
        self.active_generation = None;
        true
    }

    /// validate exact state and generation ownership before a new effect
    fn owns(&self, generation: TideForecastRefreshGeneration) -> bool {
        generation.state_id == self.state_id && self.active_generation == Some(generation)
    }
}

/// allocate one process-unique state identity without mutating on exhaustion
fn next_tide_forecast_state_id(counter: &AtomicU64) -> u64 {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("tide forecast state id space exhausted")
}

impl Default for TideForecastRefreshState {
    /// Preserve the same first generation as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Keep Pacific clock, terminal cache, provider, writes, and telemetry injectable.
pub trait TideForecastRefreshEffects {
    type Error;

    /// Read local Pacific epoch seconds for TTL and `fetchedAt`.
    fn now_epoch_seconds(&mut self) -> f64;

    /// Format the inclusive 16-day Pacific provider range.
    fn forecast_date_range(
        &mut self,
        now_epoch_seconds: f64,
        forecast_days: u8,
    ) -> TideForecastDateRange;

    /// Snapshot current terminal IDs in cache enumeration order.
    fn terminal_ids(&mut self) -> Vec<String>;

    /// Initiate one NOAA station request without awaiting it.
    fn start_station_fetch(
        &mut self,
        station_id: &str,
        date_range: &TideForecastDateRange,
        token: TideForecastStationToken,
    );

    /// Initiate one terminal bulk upsert without awaiting it.
    fn start_terminal_write(
        &mut self,
        terminal_id: &str,
        records: Vec<TideForecastWrite>,
        policy: TideForecastUpsertPolicy,
        token: TideForecastWriteToken,
    );

    /// Record fixed station success telemetry after every target write fulfills.
    fn report_station_success(
        &mut self,
        station_id: &str,
        terminal_ids: &[String],
        provider_hours: usize,
    );

    /// Record fixed station failure telemetry without provider error contents.
    fn report_station_failure(
        &mut self,
        station_id: &str,
        terminal_ids: &[String],
        reason: TideForecastFailureReason,
    );
}

/// Reduce isolated provider, payload, and write failures to fixed telemetry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TideForecastFailureReason {
    Provider,
    EmptyPayload,
    Store,
}

/// Return joined admission, TTL skip, empty completion, or active station work.
pub enum TideForecastRefreshStart {
    Joined(TideForecastJoin),
    Skipped(TideForecastRefreshReport),
    Completed(TideForecastRefreshReport),
    Running(RunningTideForecastRefresh),
}

/// retain opaque single-flight identity until the owner mints a receipt
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TideForecastJoin {
    generation: TideForecastRefreshGeneration,
}

impl TideForecastJoin {
    /// accept only an exact core-minted receipt for this generation
    pub fn observe(
        self,
        receipt: TideForecastCompletionReceipt,
    ) -> Result<TideForecastJoinOutcome, Self> {
        // unrelated state or generation receipts cannot settle this join
        if receipt.generation != self.generation {
            return Err(self);
        }
        Ok(receipt.outcome)
    }
}

/// report exact owner completion or guard abandonment to joined callers
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TideForecastJoinOutcome {
    Completed(TideForecastRefreshReport),
    Abandoned,
}

/// carry only core-minted generation completion identity
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TideForecastCompletionReceipt {
    generation: TideForecastRefreshGeneration,
    outcome: TideForecastJoinOutcome,
}

/// Preserve public refresh counts and TTL skip state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TideForecastRefreshReport {
    pub records_written: usize,
    pub skipped: bool,
}

#[derive(Debug)]
enum TideStationStage {
    Fetching,
    Writing {
        provider_hours: usize,
        records_per_terminal: usize,
        write_tokens: HashSet<TideForecastWriteToken>,
    },
    Terminal {
        records_written: usize,
        succeeded: bool,
    },
}

#[derive(Debug)]
struct TideStationWork {
    group: TideForecastStationGroup,
    stage: TideStationStage,
}

/// Report callback progress, including writes that outlive a rejected station barrier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TideForecastRefreshProgress {
    Ignored,
    Running,
    Completed {
        receipt: TideForecastCompletionReceipt,
        report: TideForecastRefreshReport,
    },
    BackgroundSettled,
}

/// Own parallel station promises and their nested terminal-write barriers.
pub struct RunningTideForecastRefresh {
    completed: bool,
    fetched_at: f64,
    generation: TideForecastRefreshGeneration,
    next_write_token: u64,
    station_tokens: HashMap<TideForecastStationToken, usize>,
    stations: Vec<TideStationWork>,
    write_token_stations: HashMap<TideForecastWriteToken, usize>,
}

impl RunningTideForecastRefresh {
    /// prove exact current station token ownership before provider callback effects
    pub(super) fn owns_station_token(&self, token: TideForecastStationToken) -> bool {
        token.generation == self.generation && self.station_tokens.contains_key(&token)
    }

    /// prove exact current write token ownership before callback observation
    pub(super) fn owns_write_token(&self, token: TideForecastWriteToken) -> bool {
        token.generation == self.generation && self.write_token_stations.contains_key(&token)
    }

    /// report whether already-handed callbacks remain after outer resolution
    pub(super) fn has_unresolved_callbacks(&self) -> bool {
        !self.station_tokens.is_empty() || !self.write_token_stations.is_empty()
    }

    /// prove a core receipt belongs to this exact state-bound generation
    pub(super) fn owns_receipt(&self, receipt: TideForecastCompletionReceipt) -> bool {
        receipt.generation == self.generation
    }

    /// retire one abandoned station callback without starting writes
    pub(super) fn observe_abandoned_station(&mut self, token: TideForecastStationToken) -> bool {
        token.generation == self.generation && self.station_tokens.remove(&token).is_some()
    }

    /// retire one already-handed write callback without telemetry or TTL effects
    pub(super) fn observe_abandoned_write(&mut self, token: TideForecastWriteToken) -> bool {
        token.generation == self.generation && self.write_token_stations.remove(&token).is_some()
    }

    /// release only the exact local guard and mint an opaque abandonment receipt
    pub(super) fn abandon_outer(
        &mut self,
        state: &mut TideForecastRefreshState,
    ) -> Option<TideForecastCompletionReceipt> {
        // a foreign state cannot poison this generation or mint follower proof
        if !state.release(self.generation) {
            return None;
        }
        self.completed = true;
        Some(TideForecastCompletionReceipt {
            generation: self.generation,
            outcome: TideForecastJoinOutcome::Abandoned,
        })
    }

    /// Accept one station provider result and start every target write for nonempty data.
    pub fn complete_station<E: TideForecastRefreshEffects>(
        &mut self,
        token: TideForecastStationToken,
        outcome: Result<Vec<TideForecastRecord>, E::Error>,
        state: &mut TideForecastRefreshState,
        effects: &mut E,
    ) -> TideForecastRefreshProgress {
        // foreign state or generation callbacks cannot cross into store writes
        if token.generation != self.generation || !state.owns(self.generation) {
            return TideForecastRefreshProgress::Ignored;
        }
        let Some(station_index) = self.station_tokens.remove(&token) else {
            return TideForecastRefreshProgress::Ignored;
        };
        let station = &mut self.stations[station_index];
        // only the exact fetching station token may cross into writes
        if !matches!(station.stage, TideStationStage::Fetching) {
            return TideForecastRefreshProgress::Ignored;
        }
        let records = match outcome {
            Ok(records) => records,
            Err(_) => {
                effects.report_station_failure(
                    &station.group.station_id,
                    &station.group.terminal_ids,
                    TideForecastFailureReason::Provider,
                );
                station.stage = TideStationStage::Terminal {
                    records_written: 0,
                    succeeded: false,
                };
                return self.finish_if_ready(state);
            }
        };
        // empty station payloads are isolated failures and start no store writes
        if records.is_empty() {
            effects.report_station_failure(
                &station.group.station_id,
                &station.group.terminal_ids,
                TideForecastFailureReason::EmptyPayload,
            );
            station.stage = TideStationStage::Terminal {
                records_written: 0,
                succeeded: false,
            };
            return self.finish_if_ready(state);
        }
        let provider_hours = records.len();
        let mut write_tokens = HashSet::new();
        let mut records_per_terminal = 0;
        // Promise.all starts every target upsert before awaiting the station barrier
        for terminal_id in &station.group.terminal_ids {
            let writes = tide_forecast_writes(terminal_id, self.fetched_at, records.clone());
            records_per_terminal = writes.len();
            let write_token = TideForecastWriteToken {
                generation: self.generation,
                sequence: self.next_write_token,
            };
            self.next_write_token = self
                .next_write_token
                .checked_add(1)
                .expect("tide forecast write token space exhausted");
            write_tokens.insert(write_token);
            self.write_token_stations.insert(write_token, station_index);
            effects.start_terminal_write(
                terminal_id,
                writes,
                TIDE_FORECAST_UPSERT_POLICY,
                write_token,
            );
        }
        station.stage = TideStationStage::Writing {
            provider_hours,
            records_per_terminal,
            write_tokens,
        };
        TideForecastRefreshProgress::Running
    }

    /// Accept one terminal write result with Promise-all rejection and background semantics.
    pub fn complete_write<E: TideForecastRefreshEffects>(
        &mut self,
        token: TideForecastWriteToken,
        outcome: Result<(), E::Error>,
        state: &mut TideForecastRefreshState,
        effects: &mut E,
    ) -> TideForecastRefreshProgress {
        // separate state instances cannot observe or publish this generation
        if token.generation != self.generation || token.generation.state_id != state.state_id {
            return TideForecastRefreshProgress::Ignored;
        }
        let Some(station_index) = self.write_token_stations.remove(&token) else {
            return TideForecastRefreshProgress::Ignored;
        };
        let station = &mut self.stations[station_index];
        let TideStationStage::Writing {
            provider_hours,
            records_per_terminal,
            write_tokens,
        } = &mut station.stage
        else {
            return if self.completed {
                TideForecastRefreshProgress::BackgroundSettled
            } else {
                TideForecastRefreshProgress::Ignored
            };
        };
        // duplicated callbacks cannot affect station completion
        if !write_tokens.remove(&token) {
            return TideForecastRefreshProgress::Ignored;
        }
        // first rejected write immediately rejects this station Promise.all
        if outcome.is_err() {
            effects.report_station_failure(
                &station.group.station_id,
                &station.group.terminal_ids,
                TideForecastFailureReason::Store,
            );
            station.stage = TideStationStage::Terminal {
                records_written: 0,
                succeeded: false,
            };
            return self.finish_if_ready(state);
        }
        // fulfilled writes wait for every target in this station
        if !write_tokens.is_empty() {
            return TideForecastRefreshProgress::Running;
        }
        let records_written = *records_per_terminal * station.group.terminal_ids.len();
        effects.report_station_success(
            &station.group.station_id,
            &station.group.terminal_ids,
            *provider_hours,
        );
        station.stage = TideStationStage::Terminal {
            records_written,
            succeeded: true,
        };
        self.finish_if_ready(state)
    }

    /// Complete the outer station barrier and advance TTL only on total success.
    fn finish_if_ready(
        &mut self,
        state: &mut TideForecastRefreshState,
    ) -> TideForecastRefreshProgress {
        // Promise.all remains pending while any station fetch or write barrier is active
        if self
            .stations
            .iter()
            .any(|station| !matches!(station.stage, TideStationStage::Terminal { .. }))
        {
            return TideForecastRefreshProgress::Running;
        }
        // late background callbacks cannot publish a second outer result
        if self.completed {
            return TideForecastRefreshProgress::BackgroundSettled;
        }
        self.completed = true;
        let mut records_written = 0;
        let mut all_stations_succeeded = !self.stations.is_empty();
        // aggregate only station results visible to the resolved outer barrier
        for station in &self.stations {
            let TideStationStage::Terminal {
                records_written: station_records,
                succeeded,
            } = station.stage
            else {
                unreachable!("checked terminal tide station state");
            };
            records_written += station_records;
            all_stations_succeeded &= succeeded;
        }
        // only a nonempty all-successful refresh advances the three-hour TTL marker
        if all_stations_succeeded {
            state.last_refresh_at = Some(self.fetched_at);
        }
        state.release(self.generation);
        let report = TideForecastRefreshReport {
            records_written,
            skipped: false,
        };
        TideForecastRefreshProgress::Completed {
            receipt: TideForecastCompletionReceipt {
                generation: self.generation,
                outcome: TideForecastJoinOutcome::Completed(report),
            },
            report,
        }
    }
}

/// Start or join the process-local tide forecast refresh.
pub fn start_tide_forecast_refresh<E: TideForecastRefreshEffects>(
    state: &mut TideForecastRefreshState,
    options: TideForecastRefreshOptions,
    effects: &mut E,
) -> TideForecastRefreshStart {
    // overlapping callers await the same source promise and initiate no new effects
    if let Some(generation) = state.active_generation {
        return TideForecastRefreshStart::Joined(TideForecastJoin { generation });
    }
    let generation = TideForecastRefreshGeneration {
        sequence: state.next_generation,
        state_id: state.state_id,
    };
    state.next_generation = state
        .next_generation
        .checked_add(1)
        .expect("tide forecast refresh generation space exhausted");
    state.active_generation = Some(generation);
    let now = effects.now_epoch_seconds();
    let should_skip = !options.force
        && state
            .last_refresh_at
            .is_some_and(|last_refresh| (now - last_refresh) / 3_600.0 < options.ttl_hours);
    // unforced work inside the TTL performs no date, terminal, provider, or store effects
    if should_skip {
        state.release(generation);
        return TideForecastRefreshStart::Skipped(TideForecastRefreshReport {
            records_written: 0,
            skipped: true,
        });
    }
    let date_range = effects.forecast_date_range(now, TIDE_FORECAST_DAYS);
    let groups = group_tide_forecast_targets(tide_forecast_targets(effects.terminal_ids()));
    // an empty station Promise.all resolves without advancing the TTL marker
    if groups.is_empty() {
        state.release(generation);
        return TideForecastRefreshStart::Completed(TideForecastRefreshReport {
            records_written: 0,
            skipped: false,
        });
    }
    let mut stations = Vec::with_capacity(groups.len());
    let mut station_tokens = HashMap::with_capacity(groups.len());
    // station fetch promises start in first-station encounter order
    for (station_index, group) in groups.into_iter().enumerate() {
        let token = TideForecastStationToken {
            generation,
            sequence: (station_index as u64) + 1,
        };
        effects.start_station_fetch(&group.station_id, &date_range, token);
        station_tokens.insert(token, station_index);
        stations.push(TideStationWork {
            group,
            stage: TideStationStage::Fetching,
        });
    }
    TideForecastRefreshStart::Running(RunningTideForecastRefresh {
        completed: false,
        fetched_at: now,
        generation,
        next_write_token: 1,
        station_tokens,
        stations,
        write_token_stations: HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CONTRACT_SOURCE: &str = include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_SOURCE: &str = include_str!("../../../server/lib/tides/updateForecasts.ts");
    const STATION_SOURCE: &str = include_str!("../../../server/lib/tides/stations.ts");

    // prove reviewed mapping, unknown filtering, and first-station grouping order
    #[test]
    fn terminal_targets_group_by_station_in_cache_order() {
        let targets = tide_forecast_targets(vec![
            "7".to_owned(),
            "missing".to_owned(),
            "9".to_owned(),
            "1".to_owned(),
        ]);
        assert_eq!(
            group_tide_forecast_targets(targets),
            vec![
                TideForecastStationGroup {
                    station_id: "9447130".to_owned(),
                    terminal_ids: vec!["7".to_owned(), "9".to_owned()],
                },
                TideForecastStationGroup {
                    station_id: "9444900".to_owned(),
                    terminal_ids: vec!["1".to_owned()],
                },
            ]
        );
        assert!(STATION_SOURCE.contains("const TERMINAL_TIDE_STATIONS"));
        assert!(STATION_SOURCE.contains("groupTideTargetsByStation"));
    }

    // prove dedupe retains first key order while later provider records replace values
    #[test]
    fn terminal_write_projection_dedupes_hour_provider_keys() {
        let writes = tide_forecast_writes(
            "7",
            100.0,
            vec![record(10, -0.2), record(11, 0.1), record(10, -0.3)],
        );
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].forecast_for, 10);
        assert_eq!(writes[0].water_level_m, Some(-0.3));
        assert_eq!(writes[1].forecast_for, 11);
        assert_eq!(writes[0].terminal_id, "7");
        assert_eq!(
            TIDE_FORECAST_UPSERT_POLICY.conflict_fields,
            ["terminalId", "forecastFor", "provider"]
        );
        assert!(NODE_SOURCE.contains("recordsByKey.set"));
        assert!(
            NODE_SOURCE
                .contains("conflictAttributes: [\"terminalId\", \"forecastFor\", \"provider\"]")
        );
    }

    // prove same-station terminals share one provider fetch and each publish unique hours
    #[test]
    fn shared_station_fetches_once_and_counts_every_terminal_write() {
        let mut state = TideForecastRefreshState::new();
        let mut effects = Effects::new(vec!["7", "9"]);
        let TideForecastRefreshStart::Running(mut running) = start_tide_forecast_refresh(
            &mut state,
            TideForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("mapped station must start");
        };
        assert_eq!(effects.fetches.len(), 1);
        let station_token = effects.fetches[0].2;
        assert_eq!(
            running.complete_station(
                station_token,
                Ok::<_, &'static str>(vec![record(10, -0.2), record(10, -0.3), record(11, 0.1)]),
                &mut state,
                &mut effects,
            ),
            TideForecastRefreshProgress::Running
        );
        assert_eq!(effects.writes.len(), 2);
        assert_eq!(effects.writes[0].1.len(), 2);
        assert_eq!(effects.writes[0].1[0].water_level_m, Some(-0.3));
        let write_tokens = effects.write_tokens();
        assert_eq!(
            running.complete_write(
                write_tokens[1],
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects
            ),
            TideForecastRefreshProgress::Running
        );
        assert!(matches!(
            running.complete_write(
                write_tokens[0],
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects
            ),
            TideForecastRefreshProgress::Completed {
                report: TideForecastRefreshReport {
                    records_written: 4,
                    skipped: false
                },
                ..
            }
        ));
        assert_eq!(state.last_refresh_at(), Some(1_800_000_000.0));
        assert!(!state.is_in_flight());
        assert_eq!(effects.successes, vec![("9447130", 3)]);
    }

    // prove any station failure preserves successful counts but forbids TTL advancement
    #[test]
    fn station_failures_are_isolated_and_leave_refresh_retryable() {
        let mut state = TideForecastRefreshState::new();
        let mut effects = Effects::new(vec!["7", "1"]);
        let TideForecastRefreshStart::Running(mut running) = start_tide_forecast_refresh(
            &mut state,
            TideForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("two stations must start");
        };
        let station_tokens = effects.station_tokens();
        assert_eq!(
            running.complete_station::<Effects>(
                station_tokens[0],
                Err("provider failed"),
                &mut state,
                &mut effects,
            ),
            TideForecastRefreshProgress::Running
        );
        assert_eq!(
            running.complete_station(
                station_tokens[1],
                Ok::<_, &'static str>(vec![record(10, -0.2)]),
                &mut state,
                &mut effects,
            ),
            TideForecastRefreshProgress::Running
        );
        let write_token = effects.write_tokens()[0];
        assert!(matches!(
            running.complete_write(
                write_token,
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects
            ),
            TideForecastRefreshProgress::Completed {
                report: TideForecastRefreshReport {
                    records_written: 1,
                    skipped: false
                },
                ..
            }
        ));
        assert_eq!(state.last_refresh_at(), None);
        assert!(!state.is_in_flight());
        assert_eq!(
            effects.failures,
            vec![("9447130", TideForecastFailureReason::Provider)]
        );
    }

    // prove first write rejection resolves refresh while sibling writes remain background work
    #[test]
    fn write_failure_releases_refresh_without_cancelling_sibling_write() {
        let mut state = TideForecastRefreshState::new();
        let mut effects = Effects::new(vec!["7", "9"]);
        let TideForecastRefreshStart::Running(mut running) = start_tide_forecast_refresh(
            &mut state,
            TideForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("shared station must start");
        };
        let station_token = effects.station_tokens()[0];
        running.complete_station(
            station_token,
            Ok::<_, &'static str>(vec![record(10, -0.2)]),
            &mut state,
            &mut effects,
        );
        let write_tokens = effects.write_tokens();
        assert!(matches!(
            running.complete_write(
                write_tokens[0],
                Err("write failed"),
                &mut state,
                &mut effects
            ),
            TideForecastRefreshProgress::Completed {
                report: TideForecastRefreshReport {
                    records_written: 0,
                    skipped: false
                },
                ..
            }
        ));
        assert!(!state.is_in_flight());
        assert_eq!(
            running.complete_write(
                write_tokens[1],
                Ok::<_, &'static str>(()),
                &mut state,
                &mut effects
            ),
            TideForecastRefreshProgress::BackgroundSettled
        );
        assert_eq!(state.last_refresh_at(), None);
    }

    // prove single-flight joining, TTL skip, and manual force precedence
    #[test]
    fn overlap_ttl_and_force_guards_match_source_order() {
        let mut state = TideForecastRefreshState::new();
        let mut effects = Effects::new(vec!["7"]);
        let TideForecastRefreshStart::Running(mut running) = start_tide_forecast_refresh(
            &mut state,
            TideForecastRefreshOptions::default(),
            &mut effects,
        ) else {
            panic!("first refresh must start");
        };
        let TideForecastRefreshStart::Joined(join) = start_tide_forecast_refresh(
            &mut state,
            TideForecastRefreshOptions {
                force: true,
                ttl_hours: 3.0,
            },
            &mut effects,
        ) else {
            panic!("overlap must return an opaque join");
        };
        assert_eq!(effects.clock_reads, 1);
        let station_token = effects.station_tokens()[0];
        running.complete_station(
            station_token,
            Ok::<_, &'static str>(vec![record(10, -0.2)]),
            &mut state,
            &mut effects,
        );
        let write_token = effects.write_tokens()[0];
        let TideForecastRefreshProgress::Completed { receipt, report } = running.complete_write(
            write_token,
            Ok::<_, &'static str>(()),
            &mut state,
            &mut effects,
        ) else {
            panic!("owner completion must mint one opaque receipt");
        };
        assert_eq!(
            join.observe(receipt),
            Ok(TideForecastJoinOutcome::Completed(report))
        );

        effects.now = 1_800_003_600.0;
        assert!(matches!(
            start_tide_forecast_refresh(
                &mut state,
                TideForecastRefreshOptions::default(),
                &mut effects,
            ),
            TideForecastRefreshStart::Skipped(TideForecastRefreshReport {
                records_written: 0,
                skipped: true,
            })
        ));
        let prior_fetches = effects.fetches.len();
        assert!(matches!(
            start_tide_forecast_refresh(
                &mut state,
                TideForecastRefreshOptions {
                    force: true,
                    ttl_hours: 3.0,
                },
                &mut effects,
            ),
            TideForecastRefreshStart::Running(_)
        ));
        assert_eq!(effects.fetches.len(), prior_fetches + 1);
        assert!(NODE_SOURCE.contains("if (inFlightRefresh)"));
        assert!(ADMIN_SOURCE.contains("await updateTideForecasts({ force: true });"));
    }

    // prove nested cadence and manual lease contracts remain unchanged
    #[test]
    fn metadata_matches_nested_and_admin_operation_contracts() {
        assert_eq!(TIDE_FORECAST_DAYS, 16);
        assert_eq!(TIDE_FORECAST_DEFAULT_TTL_HOURS, 3.0);
        assert_eq!(TIDE_FORECAST_NESTED_CADENCE_MS, 3_600_000);
        assert_eq!(TIDE_FORECAST_REGISTRY_LEASE_MS, 900_000);
        assert!(CONTRACT_SOURCE.contains("id: \"job.tide-forecast-refresh\""));
        assert!(
            CONTRACT_SOURCE
                .contains("nested best-effort refresh uses a process-local overlap/rate guard")
        );
        assert!(
            CONTRACT_SOURCE
                .contains("after each short WSF refresh finally block when one hour elapsed")
        );
    }

    // prove caught exhaustion cannot wrap or mutate the shared identity counter
    #[test]
    fn state_identity_exhaustion_leaves_atomic_value_unchanged() {
        let counter = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_tide_forecast_state_id(&counter), u64::MAX - 1);
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
        assert!(std::panic::catch_unwind(|| next_tide_forecast_state_id(&counter)).is_err());
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }

    struct Effects {
        clock_reads: usize,
        failures: Vec<(&'static str, TideForecastFailureReason)>,
        fetches: Vec<(String, TideForecastDateRange, TideForecastStationToken)>,
        now: f64,
        successes: Vec<(&'static str, usize)>,
        terminal_ids: Vec<String>,
        writes: Vec<(String, Vec<TideForecastWrite>, TideForecastWriteToken)>,
    }

    impl Effects {
        /// Construct one terminal-cache and clock fixture.
        fn new(terminal_ids: Vec<&str>) -> Self {
            Self {
                clock_reads: 0,
                failures: Vec::new(),
                fetches: Vec::new(),
                now: 1_800_000_000.0,
                successes: Vec::new(),
                terminal_ids: terminal_ids.into_iter().map(str::to_owned).collect(),
                writes: Vec::new(),
            }
        }

        /// Snapshot station tokens in initiation order.
        fn station_tokens(&self) -> Vec<TideForecastStationToken> {
            self.fetches.iter().map(|fetch| fetch.2).collect()
        }

        /// Snapshot terminal write tokens in initiation order.
        fn write_tokens(&self) -> Vec<TideForecastWriteToken> {
            self.writes.iter().map(|write| write.2).collect()
        }
    }

    impl TideForecastRefreshEffects for Effects {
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
        ) -> TideForecastDateRange {
            assert_eq!(forecast_days, 16);
            TideForecastDateRange {
                end_date: "2027-01-29".to_owned(),
                start_date: "2027-01-14".to_owned(),
            }
        }

        /// Return current terminal IDs without a model import.
        fn terminal_ids(&mut self) -> Vec<String> {
            self.terminal_ids.clone()
        }

        /// Capture one NOAA station request without network access.
        fn start_station_fetch(
            &mut self,
            station_id: &str,
            date_range: &TideForecastDateRange,
            token: TideForecastStationToken,
        ) {
            self.fetches
                .push((station_id.to_owned(), date_range.clone(), token));
        }

        /// Capture one terminal upsert without database access.
        fn start_terminal_write(
            &mut self,
            terminal_id: &str,
            records: Vec<TideForecastWrite>,
            policy: TideForecastUpsertPolicy,
            token: TideForecastWriteToken,
        ) {
            assert_eq!(policy, TIDE_FORECAST_UPSERT_POLICY);
            self.writes.push((terminal_id.to_owned(), records, token));
        }

        /// Capture fixed success telemetry.
        fn report_station_success(
            &mut self,
            station_id: &str,
            _terminal_ids: &[String],
            provider_hours: usize,
        ) {
            self.successes
                .push((static_station(station_id), provider_hours));
        }

        /// Capture fixed failure telemetry.
        fn report_station_failure(
            &mut self,
            station_id: &str,
            _terminal_ids: &[String],
            reason: TideForecastFailureReason,
        ) {
            self.failures.push((static_station(station_id), reason));
        }
    }

    /// Construct one normalized NOAA record fixture.
    fn record(time: i64, water_level_m: f64) -> TideForecastRecord {
        TideForecastRecord {
            datum: "MLLW".to_owned(),
            provider: "noaa-coops".to_owned(),
            station_id: "9447130".to_owned(),
            time,
            timezone: "America/Los_Angeles".to_owned(),
            water_level_m: Some(water_level_m),
        }
    }

    /// Retain known station fixtures for exact telemetry assertions.
    fn static_station(station_id: &str) -> &'static str {
        match station_id {
            "9444900" => "9444900",
            "9447130" => "9447130",
            _ => panic!("unexpected station fixture"),
        }
    }
}
