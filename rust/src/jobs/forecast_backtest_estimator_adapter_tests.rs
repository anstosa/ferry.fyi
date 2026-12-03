//! Verify the direct adapter with caller-owned indexes and inert estimator ports.

use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    rc::Rc,
};

use super::*;
use crate::jobs::{
    forecast_backtest_history::get_backtest_as_of,
    forecast_backtest_sweep::BacktestSweepDemandShock,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarObservation,
    forecast_historical_raw_estimate::ForecastHistoricalRawWeightRequest,
    forecast_historical_raw_estimator_input::ForecastHistoricalRawTargetProfileRequest,
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditId, ForecastHistoricalAuditRef,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
        ForecastWeightHolidayFlags, ForecastWeightLocalTime,
    },
    forecast_worker_input::ForecastWorkerRouteIdRef,
};

const TARGET_TIME: f64 = 1_782_158_400.0;

/// Build one exact reduced row with its runtime route-ID shapes intact.
fn crossing(
    id: f64,
    departure: DemandShockRouteId,
    arrival: DemandShockRouteId,
    departure_time: f64,
) -> BacktestCrossing {
    BacktestCrossing {
        demand_shock: DemandShockCrossing {
            arrival_id: arrival,
            departure_id: departure,
            departure_delta: None,
            departure_time,
            drive_up_capacity: 70.0,
            is_cancelled: false,
            reservable_capacity: Some(20.0),
            total_capacity: 100.0,
        },
        has_reservations: true,
        id: ForecastHistoricalAuditId::Number(id),
    }
}

/// Encode one runtime route identity without coercing numeric-looking text.
fn route_token(route: ForecastWorkerRouteIdRef<'_>) -> String {
    match route {
        ForecastWorkerRouteIdRef::Int4(value) => format!("i{value}"),
        ForecastWorkerRouteIdRef::Text(value) => format!("s{value}"),
    }
}

/// Supply neutral source profiles while recording exact target and sample route shapes.
struct Held {
    events: Rc<RefCell<Vec<String>>>,
}

impl ForecastHistoricalRawTargetProfilePort for Held {
    type Error = Infallible;
    type Profile = ForecastHistoricalRawEstimateProfile<'static>;

    /// Record the raw target route before returning one neutral profile.
    fn prepare_target_profile(
        &mut self,
        request: ForecastHistoricalRawTargetProfileRequest<'_>,
    ) -> Result<Self::Profile, Self::Error> {
        self.events.borrow_mut().push(format!(
            "profile:{}>{}",
            route_token(request.departure_id),
            route_token(request.arrival_id)
        ));
        Ok(ForecastHistoricalRawEstimateProfile {
            calendar_total_pressure: 0.0,
            days_until_holiday: None,
            holiday_name: None,
            is_holiday_date: false,
            is_holiday_window: false,
            local: ForecastWeightLocalTime {
                hour: 12.0,
                minute: 0.0,
                month: 6.0,
                ordinal: 152.0,
                utc_offset_minutes: -420.0,
            },
            school_break_name: None,
            school_break_pressure: 0.0,
            sports_event_pressure: 0.0,
            sports_team_name: None,
            summer_weekend_pressure: 0.0,
            terminal: None,
        })
    }
}

impl ForecastHistoricalRawWeightProjection for Held {
    type Error = Infallible;

    /// Record the selected sample route and return one neutral source weight profile.
    fn project_raw_weight_crossing(
        &mut self,
        request: ForecastHistoricalRawWeightRequest<'_, '_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        self.events.borrow_mut().push(format!(
            "weight:{}>{}",
            route_token(request.occurrence.departure_id),
            route_token(request.occurrence.arrival_id)
        ));
        Ok(ForecastHistoricalSampleWeightCrossing {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: 0.0,
                total_pressure: 0.0,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: false,
                is_window: false,
            },
            local: ForecastWeightLocalTime {
                hour: 12.0,
                minute: 0.0,
                month: 6.0,
                ordinal: 145.0,
                utc_offset_minutes: -420.0,
            },
            target_minus_crossing_weeks: 1.0,
        })
    }
}

/// Count only Pacific service projections while delegating to the reviewed authority.
struct CountingPacific {
    projections: Rc<Cell<usize>>,
    reviewed: ForecastPacificCalendar,
}

impl DemandShockPacificProjection for CountingPacific {
    type Error = super::super::forecast_pacific_calendar::ForecastPacificCalendarError;
    type Identity = super::super::forecast_pacific_calendar::ForecastPacificCalendarIdentity;

    /// Return the reviewed Pacific authority identity.
    fn identity(&self) -> Self::Identity {
        self.reviewed.identity()
    }

    /// Count actual index projections before delegating to reviewed TZif evidence.
    fn project_pacific_service_calendar(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.projections.set(self.projections.get() + 1);
        self.reviewed
            .project_pacific_service_calendar(epoch_seconds)
    }
}

