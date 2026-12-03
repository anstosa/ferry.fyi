use std::collections::BTreeMap;

use super::*;
use crate::jobs::forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation;
use crate::jobs::forecast_demand_shock_history::{
    DemandShockPacificProjection, DemandShockPacificServiceCalendar, DemandShockRouteId,
};

const AS_OF: f64 = 1_782_154_800.0;
const TARGET_TIME: f64 = 1_782_234_000.0;
const REFERENCE_START: f64 = 1_719_082_800.0;
const RECENT_START: f64 = 1_780_340_400.0;
const DAY_SECONDS: f64 = 24.0 * 60.0 * 60.0;

/// Describe one held Pacific projection result.
#[derive(Clone)]
struct CalendarSpec {
    hour: u8,
    month: u8,
    service_date: &'static str,
    weekday: u8,
}

/// Project only held buckets and Pacific calendar boundaries.
struct FixtureCalendar {
    bounds_calls: usize,
    bounds_error: bool,
    identity: u8,
    projection_calls: usize,
    projection_error_epoch: Option<u64>,
    rows: BTreeMap<u64, CalendarSpec>,
}

impl FixtureCalendar {
    /// Construct one stable held calendar authority.
    fn new() -> Self {
        Self {
            bounds_calls: 0,
            bounds_error: false,
            identity: 7,
            projection_calls: 0,
            projection_error_epoch: None,
            rows: BTreeMap::new(),
        }
    }

    /// Attach one exact held projection to an epoch.
    fn insert(&mut self, epoch: f64, spec: CalendarSpec) {
        self.rows.insert(epoch.to_bits(), spec);
    }
}

impl DemandShockPacificProjection for FixtureCalendar {
    type Error = &'static str;
    type Identity = u8;

    /// Identify this exact held calendar table.
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// Return one held Pacific service-calendar observation.
    fn project_pacific_service_calendar(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.projection_calls += 1;
        // expose one exact projection failure without changing authority
        if self.projection_error_epoch == Some(epoch_seconds.to_bits()) {
            return Err("projection failed");
        }
        let default_spec = CalendarSpec {
            hour: 10,
            month: 6,
            service_date: "2026-06-23",
            weekday: 2,
        };
        let spec = self
            .rows
            .get(&epoch_seconds.to_bits())
            .unwrap_or(&default_spec);
        Ok(DemandShockPacificServiceCalendar::new(
            spec.hour,
            spec.month,
            spec.service_date.to_owned(),
            spec.weekday,
        ))
    }
}

impl DemandShockCohortCalendarPort for FixtureCalendar {
    /// Return held Luxon-derived two-year and twenty-one-day boundaries.
    fn observe_cohort_calendar(
        &mut self,
        _as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.bounds_calls += 1;
        // retain one exact port failure for propagation tests
        if self.bounds_error {
            return Err("bounds failed");
        }
        Ok(DemandShockCohortCalendarObservation {
            recent_start: RECENT_START,
            reference_start: REFERENCE_START,
        })
    }
}

/// Supply exact powers of two for the supported closed vectors.
struct NativePow2;

impl ForecastDemandShockPow2Port for NativePow2 {
    /// Evaluate one test-only native vector compared with actual source output.
    fn pow2(&mut self, exponent: f64) -> f64 {
        2.0_f64.powf(exponent)
    }
}

/// Remove decay only in ordering and boundary tests.
#[derive(Default)]
struct UnitPow2 {
    calls: usize,
}

impl ForecastDemandShockPow2Port for UnitPow2 {
    /// Count each exact held decay request and return unit weight.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        self.calls += 1;
        1.0
    }
}

/// Reject every decay call in an early-exit test.
struct RejectPow2;

impl ForecastDemandShockPow2Port for RejectPow2 {
    /// Fail if invalid capacity reaches numerical work.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        panic!("invalid capacity reached pow2")
    }
}

