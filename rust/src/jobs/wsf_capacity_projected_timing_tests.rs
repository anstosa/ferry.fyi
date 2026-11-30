use super::*;

use crate::contract::{
    Crossing, CrossingEstimate, GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource,
    GpsDelaySignals, VesselInfo,
};
use crate::jobs::forecast_live_crossing::ForecastLiveCrossing;
use crate::jobs::forecast_live_crossing::{ForecastEstimateCapacity, LiveCrossingValue};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    Now,
    Service(u64),
}

struct Clock {
    calls: Vec<Call>,
    dates: Vec<(u64, u8)>,
    fail_service_at: Option<u64>,
    now: f64,
}

impl Clock {
    /// construct one deterministic timing authority.
    fn new(now: f64) -> Self {
        Self {
            calls: Vec::new(),
            dates: Vec::new(),
            fail_service_at: None,
            now,
        }
    }

    /// assign one projected service date.
    fn with_date(mut self, epoch_seconds: f64, date: u8) -> Self {
        self.dates.push((epoch_seconds.to_bits(), date));
        self
    }

    /// fail one trusted service-date projection.
    fn with_service_failure(mut self, epoch_seconds: f64) -> Self {
        self.fail_service_at = Some(epoch_seconds.to_bits());
        self
    }
}

impl WsfCapacityProjectedTimingClock for Clock {
    type Error = &'static str;
    type PacificServiceDate = u8;

    /// record one explicit source clock observation.
    fn local_now_seconds(&mut self) -> f64 {
        self.calls.push(Call::Now);
        self.now
    }

    /// record one trusted Pacific service-date projection.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.calls.push(Call::Service(epoch_seconds.to_bits()));
        // fail before manufacturing a date sentinel
        if self.fail_service_at == Some(epoch_seconds.to_bits()) {
            return Err("service date unavailable");
        }
        Ok(self
            .dates
            .iter()
            .find_map(|(instant, date)| (*instant == epoch_seconds.to_bits()).then_some(*date))
            .unwrap_or_default())
    }
}

/// construct one canonical GPS observation.
fn gps_delay(scheduled_departure_time: f64, delay_seconds: f64) -> GpsDelayDetails {
    GpsDelayDetails {
        confidence: GpsDelayConfidence::High,
        delay_seconds,
        explanation: "fixture".to_owned(),
        signals: GpsDelaySignals {
            dock_delay_seconds: None,
            eta_delay_seconds: None,
            progress: 0.5,
            scheduled_arrival_time: scheduled_departure_time + 1_200.0,
            scheduled_departure_time,
        },
        source: GpsDelayDetailsSource::Gps,
    }
}

