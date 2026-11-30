//! focused ordered-cache and authority fixtures for notification category snapshots.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use crate::{
    contract::{Crossing, Vessel, VesselInfo},
    jobs::{
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_notification_actor_composition::WsfNotificationCategorySource,
        wsf_sailing_lifecycle_notifications::{
            WsfSailingLifecycleBaseUrl, WsfSailingLifecycleCache, WsfSailingLifecycleClock,
        },
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
    },
};

use super::*;

/// hold complete terminal and vessel rows behind the exact lookup port.
#[derive(Default)]
struct Directory {
    terminals: BTreeMap<String, WsfNotificationCacheTerminal>,
    vessels: BTreeMap<String, Vessel>,
}

impl WsfNotificationCacheDirectory for Directory {
    /// clone one current terminal row without completing absent fields.
    fn notification_terminal(&self, terminal_id: &str) -> Option<WsfNotificationCacheTerminal> {
        self.terminals.get(terminal_id).cloned()
    }

    /// clone one current complete vessel row without consulting a schedule fallback.
    fn notification_vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.vessels
            .get(vessel_id)
            .map(WsfLifecycleVesselObservation::from_contract)
    }
}

/// identify every distinct runtime authority call used by the adapter.
#[derive(Debug, PartialEq)]
enum Call {
    CancellationDate,
    CancellationLabel(u64),
    CancellationNow,
    DelayLocal,
    DelayNow,
    DelayServiceDate(u64),
    LifecycleDate,
    LifecycleLocal,
    LifecycleNow,
}

/// record deterministic observations without choosing a production clock implementation.
#[derive(Default)]
struct Clock {
    calls: Vec<Call>,
}

impl WsfNotificationCacheClock for Clock {
    type Error = &'static str;
    type PacificServiceDate = String;

    /// record one projected-delay local-clock read.
    fn projected_timing_local_now_seconds(&mut self) -> f64 {
        self.calls.push(Call::DelayLocal);
        1_800_000_000.0
    }

    /// record one projected-delay Pacific service-date read.
    fn projected_timing_pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.calls
            .push(Call::DelayServiceDate(epoch_seconds.to_bits()));
        Ok("2026-11-24".to_owned())
    }

    /// record one cancellation service-date read.
    fn cancellation_service_date(&mut self) -> Result<String, Self::Error> {
        self.calls.push(Call::CancellationDate);
        Ok("2026-11-24".to_owned())
    }

    /// record one cancellation sailing-label formatter call.
    fn cancellation_sailing_time_label(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<String, Self::Error> {
        self.calls
            .push(Call::CancellationLabel(epoch_seconds.to_bits()));
        Ok("1:00 PM".to_owned())
    }

    /// record one cancellation message timestamp read.
    fn cancellation_now_epoch_millis(&mut self) -> i64 {
        self.calls.push(Call::CancellationNow);
        1_800_000_000_001
    }

    /// record one delay message timestamp read.
    fn delay_now_epoch_millis(&mut self) -> i64 {
        self.calls.push(Call::DelayNow);
        1_800_000_000_002
    }

    /// record one lifecycle local-clock read.
    fn lifecycle_local_now_seconds(&mut self) -> f64 {
        self.calls.push(Call::LifecycleLocal);
        1_800_000_000.0
    }

    /// record one lifecycle service-date read.
    fn lifecycle_service_date(&mut self) -> String {
        self.calls.push(Call::LifecycleDate);
        "2026-11-24".to_owned()
    }

    /// record one lifecycle message timestamp read.
    fn lifecycle_date_now_millis(&mut self) -> i64 {
        self.calls.push(Call::LifecycleNow);
        1_800_000_000_003
    }
}

/// build one complete notification terminal row.
fn terminal(id: &str, name: &str, slug: &str) -> WsfNotificationCacheTerminal {
    WsfNotificationCacheTerminal {
        has_overhead_loading: false,
        id: id.to_owned(),
        latitude: WsfTerminalCoordinatePresence::Value(47.0),
        longitude: WsfTerminalCoordinatePresence::Value(-122.0),
        name: name.to_owned(),
        slug: Some(slug.to_owned()),
    }
}