/// Construct one raw crossing with an explicit source capacity shape.
fn crossing(epoch: f64, occupied_share: f64, total_capacity: f64) -> DemandShockCrossing {
    DemandShockCrossing {
        arrival_id: DemandShockRouteId::Text("14".to_owned()),
        departure_id: DemandShockRouteId::Text("5".to_owned()),
        departure_delta: None,
        departure_time: epoch,
        drive_up_capacity: total_capacity * (1.0 - occupied_share),
        is_cancelled: false,
        reservable_capacity: Some(0.0),
        total_capacity,
    }
}

/// Construct one non-null normalization occurrence whose observed share is NaN.
fn nan_crossing(epoch: f64) -> DemandShockCrossing {
    let mut crossing = crossing(epoch, 0.5, 1.0);
    crossing.drive_up_capacity = f64::NAN;
    crossing
}

/// Construct the exact target direction and original departure.
fn target(departure_time: f64) -> DemandShockTarget {
    DemandShockTarget {
        arrival_id: "14".to_owned(),
        departure_id: "5".to_owned(),
        departure_time,
    }
}

/// Construct one normalized base sample at forty-percent occupancy.
fn base_samples() -> [DemandShockBaseSample; 1] {
    [DemandShockBaseSample {
        drive_up_capacity: 0.6,
        reservable_capacity: Some(0.0),
        weight: 1.0,
    }]
}

/// Add established reference and recent-regime rows to one fixture.
fn add_established_rows(rows: &mut Vec<DemandShockCrossing>, calendar: &mut FixtureCalendar) {
    let reference_ages = [180.0, 360.0, 540.0, 720.0];
    // construct twenty exact integer-half-life reference rows
    for index in 0..20 {
        let age_days = reference_ages[index % reference_ages.len()];
        rows.push(crossing(AS_OF - age_days * DAY_SECONDS, 0.5, 1.0));
    }
    // construct eight recent rows over two service dates
    for index in 0..8 {
        let age_days = if index < 4 { 7.0 } else { 14.0 };
        let epoch = AS_OF - age_days * DAY_SECONDS;
        rows.push(crossing(epoch, 0.7, 1.0));
        calendar.insert(
            epoch,
            CalendarSpec {
                hour: 10,
                month: 6,
                service_date: if index < 4 {
                    "2026-06-15"
                } else {
                    "2026-06-08"
                },
                weekday: 2,
            },
        );
    }
}

/// Add newest-five ordering, a reference hole and one excluded older row.
fn add_same_day_rows(rows: &mut Vec<DemandShockCrossing>, calendar: &mut FixtureCalendar) {
    let newest = AS_OF - 30.0 * 60.0;
    let tied = AS_OF - 60.0 * 60.0;
    let missing = AS_OF - 90.0 * 60.0;
    let fourth = AS_OF - 120.0 * 60.0;
    let older = AS_OF - 150.0 * 60.0;
    rows.push(crossing(newest, 0.1, 1.0));
    rows.push(crossing(tied, 0.1, 1.0));
    rows.push(crossing(tied, 1.0, 1.0));
    rows.push(crossing(missing, 0.8, 1.0));
    rows.push(crossing(fourth, 0.1, 1.0));
    rows.push(crossing(older, 1.0, 1.0));
    calendar.insert(
        missing,
        CalendarSpec {
            hour: 15,
            month: 6,
            service_date: "2026-06-22",
            weekday: 2,
        },
    );
}

/// Build the complete raw held fixture and its projection authority.
fn full_fixture() -> (Vec<DemandShockCrossing>, FixtureCalendar) {
    let mut rows = Vec::new();
    let mut calendar = FixtureCalendar::new();
    add_established_rows(&mut rows, &mut calendar);
    add_same_day_rows(&mut rows, &mut calendar);
    (rows, calendar)
}

