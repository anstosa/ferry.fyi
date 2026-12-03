use std::collections::BTreeMap;

use super::*;
use crate::jobs::forecast_demand_shock_history::{
    DemandShockCrossing, DemandShockPacificServiceCalendar, DemandShockRouteId,
    create_demand_shock_history_index,
};

const AS_OF: f64 = 1_782_154_800.0;
const TARGET_TIME: f64 = 1_782_234_000.0;
const REFERENCE_START: f64 = 1_719_082_800.0;
const RECENT_START: f64 = 1_780_340_400.0;
const RECENT_END: f64 = AS_OF - 600.0;
const DAY_SECONDS: f64 = 24.0 * 60.0 * 60.0;

/// Describe one held Pacific projection result.
#[derive(Clone)]
struct CalendarSpec {
    hour: u8,
    month: u8,
    service_date: &'static str,
    weekday: u8,
}

/// Project held buckets and exact calendar windows without a runtime clock or zone database.
struct FixtureCalendar {
    anchor_hour: DemandShockHour,
    anchor_month: DemandShockMonth,
    calendar_calls: Vec<f64>,
    identity: u8,
    identity_after_bounds: Option<u8>,
    projection_calls: Vec<f64>,
    rows: BTreeMap<u64, CalendarSpec>,
}