/// build one current complete vessel row with distinguishable lifecycle fields.
fn vessel(name: &str) -> Vessel {
    Vessel {
        abbreviation: "TOK".to_owned(),
        arriving_terminal_id: Some(21.0),
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departure_delta: None,
        departing_terminal_id: Some(16.0),
        docked_time: None,
        estimated_arrival_time: Some(1_800_001_200.0),
        gps_delay: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: "68".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: name.to_owned(),
        passenger_capacity: 0.0,
        scheduled_departure_time: Some(1_800_000_000.0),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 100.0,
        vessel_watch_url: String::new(),
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// build one directed schedule containing an intentionally partial provider vessel.
fn schedule(
    departure: &str,
    arrival: &str,
    revision: f64,
) -> WsfSchedulePairData<Crossing, Vessel> {
    WsfSchedulePairData {
        date: "2026-11-24".to_owned(),
        forecast_source_updated_at: None,
        key: format!("{departure}-{arrival}-2026-11-24"),
        mate_id: arrival.to_owned(),
        slots: vec![WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(1_800_001_200.0),
            cancellation_reason: None,
            crossing: None,
            has_passed: false,
            mate_id: arrival.to_owned(),
            time: 1_800_000_000.0,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "partial".to_owned(),
                id: "68".to_owned(),
                name: "Provider fallback".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: None,
            wuid: format!("{departure}-{arrival}"),
        }],
        source_updated_at: revision,
        terminal_id: departure.to_owned(),
        valid_range: None,
    }
}

/// build the current directory rows shared by every category projection.
fn directory() -> Directory {
    Directory {
        terminals: BTreeMap::from([
            ("16".to_owned(), terminal("16", "Alpha", "alpha")),
            ("21".to_owned(), terminal("21", "Beta", "beta")),
            ("1".to_owned(), terminal("1", "Gamma", "gamma")),
            ("10".to_owned(), terminal("10", "Delta", "delta")),
        ]),
        vessels: BTreeMap::from([("68".to_owned(), vessel("Current cached vessel"))]),
    }
}

/// return schedule keys from a category-owned record snapshot.
fn record_keys(records: &[Rc<WsfPublicScheduleRecord>]) -> Vec<&str> {
    records.iter().map(|record| record.key.as_str()).collect()
}

/// observe fresh category snapshots across replacement, purge, and reinsertion.
#[test]
fn category_snapshots_follow_actual_cache_order_and_identity() {
    let cache = WsfPublicScheduleCache::default();
    let first = cache.publish(schedule("16", "21", 10.0)).schedule;
    let second = cache.publish(schedule("21", "16", 11.0)).schedule;
    let directory = directory();
    let mut clock = Clock::default();
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.test").expect("valid origin");
    let mut source = WsfNotificationCacheSource::new(&cache, &directory, &mut clock, base_url);

    let first_revision = first.snapshot();
    let cancellation = source.cancellation_records().unwrap();
    assert!(Rc::ptr_eq(&cancellation[0], &first_revision));
    assert_eq!(
        record_keys(&cancellation),
        ["16-21-2026-11-24", "21-16-2026-11-24"]
    );
    let delays = source.delay_handles().unwrap();
    assert!(delays[0].same_object(&first));
    assert!(delays[1].same_object(&second));

    let replacement = cache.publish(schedule("16", "21", 12.0)).schedule;
    assert!(replacement.same_object(&first));
    let replacement_delays = source.delay_handles().unwrap();
    assert!(replacement_delays[0].same_object(&first));
    assert_eq!(
        replacement_delays[0].snapshot().source_updated_at,
        Some(Some(12.0))
    );
    assert_eq!(cancellation[0].source_updated_at, Some(Some(10.0)));

    let lifecycle = source.lifecycle_snapshot().unwrap();
    assert_eq!(
        record_keys(lifecycle.schedules()),
        ["16-21-2026-11-24", "21-16-2026-11-24"]
    );
    assert_eq!(
        lifecycle.terminal("16").expect("terminal snapshot").name,
        "Alpha"
    );
    assert_eq!(
        lifecycle
            .vessel("68")
            .expect("current vessel snapshot")
            .name(),
        "Current cached vessel"
    );

    cache.purge();
    assert!(source.cancellation_records().unwrap().is_empty());
    assert!(source.delay_handles().unwrap().is_empty());
    assert!(source.lifecycle_snapshot().unwrap().schedules().is_empty());
    cache.publish(schedule("1", "10", 20.0));
    cache.publish(schedule("16", "21", 21.0));
    assert_eq!(
        record_keys(&source.cancellation_records().unwrap()),
        ["1-10-2026-11-24", "16-21-2026-11-24"]
    );
    assert_eq!(first.snapshot().source_updated_at, Some(Some(12.0)));
}

/// share exact source-order clock and directory evidence across both injected ports.
type LookupTrace = Rc<RefCell<Vec<String>>>;

struct TraceDirectory {
    trace: LookupTrace,
    terminals: BTreeMap<String, WsfNotificationCacheTerminal>,
    vessels: BTreeMap<String, Vessel>,
}

impl WsfNotificationCacheDirectory for TraceDirectory {
    /// record and resolve one terminal only when an actor lookup reaches it
    fn notification_terminal(&self, terminal_id: &str) -> Option<WsfNotificationCacheTerminal> {
        self.trace
            .borrow_mut()
            .push(format!("terminal:{terminal_id}"));
        self.terminals.get(terminal_id).cloned()
    }

    /// record and resolve one current vessel only after the source terminal lookups
    fn notification_vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.trace.borrow_mut().push(format!("vessel:{vessel_id}"));
        self.vessels
            .get(vessel_id)
            .map(WsfLifecycleVesselObservation::from_contract)
    }
}

