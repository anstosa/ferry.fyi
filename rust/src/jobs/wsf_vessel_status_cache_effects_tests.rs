use std::rc::Rc;

use super::*;
use crate::{
    contract::Vessel,
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    leaderboard_vessel_snapshot_ingestion::LeaderboardVesselSnapshotMetadata,
    wsf_corrected_departure::{CorrectedDepartureEffects, CorrectedDepartureSlot},
    wsf_notification_cache_source::WsfNotificationCacheDirectory,
    wsf_notification_model_directory::WsfNotificationModelDirectory,
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleCorrectedCrossing},
    wsf_schedule_pair_refresh::{WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel},
    wsf_short_refresh_json::{WsfOptionalNullable, WsfVesselLocation},
    wsf_terminal_model_cache::{
        WsfTerminalModelCache, WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection,
    },
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord,
        WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
    },
    wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    wsf_vessel_model_cache::WsfVesselModelCache,
    wsf_vessel_status_async::WsfVesselStatusAsyncCache,
    wsf_vessel_status_projection::{
        WsfVesselStatusInfo, WsfVesselStatusProjectionEffects, WsfVesselStatusUpdate,
        process_live_wsf_vessel_location, process_wsf_vessel_location,
    },
    wsf_vessel_status_refresh::WsfVesselStatusMutation,
};

/// Record correction-port calls while retaining the accepted schedule wrapper.
#[derive(Default)]
struct Corrections {
    calls: Vec<&'static str>,
}

impl CorrectedDepartureEffects for Corrections {
    type Crossing = WsfPublicScheduleCorrectedCrossing;
    type CrossingObjectIdentity = u64;
    type Error = &'static str;
    type Schedule = WsfVesselStatusCachedSchedule;
    type UpdateTask = u8;

    /// Read the batch-frozen terminal ID rather than copying schedule state.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
        self.calls.push("terminal");
        schedule.terminal_id()
    }

    /// Return one deterministic slot to prove delegation remains on the correction port.
    fn corrected_slot(
        &mut self,
        schedule: &Self::Schedule,
        departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        self.calls.push("slot");
        let crossing = schedule.corrected_departure_slot(departure_time_seconds as f64)?;
        Some(CorrectedDepartureSlot {
            assigned_vessel_id: crossing.assigned_vessel_id().map(str::to_owned),
            crossing: Some(crossing),
        })
    }

    /// Preserve the correction owner's object identity decision.
    fn crossing_object_identity(
        &mut self,
        crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        self.calls.push("identity");
        crossing.object_identity()
    }

    /// Preserve the correction owner's persisted-value read.
    fn crossing_departure_delta(&mut self, crossing: &Self::Crossing) -> Option<i64> {
        self.calls.push("delta");
        crossing
            .crossing()
            .departure_delta
            .map(|value| value as i64)
    }

    /// Preserve the correction owner's task custody.
    fn start_crossing_update(
        &mut self,
        crossing: Self::Crossing,
        departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        self.calls.push("start");
        let physical = crossing.physical();
        assert!(crossing.publish_departure_delta(
            i32::try_from(departure_delta_seconds).expect("fixture delta")
        ));
        Ok(u8::try_from(physical.row_id).expect("fixture row ID"))
    }

    /// Preserve the correction owner's terminal barrier.
    fn await_crossing_updates(&mut self, tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        self.calls.push("await");
        assert_eq!(tasks, [7]);
        Ok(())
    }
}

/// Count only the outer actor's explicit receive-clock read.
struct Clock {
    calls: usize,
    now_ms: i64,
}

impl WsfVesselStatusClock for Clock {
    /// Return the fixed receive time and record its exact sample count.
    fn now_ms(&mut self) -> i64 {
        self.calls += 1;
        self.now_ms
    }
}

/// Leave provider terminal records unchanged for cache-context fixtures.
struct TerminalAuthority;

