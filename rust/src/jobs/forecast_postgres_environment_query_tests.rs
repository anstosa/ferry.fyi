use super::*;
use crate::jobs::forecast_postgres_query::ForecastPostgresType;

/// render one static query protocol without executing it.
fn protocol(query: &ForecastPostgresQuery) -> String {
    let kind = match query.kind {
        ForecastPostgresQueryKind::WeatherForecasts => "weather-forecasts",
        ForecastPostgresQueryKind::WeatherRules => "weather-rules",
        ForecastPostgresQueryKind::TideForecasts => "tide-forecasts",
        _ => panic!("unexpected environment query kind"),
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

/// build the three normal queries used by the closed differential fixture.
fn normal_queries() -> Vec<ForecastPostgresQuery> {
    let hours = [1_900_000_000.0, 1_900_003_600.0];
    vec![
        build_forecast_postgres_environment_query(
            ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
                terminal_id: "dep",
                forecast_hours: &hours,
                fetched_at_gte_seconds: 1_899_978_400.25,
            }),
        )
        .expect("finite weather forecast query"),
        build_forecast_postgres_environment_query(
            ForecastPostgresEnvironmentQueryInput::WeatherRules(ScheduleWeatherRulesQuery {
                arrival_id: "arr",
                departure_id: "dep",
            }),
        )
        .expect("weather rules query"),
        build_forecast_postgres_environment_query(
            ForecastPostgresEnvironmentQueryInput::TideForecasts(ScheduleTideRowsQuery {
                terminal_id: "dep",
                forecast_hours: &hours,
            }),
        )
        .expect("finite tide forecast query"),
    ]
}

/// build every source read with full projections and unspecified database order.
#[test]
fn builds_all_three_static_environment_plans() {
    let queries = normal_queries();
    assert_eq!(queries.len(), 3);
    assert_eq!(
        queries.iter().map(|query| query.kind).collect::<Vec<_>>(),
        vec![
            ForecastPostgresQueryKind::WeatherForecasts,
            ForecastPostgresQueryKind::WeatherRules,
            ForecastPostgresQueryKind::TideForecasts,
        ]
    );
    assert!(queries[0].sql.contains("\"windGustKmh\""));
    assert!(queries[1].sql.contains("\"effectSize\""));
    assert!(queries[2].sql.contains("\"datum\""));
    // retain implicit model fields and avoid inventing result ordering
    for query in &queries {
        assert!(query.sql.starts_with("SELECT \"id\","));
        assert!(query.sql.contains("\"createdAt\", \"updatedAt\""));
        assert!(!query.sql.contains("ORDER BY"));
    }
}

/// keep all source strings in typed binds and preserve predicate order.
#[test]
fn binds_terminal_and_route_text_without_interpolation() {
    let hours = [123.0];
    let weather = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
            terminal_id: "terminal'one",
            forecast_hours: &hours,
            fetched_at_gte_seconds: 100.0,
        }),
    )
    .unwrap();
    assert_eq!(
        weather.binds,
        vec![
            ForecastPostgresBind::Int4(100),
            ForecastPostgresBind::Int4Array(vec![123]),
            ForecastPostgresBind::Text("terminal'one".to_owned()),
        ]
    );
    assert!(!weather.sql.contains("terminal'one"));

    let rules = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherRules(ScheduleWeatherRulesQuery {
            arrival_id: "arrival'one",
            departure_id: "departure two",
        }),
    )
    .unwrap();
    assert_eq!(
        rules.binds,
        vec![
            ForecastPostgresBind::Text("arrival'one".to_owned()),
            ForecastPostgresBind::Text("departure two".to_owned()),
        ]
    );
    assert!(rules.sql.ends_with("\"departureId\" = $2::text"));
}

/// convert only values that can exactly match an int4 forecast hour.
#[test]
fn normalizes_exact_int4_membership_without_reordering() {
    let hours = [
        12.0,
        12.5,
        -0.0,
        f64::from(i32::MAX) + 1.0,
        12.0,
        f64::from(i32::MIN),
    ];
    let query = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::TideForecasts(ScheduleTideRowsQuery {
            terminal_id: "dep",
            forecast_hours: &hours,
        }),
    )
    .unwrap();
    assert_eq!(
        query.binds[0],
        ForecastPostgresBind::Int4Array(vec![12, 0, 12, i32::MIN])
    );
    assert!(query.sql.contains("= ANY($1::int4[])"));
    assert!(!query.sql.contains("::numeric"));
}

