use std::rc::Rc;

use super::*;
use crate::jobs::{
    wsf_terminal_model_cache::{
        WsfTerminalModelCache, WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection,
    },
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord, WsfTerminalLocationOrder,
        WsfTerminalTextPresence,
    },
};

const TIDE_SOURCE: &str = include_str!("../../../server/lib/tides/backfill.ts");
const WEATHER_SOURCE: &str = include_str!("../../../server/lib/weather/backfill.ts");
const TIDE_SCRIPT_SOURCE: &str = include_str!("../../../server/scripts/backfillTides.ts");
const WEATHER_SCRIPT_SOURCE: &str = include_str!("../../../server/scripts/backfillWeather.ts");

type Cache = WsfTerminalModelCache<(), (), ()>;

#[derive(Default)]
struct NoOverride;

impl WsfTerminalOverrideAuthority<(), ()> for NoOverride {
    type Error = &'static str;

    /// Keep provider coordinates while exercising the actual terminal cache owner.
    fn terminal_override(
        &mut self,
        _terminal_id: &str,
        _record: Rc<TerminalCacheRecord<(), ()>>,
    ) -> Result<Option<WsfTerminalOverrideProjection<(), ()>>, Self::Error> {
        Ok(None)
    }
}

/// Build one complete terminal record for the actual ordered cache.
fn terminal_record(id: &str, latitude: f64, longitude: f64) -> TerminalCacheRecord<(), ()> {
    TerminalCacheRecord {
        abbreviation: id.to_owned(),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: false,
        has_waiting_room: false,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Absent,
            airport: String::new(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: String::new(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Value(latitude),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Absent,
            line_one: WsfTerminalTextPresence::Absent,
            line_two: WsfTerminalTextPresence::Absent,
            state: WsfTerminalTextPresence::Absent,
            zip: WsfTerminalTextPresence::Absent,
        },
        location_link: WsfTerminalTextPresence::Absent,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Value(longitude),
        name: id.to_owned(),
        terminal_url: String::new(),
        wait_times: Vec::new(),
    }
}

/// Seed numeric terminal keys through the existing JavaScript-order cache.
fn terminal_cache(ids: &[&str]) -> Cache {
    let mut cache = Cache::new();
    let mut authority = NoOverride;
    // insertion order is intentionally different from numeric own-key order
    for (index, id) in ids.iter().enumerate() {
        cache
            .get_or_create(
                terminal_record(id, 47.0 + index as f64, -122.0 - index as f64),
                &mut authority,
            )
            .expect("fixture terminal saves");
    }
    cache
}

/// Build one tide DTO with a value that reveals duplicate replacement.
fn tide_record(time: f64, water_level_m: f64) -> NoaaTideRecord {
    NoaaTideRecord {
        datum: "MLLW",
        provider: NOAA_TIDE_PROVIDER,
        station_id: "9447130".to_owned(),
        time,
        timezone: "America/Los_Angeles",
        water_level_m: Some(water_level_m),
    }
}

/// Build one weather DTO with a value that reveals duplicate replacement.
fn weather_record(time: f64, temperature_c: f64) -> OpenMeteoWeatherRecord {
    OpenMeteoWeatherRecord {
        cloud_cover_percent: Some(50.0),
        latitude: 47.0,
        longitude: -122.0,
        precipitation_mm: Some(0.0),
        provider: OPEN_METEO_PROVIDER,
        temperature_c: Some(temperature_c),
        time,
        timezone: Some("America/Los_Angeles".to_owned()),
        wind_gust_kmh: Some(20.0),
        wind_speed_kmh: Some(10.0),
    }
}

#[derive(Default)]
struct TideFixturePort {
    calls: Vec<String>,
    traces: Vec<TideBackfillTrace>,
    writes: Vec<(String, Vec<NoaaTideRecord>)>,
}

impl HistoricalBackfillRangePort for TideFixturePort {
    type Error = &'static str;

    /// Return one fixed source minimum while recording order.
    fn oldest_crossing_departure_seconds(&mut self) -> Result<Option<f64>, Self::Error> {
        self.calls.push("range:min".to_owned());
        Ok(Some(1_767_268_800.0))
    }

    /// Return one fixed source maximum while recording order.
    fn newest_crossing_departure_seconds(&mut self) -> Result<Option<f64>, Self::Error> {
        self.calls.push("range:max".to_owned());
        Ok(Some(1_767_268_800.0))
    }
}

impl TideHistoricalBackfillPort for TideFixturePort {
    /// Mark only terminal one as complete for the one-day fixture.
    fn count_existing_tide_hours(
        &mut self,
        intent: TideCoverageCountIntent<'_>,
    ) -> Result<u64, Self::Error> {
        self.calls.push(format!("count:{}", intent.terminal_id));
        Ok(if matches!(intent.terminal_id, "1" | "9") {
            24
        } else {
            0
        })
    }

    /// Return one duplicate-last station fixture.
    fn fetch_tides(
        &mut self,
        intent: TideBackfillFetchIntent<'_>,
    ) -> Result<Vec<NoaaTideRecord>, Self::Error> {
        self.calls.push(format!("fetch:{}", intent.station_id));
        Ok(vec![
            tide_record(10.0, 1.0),
            tide_record(11.0, 2.0),
            tide_record(10.0, 3.0),
        ])
    }

    /// Freeze each held tide write for assertions.
    fn upsert_tides(&mut self, intent: TideBackfillUpsertIntent<'_>) -> Result<(), Self::Error> {
        assert_eq!(intent.policy, TIDE_OBSERVATION_UPSERT_POLICY);
        self.calls.push(format!("upsert:{}", intent.terminal_id));
        self.writes
            .push((intent.terminal_id.to_owned(), intent.records.to_vec()));
        Ok(())
    }

    /// Freeze each held tide log decision for assertions.
    fn observe_tide_trace(&mut self, trace: TideBackfillTrace) {
        self.calls.push(match &trace {
            TideBackfillTrace::Complete { .. } => "trace:complete".to_owned(),
            TideBackfillTrace::Skipped { .. } => "trace:skipped".to_owned(),
        });
        self.traces.push(trace);
    }
}

#[derive(Default)]
struct WeatherFixturePort {
    calls: Vec<String>,
    traces: Vec<WeatherBackfillTrace>,
    writes: Vec<(String, Vec<OpenMeteoWeatherRecord>)>,
}

impl HistoricalBackfillRangePort for WeatherFixturePort {
    type Error = &'static str;

    /// Return one fixed source minimum while recording order.
    fn oldest_crossing_departure_seconds(&mut self) -> Result<Option<f64>, Self::Error> {
        self.calls.push("range:min".to_owned());
        Ok(Some(1_767_268_800.0))
    }

    /// Return one fixed source maximum while recording order.
    fn newest_crossing_departure_seconds(&mut self) -> Result<Option<f64>, Self::Error> {
        self.calls.push("range:max".to_owned());
        Ok(Some(1_767_268_800.0))
    }
}

impl WeatherHistoricalBackfillPort for WeatherFixturePort {
    /// Mark only terminal one as complete for the one-day fixture.
    fn count_existing_weather_hours(
        &mut self,
        intent: WeatherCoverageCountIntent<'_>,
    ) -> Result<u64, Self::Error> {
        assert!(intent.require_wind_gust);
        self.calls.push(format!("count:{}", intent.terminal_id));
        Ok(if intent.terminal_id == "1" { 24 } else { 0 })
    }

    /// Return duplicates for terminal seven and no rows for terminal nine.
    fn fetch_weather(
        &mut self,
        intent: WeatherBackfillFetchIntent<'_>,
    ) -> Result<Vec<OpenMeteoWeatherRecord>, Self::Error> {
        let terminal = if intent.latitude == 47.0 {
            "7"
        } else if intent.latitude == 48.0 {
            "1"
        } else {
            "9"
        };
        self.calls.push(format!("fetch:{terminal}"));
        // the final numeric target proves empty completion remains observable
        if terminal == "9" {
            return Ok(Vec::new());
        }
        Ok(vec![
            weather_record(10.0, 1.0),
            weather_record(11.0, 2.0),
            weather_record(10.0, 3.0),
        ])
    }

    /// Freeze each held weather write for assertions.
    fn upsert_weather(
        &mut self,
        intent: WeatherBackfillUpsertIntent<'_>,
    ) -> Result<(), Self::Error> {
        assert_eq!(intent.policy, WEATHER_OBSERVATION_UPSERT_POLICY);
        self.calls.push(format!("upsert:{}", intent.terminal_id));
        self.writes
            .push((intent.terminal_id.to_owned(), intent.records.to_vec()));
        Ok(())
    }

    /// Freeze each held weather log decision for assertions.
    fn observe_weather_trace(&mut self, trace: WeatherBackfillTrace) {
        self.calls.push(match &trace {
            WeatherBackfillTrace::Complete { terminal_id, .. } => {
                format!("trace:complete:{terminal_id}")
            }
            WeatherBackfillTrace::Skipped { terminal_id, .. } => {
                format!("trace:skipped:{terminal_id}")
            }
        });
        self.traces.push(trace);
    }
}

/// Match spring and fall Luxon chunk coverage from the frozen source fixture.
#[test]
fn pacific_chunks_match_source_dst_coverage_and_fail_closed() {
    let mut calendar = HistoricalBackfillPacificCalendar::default();
    let spring = calendar
        .date_chunks(1_772_971_200.0, 1_773_057_600.0, 2.0)
        .expect("reviewed spring dates");
    assert_eq!(spring.len(), 1);
    assert_eq!(spring[0].start_date, "2026-03-08");
    assert_eq!(spring[0].end_date, "2026-03-09");
    assert_eq!(spring[0].expected_hours, 47);
    let fall = calendar
        .date_chunks(1_793_534_400.0, 1_793_620_800.0, 2.0)
        .expect("reviewed fall dates");
    assert_eq!(fall[0].expected_hours, 49);
    // every nonpositive, fractional, or nonfinite step is rejected before iteration
    for invalid in [0.0, -1.0, 0.5, f64::INFINITY, f64::NAN] {
        assert!(matches!(
            calendar.date_chunks(1_772_971_200.0, 1_773_057_600.0, invalid),
            Err(HistoricalBackfillCalendarError::InvalidChunkDays(_))
        ));
    }
    assert!(TIDE_SOURCE.contains("expectedHours: Math.round"));
    assert!(WEATHER_SOURCE.contains("expectedHours: Math.round"));
}

/// Differentially match station order, coverage, fetch, dedupe, and report criteria.
#[test]
fn tide_pipeline_matches_actual_source_fixture() {
    let cache = terminal_cache(&["7", "1", "9"]);
    let mut port = TideFixturePort::default();
    let report = backfill_tide_observations(
        &cache.read_view(),
        TideBackfillInput {
            chunk_days: Some(1.0),
            dry_run: false,
        },
        &mut port,
    )
    .expect("held tide fixture");
    assert_eq!(
        report
            .chunks
            .iter()
            .map(|chunk| (chunk.station_id.as_str(), chunk.terminal_ids.as_slice()))
            .collect::<Vec<_>>(),
        vec![
            ("9444900", &["1".to_owned()][..]),
            ("9447130", &["7".to_owned(), "9".to_owned()][..]),
        ]
    );
    assert_eq!(report.records_written, 2);
    assert_eq!(report.skipped_chunks, 1);
    assert_eq!(port.writes.len(), 1);
    assert_eq!(port.writes[0].0, "7");
    assert_eq!(port.writes[0].1[0].time, 10.0);
    assert_eq!(port.writes[0].1[0].water_level_m, Some(3.0));
    assert_eq!(port.writes[0].1[1].time, 11.0);
    assert_eq!(
        port.calls,
        [
            "range:min",
            "range:max",
            "count:1",
            "trace:skipped",
            "count:7",
            "count:9",
            "fetch:9447130",
            "upsert:7",
            "trace:complete",
        ]
    );
    assert!(TIDE_SOURCE.contains("for (const [stationId, targets] of targetsByStation)"));
    assert!(TIDE_SOURCE.contains("recordsByKey.set"));
    assert!(TIDE_SOURCE.contains("missingTerminalIds.length === 0"));
}

/// Differentially match terminal order, gust coverage, empty writes, and reports.
#[test]
fn weather_pipeline_matches_actual_source_fixture() {
    let cache = terminal_cache(&["7", "1", "9"]);
    let mut port = WeatherFixturePort::default();
    let report = backfill_weather_observations(
        &cache.read_view(),
        WeatherBackfillInput {
            chunk_days: Some(1.0),
            dry_run: false,
        },
        &mut port,
    )
    .expect("held weather fixture");
    assert_eq!(
        report
            .chunks
            .iter()
            .map(|chunk| chunk.terminal_id.as_str())
            .collect::<Vec<_>>(),
        ["1", "7", "9"]
    );
    assert_eq!(report.records_written, 2);
    assert_eq!(report.skipped_chunks, 1);
    assert_eq!(port.writes.len(), 1);
    assert_eq!(port.writes[0].0, "7");
    assert_eq!(port.writes[0].1[0].temperature_c, Some(3.0));
    assert_eq!(
        port.calls,
        [
            "range:min",
            "range:max",
            "count:1",
            "trace:skipped:1",
            "count:7",
            "fetch:7",
            "upsert:7",
            "trace:complete:7",
            "count:9",
            "fetch:9",
            "trace:complete:9",
        ]
    );
    assert!(WEATHER_SOURCE.contains("Object.values(Terminal.getAll())"));
    assert!(WEATHER_SOURCE.contains("windGustKmh: { [Op.not]: null }"));
    assert!(WEATHER_SOURCE.contains("recordsByKey.set"));
}

/// Prove dry-run reports precede and suppress every coverage/provider/write effect.
#[test]
fn dry_run_guards_all_effects_after_range_reads() {
    let cache = terminal_cache(&["7", "1", "9"]);
    let mut tide = TideFixturePort::default();
    let tide_report = backfill_tide_observations(
        &cache.read_view(),
        TideBackfillInput {
            chunk_days: Some(1.0),
            dry_run: true,
        },
        &mut tide,
    )
    .expect("tide dry run");
    assert_eq!(tide.calls, ["range:min", "range:max"]);
    assert_eq!(tide_report.chunks.len(), 2);
    let mut weather = WeatherFixturePort::default();
    let weather_report = backfill_weather_observations(
        &cache.read_view(),
        WeatherBackfillInput {
            chunk_days: Some(1.0),
            dry_run: true,
        },
        &mut weather,
    )
    .expect("weather dry run");
    assert_eq!(weather.calls, ["range:min", "range:max"]);
    assert_eq!(weather_report.chunks.len(), 3);
    assert!(TIDE_SOURCE.contains("chunks.push({ ...chunk, stationId, terminalIds })"));
    assert!(WEATHER_SOURCE.contains("chunks.push({"));
}

/// Preserve duplicate-last values and first-key order for signed zero and NaN.
#[test]
fn duplicate_last_map_semantics_match_javascript_number_keys() {
    let tide = dedupe_tide_records(vec![
        tide_record(-0.0, 1.0),
        tide_record(2.0, 2.0),
        tide_record(0.0, 3.0),
        tide_record(f64::NAN, 4.0),
        tide_record(f64::NAN, 5.0),
    ]);
    assert_eq!(tide.len(), 3);
    assert_eq!(tide[0].water_level_m, Some(3.0));
    assert_eq!(tide[1].time, 2.0);
    assert_eq!(tide[2].water_level_m, Some(5.0));
    let weather = dedupe_weather_records(vec![
        weather_record(1.0, 1.0),
        weather_record(2.0, 2.0),
        weather_record(1.0, 3.0),
    ]);
    assert_eq!(weather[0].temperature_c, Some(3.0));
    assert_eq!(weather[1].time, 2.0);
}

/// Match both direct scripts without selecting process or database effects.
#[test]
fn direct_script_plans_match_actual_controls() {
    let tide = plan_tide_backfill_script(&[
        "node".to_owned(),
        "--dry-run".to_owned(),
        "--chunk-days=0x10".to_owned(),
        "--chunk-days=2".to_owned(),
    ])
    .expect("safe tide controls");
    assert_eq!(tide.chunk_days, Some(16.0));
    assert!(tide.dry_run);
    assert_eq!(tide.seed, HistoricalBackfillSeedIntent::HydrateWsfSeed);
    assert_eq!(
        tide.close_database,
        HistoricalBackfillDatabaseCloseIntent::Finally
    );
    let weather = plan_weather_backfill_script(&["--dry-run".to_owned()]);
    assert!(weather.dry_run);
    assert_eq!(
        weather.seed,
        HistoricalBackfillSeedIntent::InitializeWsfSeed
    );
    assert_eq!(
        weather.close_database,
        HistoricalBackfillDatabaseCloseIntent::None
    );
    // source Number parsing precedes the range guard; only chunk construction rejects zero
    assert_eq!(
        plan_tide_backfill_script(&["--chunk-days=0".to_owned()])
            .unwrap()
            .chunk_days,
        Some(0.0)
    );
    assert!(TIDE_SCRIPT_SOURCE.contains("arg.startsWith(\"--chunk-days=\")"));
    assert!(TIDE_SCRIPT_SOURCE.contains(".finally(async () =>"));
    assert!(!WEATHER_SCRIPT_SOURCE.contains("db.close"));
}

use crate::jobs::wsf_seed::{WsfSeedRecord, WsfSeedTerminalRelations};
use std::{
    cell::RefCell,
    future::ready,
    task::{Context, Poll, Waker},
};

/// settle the inert lifecycle future without a physical database or runtime
fn settle<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture must settle immediately"),
    }
}