impl DemandShockCohortCalendarPort for CountingPacific {
    /// Delegate cohort calendar bounds without incrementing index projection evidence.
    fn observe_cohort_calendar(
        &mut self,
        as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error> {
        self.reviewed.observe_cohort_calendar(as_of)
    }
}

/// Use the exact source exponential primitive for candidate decay.
struct Pow2;

impl ForecastDemandShockPow2Port for Pow2 {
    /// Evaluate the requested binary exponent without external effects.
    fn pow2(&mut self, exponent: f64) -> f64 {
        exponent.exp2()
    }
}

/// Record one actual prepared audit and preserve its route shapes.
#[derive(Default)]
struct Audit {
    rows: Vec<String>,
}

impl super::super::forecast_historical_estimator_held::ForecastHistoricalAuditSink for Audit {
    type Error = Infallible;

    /// Record actual normalized sample identities from the estimator callback.
    fn emit_historical_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error> {
        self.rows.push(format!(
            "{}>{}@{}:{}",
            audit.departure_id(),
            audit.arrival_id(),
            audit.as_of(),
            audit
                .samples()
                .map(|sample| format!(
                    "{}>{}",
                    route_token(sample.departure_id()),
                    route_token(sample.arrival_id())
                ))
                .collect::<Vec<_>>()
                .join(",")
        ));
        Ok(())
    }
}

/// Prove baseline mode skips preparation and paired mode preserves first-seen stable directions.
#[test]
fn direction_preparation_is_once_owned_and_source_ordered() {
    let history = vec![
        crossing(
            1.0,
            DemandShockRouteId::Text("5".into()),
            DemandShockRouteId::Text("14".into()),
            TARGET_TIME - 86_400.0,
        ),
        crossing(
            2.0,
            DemandShockRouteId::Text("7".into()),
            DemandShockRouteId::Text("8".into()),
            TARGET_TIME - 90_000.0,
        ),
        crossing(
            3.0,
            DemandShockRouteId::Text("5".into()),
            DemandShockRouteId::Text("14".into()),
            TARGET_TIME - 172_800.0,
        ),
    ];

    assert!(prepare_backtest_direction_rows(&history, false).is_empty());
    let rows = prepare_backtest_direction_rows(&history, true);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].pair(), "5-14");
    assert_eq!(rows[1].pair(), "7-8");
    assert_eq!(rows[0].rows()[0].departure_time, TARGET_TIME - 172_800.0);
    assert_eq!(rows[0].rows()[1].departure_time, TARGET_TIME - 86_400.0);
    let mut pacific = ForecastPacificCalendar::new();
    let indexes = prepare_backtest_direction_indexes(&rows, &mut pacific).unwrap();
    assert_eq!(indexes[0].index.len(), 2);
    assert_eq!(indexes[1].index.len(), 1);
}

/// Prove the adapter calls the real raw estimator with preindexed history and exact raw IDs.
#[test]
fn actual_estimator_uses_prebuilt_index_and_preserves_route_shapes() {
    let history = vec![crossing(
        1.0,
        DemandShockRouteId::Int4(5),
        DemandShockRouteId::Text("14".into()),
        TARGET_TIME - 7.0 * 86_400.0,
    )];
    let target = crossing(
        2.0,
        DemandShockRouteId::Int4(5),
        DemandShockRouteId::Text("14".into()),
        TARGET_TIME,
    );
    let owned = prepare_backtest_direction_rows(&history, true);
    let projection_count = Rc::new(Cell::new(0));
    let mut preparation = CountingPacific {
        projections: Rc::clone(&projection_count),
        reviewed: ForecastPacificCalendar::new(),
    };
    let indexes = prepare_backtest_direction_indexes(&owned, &mut preparation).unwrap();
    assert_eq!(projection_count.get(), 1);
    projection_count.set(0);
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut held = Held {
        events: Rc::clone(&events),
    };
    let local =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let mut calendars = ForecastBacktestCalendars::new(
        local,
        CountingPacific {
            projections: Rc::clone(&projection_count),
            reviewed: ForecastPacificCalendar::new(),
        },
    );
    let mut pow2 = Pow2;
    let holidays = BTreeSet::new();
    let mut adapter = ForecastBacktestEstimatorAdapter::new(
        &indexes,
        &holidays,
        &mut held,
        &mut calendars,
        &mut pow2,
    );
    let direction = adapter
        .prepare_direction_history("5-14", &[&history[0]])
        .unwrap();
    let candidates = [&history[0]];
    let mut audit = Audit::default();
    let estimate = adapter
        .estimate(
            BacktestSweepEstimateRequest {
                as_of: get_backtest_as_of(TARGET_TIME, 30.0).unwrap(),
                comparable_candidates: &candidates,
                daypart: super::super::forecast_schedule_read_prepare::ForecastCalibrationDaypart::Midday,
                demand_shock: Some(BacktestSweepDemandShock {
                    baseline_full_probability: 0.4,
                    history: &direction,
                }),
                pair: "5-14",
                persisted_full_bias: None,
                target: &target,
            },
            &mut audit,
        )
        .unwrap()
        .expect("one actual historical candidate");

    assert!(estimate.numeric.full_probability.is_finite());
    // indexed candidate work projects only its anchor, not the retained history row again
    assert_eq!(projection_count.get(), 1);
    assert_eq!(
        &*events.borrow(),
        &["profile:i5>s14".to_owned(), "weight:i5>s14".to_owned()]
    );
    assert_eq!(audit.rows.len(), 1);
    assert!(audit.rows[0].ends_with(":i5>s14"));
}