/// construct one complete canonical vessel.
fn complete_vessel(id: &str) -> Vessel {
    Vessel {
        abbreviation: "VES".to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: None,
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: None,
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: id.to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: false,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: "Vessel".to_owned(),
        passenger_capacity: 0.0,
        speed: 0.0,
        tall_vehicle_capacity: 20.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 120.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// construct one represented fallback vessel.
fn fallback_vessel(id: &str) -> WsfScheduleSlotVessel<Vessel> {
    WsfScheduleSlotVessel::Fallback {
        abbreviation: "PART".to_owned(),
        id: id.to_owned(),
        name: "Partial".to_owned(),
        speed: 0.0,
        tall_vehicle_capacity: 20.0,
        vehicle_capacity: 120.0,
        vessel_watch_url: String::new(),
    }
}

/// construct one crossing with a recorded delay.
fn crossing(departure_delta: Option<f64>) -> ForecastLiveCrossing {
    Crossing {
        arrival_id: "2".to_owned(),
        departure_delta,
        departure_id: "1".to_owned(),
        departure_time: 0.0,
        drive_up_capacity: 50.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: 10.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
    .into()
}

/// construct one forecast estimate with explicit spaces.
fn estimate(drive_up_capacity: f64, reservable_capacity: Option<f64>) -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity,
        factors: None,
        full_probability: None,
        full_risk: None,
        reservable_capacity,
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// construct one public schedule slot.
fn slot(
    time: f64,
    has_passed: bool,
    vessel: WsfScheduleSlotVessel<Vessel>,
) -> WsfPublicScheduleSlot {
    WsfPublicScheduleSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: None,
        estimate_capacity: None,
        has_passed,
        mate_id: "2".to_owned(),
        time,
        vessel,
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: format!("fixture-{time}"),
    }
}

/// construct one public record without changing slot order.
fn record(slots: Vec<WsfPublicScheduleSlot>) -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: "2026-11-24".to_owned(),
        key: "1-2-2026-11-24".to_owned(),
        mate_id: "2".to_owned(),
        terminal_id: "1".to_owned(),
        slots,
        source_updated_at: Some(Some(1.0)),
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

#[test]
fn passed_slot_prefers_valid_observed_departure_over_gps_and_recorded_delay() {
    let time = 10_000.0;
    let mut vessel = complete_vessel("18");
    vessel.scheduled_departure_time = Some(time);
    vessel.departed_time = Some(time + 240.0);
    vessel.gps_delay = Some(gps_delay(time, 180.0));
    let mut target = slot(time, true, WsfScheduleSlotVessel::Cached(vessel));
    target.crossing = Some(crossing(Some(120.0)));
    let schedule = record(vec![target]);
    let mut clock = Clock::new(time + 300.0);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert_eq!(projected, time + 240.0);
    assert_eq!(clock.calls, vec![Call::Now]);
}

#[test]
fn observed_departure_accepts_the_exact_early_tolerance_boundary() {
    let time = 10_000.0;
    let mut vessel = complete_vessel("18");
    vessel.scheduled_departure_time = Some(time);
    vessel.departed_time = Some(time - EARLY_DEPARTURE_TOLERANCE_SECONDS);
    vessel.gps_delay = Some(gps_delay(time, 180.0));
    let schedule = record(vec![slot(
        time,
        true,
        WsfScheduleSlotVessel::Cached(vessel),
    )]);
    let mut clock = Clock::new(time + 300.0);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert_eq!(projected, time - EARLY_DEPARTURE_TOLERANCE_SECONDS);
    assert_eq!(clock.calls, vec![Call::Now]);
}

#[test]
fn duplicate_value_slots_preserve_stable_order_and_pointer_target_identity() {
    let time = 10_000.0;
    let mut first_vessel = complete_vessel("18");
    first_vessel.gps_delay = Some(gps_delay(time, 600.0));
    first_vessel.is_at_dock = Some(true);
    let first = slot(time, false, WsfScheduleSlotVessel::Cached(first_vessel));
    let target = first.clone();
    let schedule = record(vec![first, target]);
    let mut clock = Clock::new(time);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[1], &mut clock)
        .expect("projection");

    assert_eq!(projected, time + 360.0);
    assert!(clock.calls.is_empty());
}

#[test]
fn undocked_observed_leg_defers_recovery_until_the_next_same_vessel_sailing() {
    let mut current_vessel = complete_vessel("18");
    current_vessel.gps_delay = Some(gps_delay(10_000.0, 600.0));
    current_vessel.scheduled_departure_time = Some(10_000.0);
    current_vessel.departed_time = Some(10_100.0);
    current_vessel.is_at_dock = Some(false);
    let current = slot(
        10_000.0,
        true,
        WsfScheduleSlotVessel::Cached(current_vessel),
    );
    let foreign = slot(15_000.0, false, fallback_vessel("99"));
    let intermediate = slot(20_000.0, false, fallback_vessel("18"));
    let target = slot(30_000.0, false, fallback_vessel("18"));
    let schedule = record(vec![target, foreign, intermediate, current]);
    let mut clock = Clock::new(10_200.0);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert_eq!(projected, 30_360.0);
    assert_eq!(clock.calls, vec![Call::Now]);
}

#[test]
fn partial_vessel_capacity_applies_fullness_without_inventing_speed_fields() {
    let mut current_vessel = complete_vessel("18");
    current_vessel.gps_delay = Some(gps_delay(10_000.0, 600.0));
    current_vessel.scheduled_departure_time = Some(10_000.0);
    current_vessel.departed_time = Some(10_100.0);
    current_vessel.is_at_dock = Some(false);
    let current = slot(
        10_000.0,
        true,
        WsfScheduleSlotVessel::Cached(current_vessel),
    );
    let mut intermediate = slot(20_000.0, false, fallback_vessel("18"));
    intermediate.estimate = Some(estimate(0.0, Some(0.0)));
    let target = slot(30_000.0, false, fallback_vessel("18"));
    let schedule = record(vec![current, intermediate, target]);
    let mut clock = Clock::new(10_200.0);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[2], &mut clock)
        .expect("projection");

    assert_eq!(projected, 30_480.0);
    assert_eq!(clock.calls, vec![Call::Now]);

    let mut missing_capacity = schedule.clone();
    missing_capacity.slots[1].estimate_capacity = Some(ForecastEstimateCapacity {
        drive_up: LiveCrossingValue::Missing,
        reservable: LiveCrossingValue::Null,
    });
    let mut clock = Clock::new(10_200.0);
    let projected =
        wsf_capacity_projected_departure(&missing_capacity, &missing_capacity.slots[2], &mut clock)
            .expect("missing drive-up projection");
    assert_eq!(projected, 30_360.0);

    let mut live = crossing(None);
    live.drive_up_capacity = LiveCrossingValue::Null;
    live.reservable_capacity = LiveCrossingValue::Value(10.0);
    live.total_capacity = LiveCrossingValue::Value(100.0);
    let mut passed = slot(40_000.0, true, fallback_vessel("18"));
    passed.crossing = Some(live.clone());
    assert_eq!(get_slot_fullness(&passed), Some(90.0));
    live.drive_up_capacity = LiveCrossingValue::Missing;
    passed.crossing = Some(live.clone());
    assert_eq!(get_slot_fullness(&passed), None);
    live.drive_up_capacity = LiveCrossingValue::Value(10.0);
    live.total_capacity = LiveCrossingValue::Null;
    passed.crossing = Some(live);
    assert_eq!(get_slot_fullness(&passed), None);
}