/// retain source seed function observations over a held fixture directory
struct CommandSeed {
    trace: Rc<RefCell<Vec<&'static str>>>,
    ids: Vec<String>,
    fail_purge: bool,
}
impl WsfSeedEffects for CommandSeed {
    type Camera = ();
    type CameraData = ();
    type Cameras = ();
    type Error = &'static str;
    type Mates = ();
    type Route = ();
    type RouteData = ();
    type Routes = ();
    type Terminal = String;
    type TerminalData = ();
    /// observe the actual initial seed pass before any backfill effects
    fn seed_cameras(&mut self) -> Vec<WsfSeedRecord<()>> {
        self.trace.borrow_mut().push("seed");
        vec![]
    }
    /// this fixture has no new camera rows
    fn get_or_create_camera(&mut self, _: &WsfSeedRecord<()>) -> Result<((), bool), Self::Error> {
        Err("unexpected camera")
    }
    /// this fixture has no camera update
    fn update_camera(&mut self, _: &mut (), _: &()) -> Result<(), Self::Error> {
        Err("unexpected camera update")
    }
    /// this fixture has no camera save
    fn save_camera(&mut self, _: &mut ()) -> Result<(), Self::Error> {
        Err("unexpected camera save")
    }
    /// preserve empty base route hydration
    fn seed_routes(&mut self) -> Vec<WsfSeedRecord<()>> {
        vec![]
    }
    /// this fixture has no new route row
    fn get_or_create_route(&mut self, _: &WsfSeedRecord<()>) -> Result<((), bool), Self::Error> {
        Err("unexpected route")
    }
    /// this fixture has no route update
    fn update_route(&mut self, _: &mut (), _: &()) -> Result<(), Self::Error> {
        Err("unexpected route update")
    }
    /// this fixture has no route save
    fn save_route(&mut self, _: &mut ()) -> Result<(), Self::Error> {
        Err("unexpected route save")
    }
    /// existing terminal cache already owns the fixture's terminal identities
    fn seed_terminals(&mut self) -> Vec<WsfSeedRecord<()>> {
        vec![]
    }
    /// refuse new terminal identity in this preloaded fixture
    fn get_or_create_terminal(
        &mut self,
        _: &WsfSeedRecord<()>,
    ) -> Result<(String, bool), Self::Error> {
        Err("unexpected terminal creation")
    }
    /// refuse a base terminal overwrite in the fixture
    fn update_terminal(&mut self, _: &mut String, _: &()) -> Result<(), Self::Error> {
        Err("unexpected terminal update")
    }
    /// settle the existing terminal's link save
    fn save_terminal(&mut self, _: &mut String) -> Result<(), Self::Error> {
        Ok(())
    }
    /// record the actual source purge boundary and optional held failure
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("purge");
        if self.fail_purge {
            Err("purge")
        } else {
            Ok(())
        }
    }
    /// preserve the fixture's already retained terminal identities
    fn cached_terminals(&mut self) -> Vec<String> {
        self.ids.clone()
    }
    /// return the exact existing terminal ID
    fn terminal_id<'a>(&mut self, terminal: &'a String) -> &'a str {
        terminal
    }
    /// resolve inert fixture relations without a provider
    fn sorted_cameras_by_terminal(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }
    /// resolve inert fixture mates without a provider
    fn route_mates_by_terminal(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }
    /// resolve inert fixture routes without a provider
    fn routes_by_terminal(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }
    /// accept the existing terminal's complete inert relations
    fn update_terminal_relations(
        &mut self,
        _: &mut String,
        _: WsfSeedTerminalRelations<(), (), ()>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    /// count the exact cache fixture directory
    fn terminal_count(&mut self) -> usize {
        self.ids.len()
    }
    /// observe the actual seed completion log
    fn log_hydrated_seed(&mut self, count: usize) {
        assert_eq!(count, self.ids.len());
        self.trace.borrow_mut().push("hydrated");
    }
    /// distinguish the weather initialization from tide hydration
    fn publish_core_ready(&mut self) {
        self.trace.borrow_mut().push("core-ready");
    }
}