impl WsfTerminalOverrideAuthority<String, String> for TerminalAuthority {
    type Error = &'static str;

    /// Return no static override because only live GPS coordinates are under test.
    fn terminal_override(
        &mut self,
        _terminal_id: &str,
        _record: Rc<TerminalCacheRecord<String, String>>,
    ) -> Result<Option<WsfTerminalOverrideProjection<String, String>>, Self::Error> {
        Ok(None)
    }
}

/// Build one complete retained long-metadata record.
fn metadata(id: &str, in_maintenance: bool) -> VesselMetadataRecord {
    VesselMetadataRecord {
        abbreviation: "CHI".to_owned(),
        beam: "78 feet".to_owned(),
        class_id: "6".to_owned(),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wifi: true,
        horsepower: WsfVesselMetadataNumber::Value(5_000.0),
        id: id.to_owned(),
        in_maintenance,
        in_service: !in_maintenance,
        info_ada: Some("metadata ADA".to_owned()),
        is_ada_accessible: true,
        length: "300 feet".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Value(15.5),
        name: "Chimacum".to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Value(1_200.0),
        speed: WsfVesselMetadataNumber::Value(18.0),
        tall_vehicle_capacity: WsfVesselMetadataNumber::Value(30.0),
        vessel_watch_url: "https://vessel.test/Chimacum".to_owned(),
        vehicle_capacity: 144.0,
        weight: WsfVesselMetadataNumber::Value(2_500.0),
        year_built: WsfVesselMetadataNumber::Value(1998.0),
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// Build one source location that cannot initiate a corrected departure.
fn location(vessel_id: i64) -> WsfVesselLocation {
    WsfVesselLocation {
        arriving_terminal_id: WsfOptionalNullable::Null,
        at_dock: false,
        departing_terminal_id: 5,
        eta: None,
        eta_basis: WsfOptionalNullable::Value("GPS".to_owned()),
        heading: 90.0,
        in_service: true,
        latitude: 47.6,
        left_dock: None,
        longitude: -122.3,
        mmsi: Some(366_000_001.0),
        scheduled_departure: None,
        speed: 21.5,
        time_stamp: "/Date(1800000500000-0800)/".to_owned(),
        vessel_id,
    }
}

/// Build one location on the retained route for rollover and correction testing.
fn corrected_location(at_dock: bool, left_dock_seconds: i64) -> WsfVesselLocation {
    WsfVesselLocation {
        arriving_terminal_id: WsfOptionalNullable::Value(2),
        at_dock,
        departing_terminal_id: 5,
        eta: Some("/Date(1600000-0700)/".to_owned()),
        eta_basis: WsfOptionalNullable::Null,
        heading: 90.0,
        in_service: true,
        latitude: 47.0,
        left_dock: Some(format!("/Date({left_dock_seconds}000-0700)/")),
        longitude: -122.0,
        mmsi: None,
        scheduled_departure: Some("/Date(1800000-0700)/".to_owned()),
        speed: 12.0,
        time_stamp: "/Date(1200000-0700)/".to_owned(),
        vessel_id: 74,
    }
}

/// Build one terminal publication with configurable GPS coordinates.
fn terminal_record(
    id: &str,
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
) -> TerminalCacheRecord<String, String> {
    TerminalCacheRecord {
        abbreviation: format!("T{id}"),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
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
        latitude,
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Absent,
            line_one: WsfTerminalTextPresence::Absent,
            line_two: WsfTerminalTextPresence::Absent,
            state: WsfTerminalTextPresence::Absent,
            zip: WsfTerminalTextPresence::Absent,
        },
        location_link: WsfTerminalTextPresence::Absent,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude,
        name: format!("Terminal {id}"),
        terminal_url: format!("https://terminal.test/{id}"),
        wait_times: Vec::new(),
    }
}

/// Build one retained actual schedule with a provider-fallback vessel assignment.
fn schedule_data() -> WsfSchedulePairData<WsfOwnedScheduleCrossing, Vessel> {
    let crossing = WsfOwnedScheduleCrossing::from_postgres_row(ForecastPostgresCrossingRow {
        id: 7,
        arrival_id: Some(2),
        departure_delta: None,
        departure_id: Some(5),
        departure_time: Some(1_000),
        drive_up_capacity: Some(100),
        capacity_report_updated_at: None,
        capacity_reporting_started_at: None,
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(false),
        reservable_capacity: Some(0),
        total_capacity: Some(100),
        vessel_id: Some("74".to_owned()),
        vessel_name: Some("Chimacum".to_owned()),
    })
    .expect("physical crossing");
    WsfSchedulePairData {
        date: "2026-11-24".to_owned(),
        forecast_source_updated_at: None,
        key: "5-2-2026-11-24".to_owned(),
        mate_id: "2".to_owned(),
        slots: vec![
            WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: Some(1_600.0),
                cancellation_reason: None,
                crossing: Some(crossing),
                has_passed: false,
                mate_id: "2".to_owned(),
                time: 1_000.0,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "CHI".to_owned(),
                    id: "74".to_owned(),
                    name: "Chimacum".to_owned(),
                    speed: 18.0,
                    tall_vehicle_capacity: 30.0,
                    vehicle_capacity: 144.0,
                    vessel_watch_url: "https://vessel.test/Chimacum".to_owned(),
                },
                vessel_position: None,
                wuid: "fixture".to_owned(),
            },
            WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: Some(2_400.0),
                cancellation_reason: None,
                crossing: None,
                has_passed: false,
                mate_id: "2".to_owned(),
                time: 1_800.0,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "OTHER".to_owned(),
                    id: "75".to_owned(),
                    name: "Other".to_owned(),
                    speed: 18.0,
                    tall_vehicle_capacity: 30.0,
                    vehicle_capacity: 144.0,
                    vessel_watch_url: "https://vessel.test/Other".to_owned(),
                },
                vessel_position: None,
                wuid: "reported".to_owned(),
            },
        ],
        source_updated_at: 10.0,
        terminal_id: "5".to_owned(),
        valid_range: None,
    }
}

