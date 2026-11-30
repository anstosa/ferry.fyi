use std::{borrow::Cow, collections::BTreeSet};

use super::*;
use crate::jobs::{
    forecast_historical_raw_estimate::{
        ForecastHistoricalRawEstimateProfile, ForecastHistoricalRawWeightProjection,
        ForecastHistoricalRawWeightRequest,
    },
    forecast_historical_raw_estimator_input::{
        ForecastHistoricalRawTargetProfilePort, ForecastHistoricalRawTargetProfileRequest,
    },
    forecast_historical_sample_preparation::{
        ForecastHistoricalCrossing, ForecastHistoricalDirectCrossing,
        ForecastHistoricalWeightOccurrence,
    },
    forecast_source_demand_calendar::{DemandCalendarEvent, DemandCalendarEventType},
};

const TARGET: f64 = 1_783_364_400.125;
const CROSSING: f64 = 1_782_759_600.125;

/// Construct one exact held holiday date without provider work.
fn holiday(year: i32, month: u8, day: u8) -> ForecastLocalDate {
    ForecastLocalDate::new(year, month, day).expect("valid fixture holiday")
}

/// Construct one original demand-event observation.
fn event(
    event_type: DemandCalendarEventType,
    starts_at: f64,
    ends_at: f64,
    pressure: f64,
    title: &str,
) -> DemandCalendarEvent {
    DemandCalendarEvent {
        ends_at,
        event_type,
        pressure,
        starts_at,
        title: title.to_owned(),
    }
}

/// Bind the exact loaded route and terminal data used by the direct script.
fn loaded_context<'a>(
    holidays: &'a BTreeSet<ForecastLocalDate>,
    events: &'a [DemandCalendarEvent],
    routes: &'a [ForecastBacktestSourceRoute<'a>],
    terminals: &'a [ForecastBacktestTerminalLocation<'a>],
    crossing_zone: ForecastServerLocalZone,
) -> ForecastBacktestSourceProfile<'a> {
    ForecastBacktestSourceProfile::new(crossing_zone, holidays, events, routes, terminals)
}

/// Project one target through the raw estimator's actual target-profile trait.
fn target_profile<'a>(
    authority: &mut ForecastBacktestSourceProfile<'a>,
) -> ForecastHistoricalRawEstimateProfile<'a> {
    authority
        .prepare_target_profile(ForecastHistoricalRawTargetProfileRequest {
            arrival_id: ForecastWorkerRouteIdRef::Int4(14),
            departure_id: ForecastWorkerRouteIdRef::Int4(5),
            target_departure_time: TARGET,
        })
        .expect("held target profile")
}

/// Prove exact loaded holidays, events and terminal data reach the target profile.
#[test]
fn target_profile_consumes_loaded_holidays_events_and_terminal() {
    let holidays = BTreeSet::from([holiday(2026, 7, 6)]);
    let events = vec![
        event(
            DemandCalendarEventType::SchoolBreak,
            TARGET - 60.0,
            TARGET + 60.0,
            0.2,
            "Washington\\sSSCascade\\sSschool break",
        ),
        event(
            DemandCalendarEventType::Sports,
            TARGET + 2.0 * 3_600.0,
            TARGET + 4.0 * 3_600.0,
            0.1,
            "Seattle Mariners at Seattle Storm",
        ),
    ];
    let routes = [ForecastBacktestSourceRoute {
        arrival_id: "14",
        departure_id: "5",
    }];
    let location = ForecastWeightTerminalLocation {
        latitude: 47.6026,
        longitude: -122.3382,
    };
    let terminals = [ForecastBacktestTerminalLocation {
        terminal_id: "5",
        location,
    }];
    let mut loaded = loaded_context(
        &holidays,
        &events,
        &routes,
        &terminals,
        ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
    );
    let profile = target_profile(&mut loaded);

    assert!(profile.is_holiday_date);
    assert!(profile.is_holiday_window);
    assert_eq!(profile.days_until_holiday, Some(0.0));
    assert_eq!(profile.holiday_name, Some("holiday"));
    assert_eq!(profile.school_break_pressure, 0.2);
    assert_eq!(profile.sports_event_pressure, 0.1);
    assert_eq!(profile.sports_team_name, Some("Seattle Mariners"));
    assert_eq!(profile.terminal, Some(location));
    assert_eq!(profile.local.hour, 12.0);

    let empty_holidays = BTreeSet::new();
    let empty_events = Vec::new();
    let mut empty = loaded_context(
        &empty_holidays,
        &empty_events,
        &routes,
        &[],
        ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
    );
    let empty_profile = target_profile(&mut empty);
    assert!(!empty_profile.is_holiday_date);
    assert_eq!(empty_profile.school_break_pressure, 0.0);
    assert_eq!(empty_profile.sports_event_pressure, 0.0);
    assert_eq!(empty_profile.sports_team_name, None);
    assert_eq!(empty_profile.terminal, None);
}