/// keep an empty source membership as an executable typed select.
#[test]
fn preserves_empty_membership_without_bypassing_the_read() {
    let query = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::TideForecasts(ScheduleTideRowsQuery {
            terminal_id: "dep",
            forecast_hours: &[],
        }),
    )
    .unwrap();
    assert_eq!(
        query.binds,
        vec![
            ForecastPostgresBind::Int4Array(Vec::new()),
            ForecastPostgresBind::Text("dep".to_owned()),
        ]
    );
    assert!(query.sql.starts_with("SELECT \"id\""));
    assert!(!query.sql.contains("WHERE FALSE"));
}

/// use ceil so the int4 predicate is equivalent to the source numeric lower bound.
#[test]
fn normalizes_weather_cutoff_without_casting_the_indexed_column() {
    let hours = [500.0];
    let query = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
            terminal_id: "dep",
            forecast_hours: &hours,
            fetched_at_gte_seconds: 123.25,
        }),
    )
    .unwrap();
    assert_eq!(query.binds[0], ForecastPostgresBind::Int4(124));
    assert!(query.sql.contains("\"fetchedAt\" >= $1::int4"));
    assert!(!query.sql.contains("\"fetchedAt\"::"));
}

/// retain full query validation at both finite cutoff extremes.
#[test]
fn preserves_weather_cutoff_extreme_semantics() {
    let hours = [500.0];
    let all = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
            terminal_id: "dep",
            forecast_hours: &hours,
            fetched_at_gte_seconds: f64::from(i32::MIN) - 0.5,
        }),
    )
    .unwrap();
    assert_eq!(all.binds[0], ForecastPostgresBind::Int4(i32::MIN));
    assert!(!all.sql.ends_with("AND FALSE"));

    let empty = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
            terminal_id: "dep",
            forecast_hours: &hours,
            fetched_at_gte_seconds: f64::from(i32::MAX) + 0.5,
        }),
    )
    .unwrap();
    assert_eq!(empty.binds[0], ForecastPostgresBind::Int4(i32::MAX));
    assert!(empty.sql.ends_with("AND FALSE"));
    assert!(empty.sql.contains("= ANY($2::int4[])"));
}

/// fail closed on every invalid clock before a query can start.
#[test]
fn rejects_nonfinite_cutoffs_and_forecast_hours() {
    let valid_hours = [500.0];
    let cutoff = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
            terminal_id: "dep",
            forecast_hours: &valid_hours,
            fetched_at_gte_seconds: f64::NAN,
        }),
    );
    assert_eq!(
        cutoff,
        Err(ForecastPostgresEnvironmentQueryError::NonFinite(
            ForecastPostgresEnvironmentNumericField::WeatherFetchedAtLowerBound,
        ))
    );

    let weather_hours = [500.0, f64::INFINITY];
    let weather = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::WeatherForecasts(ScheduleWeatherRowsQuery {
            terminal_id: "dep",
            forecast_hours: &weather_hours,
            fetched_at_gte_seconds: 100.0,
        }),
    );
    assert_eq!(
        weather,
        Err(ForecastPostgresEnvironmentQueryError::NonFinite(
            ForecastPostgresEnvironmentNumericField::WeatherForecastHour(1),
        ))
    );

    let tide_hours = [f64::NEG_INFINITY];
    let tide = build_forecast_postgres_environment_query(
        ForecastPostgresEnvironmentQueryInput::TideForecasts(ScheduleTideRowsQuery {
            terminal_id: "dep",
            forecast_hours: &tide_hours,
        }),
    );
    assert_eq!(
        tide,
        Err(ForecastPostgresEnvironmentQueryError::NonFinite(
            ForecastPostgresEnvironmentNumericField::TideForecastHour(0),
        ))
    );
}

/// expose exact driver types independently from SQL casts.
#[test]
fn exposes_environment_wire_types() {
    let queries = normal_queries();
    assert_eq!(
        queries[0]
            .binds
            .iter()
            .map(ForecastPostgresBind::postgres_type)
            .collect::<Vec<_>>(),
        vec![
            ForecastPostgresType::Int4,
            ForecastPostgresType::Int4Array,
            ForecastPostgresType::Text,
        ]
    );
    assert_eq!(
        queries[2]
            .binds
            .iter()
            .map(ForecastPostgresBind::postgres_type)
            .collect::<Vec<_>>(),
        vec![ForecastPostgresType::Int4Array, ForecastPostgresType::Text,]
    );
}

/// emit the three-case differential protocol only to the isolated checker.
#[test]
fn closed_oracle_vectors() {
    // keep ordinary test output quiet outside checker protocol capture
    if std::env::var_os("FORECAST_POSTGRES_ENVIRONMENT_QUERY_EMIT_ORACLE").is_none() {
        return;
    }
    println!("forecast postgres environment query oracle begin");
    // retain the original read kind order in the closed protocol
    for query in normal_queries() {
        println!("{}", protocol(&query));
    }
    println!("forecast postgres environment query oracle end");
}