/// Project a short update through the actual cache while retaining long metadata identity.
#[test]
fn projection_updates_the_same_long_cache_handle() {
    let mut vessels = WsfVesselModelCache::new();
    let retained = vessels
        .get_or_create_metadata(metadata("74", false))
        .expect("create metadata Vessel")
        .vessel;
    let before = retained.publication();
    let schedules = WsfPublicScheduleCache::default();
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let directory = WsfNotificationModelDirectory::new(&terminals, vessels.read_view());
    let initial_observation = directory
        .notification_vessel("74")
        .expect("metadata observation");
    assert_eq!(
        initial_observation.is_at_dock_state(),
        WsfOptionalNullable::Absent
    );
    let mut corrections = Corrections::default();
    let mut clock = Clock {
        calls: 0,
        now_ms: 1_800_000_500_000,
    };
    let mutation = {
        let mut effects = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedules,
            &terminals,
            &mut corrections,
            &mut clock,
        );
        let received_at_ms = effects.now_ms();
        let schedule_context = effects.vessel_status_schedules();
        let terminal_context = effects.vessel_status_terminals();
        let mutation = process_wsf_vessel_location(
            &mut effects,
            &location(74),
            &schedule_context,
            &terminal_context,
            received_at_ms,
        );
        // the same live directory remains readable while foreground writer custody is retained
        let observed = directory
            .notification_vessel("74")
            .expect("current status observation");
        assert_eq!(
            observed.is_at_dock_state(),
            WsfOptionalNullable::Value(false)
        );
        assert!(matches!(
            observed.location_state(),
            WsfOptionalNullable::Value(_)
        ));
        assert_eq!(
            initial_observation.is_at_dock_state(),
            WsfOptionalNullable::Absent
        );
        mutation
    };
    assert!(matches!(
        mutation,
        WsfVesselStatusMutation::Updated {
            at_dock: false,
            corrected_departure: None,
        }
    ));
    assert_eq!(clock.calls, 1);
    assert!(corrections.calls.is_empty());
    let found = vessels.get("74").expect("same retained Vessel");
    assert!(found.same_object(&retained));
    let after = found.publication();
    assert!(Rc::ptr_eq(&before.metadata, &after.metadata));
    assert!(!Rc::ptr_eq(&before.status, &after.status));
    assert_eq!(after.status.speed, WsfOptionalNullable::Value(21.5));
    assert_eq!(
        after.status.info.crossing,
        WsfOptionalNullable::Value("GPS".to_owned())
    );
    assert_eq!(
        after.status.status_updated_at,
        WsfOptionalNullable::Value(1_800_000_500_000)
    );
}

