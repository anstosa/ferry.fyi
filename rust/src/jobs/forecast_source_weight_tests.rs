use super::*;
use crate::contract::Crossing;

use crate::jobs::{
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCache, ForecastHistoricalSampleWeightTarget,
        ForecastWeightDemandProfile, ForecastWeightHolidayFlags,
    },
    forecast_local_calendar::ForecastServerLocalZone,
    forecast_schedule_coordinator::HeldForecastRouteEstimatorSource,
    forecast_source_demand_calendar::{DemandCalendarEvent, DemandCalendarEventType},
    forecast_worker_input::ForecastWorkerRouteIdRef,
};

/// Encode exact arithmetic output without hiding a NaN or signed zero.
fn bits(value: f64) -> String {
    // preserve invalid numeric identity
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("{:016x}", value.to_bits())
    }
}

/// Construct one inert canonical crossing used only by the pure weight boundary.
fn crossing(departure_time: f64, departure_id: &str, arrival_id: &str) -> Crossing {
    Crossing {
        arrival_id: arrival_id.to_owned(),
        departure_delta: None,
        departure_id: departure_id.to_owned(),
        departure_time,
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

/// Build one sports event using the exact held source fields.
fn sports(starts_at: f64, ends_at: f64) -> DemandCalendarEvent {
    DemandCalendarEvent {
        ends_at,
        event_type: DemandCalendarEventType::Sports,
        pressure: 0.2,
        starts_at,
        title: "Seattle Mariners".to_owned(),
    }
}

/// Return one checked local holiday date.
fn holiday(year: i32, month: u8, day: u8) -> ForecastLocalDate {
    ForecastLocalDate::new(year, month, day).expect("fixture holiday")
}

/// Carry one direct source-weight case without any provider or cache side effect.
struct Case {
    name: &'static str,
    target: f64,
    crossing: f64,
    departure_id: &'static str,
    arrival_id: &'static str,
    holidays: Vec<ForecastLocalDate>,
    events: Vec<DemandCalendarEvent>,
    terminal: Option<ForecastWeightTerminalLocation>,
}

/// Produce the target shape that the scheduled estimator passes to its slot cache.
fn target(profile: ForecastHistoricalScheduledProfile<'_>) -> ForecastHistoricalSampleWeightTarget {
    ForecastHistoricalSampleWeightTarget {
        demand: ForecastWeightDemandProfile {
            sports_event_pressure: profile.sports_event_pressure,
            total_pressure: profile.calendar_total_pressure,
        },
        holiday: ForecastWeightHolidayFlags {
            is_date: profile.is_holiday_date,
            is_window: profile.is_holiday_window,
        },
        local: profile.local,
        terminal: profile.terminal,
    }
}

/// Compare complete source weights and duplicate-key cache behavior with TypeScript.
#[test]
fn forecast_source_weight_differential() {
    let seattle = ForecastWeightTerminalLocation {
        latitude: 47.6026,
        longitude: -122.3382,
    };
    let cases = [
        Case {
            name: "neutral-two-weeks",
            target: 1_784_561_400.0,
            crossing: 1_783_351_800.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: Vec::new(),
            events: Vec::new(),
            terminal: None,
        },
        Case {
            name: "spring-dst-week",
            target: 1_773_068_400.0,
            crossing: 1_772_467_200.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: Vec::new(),
            events: Vec::new(),
            terminal: None,
        },
        Case {
            name: "fall-dst-week",
            target: 1_793_635_200.0,
            crossing: 1_793_026_800.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: Vec::new(),
            events: Vec::new(),
            terminal: None,
        },
        Case {
            name: "sports-mismatch",
            target: 1_784_559_600.0,
            crossing: 1_783_954_800.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: Vec::new(),
            events: vec![sports(1_784_566_800.0, 1_784_574_000.0)],
            terminal: None,
        },
        Case {
            name: "holiday-mismatch",
            target: 1_783_177_200.0,
            crossing: 1_781_967_600.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: vec![holiday(2026, 7, 4)],
            events: Vec::new(),
            terminal: None,
        },
        Case {
            name: "terminal-daylight-mismatch",
            target: 1_797_350_400.0,
            crossing: 1_796_781_600.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: Vec::new(),
            events: Vec::new(),
            terminal: Some(seattle),
        },
        Case {
            name: "summer-weekend-match",
            target: 1_784_394_000.0,
            crossing: 1_783_789_200.0,
            departure_id: "14",
            arrival_id: "5",
            holidays: Vec::new(),
            events: Vec::new(),
            terminal: None,
        },
        Case {
            name: "all-modifiers-match",
            target: 1_783_180_800.0,
            crossing: 1_782_576_000.0,
            departure_id: "5",
            arrival_id: "14",
            holidays: vec![holiday(2026, 6, 27), holiday(2026, 7, 4)],
            events: vec![
                sports(1_783_188_000.0, 1_783_195_200.0),
                sports(1_782_583_200.0, 1_782_590_400.0),
            ],
            terminal: Some(seattle),
        },
    ];
    let calendar =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    println!("forecast source weight oracle begin");
    // keep the exact TypeScript fixture order
    for case in cases {
        let mut authority = ForecastSourceWeightAuthority;
        let terminal = case.terminal;
        let holidays = case.holidays.into_iter().collect();
        let mut route = authority.bind_route(
            HeldForecastRouteProfileInput {
                terminal: terminal.as_ref(),
                departure_id: case.departure_id,
                arrival_id: case.arrival_id,
                events: &case.events,
                holidays: &holidays,
            },
            &calendar,
        );
        let target_profile = route.profile(case.target).expect("target profile");
        let crossing = crossing(case.crossing, case.departure_id, case.arrival_id);
        let historical = ForecastHistoricalCrossing::from(&crossing);
        let occurrence = ForecastHistoricalWeightOccurrence {
            crossing: &historical,
            occurrence_index: 0,
            arrival_id: ForecastWorkerRouteIdRef::Text(case.arrival_id),
            departure_id: ForecastWorkerRouteIdRef::Text(case.departure_id),
        };
        let mut cache = ForecastHistoricalSampleWeightCache::new(target(target_profile));
        let first = cache
            .try_get_sample_weight(case.crossing, || {
                route.project_weight_crossing(case.target, occurrence)
            })
            .expect("crossing profile");
        let second = cache
            .try_get_sample_weight(case.crossing, || -> Result<_, ForecastSourceWeightError> {
                panic!("the duplicate departure key must not project again")
            })
            .expect("cached crossing weight");
        println!(
            "{};{};{};{};{}",
            case.name,
            case.target,
            case.crossing,
            bits(first),
            bits(second)
        );
    }
    println!("forecast source weight oracle end");
}

/// Prove a target profile is the exact route-cache value reused by a crossing.
#[test]
fn target_and_crossing_share_one_profile_cache() {
    let holidays = BTreeSet::new();
    let events = Vec::new();
    let calendar =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let mut authority = ForecastSourceWeightAuthority;
    let mut route = authority.bind_route(
        HeldForecastRouteProfileInput {
            terminal: None,
            departure_id: "5",
            arrival_id: "14",
            events: &events,
            holidays: &holidays,
        },
        &calendar,
    );
    let seconds = 1_784_561_400.0;
    let target = route.profile(seconds).expect("target profile");
    let crossing = route
        .profile_cache()
        .get_or_project(
            source_forecast_profile_seconds(seconds),
            || -> Result<_, ForecastSourceWeightError> {
                panic!("the crossing must reuse the target profile")
            },
        )
        .expect("cached crossing profile");

    assert_eq!(target, crossing);
}

/// Return a calendar evidence error before projecting a crossing profile.
#[test]
fn calendar_evidence_failure_is_typed() {
    let holidays = BTreeSet::new();
    let events = Vec::new();
    let calendar =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let mut authority = ForecastSourceWeightAuthority;
    let mut route = authority.bind_route(
        HeldForecastRouteProfileInput {
            terminal: None,
            departure_id: "5",
            arrival_id: "14",
            events: &events,
            holidays: &holidays,
        },
        &calendar,
    );
    let crossing = crossing(-6_000_000_000.0, "5", "14");
    let historical = ForecastHistoricalCrossing::from(&crossing);
    let result = route.project_weight_crossing(
        1_784_561_400.0,
        ForecastHistoricalWeightOccurrence {
            crossing: &historical,
            occurrence_index: 0,
            arrival_id: ForecastWorkerRouteIdRef::Text("14"),
            departure_id: ForecastWorkerRouteIdRef::Text("5"),
        },
    );

    assert_eq!(
        result,
        Err(ForecastSourceWeightError::Weeks(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence
        ))
    );
}
