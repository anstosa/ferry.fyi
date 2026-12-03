use super::*;

const TYPESCRIPT_BACKTEST_FIXTURE: &str =
    include_str!("../../../tests/server/forecast-backtest.test.ts");

/// build one typed backtest row with a numeric audit marker
fn crossing(id: i32, departure_time: f64) -> BacktestCrossing {
    BacktestCrossing {
        demand_shock: DemandShockCrossing {
            arrival_id: DemandShockRouteId::Text("14".to_owned()),
            departure_id: DemandShockRouteId::Text("5".to_owned()),
            departure_delta: Some(0.0),
            departure_time,
            drive_up_capacity: 20.0,
            is_cancelled: false,
            reservable_capacity: Some(0.0),
            total_capacity: 120.0,
        },
        has_reservations: false,
        id: ForecastHistoricalAuditId::Number(f64::from(id)),
    }
}

/// return the numeric fixture IDs in selected order
fn ids(rows: &[&BacktestCrossing]) -> Vec<i32> {
    // project each borrowed row to its numeric fixture identity
    rows.iter()
        .map(|row| {
            // require the numeric shape used by every local fixture
            match row.id {
                ForecastHistoricalAuditId::Number(value) => value as i32,
                _ => panic!("fixture IDs are numeric"),
            }
        })
        .collect()
}

/// mirror the actual TypeScript dual-index fixture and strict cutoff assertions
#[test]
fn actual_typescript_fixture_limits_candidates_without_truncating_shock_history() {
    assert!(
        TYPESCRIPT_BACKTEST_FIXTURE
            .contains("limits comparable history but preserves every direction row before asOf")
    );
    let target_time = 1_788_210_000.0;
    let target = crossing(100, target_time);
    let mut history = Vec::new();
    // reproduce the twelve chronological same-hour fixture rows
    for id in 0..12 {
        history.push(crossing(id, target_time - f64::from(12 - id) * 86_400.0));
    }
    let as_of = target_time - 30.0 * 60.0;
    history.push(crossing(20, as_of));
    let mut reverse = crossing(21, target_time - 86_400.0);
    reverse.demand_shock.arrival_id = DemandShockRouteId::Text("5".to_owned());
    reverse.demand_shock.departure_id = DemandShockRouteId::Text("14".to_owned());
    history.push(reverse);

    let index = build_backtest_history_index(&history).expect("fixture index");
    let comparable =
        get_backtest_comparable_candidates(&target, &index, 5.0, as_of).expect("fixture selection");
    let shock =
        get_shock_history_before_as_of(&target, &index, as_of).expect("fixture shock history");

    assert_eq!(ids(&comparable), vec![7, 8, 9, 10, 11]);
    assert_eq!(ids(&shock), (0..12).collect::<Vec<_>>());
}

/// verify Number conversion and finite nonnegative validation
#[test]
fn lead_parser_matches_source_number_cases() {
    assert_eq!(parse_backtest_lead_minutes(None), Ok(30.0));
    assert_eq!(parse_backtest_lead_minutes(Some("0")), Ok(0.0));
    assert_eq!(parse_backtest_lead_minutes(Some("120")), Ok(120.0));
    assert_eq!(parse_backtest_lead_minutes(Some("  2.5\u{a0}")), Ok(2.5));
    assert_eq!(parse_backtest_lead_minutes(Some("")), Ok(0.0));
    assert_eq!(parse_backtest_lead_minutes(Some("0x20")), Ok(32.0));
    assert_eq!(
        parse_backtest_lead_minutes(Some("-1")),
        Err(ForecastBacktestHistoryError::InvalidLeadMinutes)
    );
    assert_eq!(
        parse_backtest_lead_minutes(Some("invalid")),
        Err(ForecastBacktestHistoryError::InvalidLeadMinutes)
    );
    assert_eq!(
        parse_backtest_lead_minutes(Some("Infinity")),
        Err(ForecastBacktestHistoryError::InvalidLeadMinutes)
    );
    assert_eq!(
        parse_backtest_lead_minutes(Some("+0x20")),
        Err(ForecastBacktestHistoryError::InvalidLeadMinutes)
    );
}

/// verify absolute lead subtraction through the spring Pacific gap
#[test]
fn as_of_uses_absolute_minutes_across_dst() {
    let target = 1_772_965_800.0;
    let as_of = get_backtest_as_of(target, 60.0).expect("reviewed cutoff");

    assert_eq!(as_of.epoch_seconds(), target - 60.0 * 60.0);
    assert_eq!(as_of.offset_seconds(), -8 * 60 * 60);
    assert_eq!(as_of.local_hour(), Ok(1));
}

/// verify Luxon clips the target millisecond but retains a fractional duration result
#[test]
fn as_of_preserves_fractional_lead_milliseconds_and_exact_range_admission() {
    let as_of =
        get_backtest_as_of(1_788_180_000.123_456, 0.000_01).expect("fractional reviewed cutoff");

    assert_eq!(as_of.epoch_seconds(), 1_788_180_000.122_399_8);
    assert_eq!(
        get_backtest_as_of(REVIEWED_START_MILLIS as f64 / 1_000.0 + 0.000_6, 0.000_01),
        Err(ForecastBacktestHistoryError::OutsideReviewedPacificRange)
    );
    assert!(get_backtest_as_of(REVIEWED_START_MILLIS as f64 / 1_000.0 + 0.001, 0.000_01).is_ok());
}