struct CommandLifecycle {
    trace: Rc<RefCell<Vec<&'static str>>>,
    output: Vec<u8>,
    fail_ready: bool,
    fail_close: bool,
}
impl HistoricalBackfillCommandLifecycle<&'static str, &'static str> for CommandLifecycle {
    type Error = &'static str;
    /// observe database init before the source seed owner
    fn database_ready(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        self.trace.borrow_mut().push("db");
        ready(if self.fail_ready { Err("db") } else { Ok(()) })
    }
    /// retain exact output from the actual command renderer
    fn emit_report(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("emit");
        self.output.extend_from_slice(bytes);
        Ok(())
    }
    /// observe catch reporting before finally
    fn report_failure(
        &mut self,
        _: &HistoricalBackfillCommandFailure<Self::Error, &'static str, &'static str>,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push("report");
        Ok(())
    }
    /// observe exact tide-only finally close
    fn close_database(&mut self) -> impl Future<Output = Result<(), Self::Error>> {
        self.trace.borrow_mut().push("close");
        ready(if self.fail_close {
            Err("close")
        } else {
            Ok(())
        })
    }
}

/// run both actual direct scripts over the retained fixture directory without physical effects
#[test]
fn direct_commands_preserve_seed_output_and_tide_only_close() {
    let cache = terminal_cache(&["7", "1", "9"]);
    let terminals = cache.read_view();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut seed = CommandSeed {
        trace: trace.clone(),
        ids: vec!["1".into(), "7".into(), "9".into()],
        fail_purge: false,
    };
    let mut state = WsfSeedState::new();
    let mut lifecycle = CommandLifecycle {
        trace: trace.clone(),
        output: vec![],
        fail_ready: false,
        fail_close: false,
    };
    let mut tide = TideFixturePort::default();
    let result = settle(run_tide_backfill_command(
        &["--dry-run".into(), "--chunk-days=1".into()],
        HistoricalBackfillSeedContext {
            state: &mut state,
            effects: &mut seed,
            terminals: &terminals,
        },
        &mut tide,
        &mut lifecycle,
    ))
    .unwrap();
    let HistoricalBackfillCommandOutcome::Completed(report) = result else {
        panic!("tide command completed")
    };
    assert!(report.dry_run);
    assert_eq!(report.chunks.len(), 2);
    assert_eq!(tide.calls, ["range:min", "range:max"]);
    assert_eq!(lifecycle.output, render_tide_backfill_report(&report));
    assert_eq!(
        *trace.borrow(),
        ["db", "seed", "purge", "hydrated", "emit", "close"]
    );
    trace.borrow_mut().clear();
    lifecycle.output.clear();
    let mut state = WsfSeedState::new();
    let mut weather = WeatherFixturePort::default();
    let result = settle(run_weather_backfill_command(
        &["--dry-run".into()],
        HistoricalBackfillSeedContext {
            state: &mut state,
            effects: &mut seed,
            terminals: &terminals,
        },
        &mut weather,
        &mut lifecycle,
    ))
    .unwrap();
    let HistoricalBackfillCommandOutcome::Completed(report) = result else {
        panic!("weather command completed")
    };
    assert!(report.dry_run);
    assert_eq!(report.chunks.len(), 3);
    assert_eq!(weather.calls, ["range:min", "range:max"]);
    assert_eq!(lifecycle.output, render_weather_backfill_report(&report));
    assert_eq!(
        *trace.borrow(),
        ["db", "seed", "purge", "hydrated", "core-ready", "emit"]
    );
}