struct TraceClock {
    trace: LookupTrace,
}

impl WsfNotificationCacheClock for TraceClock {
    type Error = &'static str;
    type PacificServiceDate = String;

    /// keep unused delay timing outside the lifecycle-order fixture
    fn projected_timing_local_now_seconds(&mut self) -> f64 {
        panic!("delay clock is outside this fixture")
    }

    /// keep unused delay service dates outside the lifecycle-order fixture
    fn projected_timing_pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        panic!("delay service date is outside this fixture")
    }

    /// keep unused cancellation dates outside the lifecycle-order fixture
    fn cancellation_service_date(&mut self) -> Result<String, Self::Error> {
        panic!("cancellation date is outside this fixture")
    }

    /// keep unused cancellation labels outside the lifecycle-order fixture
    fn cancellation_sailing_time_label(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<String, Self::Error> {
        panic!("cancellation label is outside this fixture")
    }

    /// keep unused cancellation message time outside the lifecycle-order fixture
    fn cancellation_now_epoch_millis(&mut self) -> i64 {
        panic!("cancellation message clock is outside this fixture")
    }

    /// keep unused delay message time outside the lifecycle-order fixture
    fn delay_now_epoch_millis(&mut self) -> i64 {
        panic!("delay message clock is outside this fixture")
    }

    /// record the source clock sampled before any schedule or directory work
    fn lifecycle_local_now_seconds(&mut self) -> f64 {
        self.trace.borrow_mut().push("clock".to_owned());
        1_800_000_000.0
    }

    /// record one service-date clock for every schedule before its slot guards
    fn lifecycle_service_date(&mut self) -> String {
        self.trace.borrow_mut().push("clock".to_owned());
        "2026-11-24".to_owned()
    }

    /// keep message time outside this no-event lifecycle fixture
    fn lifecycle_date_now_millis(&mut self) -> i64 {
        panic!("lifecycle message clock is outside this fixture")
    }
}

