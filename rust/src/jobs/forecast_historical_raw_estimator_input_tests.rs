use super::*;
use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_candidates::ForecastLocalCalendar,
        forecast_historical_factors::{ForecastHistoricalCount, ForecastHistoricalDepartureTime},
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
            ForecastHistoricalRawCapacities,
        },
        forecast_worker_input::{ForecastWorkerRawRouteId, ForecastWorkerRouteIdRef},
    },
};

const HISTORY_YEAR_SECONDS: i64 = 31_557_600;
const FIRST_TIME: i64 = 100;
const SECOND_TIME: i64 = FIRST_TIME + 6 * HISTORY_YEAR_SECONDS + 1;
const TARGET_TIME: f64 = 500.0;
const NOW: f64 = 1_000_000_000.0;
const ORACLE_BEGIN: &str = "forecast historical raw estimator input oracle begin";
const ORACLE_END: &str = "forecast historical raw estimator input oracle end";

/// Build one canonical raw crossing with exact route and timestamp fields.
fn crossing(label: &str, departure_time: i64, is_cancelled: bool) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: departure_time as f64,
        drive_up_capacity: 80.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled,
        reservable_capacity: 20.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: Some(Some(label.to_owned())),
    }
}

/// Bind one canonical crossing to exact raw route, capacity and timestamp shapes.
fn raw_occurrence<'a>(
    crossing: &'a Crossing,
    raw_routes_are_int4: bool,
) -> ForecastHistoricalRawOccurrence<'a> {
    let route = |value: i32| {
        // preserve numeric and numeric-looking text as distinct fixture shapes
        if raw_routes_are_int4 {
            ForecastWorkerRawRouteId::Int4(value)
        } else {
            ForecastWorkerRawRouteId::Text(value.to_string())
        }
    };
    let comparable = ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: route(14),
            audit_id: ForecastHistoricalAuditId::Text(label(crossing).to_owned()),
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(80.0),
                reservable_capacity: Some(20.0),
                total_capacity: Some(100.0),
            },
            departure_id: route(5),
        },
    )
    .unwrap();
    ForecastHistoricalRawOccurrence::new(
        comparable,
        ForecastHistoricalDepartureTime::new(crossing.departure_time as i64).unwrap(),
    )
    .unwrap()
}

/// Borrow the visible fixture label from its canonical optional field.
fn label(crossing: &Crossing) -> &str {
    crossing
        .vessel_name
        .as_ref()
        .and_then(Option::as_deref)
        .unwrap_or("")
}

/// Encode one exact raw route without converting text to an integer.
fn route_id_token(route_id: ForecastWorkerRouteIdRef<'_>) -> String {
    match route_id {
        ForecastWorkerRouteIdRef::Int4(value) => format!("i{value}"),
        ForecastWorkerRouteIdRef::Text(value) => format!("s{value}"),
    }
}

/// Encode the effective route consumed by profile and downstream work.
fn route_token(route: &ForecastHistoricalRawEstimatorRoute<'_, '_>) -> String {
    format!(
        "{}>{}",
        route_id_token(route.arrival_id()),
        route_id_token(route.departure_id())
    )
}

/// Record exact target-profile calls and return one opaque held profile.
#[derive(Default)]
struct RecordingProfile {
    events: Vec<String>,
    fail: bool,
}

impl ForecastHistoricalRawTargetProfilePort for RecordingProfile {
    type Error = &'static str;
    type Profile = String;

    /// Record route shape and target time before returning the opaque profile.
    fn prepare_target_profile(
        &mut self,
        request: ForecastHistoricalRawTargetProfileRequest<'_>,
    ) -> Result<Self::Profile, Self::Error> {
        let route = format!(
            "{}>{}",
            route_id_token(request.arrival_id),
            route_id_token(request.departure_id)
        );
        self.events
            .push(format!("profile:{route}@{}", request.target_departure_time));
        // configured failure stops before the calendar selector
        if self.fail {
            return Err("profile failed");
        }
        Ok(format!("held:{route}"))
    }
}