/// Skip absent metadata before correction and read maintenance from the current publication.
#[test]
fn missing_metadata_skips_and_maintenance_reads_current_publication() {
    let mut vessels = WsfVesselModelCache::new();
    let retained = vessels
        .get_or_create_metadata(metadata("74", false))
        .expect("create metadata Vessel")
        .vessel;
    let schedules = WsfPublicScheduleCache::default();
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let mut corrections = Corrections::default();
    let mut clock = Clock {
        calls: 0,
        now_ms: 10,
    };
    {
        let mut effects = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedules,
            &terminals,
            &mut corrections,
            &mut clock,
        );
        let mut contexts = effects.vessel_status_schedules();
        assert!(matches!(
            process_live_wsf_vessel_location(&mut effects, &location(99), &mut contexts, &[], 10),
            WsfVesselStatusMutation::SkippedMissingMetadata
        ));
        assert_eq!(effects.in_maintenance("74"), Some(false));
        assert_eq!(effects.in_maintenance("99"), None);
    }
    assert!(corrections.calls.is_empty());

    vessels
        .update_metadata(&retained, metadata("74", true))
        .expect("publish changed maintenance");
    let mut effects = WsfVesselStatusCacheEffects::new(
        &mut vessels,
        &schedules,
        &terminals,
        &mut corrections,
        &mut clock,
    );
    assert_eq!(effects.in_maintenance("74"), Some(true));
}

/// Project actual schedule and terminal caches without changing source order or identity.
#[test]
fn schedule_and_terminal_context_uses_actual_cache_order() {
    let schedules = WsfPublicScheduleCache::default();
    let published = schedules.publish_owned(schedule_data()).schedule;
    let mut terminals = WsfTerminalModelCache::<String, String, String>::new();
    let mut authority = TerminalAuthority;
    // insertion deliberately differs from JavaScript integer-key enumeration order
    terminals
        .get_or_create(
            terminal_record(
                "10",
                WsfTerminalCoordinatePresence::Null,
                WsfTerminalCoordinatePresence::Absent,
            ),
            &mut authority,
        )
        .expect("terminal 10");
    terminals
        .get_or_create(
            terminal_record(
                "2",
                WsfTerminalCoordinatePresence::Value(47.1),
                WsfTerminalCoordinatePresence::Value(-122.1),
            ),
            &mut authority,
        )
        .expect("terminal 2");
    let mut vessels = WsfVesselModelCache::new();
    let mut corrections = Corrections::default();
    let mut clock = Clock {
        calls: 0,
        now_ms: 10,
    };
    let mut effects = WsfVesselStatusCacheEffects::new(
        &mut vessels,
        &schedules,
        &terminals,
        &mut corrections,
        &mut clock,
    );

    let schedule_context = effects.vessel_status_schedules();
    assert_eq!(schedule_context.correction_schedules.len(), 1);
    assert!(schedule_context.correction_schedules[0].same_source(&published));
    assert_eq!(schedule_context.correction_schedules[0].terminal_id(), "5");
    assert_eq!(schedule_context.gps_schedules.len(), 1);
    let gps = &schedule_context.gps_schedules[0];
    assert_eq!(gps.terminal_id, "5");
    assert_eq!(gps.mate_id, "2");
    assert_eq!(gps.slots.len(), 2);
    assert_eq!(gps.slots[0].arrival_time, Some(1_600.0));
    assert_eq!(gps.slots[0].departure_delta, None);
    assert_eq!(gps.slots[0].time, 1_000.0);
    assert_eq!(gps.slots[0].vessel_id.as_deref(), Some("74"));

    let terminal_context = effects.vessel_status_terminals();
    assert_eq!(
        terminal_context
            .iter()
            .map(|terminal| terminal.id.as_str())
            .collect::<Vec<_>>(),
        ["2", "10"]
    );
    assert_eq!(terminal_context[0].location.latitude, 47.1);
    assert_eq!(terminal_context[0].location.longitude, -122.1);
    assert_eq!(terminal_context[1].location.latitude, 0.0);
    assert!(terminal_context[1].location.longitude.is_nan());
    assert_eq!(clock.calls, 0);
}