/// build one distinct cache record for the source-order lookup fixture
fn lookup_schedule(
    key: &str,
    date: &str,
    terminal_id: &str,
    mate_id: &str,
    vessel_id: &str,
    cancelled: bool,
) -> WsfSchedulePairData<Crossing, Vessel> {
    let mut data = schedule(terminal_id, mate_id, 1.0);
    data.key = key.to_owned();
    data.date = date.to_owned();
    let slot = &mut data.slots[0];
    slot.vessel = WsfScheduleSlotVessel::Fallback {
        abbreviation: vessel_id.to_owned(),
        id: vessel_id.to_owned(),
        name: vessel_id.to_owned(),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
    };
    // only the cancelled fixture receives a truthy crossing guard
    if cancelled {
        slot.crossing = Some(Crossing {
            arrival_id: mate_id.to_owned(),
            departure_delta: None,
            departure_id: terminal_id.to_owned(),
            departure_time: slot.time,
            drive_up_capacity: 0.0,
            capacity_report_updated_at: None,
            has_drive_up: false,
            has_reservations: false,
            is_cancelled: true,
            reservable_capacity: 0.0,
            total_capacity: 0.0,
            vessel_id: Some(Some(vessel_id.to_owned())),
            vessel_name: Some(Some(vessel_id.to_owned())),
        });
    }
    data
}

/// prove off-day and cancelled guards avoid eager directory cloning in source order
#[test]
fn lifecycle_directory_reads_are_lazy_and_match_source_order() {
    let cache = WsfPublicScheduleCache::default();
    cache.publish(lookup_schedule(
        "10-20-2026-11-23",
        "2026-11-23",
        "10",
        "20",
        "v1",
        false,
    ));
    cache.publish(lookup_schedule(
        "20-10-2026-11-24",
        "2026-11-24",
        "20",
        "10",
        "v2",
        true,
    ));
    cache.publish(lookup_schedule(
        "10-20-2026-11-24",
        "2026-11-24",
        "10",
        "20",
        "v3",
        false,
    ));
    cache.publish(lookup_schedule(
        "missing-20-2026-11-24",
        "2026-11-24",
        "missing",
        "20",
        "v4",
        false,
    ));
    let trace = LookupTrace::default();
    let mut vessel_three = vessel("Vessel three");
    vessel_three.id = "v3".to_owned();
    let mut vessel_four = vessel("Vessel four");
    vessel_four.id = "v4".to_owned();
    let directory = TraceDirectory {
        trace: trace.clone(),
        terminals: BTreeMap::from([
            ("10".to_owned(), terminal("10", "Ten", "ten")),
            ("20".to_owned(), terminal("20", "Twenty", "twenty")),
        ]),
        vessels: BTreeMap::from([
            ("v3".to_owned(), vessel_three),
            ("v4".to_owned(), vessel_four),
        ]),
    };
    let mut clock = TraceClock {
        trace: trace.clone(),
    };
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.test").unwrap();
    let mut source = WsfNotificationCacheSource::new(&cache, &directory, &mut clock, base_url);
    let snapshot = source.lifecycle_snapshot().unwrap();
    assert!(
        trace.borrow().is_empty(),
        "snapshot must not preload directory rows"
    );
    let now = WsfSailingLifecycleClock::local_now_seconds(&mut source);
    let mut state =
        crate::jobs::wsf_sailing_lifecycle_notifications::WsfSailingLifecycleNotificationState::new(
        );
    let events = state
        .collect_events(&snapshot, now, || source.service_date())
        .unwrap();

    assert!(events.is_empty());
    let expected = [
        "clock",
        "clock",
        "clock",
        "clock",
        "terminal:10",
        "terminal:20",
        "vessel:v3",
        "clock",
        "terminal:missing",
        "terminal:20",
        "vessel:v4",
    ];
    assert_eq!(trace.borrow().as_slice(), expected);
    let json = trace
        .borrow()
        .iter()
        .map(|value| format!("\"{value}\""))
        .collect::<Vec<_>>()
        .join(",");
    println!("TRACE [\"lifecycle-cache-order\",[{json}]]");
}