/// verify unsupported timestamps and cutoffs fail closed
#[test]
fn invalid_and_unreviewed_times_are_held() {
    let invalid = vec![crossing(1, f64::NAN)];
    assert_eq!(
        build_backtest_history_index(&invalid).unwrap_err(),
        ForecastBacktestHistoryError::InvalidDepartureTime { row_index: Some(0) }
    );
    let outside = vec![crossing(1, 1.0)];
    assert_eq!(
        build_backtest_history_index(&outside).unwrap_err(),
        ForecastBacktestHistoryError::OutsideReviewedPacificRange
    );
    assert_eq!(
        get_backtest_as_of(f64::NAN, 30.0),
        Err(ForecastBacktestHistoryError::InvalidDepartureTime { row_index: None })
    );
}

/// verify whole-direction sorting preserves equal-time source order
#[test]
fn direction_sort_is_chronological_and_stable_for_equal_timestamps() {
    let target = crossing(99, 1_788_210_000.0);
    let history = vec![
        crossing(3, 1_788_000_300.0),
        crossing(1, 1_788_000_100.0),
        crossing(2, 1_788_000_100.0),
    ];
    let index = build_backtest_history_index(&history).expect("stable index");
    let selected =
        get_shock_history_before_as_of(&target, &index, target.demand_shock.departure_time)
            .expect("stable selection");

    assert_eq!(ids(&selected), vec![1, 2, 3]);
}

/// verify five circular buckets each apply their own maximum
#[test]
fn comparable_selection_preserves_circular_bucket_order_and_per_bucket_maximum() {
    let target = crossing(99, 1_788_163_200.0);
    let mut history = Vec::new();
    let hours = [23_i32, 0, 1, 2, 3];
    // create two older dates for each selected Pacific hour
    for (bucket, hour) in hours.into_iter().enumerate() {
        let newer = 1_787_986_800.0 + f64::from(hour) * 3_600.0;
        history.push(crossing((bucket as i32) * 10, newer - 86_400.0));
        history.push(crossing((bucket as i32) * 10 + 1, newer));
    }
    history.reverse();
    let index = build_backtest_history_index(&history).expect("circular index");
    let selected = get_backtest_comparable_candidates(
        &target,
        &index,
        1.0,
        target.demand_shock.departure_time,
    )
    .expect("circular selection");

    assert_eq!(ids(&selected), vec![1, 11, 21, 31, 41]);
}

/// verify Array.slice conversion for fractional and invalid maxima
#[test]
fn comparable_maximum_matches_canonical_slice_semantics() {
    let target = crossing(99, 1_788_210_000.0);
    // build five chronological rows in the target hour bucket
    let history = (0..5)
        .map(|id| {
            crossing(
                id,
                target.demand_shock.departure_time - f64::from(5 - id) * 86_400.0,
            )
        })
        .collect::<Vec<_>>();
    let cutoff = history[4].demand_shock.departure_time;
    let index = build_backtest_history_index(&history).expect("slice index");

    // project each maximum through the public candidate selector
    let selected = |maximum| {
        get_backtest_comparable_candidates(&target, &index, maximum, cutoff)
            .map(|rows| ids(&rows))
            .expect("slice selection")
    };
    assert_eq!(selected(2.5), vec![1, 2, 3]);
    assert_eq!(selected(f64::NAN), vec![0, 1, 2, 3]);
    assert_eq!(selected(f64::INFINITY), vec![0, 1, 2, 3]);
    assert!(selected(f64::NEG_INFINITY).is_empty());
    assert!(selected(-1.0).is_empty());
    assert!(selected(0.0).is_empty());
}

/// verify binary lookup excludes every row equal to the cutoff
#[test]
fn prior_index_uses_a_strict_cutoff() {
    let rows = [
        crossing(0, 1_788_000_000.0),
        crossing(1, 1_788_000_100.0),
        crossing(2, 1_788_000_100.0),
        crossing(3, 1_788_000_200.0),
    ];
    let borrowed = rows.iter().collect::<Vec<_>>();

    assert_eq!(get_backtest_prior_index(&borrowed, 1_788_000_100.0), Ok(1));
    assert_eq!(
        get_backtest_prior_index(&borrowed, f64::NAN),
        Err(ForecastBacktestHistoryError::InvalidAsOf)
    );
}

/// verify route shapes use canonical interpolation and exclude reverse pairs
#[test]
fn pair_keys_preserve_route_shape_spelling_and_direction() {
    let mut target = crossing(99, 1_788_210_000.0);
    target.demand_shock.departure_id = DemandShockRouteId::Int4(5);
    let same = crossing(1, 1_788_000_000.0);
    let mut reverse = crossing(2, 1_788_000_100.0);
    reverse.demand_shock.departure_id = DemandShockRouteId::Text("14".to_owned());
    reverse.demand_shock.arrival_id = DemandShockRouteId::Text("5".to_owned());
    let history = vec![same, reverse];
    let index = build_backtest_history_index(&history).expect("direction index");
    let selected =
        get_shock_history_before_as_of(&target, &index, target.demand_shock.departure_time)
            .expect("direction selection");

    assert_eq!(get_backtest_pair_key(&target), "5-14");
    assert_eq!(ids(&selected), vec![1]);
}
