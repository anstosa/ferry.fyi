// verify static typed forecast PostgreSQL plans against closed source fixtures

use crate::jobs::{
    forecast_postgres_query::*,
    forecast_schedule_read_prepare::{
        DemandEventsReadRequest, ForecastCalibrationReadOrder, ForecastCalibrationsReadRequest,
        ForecastRouteReadKey, HistoricalCrossingsReadRequest, RouteHistoryCountReadRequest,
        RouteHistoryMaximumReadRequest, RouteHistoryMinimumReadRequest, RouteHistoryRangeColumn,
    },
};

/// build one route without normalizing its PostgreSQL text input
fn route(departure_id: &str, arrival_id: &str) -> ForecastRouteReadKey {
    ForecastRouteReadKey {
        departure_id: departure_id.to_owned(),
        arrival_id: arrival_id.to_owned(),
    }
}

/// render a closed query protocol without executing it
fn protocol(query: &ForecastPostgresQuery) -> String {
    let kind = match query.kind {
        ForecastPostgresQueryKind::HistoricalCrossings => "historical-crossings",
        ForecastPostgresQueryKind::HistoryCount => "history-count",
        ForecastPostgresQueryKind::HistoryMinimum => "history-minimum",
        ForecastPostgresQueryKind::HistoryMaximum => "history-maximum",
        ForecastPostgresQueryKind::DemandEvents => "demand-events",
        ForecastPostgresQueryKind::Calibrations => "calibrations",
        ForecastPostgresQueryKind::WeatherForecasts => "weather-forecasts",
        ForecastPostgresQueryKind::WeatherRules => "weather-rules",
        ForecastPostgresQueryKind::TideForecasts => "tide-forecasts",
    };
    let binds = query
        .binds
        .iter()
        .map(|bind| match bind {
            ForecastPostgresBind::Int4(value) => format!("int4:{value}"),
            ForecastPostgresBind::Int4Array(values) => format!("int4[]:{values:?}"),
            ForecastPostgresBind::Text(value) => format!("text:{value}"),
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{kind}\t{}\t{binds}", query.sql)
}

/// build the six normal queries used by the differential oracle
fn normal_queries() -> Vec<ForecastPostgresQuery> {
    let historical = HistoricalCrossingsReadRequest {
        route: route("5", "14"),
        departure_time_gte: 123.25,
    };
    let count = RouteHistoryCountReadRequest {
        route: route("5", "14"),
    };
    let minimum = RouteHistoryMinimumReadRequest {
        route: route("5", "14"),
        column: RouteHistoryRangeColumn::DepartureTime,
    };
    let maximum = RouteHistoryMaximumReadRequest {
        route: route("5", "14"),
        column: RouteHistoryRangeColumn::DepartureTime,
    };
    let demand = DemandEventsReadRequest {
        starts_at_gte: 100.2,
        starts_at_lte: 200.8,
    };
    let calibrations = ForecastCalibrationsReadRequest {
        route: route("dep", "arr"),
        order: ForecastCalibrationReadOrder::YearDescending,
    };
    vec![
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoricalCrossings(&historical))
            .expect("finite historical query"),
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoryCount(&count))
            .expect("count query"),
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoryMinimum(&minimum))
            .expect("minimum query"),
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoryMaximum(&maximum))
            .expect("maximum query"),
        build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&demand))
            .expect("finite demand query"),
        build_forecast_postgres_query(ForecastPostgresQueryInput::Calibrations(&calibrations))
            .expect("calibration query"),
    ]
}

#[test]
// build every source read as one independent plan
fn builds_all_six_static_parameterized_plans() {
    let queries = normal_queries();
    assert_eq!(queries.len(), 6);
    assert_eq!(
        queries.iter().map(|query| query.kind).collect::<Vec<_>>(),
        vec![
            ForecastPostgresQueryKind::HistoricalCrossings,
            ForecastPostgresQueryKind::HistoryCount,
            ForecastPostgresQueryKind::HistoryMinimum,
            ForecastPostgresQueryKind::HistoryMaximum,
            ForecastPostgresQueryKind::DemandEvents,
            ForecastPostgresQueryKind::Calibrations,
        ]
    );
    // every source value remains outside the static statement
    for query in &queries {
        assert!(!query.sql.contains("123.25"));
        assert!(!query.sql.contains("100.2"));
        assert!(!query.sql.contains("200.8"));
    }
}

#[test]
// preserve finite fractional comparisons against int4 columns exactly
fn normalizes_fractional_bounds_to_exact_int4_cutoffs() {
    let queries = normal_queries();
    assert_eq!(
        queries[0].binds,
        vec![
            ForecastPostgresBind::Text("5".to_owned()),
            ForecastPostgresBind::Text("14".to_owned()),
            ForecastPostgresBind::Int4(124),
        ]
    );
    assert_eq!(
        queries[4].binds,
        vec![
            ForecastPostgresBind::Int4(101),
            ForecastPostgresBind::Int4(200),
        ]
    );
}

#[test]
// leave route spelling and validation under PostgreSQL authority
fn retains_postgres_crossing_route_coercion_and_text_calibration_ids() {
    let history = RouteHistoryCountReadRequest {
        route: route(" +0005 ", "not-an-int"),
    };
    let historical =
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoryCount(&history))
            .expect("route validation belongs to PostgreSQL");
    assert!(historical.sql.contains("$1::text::int4"));
    assert!(historical.sql.contains("$2::text::int4"));
    assert_eq!(
        historical.binds,
        vec![
            ForecastPostgresBind::Text(" +0005 ".to_owned()),
            ForecastPostgresBind::Text("not-an-int".to_owned()),
        ]
    );

    let request = ForecastCalibrationsReadRequest {
        route: route("route'one", "route two"),
        order: ForecastCalibrationReadOrder::YearDescending,
    };
    let calibration =
        build_forecast_postgres_query(ForecastPostgresQueryInput::Calibrations(&request))
            .expect("text calibration query");
    assert!(calibration.sql.contains("$1::text"));
    assert!(!calibration.sql.contains("route'one"));
    assert!(
        calibration
            .sql
            .ends_with("ORDER BY \"ForecastCalibration\".\"year\" DESC")
    );
}