/// Prove crossing profiles use explicit frozen server-local fields while recency stays target-owned.
#[test]
fn raw_crossing_weight_uses_explicit_server_zone_and_loaded_profile_data() {
    let holidays = BTreeSet::from([holiday(2026, 6, 29)]);
    let events = vec![event(
        DemandCalendarEventType::Sports,
        CROSSING + 2.0 * 3_600.0,
        CROSSING + 4.0 * 3_600.0,
        0.3,
        "Seattle Storm",
    )];
    let routes = [ForecastBacktestSourceRoute {
        arrival_id: "14",
        departure_id: "5",
    }];
    let mut authority = loaded_context(
        &holidays,
        &events,
        &routes,
        &[],
        ForecastServerLocalZone::Utc,
    );
    let crossing = ForecastHistoricalCrossing::direct(ForecastHistoricalDirectCrossing {
        arrival_id: Cow::Borrowed("14"),
        departure_id: Cow::Borrowed("5"),
        departure_time: CROSSING,
        drive_up_capacity: 80.0,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: Some(20.0),
        total_capacity: 100.0,
    });
    let result = authority
        .project_raw_weight_crossing(ForecastHistoricalRawWeightRequest {
            effective_arrival_id: ForecastWorkerRouteIdRef::Text("14"),
            effective_departure_id: ForecastWorkerRouteIdRef::Text("5"),
            occurrence: ForecastHistoricalWeightOccurrence {
                crossing: &crossing,
                occurrence_index: 0,
                arrival_id: ForecastWorkerRouteIdRef::Text("14"),
                departure_id: ForecastWorkerRouteIdRef::Text("5"),
            },
            target_departure_time: TARGET,
        })
        .expect("held crossing profile");

    assert_eq!(result.local.hour, 19.0);
    assert!(result.holiday.is_date);
    assert!(result.holiday.is_window);
    assert_eq!(result.demand.sports_event_pressure, 0.25);
    assert_eq!(result.demand.total_pressure, 0.25);
    assert_eq!(result.target_minus_crossing_weeks, 1.0);
}

/// Prove both raw estimator ports borrow one authority and reject an unheld route.
#[test]
fn one_borrowed_authority_satisfies_both_raw_ports_and_fails_closed() {
    // require both production raw traits on one borrowed authority
    fn accepts_raw_ports<'a, H>(held: &mut H)
    where
        H: ForecastHistoricalRawTargetProfilePort<
                Profile = ForecastHistoricalRawEstimateProfile<'a>,
            > + ForecastHistoricalRawWeightProjection,
    {
        let _ = held;
    }

    let holidays = BTreeSet::new();
    let events = Vec::new();
    let routes = [ForecastBacktestSourceRoute {
        arrival_id: "14",
        departure_id: "5",
    }];
    let mut authority = loaded_context(
        &holidays,
        &events,
        &routes,
        &[],
        ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
    );
    accepts_raw_ports(&mut authority);
    let error = authority
        .prepare_target_profile(ForecastHistoricalRawTargetProfileRequest {
            arrival_id: ForecastWorkerRouteIdRef::Text("99"),
            departure_id: ForecastWorkerRouteIdRef::Text("5"),
            target_departure_time: TARGET,
        })
        .expect_err("unheld route");
    assert_eq!(
        error,
        ForecastBacktestSourceProfileError::RouteNotHeld {
            arrival_id: "99".to_owned(),
            departure_id: "5".to_owned(),
        }
    );
}