/// preserve source catch and finally precedence on early readiness and seed failure
#[test]
fn direct_command_failures_do_not_run_backfill_and_close_only_tides() {
    let cache = terminal_cache(&[]);
    let terminals = cache.read_view();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut state = WsfSeedState::new();
    let mut seed = CommandSeed {
        trace: trace.clone(),
        ids: vec![],
        fail_purge: false,
    };
    let mut tide = TideFixturePort::default();
    let mut lifecycle = CommandLifecycle {
        trace: trace.clone(),
        output: vec![],
        fail_ready: true,
        fail_close: true,
    };
    let result = settle(run_tide_backfill_command(
        &[],
        HistoricalBackfillSeedContext {
            state: &mut state,
            effects: &mut seed,
            terminals: &terminals,
        },
        &mut tide,
        &mut lifecycle,
    ));
    assert!(matches!(
        result,
        Err(HistoricalBackfillCommandTerminalError::Close {
            primary: Some(HistoricalBackfillCommandFailure::DatabaseReady("db")),
            report_failure: None,
            source: "close"
        })
    ));
    assert_eq!(*trace.borrow(), ["db", "report", "close"]);
    assert!(tide.calls.is_empty());
    assert!(!state.has_loaded_seed());
    trace.borrow_mut().clear();
    lifecycle.fail_ready = false;
    seed.fail_purge = true;
    let mut weather = WeatherFixturePort::default();
    let result = settle(run_weather_backfill_command(
        &[],
        HistoricalBackfillSeedContext {
            state: &mut state,
            effects: &mut seed,
            terminals: &terminals,
        },
        &mut weather,
        &mut lifecycle,
    ));
    assert!(matches!(
        result,
        Ok(HistoricalBackfillCommandOutcome::ReportedFailure(
            HistoricalBackfillCommandFailure::Seed(_)
        ))
    ));
    assert_eq!(*trace.borrow(), ["db", "seed", "purge", "report"]);
    assert!(weather.calls.is_empty());

    // source range reads precede the safe nonadvancing chunk refusal
    trace.borrow_mut().clear();
    seed.fail_purge = false;
    lifecycle.fail_close = false;
    let mut state = WsfSeedState::new();
    let mut tide = TideFixturePort::default();
    let result = settle(run_tide_backfill_command(
        &["--chunk-days=0".into()],
        HistoricalBackfillSeedContext {
            state: &mut state,
            effects: &mut seed,
            terminals: &terminals,
        },
        &mut tide,
        &mut lifecycle,
    ));
    assert!(matches!(
        result,
        Ok(HistoricalBackfillCommandOutcome::ReportedFailure(
            HistoricalBackfillCommandFailure::Backfill(HistoricalBackfillError::Calendar(
                HistoricalBackfillCalendarError::InvalidChunkDays(0.0)
            ))
        ))
    ));
    assert_eq!(tide.calls, ["range:min", "range:max"]);
    assert_eq!(
        *trace.borrow(),
        ["db", "seed", "purge", "hydrated", "report", "close"]
    );
}