/// Build one accepted index whose anchor buckets match actual held Luxon instants.
fn actual_oracle_fixture() -> (Vec<DemandShockCrossing>, FixtureCalendar) {
    let mut rows = Vec::new();
    let mut calendar = FixtureCalendar::new();
    let reference_groups = [
        (
            180.0,
            CalendarSpec {
                hour: 10,
                month: 6,
                service_date: "2025-12-24",
                weekday: 2,
            },
        ),
        (
            360.0,
            CalendarSpec {
                hour: 11,
                month: 6,
                service_date: "2025-06-27",
                weekday: 1,
            },
        ),
        (
            540.0,
            CalendarSpec {
                hour: 10,
                month: 6,
                service_date: "2024-12-29",
                weekday: 1,
            },
        ),
    ];
    // create one established exact-half-life reference group for each anchor bucket
    for (age_days, spec) in reference_groups {
        let epoch = AS_OF - age_days * DAY_SECONDS;
        for _ in 0..20 {
            rows.push(crossing(epoch, 0.5, 1.0));
        }
        calendar.insert(epoch, spec);
    }
    // retain the target bucket's exact recent cohort
    for index in 0..8 {
        let age_days = if index < 4 { 7.0 } else { 14.0 };
        let epoch = AS_OF - age_days * DAY_SECONDS;
        rows.push(crossing(epoch, 0.7, 1.0));
        calendar.insert(
            epoch,
            CalendarSpec {
                hour: 10,
                month: 6,
                service_date: if index < 4 {
                    "2026-06-15"
                } else {
                    "2026-06-08"
                },
                weekday: 2,
            },
        );
    }
    let same_day = [
        (AS_OF - 30.0 * 60.0, 0.1, 11, "2026-06-22"),
        (AS_OF - 60.0 * 60.0, 0.1, 11, "2026-06-22"),
        (AS_OF - 60.0 * 60.0, 1.0, 11, "2026-06-22"),
        (AS_OF - 90.0 * 60.0, 0.8, 10, "2026-06-22"),
        (AS_OF - 120.0 * 60.0, 0.1, 10, "2026-06-22"),
        (AS_OF - 150.0 * 60.0, 1.0, 9, "2026-06-22"),
    ];
    // attach actual Monday anchor buckets while preserving the tied source order
    for (epoch, share, hour, service_date) in same_day {
        rows.push(crossing(epoch, share, 1.0));
        calendar.insert(
            epoch,
            CalendarSpec {
                hour,
                month: 6,
                service_date,
                weekday: 1,
            },
        );
    }
    (rows, calendar)
}