/// Forward correction discovery and custody through the existing typed authority.
#[test]
fn correction_operations_delegate_without_parallel_state() {
    let schedules = WsfPublicScheduleCache::default();
    schedules.publish_owned(schedule_data());
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let mut vessels = WsfVesselModelCache::new();
    let mut corrections = Corrections::default();
    let mut clock = Clock {
        calls: 0,
        now_ms: 10,
    };
    {
        let mut effects = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedules,
            &terminals,
            &mut corrections,
            &mut clock,
        );
        let context = effects.vessel_status_schedules();
        let schedule = &context.correction_schedules[0];
        assert_eq!(effects.schedule_terminal_id(schedule), "5");
        let slot = effects.corrected_slot(schedule, 1_000).expect("slot");
        let crossing = slot.crossing.expect("crossing");
        assert!(effects.crossing_object_identity(&crossing) > 0);
        assert_eq!(effects.crossing_departure_delta(&crossing), None);
        let task = effects
            .start_crossing_update(crossing, 60)
            .expect("start delegated task");
        effects
            .await_crossing_updates(vec![task])
            .expect("await delegated task");
    }
    assert_eq!(
        corrections.calls,
        ["terminal", "slot", "identity", "delta", "start", "await"]
    );
}

/// Make a synchronous correction visible to the next source row before task settlement.
#[test]
fn live_crossing_delta_prevents_duplicate_correction_and_stale_rollover() {
    let schedules = WsfPublicScheduleCache::default();
    let published = schedules.publish_owned(schedule_data()).schedule;
    let original = published
        .corrected_departure_slot(1_000.0)
        .expect("physical source crossing");
    let original_identity = original.object_identity();
    let mut terminals = WsfTerminalModelCache::<String, String, String>::new();
    let mut authority = TerminalAuthority;
    terminals
        .get_or_create(
            terminal_record(
                "5",
                WsfTerminalCoordinatePresence::Value(47.0),
                WsfTerminalCoordinatePresence::Value(-122.0),
            ),
            &mut authority,
        )
        .expect("departure terminal");
    terminals
        .get_or_create(
            terminal_record(
                "2",
                WsfTerminalCoordinatePresence::Value(48.0),
                WsfTerminalCoordinatePresence::Value(-123.0),
            ),
            &mut authority,
        )
        .expect("arrival terminal");
    let mut vessels = WsfVesselModelCache::new();
    let retained = vessels
        .get_or_create_metadata(metadata("74", false))
        .expect("metadata Vessel")
        .vessel;
    let mut corrections = Corrections::default();
    let mut clock = Clock {
        calls: 0,
        now_ms: 1_200_000,
    };
    {
        let mut effects = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedules,
            &terminals,
            &mut corrections,
            &mut clock,
        );
        let mut schedule_context = effects.vessel_status_schedules();
        let terminal_context = effects.vessel_status_terminals();
        let first = process_live_wsf_vessel_location(
            &mut effects,
            &corrected_location(false, 1_200),
            &mut schedule_context,
            &terminal_context,
            1_200_000,
        );
        let receipt = match first {
            WsfVesselStatusMutation::Updated {
                corrected_departure: Some(receipt),
                ..
            } => receipt,
            _ => panic!("first location must start one correction"),
        };
        assert_eq!(
            retained.publication().status.scheduled_departure_time,
            WsfOptionalNullable::Value(1_000.0)
        );
        assert_eq!(
            schedule_context.gps_schedules[0].slots[0].departure_delta,
            None
        );

        let second = process_live_wsf_vessel_location(
            &mut effects,
            &corrected_location(true, 600),
            &mut schedule_context,
            &terminal_context,
            1_200_000,
        );
        assert!(matches!(
            second,
            WsfVesselStatusMutation::Updated {
                corrected_departure: None,
                ..
            }
        ));
        assert_eq!(
            schedule_context.gps_schedules[0].slots[0].departure_delta,
            Some(200.0)
        );
        assert_eq!(
            retained.publication().status.scheduled_departure_time,
            WsfOptionalNullable::Value(1_800.0)
        );
        let summary = receipt.complete(&mut effects).expect("correction barrier");
        assert_eq!(summary.updates_started, 1);
    }
    assert_eq!(
        corrections
            .calls
            .iter()
            .filter(|call| **call == "start")
            .count(),
        1
    );
    let corrected = published
        .corrected_departure_slot(1_000.0)
        .expect("same physical crossing");
    assert_eq!(corrected.object_identity(), original_identity);
    assert_eq!(corrected.physical().departure_delta, Some(200));
    assert_eq!(corrected.crossing().departure_delta, Some(200.0));
    assert!(
        schedules
            .get("5-2-2026-11-24")
            .expect("retained schedule")
            .same_object(&published)
    );
}