/// compare exact console JSON with the canonical report property and array ordering
#[test]
fn direct_backfill_reports_match_source_pretty_json() {
    let tide = TideBackfillReport {
        chunks: vec![TideBackfillReportChunk {
            end_date: "2026-01-01".into(),
            start_date: "2026-01-01".into(),
            station_id: "9447130".into(),
            terminal_ids: vec!["7".into(), "9".into()],
        }],
        dry_run: true,
        records_written: 0,
        skipped_chunks: 0,
    };
    assert_eq!(render_tide_backfill_report(&tide),b"{\n  \"chunks\": [\n    {\n      \"endDate\": \"2026-01-01\",\n      \"startDate\": \"2026-01-01\",\n      \"stationId\": \"9447130\",\n      \"terminalIds\": [\n        \"7\",\n        \"9\"\n      ]\n    }\n  ],\n  \"dryRun\": true,\n  \"recordsWritten\": 0,\n  \"skippedChunks\": 0\n}\n");
    let weather = WeatherBackfillReport {
        chunks: vec![WeatherBackfillReportChunk {
            end_date: "2026-01-01".into(),
            start_date: "2026-01-01".into(),
            estimated_call_cost: 1,
            terminal_id: "7".into(),
        }],
        dry_run: false,
        records_written: 2,
        skipped_chunks: 1,
    };
    assert_eq!(render_weather_backfill_report(&weather),b"{\n  \"chunks\": [\n    {\n      \"endDate\": \"2026-01-01\",\n      \"startDate\": \"2026-01-01\",\n      \"estimatedCallCost\": 1,\n      \"terminalId\": \"7\"\n    }\n  ],\n  \"dryRun\": false,\n  \"recordsWritten\": 2,\n  \"skippedChunks\": 1\n}\n");
    assert_eq!(render_tide_backfill_report(&TideBackfillReport{chunks:vec![],dry_run:false,records_written:0,skipped_chunks:0}),b"{\n  \"chunks\": [],\n  \"dryRun\": false,\n  \"recordsWritten\": 0,\n  \"skippedChunks\": 0\n}\n");
}