#[test]
fn fallback_vessel_still_observes_service_day_before_missing_live_delay() {
    let time = 10_000.0;
    let mut target = slot(time, false, fallback_vessel(""));
    target.crossing = Some(crossing(Some(180.0)));
    let schedule = record(vec![target]);
    let mut clock = Clock::new(11_000.0)
        .with_date(time, 7)
        .with_date(11_000.0, 7);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert_eq!(projected, time + 180.0);
    assert_eq!(
        clock.calls,
        vec![
            Call::Service(time.to_bits()),
            Call::Now,
            Call::Service(11_000.0_f64.to_bits()),
        ]
    );
}

#[test]
fn future_service_day_rejects_vessel_delay_but_retains_recorded_delay() {
    let time = 10_000.0;
    let mut vessel = complete_vessel("18");
    vessel.departure_delta = Some(600.0);
    let mut target = slot(time, false, WsfScheduleSlotVessel::Cached(vessel));
    target.crossing = Some(crossing(Some(180.0)));
    let schedule = record(vec![target]);
    let mut clock = Clock::new(11_000.0)
        .with_date(time, 8)
        .with_date(11_000.0, 7);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert_eq!(projected, time + 180.0);
    assert_eq!(
        clock.calls,
        vec![
            Call::Service(time.to_bits()),
            Call::Now,
            Call::Service(11_000.0_f64.to_bits()),
        ]
    );
}

#[test]
fn matching_negative_gps_delay_is_authoritative_and_clamped_to_zero() {
    let time = 10_000.0;
    let mut vessel = complete_vessel("18");
    vessel.gps_delay = Some(gps_delay(time, -60.0));
    let mut target = slot(time, false, WsfScheduleSlotVessel::Cached(vessel));
    target.crossing = Some(crossing(Some(600.0)));
    let schedule = record(vec![target]);
    let mut clock = Clock::new(time);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert_eq!(projected, time);
    assert!(clock.calls.is_empty());
}

#[test]
fn invalid_scheduled_number_remains_invalid_without_ambient_time_projection() {
    let time = f64::NAN;
    let schedule = record(vec![slot(time, false, fallback_vessel(""))]);
    let mut clock = Clock::new(11_000.0);

    let projected = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect("projection");

    assert!(projected.is_nan());
    assert_eq!(
        clock.calls,
        vec![
            Call::Service(time.to_bits()),
            Call::Now,
            Call::Service(11_000.0_f64.to_bits()),
        ]
    );
}

#[test]
fn service_date_failure_returns_before_clock_or_departure_projection() {
    let time = 10_000.0;
    let schedule = record(vec![slot(time, false, fallback_vessel(""))]);
    let mut clock = Clock::new(11_000.0).with_service_failure(time);

    let error = wsf_capacity_projected_departure(&schedule, &schedule.slots[0], &mut clock)
        .expect_err("service-date authority failure");

    assert_eq!(
        error,
        WsfCapacityProjectedTimingError::Authority("service date unavailable")
    );
    assert_eq!(clock.calls, vec![Call::Service(time.to_bits())]);
}

#[test]
fn luxon_projection_clips_fractional_milliseconds_in_reviewed_wsf_epoch() {
    let below_millisecond = luxon_departure_seconds::<&'static str>(1_782_072_000.000_9, 1.0)
        .expect("reviewed fractional projection");
    let above_millisecond = luxon_departure_seconds::<&'static str>(1_782_072_000.001_9, 1.0)
        .expect("reviewed fractional projection");

    assert_eq!(below_millisecond, 1_782_072_060.0);
    assert_eq!(above_millisecond, 1_782_072_060.001);
}

#[test]
fn luxon_projection_preserves_invalid_source_and_upper_overflow_boundaries() {
    let invalid_source =
        luxon_departure_seconds::<&'static str>(f64::NAN, 0.0).expect("invalid DateTime result");
    let upper_overflow = luxon_departure_seconds::<&'static str>(8_640_000_000_000.0, 1.0)
        .expect("invalid DateTime result");

    assert!(invalid_source.is_nan());
    assert!(upper_overflow.is_nan());
    assert_eq!(
        luxon_departure_seconds::<&'static str>(1_782_072_000.0, f64::INFINITY),
        Err(WsfCapacityProjectedTimingError::InvalidDelayMinutes)
    );
    assert_eq!(
        luxon_departure_seconds::<&'static str>(0.000_9, 1.0),
        Err(WsfCapacityProjectedTimingError::UnsupportedFractionalScheduledSeconds)
    );
}