impl FixtureCalendar {
    /// Construct one stable Pacific authority with source-compatible defaults.
    fn new() -> Self {
        Self {
            anchor_hour: DemandShockHour::Valid(10),
            anchor_month: DemandShockMonth::Valid(6),
            calendar_calls: Vec::new(),
            identity: 7,
            identity_after_bounds: None,
            projection_calls: Vec::new(),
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
        self.projection_calls.push(epoch_seconds);
        let default_spec = CalendarSpec {
            hour: match self.anchor_hour {
                DemandShockHour::Valid(hour) => hour,
                DemandShockHour::Invalid => return Ok(None),
            },
            month: match self.anchor_month {
                DemandShockMonth::Valid(month) => month,
                DemandShockMonth::Invalid => return Ok(None),
            },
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
        as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.calendar_calls.push(as_of);
        // simulate an authority replacement after one bounds observation
        if let Some(identity) = self.identity_after_bounds {
            self.identity = identity;
        }
        Ok(DemandShockCohortCalendarObservation {
            recent_start: RECENT_START,
            reference_start: REFERENCE_START,
        })
    }
}

/// Supply exact powers of two for integer half-life vectors.
struct NativePow2;

impl ForecastDemandShockPow2Port for NativePow2 {
    /// Evaluate one test-only native vector known to match the extracted source cases.
    fn pow2(&mut self, exponent: f64) -> f64 {
        2.0_f64.powf(exponent)
    }
}

/// Remove decay only in selection and threshold tests that do not compare source weights.
struct UnitPow2;

impl ForecastDemandShockPow2Port for UnitPow2 {
    /// Return one so row selection alone determines the fixture result.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        1.0
    }
}

/// Count calls to prove authority loss stops before held weight evaluation.
#[derive(Default)]
struct CountingPow2 {
    calls: usize,
}

impl ForecastDemandShockPow2Port for CountingPow2 {
    /// Record one forbidden-or-allowed primitive evaluation.
    fn pow2(&mut self, _exponent: f64) -> f64 {
        self.calls += 1;
        1.0
    }
}

/// Construct one accepted raw crossing occurrence.
fn crossing(epoch: f64, occupied_share: f64) -> DemandShockCrossing {
    DemandShockCrossing {
        arrival_id: DemandShockRouteId::Text("14".to_owned()),
        departure_id: DemandShockRouteId::Text("5".to_owned()),
        departure_delta: None,
        departure_time: epoch,
        drive_up_capacity: 100.0 * (1.0 - occupied_share),
        is_cancelled: false,
        reservable_capacity: Some(0.0),
        total_capacity: 100.0,
    }
}

/// Construct one non-null normalization occurrence whose numeric share is NaN.
fn nan_crossing(epoch: f64) -> DemandShockCrossing {
    let mut crossing = crossing(epoch, 0.5);
    crossing.drive_up_capacity = f64::NAN;
    crossing
}

/// Construct the exact target direction and original departure.
fn target() -> DemandShockTarget {
    DemandShockTarget {
        arrival_id: "14".to_owned(),
        departure_id: "5".to_owned(),
        departure_time: TARGET_TIME,
    }
}

/// Construct one post-guard target capacity.
fn target_capacity() -> DemandShockCohortTargetCapacity {
    DemandShockCohortTargetCapacity::new(100.0).expect("positive target is admitted")
}

/// Construct established reference rows at exact integer half-lives.
fn reference_rows(count: usize) -> Vec<DemandShockCrossing> {
    let ages = [180.0, 360.0, 540.0, 720.0];
    (0..count)
        .map(|index| crossing(AS_OF - ages[index % ages.len()] * DAY_SECONDS, 0.5))
        .collect()
}

/// Construct recent rows over two exact service dates and integer half-lives.
fn recent_rows(count: usize) -> Vec<DemandShockCrossing> {
    (0..count)
        .map(|index| {
            let age_days = if index < 4 { 7.0 } else { 14.0 };
            crossing(AS_OF - age_days * DAY_SECONDS, 0.7)
        })
        .collect()
}

/// Attach exact service-date evidence to recent integer-half-life rows.
fn add_recent_calendar_specs(calendar: &mut FixtureCalendar, one_date: bool) {
    calendar.insert(
        AS_OF - 7.0 * DAY_SECONDS,
        CalendarSpec {
            hour: 10,
            month: 6,
            service_date: "2026-06-15",
            weekday: 2,
        },
    );
    calendar.insert(
        AS_OF - 14.0 * DAY_SECONDS,
        CalendarSpec {
            hour: 10,
            month: 6,
            service_date: if one_date { "2026-06-15" } else { "2026-06-08" },
            weekday: 2,
        },
    );
}

/// Encode exact binary64 output while normalizing NaN payloads.
fn number_token(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one established reference result.
fn reference_token(reference: Option<DemandShockReferenceStats>) -> String {
    let Some(reference) = reference else {
        return "null".to_owned();
    };
    format!(
        "effective={};mean={};size={}",
        number_token(reference.effective_sample_size),
        number_token(reference.mean),
        reference.sample_size,
    )
}

/// Encode one recent signal result.
fn signal_token(signal: Option<ForecastDemandShockSignal>) -> String {
    let Some(signal) = signal else {
        return "null".to_owned();
    };
    format!(
        "base={};effective={};delta={};observed={};raw={};reference={};size={};target={}",
        number_token(
            signal
                .base_occupied_share
                .expect("recent base is populated")
        ),
        number_token(signal.effective_sample_size),
        number_token(signal.occupied_share_delta),
        number_token(signal.observed_occupied_share),
        number_token(signal.raw_residual),
        number_token(signal.reference_occupied_share),
        signal.sample_size,
        number_token(
            signal
                .target_occupied_share
                .expect("recent target is populated")
        ),
    )
}

/// Reuse exact normalization and weighted filtering for held base samples.
#[test]
fn base_occupied_share_filters_invalid_values_and_weights() {
    let samples = [
        DemandShockBaseSample {
            drive_up_capacity: 60.0,
            reservable_capacity: Some(0.0),
            weight: 1.0,
        },
        DemandShockBaseSample {
            drive_up_capacity: f64::NAN,
            reservable_capacity: None,
            weight: 1.0,
        },
        DemandShockBaseSample {
            drive_up_capacity: 0.0,
            reservable_capacity: None,
            weight: 0.0,
        },
    ];

    assert_eq!(
        get_base_occupied_share(&samples, target_capacity()),
        Some(0.4)
    );
    assert_eq!(get_base_occupied_share(&[], target_capacity()), None);
    assert!(DemandShockCohortTargetCapacity::new(0.0).is_none());
    let nan_target = DemandShockCohortTargetCapacity::new(f64::NAN)
        .expect("the source nonpositive guard admits NaN");
    assert_eq!(get_base_occupied_share(&samples, nan_target), None);
}

/// Enforce nineteen-to-twenty reference strength and both half-open time edges.
#[test]
fn reference_requires_twenty_rows_and_uses_half_open_window() {
    let nineteen = reference_rows(19);
    let mut calendar = FixtureCalendar::new();
    let index = create_demand_shock_history_index(&nineteen, &mut calendar).unwrap();
    let mut pow2 = UnitPow2;
    assert_eq!(
        get_reference_stats(
            TARGET_TIME,
            AS_OF,
            &index,
            &target(),
            target_capacity(),
            &mut calendar,
            &mut pow2,
        )
        .unwrap(),
        None
    );

    let mut twenty = reference_rows(19);
    twenty.push(crossing(REFERENCE_START, 0.5));
    twenty.push(crossing(REFERENCE_START - 1.0, 1.0));
    twenty.push(crossing(RECENT_START, 1.0));
    let mut calendar = FixtureCalendar::new();
    let index = create_demand_shock_history_index(&twenty, &mut calendar).unwrap();
    let reference = get_reference_stats(
        TARGET_TIME,
        AS_OF,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("the exact lower edge is the twentieth row");
    assert_eq!(reference.sample_size, 20);
    assert_eq!(reference.mean, 0.5);
}

/// Enforce seven-to-eight recent rows, two service dates and the strict end edge.
#[test]
fn recent_regime_requires_eight_rows_and_two_service_dates() {
    let base = [DemandShockBaseSample {
        drive_up_capacity: 60.0,
        reservable_capacity: Some(0.0),
        weight: 1.0,
    }];
    let mut seven = reference_rows(20);
    seven.extend(recent_rows(7));
    let mut calendar = FixtureCalendar::new();
    add_recent_calendar_specs(&mut calendar, false);
    let index = create_demand_shock_history_index(&seven, &mut calendar).unwrap();
    let mut pow2 = UnitPow2;
    assert_eq!(
        get_recent_regime_signal(
            AS_OF,
            &base,
            &index,
            &target(),
            target_capacity(),
            &mut calendar,
            &mut pow2,
        )
        .unwrap(),
        None
    );

    let mut eight = reference_rows(20);
    eight.extend(recent_rows(7));
    eight.push(crossing(RECENT_START, 0.7));
    eight.push(crossing(RECENT_END, 1.0));
    let mut calendar = FixtureCalendar::new();
    add_recent_calendar_specs(&mut calendar, false);
    calendar.insert(
        RECENT_START,
        CalendarSpec {
            hour: 10,
            month: 6,
            service_date: "2026-06-01",
            weekday: 2,
        },
    );
    let index = create_demand_shock_history_index(&eight, &mut calendar).unwrap();
    let signal = get_recent_regime_signal(
        AS_OF,
        &base,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("the lower edge is included while the finalized end is excluded");
    assert_eq!(signal.sample_size, 8);
    assert_eq!(signal.occupied_share_delta, 0.12);

    let mut one_date = reference_rows(20);
    one_date.extend(recent_rows(8));
    let mut calendar = FixtureCalendar::new();
    add_recent_calendar_specs(&mut calendar, true);
    let index = create_demand_shock_history_index(&one_date, &mut calendar).unwrap();
    assert_eq!(
        get_recent_regime_signal(
            AS_OF,
            &base,
            &index,
            &target(),
            target_capacity(),
            &mut calendar,
            &mut pow2,
        )
        .unwrap(),
        None
    );

    let mut nan_evidence = reference_rows(20);
    nan_evidence.extend((0..7).map(|_| crossing(AS_OF - 7.0 * DAY_SECONDS, 0.7)));
    let nan_epoch = AS_OF - 13.0 * DAY_SECONDS;
    nan_evidence.push(nan_crossing(nan_epoch));
    let mut calendar = FixtureCalendar::new();
    calendar.insert(
        AS_OF - 7.0 * DAY_SECONDS,
        CalendarSpec {
            hour: 10,
            month: 6,
            service_date: "2026-06-15",
            weekday: 2,
        },
    );
    calendar.insert(
        nan_epoch,
        CalendarSpec {
            hour: 10,
            month: 6,
            service_date: "2026-06-09",
            weekday: 2,
        },
    );
    let index = create_demand_shock_history_index(&nan_evidence, &mut calendar).unwrap();
    let signal = get_recent_regime_signal(
        AS_OF,
        &base,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("non-null NaN evidence counts toward rows, ESS and service dates");
    assert_eq!(signal.sample_size, 8);
    assert_eq!(signal.effective_sample_size, 8.0);
    assert_eq!(signal.observed_occupied_share, 0.7000000000000001);
}

/// Apply circular month and hour rules while honoring an independent anchor epoch.
#[test]
fn reference_uses_anchor_month_hour_and_independent_epoch() {
    let independent_anchor = TARGET_TIME - 12_345.0;
    let mut rows = Vec::new();
    let mut calendar = FixtureCalendar::new();
    calendar.anchor_hour = DemandShockHour::Valid(8);
    calendar.anchor_month = DemandShockMonth::Valid(1);
    // build four rows for each same-daypart circular hour offset
    for hour in 6..=10 {
        for occurrence in 0..4 {
            let epoch = AS_OF - 180.0 * DAY_SECONDS + f64::from(hour * 10 + occurrence);
            rows.push(crossing(epoch, if hour == 6 { 0.0 } else { 1.0 }));
            calendar.insert(
                epoch,
                CalendarSpec {
                    hour,
                    month: if occurrence < 2 { 12 } else { 3 },
                    service_date: "2025-12-01",
                    weekday: 2,
                },
            );
        }
    }
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    calendar.projection_calls.clear();
    let mut pow2 = UnitPow2;
    let reference = get_reference_stats(
        independent_anchor,
        AS_OF,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("twenty weighted rows establish the anchor cohort");

    assert_eq!(reference.sample_size, 20);
    assert_eq!(calendar.calendar_calls, vec![AS_OF]);
    assert_eq!(calendar.projection_calls, vec![independent_anchor]);
    assert_eq!(reference.mean, 6.0 / 7.0);

    let mut nan_rows = reference_rows(18);
    nan_rows.push(nan_crossing(AS_OF - 180.0 * DAY_SECONDS));
    nan_rows.push(nan_crossing(AS_OF - 360.0 * DAY_SECONDS));
    let mut calendar = FixtureCalendar::new();
    let index = create_demand_shock_history_index(&nan_rows, &mut calendar).unwrap();
    let reference = get_reference_stats(
        TARGET_TIME,
        AS_OF,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap()
    .expect("non-null NaN shares count toward row and effective-size gates");
    assert_eq!(reference.sample_size, 20);
    assert_eq!(reference.effective_sample_size, 20.0);
    assert_eq!(reference.mean, 0.5);
}

/// Refuse replaced calendar authority before bounds or held weight consumption.
#[test]
fn projection_identity_is_checked_before_and_after_bounds() {
    let rows = reference_rows(20);
    let mut calendar = FixtureCalendar::new();
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    calendar.calendar_calls.clear();
    calendar.projection_calls.clear();
    calendar.identity = 8;
    let mut pow2 = CountingPow2::default();
    let result = get_reference_stats(
        TARGET_TIME,
        AS_OF,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    );
    assert_eq!(
        result,
        Err(DemandShockCohortError::History(
            DemandShockHistoryError::ProjectionIdentityMismatch
        ))
    );
    assert!(calendar.calendar_calls.is_empty());
    assert!(calendar.projection_calls.is_empty());
    assert_eq!(pow2.calls, 0);

    calendar.identity = 7;
    calendar.identity_after_bounds = Some(8);
    let result = get_reference_stats(
        TARGET_TIME,
        AS_OF,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    );
    assert_eq!(
        result,
        Err(DemandShockCohortError::History(
            DemandShockHistoryError::ProjectionIdentityMismatch
        ))
    );
    assert_eq!(calendar.calendar_calls, vec![AS_OF]);
    assert!(calendar.projection_calls.is_empty());
    assert_eq!(pow2.calls, 0);
}

/// Emit exact integer-half-life cohort vectors for the isolated checker.
#[test]
fn closed_oracle_vectors() {
    let base = [DemandShockBaseSample {
        drive_up_capacity: 60.0,
        reservable_capacity: Some(0.0),
        weight: 1.0,
    }];
    let mut rows = reference_rows(20);
    rows.extend(recent_rows(8));
    let mut calendar = FixtureCalendar::new();
    add_recent_calendar_specs(&mut calendar, false);
    let index = create_demand_shock_history_index(&rows, &mut calendar).unwrap();
    let mut pow2 = NativePow2;
    let reference = get_reference_stats(
        TARGET_TIME,
        AS_OF,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap();
    let recent = get_recent_regime_signal(
        AS_OF,
        &base,
        &index,
        &target(),
        target_capacity(),
        &mut calendar,
        &mut pow2,
    )
    .unwrap();
    let lines = [
        format!(
            "supported/base={}",
            number_token(
                get_base_occupied_share(&base, target_capacity())
                    .expect("base fixture has one usable sample")
            )
        ),
        format!("supported/reference={}", reference_token(reference)),
        format!("supported/recent={}", signal_token(recent)),
    ];

    assert_eq!(lines.len(), 3);
    // checker-only emission keeps ordinary focused tests quiet
    if std::env::var_os("FORECAST_DEMAND_SHOCK_COHORTS_EMIT_ORACLE").is_some() {
        println!("forecast demand shock cohorts oracle begin");
        // preserve exact protocol order for cross-language comparison
        for line in lines {
            println!("{line}");
        }
        println!("forecast demand shock cohorts oracle end");
    }
}