/// Reject an update that attempts to move a retained handle to a second cache identity.
#[test]
#[should_panic(expected = "vessel-status projection changed retained cache identity")]
fn projection_identity_mismatch_panics_instead_of_being_swallowed() {
    let mut vessels = WsfVesselModelCache::new();
    let mut retained = vessels
        .get_or_create_metadata(metadata("74", false))
        .expect("create metadata Vessel")
        .vessel;
    let schedules = WsfPublicScheduleCache::default();
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let mut corrections = Corrections::default();
    let mut clock = Clock {
        calls: 0,
        now_ms: 10,
    };
    let mut effects = WsfVesselStatusCacheEffects::new(
        &mut vessels,
        &schedules,
        &terminals,
        &mut corrections,
        &mut clock,
    );
    effects.update_cached_vessel(
        &mut retained,
        WsfVesselStatusUpdate {
            arriving_terminal_id: WsfOptionalNullable::Absent,
            departing_terminal_id: 5,
            departed_time: WsfOptionalNullable::Absent,
            departure_delta: WsfOptionalNullable::Absent,
            scheduled_departure_time: 0.0,
            gps_delay: WsfOptionalNullable::Absent,
            docked_time: WsfOptionalNullable::Absent,
            estimated_arrival_time: 0.0,
            heading: 0.0,
            id: "75".to_owned(),
            is_at_dock: false,
            location: crate::contract::MapPoint {
                latitude: 47.0,
                longitude: -122.0,
            },
            mmsi: WsfOptionalNullable::Absent,
            speed: 0.0,
            status_updated_at: 10,
            raw_source_status: None,
            info: WsfVesselStatusInfo {
                ada: WsfOptionalNullable::Absent,
                crossing: WsfOptionalNullable::Absent,
            },
        },
    );
}