/// Project every finite fixture instant into the same ordinary local bucket.
struct FixtureCalendar {
    effects: usize,
    fail: bool,
    identity: &'static str,
}

impl Default for FixtureCalendar {
    /// Construct one stable successful fixture authority.
    fn default() -> Self {
        Self {
            effects: 0,
            fail: false,
            identity: "fixture-local",
        }
    }
}

impl ForecastLocalCalendarProjection for FixtureCalendar {
    type Error = &'static str;
    type Identity = &'static str;

    /// Identify this exact closed calendar fixture.
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// Project a finite source instant or return the configured port failure.
    fn project_local_millis(
        &mut self,
        _epoch_millis: f64,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.effects += 1;
        // configured failure proves profile completion precedes selection errors
        if self.fail {
            return Err("calendar failed");
        }
        Ok(ForecastLocalCalendar::new(2026, 1, 5, 12))
    }

    /// Keep local-day shifts in the same nonholiday weekday fixture.
    fn shift_local_days(
        &mut self,
        _epoch_millis: f64,
        _days: i8,
    ) -> Result<Option<ForecastLocalCalendar>, Self::Error> {
        self.effects += 1;
        Ok(ForecastLocalCalendar::new(2026, 1, 5, 12))
    }
}

/// Build raw prelude input with an optional explicit route and summary.
fn prelude<'a, 'r>(
    rows: &'a [Crossing],
    explicit_route: Option<ForecastHistoricalExplicitRawRoute<'r>>,
    explicit_record_summary: Option<ForecastHistoricalRecordSummary>,
) -> ForecastHistoricalRawEstimatorPrelude<'a, 'r> {
    ForecastHistoricalRawEstimatorPrelude {
        explicit_context: explicit_route.map(|route| ForecastHistoricalExplicitRawContext {
            record_summary: explicit_record_summary,
            route,
        }),
        now_epoch_seconds: NOW,
        occurrences: rows
            .iter()
            .enumerate()
            .map(|(index, crossing)| raw_occurrence(crossing, index == 0))
            .collect(),
        target_departure_time: TARGET_TIME,
    }
}

/// Return one explicit summary fixture that must suppress raw fallback.
fn explicit_summary() -> ForecastHistoricalRecordSummary {
    ForecastHistoricalRecordSummary {
        history_years: ForecastHistoricalCount::new(3).unwrap(),
        total_sailings: ForecastHistoricalCount::new(99).unwrap(),
    }
}