#[test]
// exclude nullable history timestamps when the lower bound is tautological
fn preserves_nullable_history_semantics_at_int4_extremes() {
    let all = HistoricalCrossingsReadRequest {
        route: route("5", "14"),
        departure_time_gte: f64::from(i32::MIN) - 0.5,
    };
    let all_query =
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoricalCrossings(&all))
            .expect("finite lower extreme");
    assert!(all_query.sql.ends_with("\"departureTime\" IS NOT NULL"));
    assert_eq!(all_query.binds.len(), 2);

    let empty = HistoricalCrossingsReadRequest {
        route: route("5", "14"),
        departure_time_gte: f64::from(i32::MAX) + 0.5,
    };
    let empty_query =
        build_forecast_postgres_query(ForecastPostgresQueryInput::HistoricalCrossings(&empty))
            .expect("finite upper extreme");
    assert!(empty_query.sql.ends_with("AND FALSE"));
    assert_eq!(empty_query.binds.len(), 2);
}

#[test]
// collapse only demand intervals proven tautological or empty
fn reduces_demand_extremes_without_changing_inclusive_semantics() {
    let all = DemandEventsReadRequest {
        starts_at_gte: f64::from(i32::MIN) - 1.0,
        starts_at_lte: f64::from(i32::MAX) + 1.0,
    };
    let all_query = build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&all))
        .expect("finite full int4 range");
    assert!(!all_query.sql.contains(" WHERE "));
    assert!(all_query.binds.is_empty());

    let disjoint = DemandEventsReadRequest {
        starts_at_gte: 10.1,
        starts_at_lte: 10.9,
    };
    let empty_query =
        build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&disjoint))
            .expect("finite empty interval");
    assert!(empty_query.sql.ends_with("WHERE FALSE"));
    assert!(empty_query.binds.is_empty());
}

#[test]
// retain the remaining indexed demand predicate at one extreme
fn emits_single_sided_demand_predicates_at_int4_edges() {
    let lower = DemandEventsReadRequest {
        starts_at_gte: 100.1,
        starts_at_lte: f64::from(i32::MAX) + 1.0,
    };
    let lower_query =
        build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&lower))
            .expect("finite lower-only interval");
    assert!(lower_query.sql.ends_with("\"startsAt\" >= $1::int4"));
    assert_eq!(lower_query.binds, vec![ForecastPostgresBind::Int4(101)]);

    let upper = DemandEventsReadRequest {
        starts_at_gte: f64::from(i32::MIN) - 1.0,
        starts_at_lte: 200.9,
    };
    let upper_query =
        build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&upper))
            .expect("finite upper-only interval");
    assert!(upper_query.sql.ends_with("\"startsAt\" <= $1::int4"));
    assert_eq!(upper_query.binds, vec![ForecastPostgresBind::Int4(200)]);
}

#[test]
// report each unsupported floating predicate before any query can start
fn rejects_every_nonfinite_source_predicate() {
    let historical = HistoricalCrossingsReadRequest {
        route: route("5", "14"),
        departure_time_gte: f64::NAN,
    };
    assert_eq!(
        build_forecast_postgres_query(
            ForecastPostgresQueryInput::HistoricalCrossings(&historical,)
        ),
        Err(ForecastPostgresQueryError::NonFinite(
            ForecastPostgresNumericField::HistoricalDepartureTimeLowerBound,
        ))
    );

    let lower = DemandEventsReadRequest {
        starts_at_gte: f64::NEG_INFINITY,
        starts_at_lte: 1.0,
    };
    assert_eq!(
        build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&lower)),
        Err(ForecastPostgresQueryError::NonFinite(
            ForecastPostgresNumericField::DemandStartsAtLowerBound,
        ))
    );

    let upper = DemandEventsReadRequest {
        starts_at_gte: 1.0,
        starts_at_lte: f64::INFINITY,
    };
    assert_eq!(
        build_forecast_postgres_query(ForecastPostgresQueryInput::DemandEvents(&upper)),
        Err(ForecastPostgresQueryError::NonFinite(
            ForecastPostgresNumericField::DemandStartsAtUpperBound,
        ))
    );
}

#[test]
// expose driver types independently from SQL casts
fn exposes_the_exact_wire_type_for_every_bind() {
    let queries = normal_queries();
    assert_eq!(
        queries[0]
            .binds
            .iter()
            .map(ForecastPostgresBind::postgres_type)
            .collect::<Vec<_>>(),
        vec![
            ForecastPostgresType::Text,
            ForecastPostgresType::Text,
            ForecastPostgresType::Int4,
        ]
    );
    assert_eq!(
        queries[4]
            .binds
            .iter()
            .map(ForecastPostgresBind::postgres_type)
            .collect::<Vec<_>>(),
        vec![ForecastPostgresType::Int4, ForecastPostgresType::Int4]
    );
}

#[test]
// emit the six-case differential protocol only to the isolated checker
fn closed_oracle_vectors() {
    // only the isolated checker requests the differential protocol
    if std::env::var_os("FORECAST_POSTGRES_QUERY_EMIT_ORACLE").is_none() {
        return;
    }
    println!("forecast postgres query oracle begin");
    // source occurrence order is part of the closed protocol
    for query in normal_queries() {
        println!("{}", protocol(&query));
    }
    println!("forecast postgres query oracle end");
}
