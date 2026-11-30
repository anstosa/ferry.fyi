use super::*;

use crate::jobs::{
    forecast_local_calendar::{
        ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
    },
    forecast_v8_pow2::ForecastV8Pow2,
};

/// Run a held schedule profile through the explicit real local calendar in this fixture.
struct RealLocalProjection {
    calendar: ForecastLocalCalendarAuthority,
}

impl HeldForecastScheduleProjection<(), u8, ForecastServerLocalZone> for RealLocalProjection {
    type Error = ForecastCalendarEvidenceError;

    /// Bind slot and history projection to the same explicit local zone.
    fn binding(&self) -> ForecastServerLocalZone {
        self.calendar.zone()
    }

    /// Compute the original slot clock with no metadata inferred from the workstation.
    fn slot_time(&mut self, seconds: f64) -> Result<HeldForecastSlotClock, Self::Error> {
        Ok(self
            .calendar
            .project_held_slot_clock(seconds)?
            .expect("valid held fixture slot"))
    }

    /// Preserve fixture scheduling without starting an external task or timer.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()> {
        ready(())
    }

    /// Use the actual local fields with the held zero-pressure route profile.
    fn profile<'a>(
        &mut self,
        input: HeldForecastProfileInput<'a, (), u8>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error> {
        let local = self
            .calendar
            .observe_weight_local_time(input.clock.time_milliseconds / 1000.0)?
            .expect("valid held fixture profile time");
        Ok(ForecastHistoricalScheduledProfile {
            calendar_total_pressure: 0.0,
            days_until_holiday: None,
            holiday_name: None,
            is_holiday_date: false,
            is_holiday_window: false,
            local,
            school_break_name: None,
            school_break_pressure: 0.0,
            sports_event_pressure: 0.0,
            sports_team_name: None,
            summer_weekend_pressure: 0.0,
            terminal: None,
        })
    }

    /// Use the same accepted local authority for a completed cancellation label.
    fn format_cancelled_label(&mut self, clock: HeldForecastSlotClock) -> String {
        self.calendar
            .format_cancelled_label(clock)
            .expect("previously verified fixture clock")
    }
}

/// Exercise actual local/Pacific calendar and exact held-host decay with material signals.
#[test]
fn real_calendar_and_decay_authorities_drive_a_material_held_candidate() {
    const AS_OF: f64 = 1_772_978_400.0;
    const TARGET: f64 = AS_OF + 3600.125;
    const WEEK: f64 = 7.0 * 86_400.0;

    // before the spring switch the same Pacific hour is one UTC hour later
    let prior_week_row = |week: i32, row: i32, drive, reserve| {
        crossing(
            TARGET + 3600.0 - f64::from(week) * WEEK + f64::from(row) * 600.0,
            drive,
            reserve,
        )
    };
    let reference = (4..=10)
        .flat_map(|week| (0..4).map(move |row| (week, row)))
        .map(|(week, row)| prior_week_row(week, row, 70.0, 20.0));
    let recent = (1..=2)
        .flat_map(|week| (0..4).map(move |row| (week, row)))
        .map(|(week, row)| prior_week_row(week, row, 5.0, 5.0));
    let same_day = [1200.0, 1500.0, 1800.0, 2100.0].map(|age| crossing(AS_OF - age, 2.0, 3.0));
    let rows = reference.chain(recent).chain(same_day).collect();
    let zone = ForecastServerLocalZone::Utc;
    let ready = reads_in(rows, zone);
    let observed: Vec<_> = ready.crossings.iter().map(observation).collect();
    let run = |mode| {
        let mut sailing = slot(TARGET);
        sailing
            .crossing
            .as_mut()
            .unwrap()
            .capacity_report_updated_at = Some(Some(AS_OF - 1801.0));
        let input = worker(vec![schedule("material", vec![sailing])]);
        let calendar = ForecastLocalCalendarAuthority::new(zone);
        let mut historical_calendar = calendar;
        settle(run_held_forecast_worker_batch(
            ForecastWorkerHeldBatchInput {
                worker: input,
                routes: vec![Some(HeldForecastScheduleRouteInput {
                    reads: &ready,
                    historical_observations: &observed,
                    holidays: &BTreeSet::new(),
                    weather_forecast_rows: &[],
                    weather_rule_rows: &[],
                    tide_forecast_rows: &[],
                })],
                mode,
                gate: CapacityReportingGate::On,
                now_milliseconds: AS_OF * 1000.0,
            },
            HeldForecastScheduleCoordinatorPorts {
                local_calendar: &mut historical_calendar,
                projection: &mut RealLocalProjection { calendar },
                pacific_calendar: &mut ForecastPacificCalendar::new(),
                pow2: &mut ForecastV8Pow2,
                weight_projection: &mut Weight::default(),
            },
        ))
        .expect("complete held batch with concrete calendar and decay inputs")
    };
    let baseline = run(ForecastScheduleDemandShockMode::Off);
    let shadow = run(ForecastScheduleDemandShockMode::Shadow);
    let on = run(ForecastScheduleDemandShockMode::On);
    assert_eq!(baseline.snapshots, shadow.snapshots);
    assert_eq!(shadow.telemetry, on.telemetry);
    assert_eq!(on.telemetry.applied_recent_regime_signals, 1.0);
    assert_eq!(on.telemetry.applied_same_day_signals, 1.0);
    assert_eq!(on.telemetry.applied_signals, 1.0);
    assert!(on.telemetry.total_absolute_spaces > 15.0);
    assert_ne!(baseline.snapshots, on.snapshots);
}