/// Encode retained raw positions and canonical labels in stable selected order.
fn selected_token(
    input: &ForecastHistoricalRawEstimatorInput<'_, '_, String>,
    raw: &[Crossing],
) -> String {
    input
        .selected()
        .iter()
        .map(|occurrence| {
            let source = occurrence
                .shared()
                .schedule_source()
                .expect("fixture occurrence retains its schedule source");
            let position = raw
                .iter()
                .position(|crossing| std::ptr::eq(crossing, source))
                .expect("selected occurrence belongs to the raw fixture");
            format!("{position}:{}", label(source))
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Execute implicit, explicit, empty and all-rejected source-order cases.
fn protocol_lines() -> Vec<String> {
    let rows = vec![
        crossing("cancelled", FIRST_TIME, true),
        crossing("selected", SECOND_TIME, false),
    ];
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let implicit = prepare_historical_raw_estimator_input(
        prelude(&rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap()
    .unwrap();
    let summary = implicit.record_summary().resolve().unwrap();
    profile
        .events
        .push(format!("summary:{}", summary.total_sailings.value()));
    profile.events.push(format!(
        "factors:{}/{}",
        summary.history_years.value(),
        summary.total_sailings.value()
    ));
    let implicit_line = format!(
        "implicit=route={};selected={};events={}",
        route_token(implicit.route()),
        selected_token(&implicit, &rows),
        profile.events.join(",")
    );

    let explicit_route = ForecastHistoricalExplicitRawRoute {
        arrival_id: ForecastWorkerRouteIdRef::Text("explicit-a"),
        departure_id: ForecastWorkerRouteIdRef::Text("explicit-d"),
    };
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let explicit = prepare_historical_raw_estimator_input(
        prelude(&rows, Some(explicit_route), Some(explicit_summary())),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap()
    .unwrap();
    profile.events.push("audit".to_owned());
    let summary = explicit.record_summary().resolve().unwrap();
    profile.events.push(format!(
        "factors:{}/{}",
        summary.history_years.value(),
        summary.total_sailings.value()
    ));
    let explicit_line = format!(
        "explicit=route={};selected={};events={}",
        route_token(explicit.route()),
        selected_token(&explicit, &rows),
        profile.events.join(",")
    );

    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let explicit_fallback = prepare_historical_raw_estimator_input(
        prelude(&rows, Some(explicit_route), None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap()
    .unwrap();
    profile.events.push("audit".to_owned());
    let summary = explicit_fallback.record_summary().resolve().unwrap();
    profile
        .events
        .push(format!("summary:{}", summary.total_sailings.value()));
    profile.events.push(format!(
        "factors:{}/{}",
        summary.history_years.value(),
        summary.total_sailings.value()
    ));
    let explicit_fallback_line = format!(
        "explicit-fallback=route={};selected={};events={}",
        route_token(explicit_fallback.route()),
        selected_token(&explicit_fallback, &rows),
        profile.events.join(",")
    );

    let empty_rows = [];
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let empty = prepare_historical_raw_estimator_input(
        prelude(&empty_rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap();
    let empty_line = format!(
        "empty=result={};events={};calendar={}",
        empty.is_some(),
        profile.events.join(","),
        calendar.effects
    );

    let rejected_rows = [crossing("cancelled", FIRST_TIME, true)];
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let rejected = prepare_historical_raw_estimator_input(
        prelude(&rejected_rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap();
    let rejected_line = format!(
        "rejected=result={};events={}",
        rejected.is_some(),
        profile.events.join(",")
    );
    vec![
        implicit_line,
        explicit_line,
        explicit_fallback_line,
        empty_line,
        rejected_line,
    ]
}

/// Match the actual source prelude, audit and lazy-summary trace.
#[test]
fn closed_oracle_vectors() {
    let lines = protocol_lines();
    assert_eq!(lines.len(), 5);
    // checker-only output keeps ordinary focused tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_RAW_INPUT_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve implicit, explicit, empty and rejected declaration order
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}

/// Derive raw int4 route identity from the first row even when it is rejected.
#[test]
fn implicit_route_and_summary_use_all_raw_rows() {
    let rows = vec![
        crossing("cancelled", FIRST_TIME, true),
        crossing("selected", SECOND_TIME, false),
    ];
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let input = prepare_historical_raw_estimator_input(
        prelude(&rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap()
    .unwrap();

    assert_eq!(route_token(input.route()), "i14>i5");
    assert_eq!(selected_token(&input, &rows), "1:selected");
    assert_eq!(input.target_departure_time(), TARGET_TIME);
    assert_eq!(input.now_epoch_seconds(), NOW);
    assert_eq!(input.target_profile(), "held:i14>i5");
    assert_eq!(profile.events, ["profile:i14>i5@500"]);
    let summary = input.record_summary().resolve().unwrap();
    assert_eq!(summary.total_sailings.value(), 2);
    assert_eq!(summary.history_years.value(), 7);
}

/// Explicit route and record summary suppress both raw fallback sources.
#[test]
fn explicit_context_overrides_implicit_route_and_summary() {
    let rows = vec![
        crossing("cancelled", FIRST_TIME, true),
        crossing("selected", SECOND_TIME, false),
    ];
    let explicit_route = ForecastHistoricalExplicitRawRoute {
        arrival_id: ForecastWorkerRouteIdRef::Text("explicit-a"),
        departure_id: ForecastWorkerRouteIdRef::Int4(9),
    };
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let input = prepare_historical_raw_estimator_input(
        prelude(&rows, Some(explicit_route), Some(explicit_summary())),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap()
    .unwrap();

    assert!(input.route().is_explicit());
    assert_eq!(route_token(input.route()), "sexplicit-a>i9");
    assert!(input.record_summary().is_explicit());
    assert_eq!(
        input.record_summary().resolve().unwrap(),
        explicit_summary()
    );
}

/// Prepare the target profile for empty input while skipping all calendar work.
#[test]
fn empty_input_profiles_empty_route_before_stopping() {
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let result = prepare_historical_raw_estimator_input(
        prelude(&[], None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap();

    assert!(result.is_none());
    assert_eq!(profile.events, ["profile:s>s@500"]);
    assert_eq!(calendar.effects, 0);
}

/// Return no retained summary authority when every raw row is rejected.
#[test]
fn all_rejected_stops_after_profile_and_selection() {
    let rows = [crossing("cancelled", FIRST_TIME, true)];
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let result = prepare_historical_raw_estimator_input(
        prelude(&rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap();

    assert!(result.is_none());
    assert_eq!(profile.events, ["profile:i14>i5@500"]);
}

/// Preserve retained order and exact canonical pointers across filtered gaps.
#[test]
fn selected_occurrences_remain_sealed_and_stable() {
    let rows = vec![
        crossing("first", FIRST_TIME, false),
        crossing("cancelled", FIRST_TIME + 1, true),
        crossing("duplicate", FIRST_TIME, false),
    ];
    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar::default();
    let input = prepare_historical_raw_estimator_input(
        prelude(&rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    )
    .unwrap()
    .unwrap();

    assert_eq!(selected_token(&input, &rows), "0:first,2:duplicate");
    assert!(std::ptr::eq(
        input.selected()[0].shared().schedule_source().unwrap(),
        &rows[0]
    ));
    assert!(std::ptr::eq(
        input.selected()[1].shared().schedule_source().unwrap(),
        &rows[2]
    ));
    assert_eq!(
        input
            .record_summary()
            .resolve()
            .unwrap()
            .total_sailings
            .value(),
        3
    );
}

/// Keep profile and calendar failures distinct at their exact phase boundary.
#[test]
fn phase_errors_stop_without_retained_input() {
    let rows = [crossing("row", FIRST_TIME, false)];
    let mut profile = RecordingProfile {
        events: Vec::new(),
        fail: true,
    };
    let mut calendar = FixtureCalendar::default();
    let profile_error = prepare_historical_raw_estimator_input(
        prelude(&rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    );
    assert!(matches!(
        profile_error,
        Err(ForecastHistoricalRawEstimatorInputError::Profile(
            "profile failed"
        ))
    ));
    assert_eq!(calendar.effects, 0);

    let mut profile = RecordingProfile::default();
    let mut calendar = FixtureCalendar {
        fail: true,
        ..FixtureCalendar::default()
    };
    let calendar_error = prepare_historical_raw_estimator_input(
        prelude(&rows, None, None),
        &BTreeSet::new(),
        &mut profile,
        &mut calendar,
    );
    assert!(matches!(
        calendar_error,
        Err(ForecastHistoricalRawEstimatorInputError::Selection(
            ForecastHistoricalDirectSelectionError::Projection("calendar failed")
        ))
    ));
    assert_eq!(profile.events, ["profile:i14>i5@500"]);
}

/// Reject a raw timestamp that cannot belong to the canonical occurrence.
#[test]
fn raw_departure_time_mismatch_is_rejected() {
    let row = crossing("row", FIRST_TIME, false);
    let comparable = ForecastHistoricalComparableOccurrence::new(
        &row,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(80.0),
                reservable_capacity: Some(20.0),
                total_capacity: Some(100.0),
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .unwrap();
    let result = ForecastHistoricalRawOccurrence::new(
        comparable,
        ForecastHistoricalDepartureTime::new(FIRST_TIME + 1).unwrap(),
    );

    assert!(matches!(
        result,
        Err(ForecastHistoricalRawDepartureTimeMismatch {
            canonical: 100.0,
            observed
        }) if observed.value() == 101
    ));
}
