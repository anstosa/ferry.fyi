use super::*;

use std::collections::VecDeque;

use crate::{
    contract::{Crossing, Schedule, Slot, Vessel, VesselInfo},
    jobs::forecast_historical_candidates::ForecastLocalCalendar,
};

#[derive(Clone, Copy)]
struct ProjectionStep {
    millis: f64,
    result: Result<Option<ForecastLocalCalendar>, &'static str>,
    next_identity: Option<u8>,
}

struct Projection {
    identity: u8,
    steps: VecDeque<ProjectionStep>,
}

impl ForecastLocalCalendarProjection for Projection {
    type Error = &'static str;
    type Identity = u8;

    /// Identify the fixture authority selected for every queued observation.
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// Return the exact queued local year for one expected source timestamp.
    fn project_local_millis(
        &mut self,
        epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        let step = self.steps.pop_front().expect("unexpected projection");
        assert_same_number(epoch_millis, step.millis);
        // an explicit step can prove the authority-change guard
        if let Some(identity) = step.next_identity {
            self.identity = identity;
        }
        step.result
    }

    /// Reject calendar shifts because year collection performs only instant projections.
    fn shift_local_days(
        &mut self,
        _epoch_millis: f64,
        _days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        panic!("holiday year collection does not shift local days")
    }
}

/// Compare ordinary values and NaN without rewriting the source number.
fn assert_same_number(actual: f64, expected: f64) {
    // JavaScript invalid DateTimes originate from a NaN timestamp
    if expected.is_nan() {
        assert!(actual.is_nan());
    } else {
        assert_eq!(actual.to_bits(), expected.to_bits());
    }
}

/// Construct one checked calendar value for a projected source year.
fn local(year: i32) -> Option<ForecastLocalCalendar> {
    ForecastLocalCalendar::new(year, 1, 1, 0)
}

/// Construct an inert generated vessel required by a source slot.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: String::new(),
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
        id: String::new(),
        in_maintenance: false,
        in_service: false,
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
        name: String::new(),
        passenger_capacity: 0.0,
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 0.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Construct one generated schedule slot with only its source time populated.
fn slot(time: f64) -> Slot {
    Slot {
        allows_passengers: false,
        allows_vehicles: false,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: None,
        has_passed: false,
        mate_id: String::new(),
        time,
        vessel: vessel(),
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: String::new(),
    }
}

/// Construct one generated schedule from source-order times.
fn schedule(times: &[f64]) -> Schedule {
    Schedule {
        date: String::new(),
        key: String::new(),
        valid_range: None,
        slots: times.iter().copied().map(slot).collect(),
        terminal_id: String::new(),
        mate_id: String::new(),
        source_updated_at: None,
    }
}

/// Construct one generated historical crossing with its source departure time.
fn crossing(time: f64) -> Crossing {
    Crossing {
        arrival_id: String::new(),
        departure_delta: None,
        departure_id: String::new(),
        departure_time: time,
        drive_up_capacity: 0.0,
        capacity_report_updated_at: None,
        has_drive_up: false,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: 0.0,
        total_capacity: 0.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Queue one successful or invalid projected year at the exact raw second value.
fn step(seconds: f64, year: Option<i32>) -> ProjectionStep {
    ProjectionStep {
        millis: seconds * 1000.0,
        result: Ok(year.and_then(local)),
        next_identity: None,
    }
}

/// Encode the same marker protocol emitted by the actual TypeScript fixture.
fn encode(years: &[ForecastHolidayYear]) -> String {
    if years.is_empty() {
        return "-".to_owned();
    }
    years
        .iter()
        .map(|year| match year {
            ForecastHolidayYear::Calendar(year) => year.to_string(),
            ForecastHolidayYear::Invalid => "invalid".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Compare source order, duplicates, invalid years and both selected zone projections.
#[test]
fn forecast_holiday_years_differential() {
    let edge_2024 = 1_735_689_599.0;
    let edge_2025 = 1_735_689_600.0;
    let edge_2026 = 1_767_225_600.0;
    let cases = [
        (
            "utc-edge",
            vec![edge_2024, edge_2025, f64::NAN, edge_2024],
            vec![edge_2026, f64::NAN, edge_2025],
            vec![
                Some(2024),
                Some(2025),
                None,
                Some(2024),
                Some(2026),
                None,
                Some(2025),
            ],
        ),
        (
            "pacific-edge",
            vec![edge_2024, edge_2025, f64::NAN, edge_2024],
            vec![edge_2026, f64::NAN, edge_2025],
            vec![
                Some(2024),
                Some(2024),
                None,
                Some(2024),
                Some(2025),
                None,
                Some(2024),
            ],
        ),
        ("empty", Vec::new(), Vec::new(), Vec::new()),
    ];
    println!("forecast holiday years oracle begin");
    // retain the actual source fixture case order
    for (name, slots, crossing_times, projected) in cases {
        let mut projection = Projection {
            identity: 7,
            steps: slots
                .iter()
                .chain(&crossing_times)
                .copied()
                .zip(projected)
                .map(|(seconds, year)| step(seconds, year))
                .collect(),
        };
        let crossings = crossing_times.into_iter().map(crossing).collect::<Vec<_>>();
        let years = collect_forecast_holiday_years(&schedule(&slots), &crossings, &mut projection)
            .expect("held projections");
        assert!(projection.steps.is_empty());
        println!("{name};{}", encode(&years));
    }
    println!("forecast holiday years oracle end");
}

/// Preserve a projection error at its exact collection and occurrence index.
#[test]
fn projection_failure_is_typed() {
    let mut projection = Projection {
        identity: 3,
        steps: VecDeque::from([ProjectionStep {
            millis: 5_000.0,
            result: Err("calendar"),
            next_identity: None,
        }]),
    };
    assert_eq!(
        collect_forecast_holiday_years(&schedule(&[5.0]), &[], &mut projection),
        Err(ForecastHolidayYearsError::Projection {
            source: ForecastHolidayYearSource::ScheduleSlot,
            index: 0,
            error: "calendar",
        })
    );
}

/// Refuse a year observed after the projection authority changes identity.
#[test]
fn projection_identity_change_is_typed() {
    let mut projection = Projection {
        identity: 3,
        steps: VecDeque::from([ProjectionStep {
            millis: 7_000.0,
            result: Ok(local(2026)),
            next_identity: Some(4),
        }]),
    };
    assert_eq!(
        collect_forecast_holiday_years(&schedule(&[]), &[crossing(7.0)], &mut projection),
        Err(ForecastHolidayYearsError::ProjectionIdentityMismatch {
            source: ForecastHolidayYearSource::HistoricalCrossing,
            index: 0,
        })
    );
}