/// delegate every formatter, clock, directory, and validated-origin call unchanged.
#[test]
fn authorities_and_directory_use_the_single_injected_source() {
    let cache = WsfPublicScheduleCache::default();
    let directory = directory();
    let mut clock = Clock::default();
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.test").expect("valid origin");
    let mut source = WsfNotificationCacheSource::new(&cache, &directory, &mut clock, base_url);

    assert_eq!(
        WsfCapacityProjectedTimingClock::local_now_seconds(&mut source),
        1_800_000_000.0
    );
    assert_eq!(source.pacific_service_date(12.0).unwrap(), "2026-11-24");
    assert_eq!(source.cancellation_service_date().unwrap(), "2026-11-24");
    assert_eq!(
        source.cancellation_sailing_time_label(13.0).unwrap(),
        "1:00 PM"
    );
    assert_eq!(source.cancellation_now_epoch_millis(), 1_800_000_000_001);
    assert_eq!(source.delay_now_epoch_millis(), 1_800_000_000_002);
    assert_eq!(
        WsfSailingLifecycleClock::local_now_seconds(&mut source),
        1_800_000_000.0
    );
    assert_eq!(source.service_date(), "2026-11-24");
    assert_eq!(source.date_now_millis(), 1_800_000_000_003);
    assert_eq!(source.cancellation_base_url(), "https://ferry.test");
    assert_eq!(source.delay_notification_base_url(), "https://ferry.test");
    assert_eq!(source.lifecycle_base_url().as_str(), "https://ferry.test");
    assert_eq!(source.cancellation_terminal("16").unwrap().name, "Alpha");
    assert_eq!(
        source.delay_notification_terminal("21").unwrap().slug,
        "beta"
    );
    assert_eq!(
        clock.calls,
        [
            Call::DelayLocal,
            Call::DelayServiceDate(12.0_f64.to_bits()),
            Call::CancellationDate,
            Call::CancellationLabel(13.0_f64.to_bits()),
            Call::CancellationNow,
            Call::DelayNow,
            Call::LifecycleLocal,
            Call::LifecycleDate,
            Call::LifecycleNow,
        ]
    );
}

/// preserve unknown terminal coordinates and stringify the slug only for notification paths.
#[test]
fn missing_terminal_slug_matches_source_url_interpolation() {
    let cache = WsfPublicScheduleCache::default();
    let mut directory = directory();
    let mut unknown = terminal("999", "Unknown", "");
    unknown.slug = None;
    unknown.latitude = WsfTerminalCoordinatePresence::Absent;
    unknown.longitude = WsfTerminalCoordinatePresence::Null;
    directory.terminals.insert("999".to_owned(), unknown);
    let mut clock = Clock::default();
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.test").unwrap();
    let mut source = WsfNotificationCacheSource::new(&cache, &directory, &mut clock, base_url);
    let delay = source.delay_notification_terminal("999").unwrap();
    let cancellation = source.cancellation_terminal("999").unwrap();
    let snapshot = source.lifecycle_snapshot().unwrap();
    let lifecycle = snapshot.terminal("999").unwrap();
    assert_eq!(lifecycle.latitude, WsfTerminalCoordinatePresence::Absent);
    assert_eq!(lifecycle.longitude, WsfTerminalCoordinatePresence::Null);
    assert_eq!(delay.slug, "undefined");
    assert_eq!(cancellation.slug, "undefined");
    assert_eq!(lifecycle.slug, "undefined");
    println!(
        "TRACE [\"notification-terminal-directory-slug\",[\"{}\",\"{}\",\"{}\"]]",
        delay.slug, cancellation.slug, lifecycle.slug
    );
    assert!(clock.calls.is_empty());
}