/// Encode exact binary64 output while normalizing NaN payloads.
fn number_token(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one nullable signal in source result order.
fn signal_token(signal: Option<ForecastDemandShockSignal>) -> String {
    let Some(signal) = signal else {
        return "null".to_owned();
    };
    format!(
        "base={};effective={};delta={};observed={};raw={};reference={};size={};target={}",
        signal
            .base_occupied_share
            .map_or_else(|| "null".to_owned(), number_token),
        number_token(signal.effective_sample_size),
        number_token(signal.occupied_share_delta),
        number_token(signal.observed_occupied_share),
        number_token(signal.raw_residual),
        number_token(signal.reference_occupied_share),
        signal.sample_size,
        signal
            .target_occupied_share
            .map_or_else(|| "null".to_owned(), number_token),
    )
}

/// Encode one complete adjustment and its retained components.
fn adjustment_token(adjustment: ForecastDemandShockAdjustment) -> String {
    format!(
        "delta={};recent={};same={}",
        number_token(adjustment.occupied_share_delta),
        signal_token(adjustment.recent_regime),
        signal_token(adjustment.same_day),
    )
}

/// Stop before raw indexing, calendars or numerical ports for nonpositive capacity.
#[test]
fn nonpositive_capacity_exits_before_every_port() {
    let rows = [DemandShockCrossing {
        departure_time: f64::NAN,
        ..crossing(1.0, 0.5, 1.0)
    }];
    let mut calendar = FixtureCalendar::new();
    calendar.bounds_error = true;
    calendar.projection_error_epoch = Some(1.0_f64.to_bits());
    let mut pow2 = RejectPow2;
    let adjustment = get_demand_shock_adjustment(
        AS_OF,
        &base_samples(),
        DemandShockAdjustmentHistory::<u8>::Raw(&rows),
        &target(TARGET_TIME),
        0.0,
        &mut calendar,
        &mut pow2,
    )
    .unwrap();

    assert_eq!(adjustment.occupied_share_delta, 0.0);
    assert_eq!(adjustment.recent_regime, None);
    assert_eq!(adjustment.same_day, None);
    assert_eq!(calendar.projection_calls, 0);
    assert_eq!(calendar.bounds_calls, 0);
}

/// Select newest five stably, preserve tied order and never fill a reference hole.
#[test]
fn same_day_selection_precedes_residual_derivation_without_backfill() {
    let (rows, mut calendar) = full_fixture();
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    let mut pow2 = UnitPow2::default();
    let signal = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(TARGET_TIME),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("four residuals survive the fixed newest-five selection");

    assert_eq!(signal.sample_size, 4);
    assert_eq!(
        signal.observed_occupied_share.to_bits(),
        0x3fd4_cccc_cccc_cccc
    );

    let (mut reversed_rows, mut reversed_calendar) = full_fixture();
    reversed_rows.swap(29, 30);
    let reversed_index =
        create_demand_shock_history_index(&reversed_rows, &mut reversed_calendar).unwrap();
    let reversed = get_history_same_day_signal(
        AS_OF,
        &reversed_index,
        &target(TARGET_TIME),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut reversed_calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("the reversed tied source order remains observable");
    assert_ne!(
        signal.observed_occupied_share.to_bits(),
        reversed.observed_occupied_share.to_bits()
    );
}

/// Consume newest-five slots before dropping nonfinite observed residual rows.
#[test]
fn nonfinite_observations_consume_slots_without_older_backfill() {
    let mut rows = Vec::new();
    let mut calendar = FixtureCalendar::new();
    add_established_rows(&mut rows, &mut calendar);
    rows.push(nan_crossing(AS_OF - 30.0 * 60.0));
    rows.push(nan_crossing(AS_OF - 40.0 * 60.0));
    rows.push(crossing(AS_OF - 50.0 * 60.0, 0.6, 1.0));
    rows.push(crossing(AS_OF - 60.0 * 60.0, 0.7, 1.0));
    rows.push(crossing(AS_OF - 70.0 * 60.0, 0.8, 1.0));
    rows.push(crossing(AS_OF - 80.0 * 60.0, 1.0, 1.0));
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    let mut pow2 = UnitPow2::default();
    let signal = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(TARGET_TIME),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("two dropped newest rows leave exactly three residuals");
    assert_eq!(signal.sample_size, 3);

    let third_nan_index = rows.len() - 4;
    rows[third_nan_index] = nan_crossing(AS_OF - 50.0 * 60.0);
    let mut calendar = FixtureCalendar::new();
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    let signal = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(TARGET_TIME),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap();
    assert_eq!(signal, None);
}

/// Preserve four-hour, finalization-lag, target exclusion and six-hour boundaries.
#[test]
fn same_day_window_and_horizon_boundaries_are_exact() {
    let mut rows = Vec::new();
    let mut calendar = FixtureCalendar::new();
    add_established_rows(&mut rows, &mut calendar);
    let lower = AS_OF - 4.0 * 60.0 * 60.0;
    let middle = AS_OF - 2.0 * 60.0 * 60.0;
    let newest = AS_OF - 601.0;
    rows.push(crossing(lower, 0.8, 1.0));
    let mut adjusted_target = crossing(middle, 0.7, 1.0);
    adjusted_target.departure_delta = Some(300.0);
    rows.push(adjusted_target);
    rows.push(crossing(newest, 0.6, 1.0));
    rows.push(crossing(lower - 1.0, 1.0, 1.0));
    rows.push(crossing(AS_OF - 600.0, 1.0, 1.0));
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    let mut pow2 = UnitPow2::default();
    let at_six = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(AS_OF + 6.0 * 60.0 * 60.0),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("both half-open edges retain exactly three rows");
    assert_eq!(at_six.sample_size, 3);
    assert_ne!(at_six.occupied_share_delta, 0.0);

    let past_six = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(AS_OF + 6.0 * 60.0 * 60.0 + 1.0),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("horizon decay does not remove the held signal");
    assert_eq!(past_six.occupied_share_delta, 0.0);

    let excluded_target = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(middle),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap();
    assert_eq!(excluded_target, None);
}

/// Preserve raw-index and preindexed source modes through full composition.
#[test]
fn raw_and_preindexed_adjustments_are_identical() {
    let (rows, mut raw_calendar) = full_fixture();
    let mut raw_pow2 = UnitPow2::default();
    let raw = get_demand_shock_adjustment(
        AS_OF,
        &base_samples(),
        DemandShockAdjustmentHistory::<u8>::Raw(&rows),
        &target(TARGET_TIME),
        1.0,
        &mut raw_calendar,
        &mut raw_pow2,
    )
    .unwrap();

    let mut indexed_calendar = FixtureCalendar::new();
    add_established_rows(&mut Vec::new(), &mut indexed_calendar);
    add_same_day_rows(&mut Vec::new(), &mut indexed_calendar);
    let index = create_demand_shock_history_index(&rows, &mut indexed_calendar).unwrap();
    let mut indexed_pow2 = UnitPow2::default();
    let indexed = get_demand_shock_adjustment(
        AS_OF,
        &base_samples(),
        DemandShockAdjustmentHistory::Indexed(&index),
        &target(TARGET_TIME),
        1.0,
        &mut indexed_calendar,
        &mut indexed_pow2,
    )
    .unwrap();

    assert_eq!(raw, indexed);
    assert!(raw.recent_regime.is_some());
    assert!(raw.same_day.is_some());
}

/// Propagate raw-index and established-calendar failures without reinterpretation.
#[test]
fn index_and_calendar_errors_propagate_exactly() {
    let rows = [crossing(1.0, 0.5, 1.0)];
    let mut calendar = FixtureCalendar::new();
    calendar.projection_error_epoch = Some(1.0_f64.to_bits());
    let mut pow2 = UnitPow2::default();
    let history_error = get_demand_shock_adjustment(
        AS_OF,
        &base_samples(),
        DemandShockAdjustmentHistory::<u8>::Raw(&rows),
        &target(TARGET_TIME),
        1.0,
        &mut calendar,
        &mut pow2,
    );
    assert_eq!(
        history_error,
        Err(ForecastDemandShockAdjustmentError::History(
            DemandShockHistoryError::Projection("projection failed")
        ))
    );

    let (rows, mut calendar) = full_fixture();
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    calendar.bounds_error = true;
    let calendar_error = get_demand_shock_adjustment(
        AS_OF,
        &base_samples(),
        DemandShockAdjustmentHistory::Indexed(&index),
        &target(TARGET_TIME),
        1.0,
        &mut calendar,
        &mut pow2,
    );
    assert_eq!(
        calendar_error,
        Err(ForecastDemandShockAdjustmentError::Cohort(
            DemandShockCohortError::Calendar("bounds failed")
        ))
    );
}

/// Emit complete actual-source adjustment vectors for the isolated checker.
#[test]
fn closed_oracle_vectors() {
    let (rows, mut calendar) = actual_oracle_fixture();
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    let mut pow2 = NativePow2;
    let same_day = get_history_same_day_signal(
        AS_OF,
        &index,
        &target(TARGET_TIME),
        DemandShockCohortTargetCapacity::new(1.0).unwrap(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap();
    let adjustment = get_demand_shock_adjustment(
        AS_OF,
        &base_samples(),
        DemandShockAdjustmentHistory::Indexed(&index),
        &target(TARGET_TIME),
        1.0,
        &mut calendar,
        &mut pow2,
    )
    .unwrap();
    let lines = [
        format!("supported/same-day={}", signal_token(same_day)),
        format!("supported/adjustment={}", adjustment_token(adjustment)),
    ];

    assert_eq!(lines.len(), 2);
    // checker-only emission keeps ordinary tests quiet
    if std::env::var_os("FORECAST_DEMAND_SHOCK_ADJUSTMENT_EMIT_ORACLE").is_some() {
        println!("forecast demand shock adjustment oracle begin");
        // preserve exact protocol order for cross-language comparison
        for line in lines {
            println!("{line}");
        }
        println!("forecast demand shock adjustment oracle end");
    }
}
