use super::*;

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

/// drive an immediately ready detached fixture.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // detached fixtures cannot remain pending
    match Pin::new(&mut future).poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("historical PostgreSQL fixture remained pending"),
    }
}

/// build one source query descriptor.
fn source_query<'a>(
    departing_id: &'a str,
    arriving_id: &'a str,
    from_seconds: f64,
    to_seconds: f64,
) -> PublicScheduleHistoricalQuery<'a> {
    PublicScheduleHistoricalQuery {
        departing_id,
        arriving_id,
        from_seconds,
        to_seconds,
    }
}

/// build one complete typed crossing row.
fn row(id: i32, departure_time: i32) -> ForecastPostgresCrossingRow {
    ForecastPostgresCrossingRow {
        id,
        arrival_id: Some(14),
        departure_delta: None,
        departure_id: Some(5),
        departure_time: Some(departure_time),
        drive_up_capacity: Some(31),
        capacity_report_updated_at: Some(departure_time - 1),
        capacity_reporting_started_at: None,
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(false),
        reservable_capacity: Some(9),
        total_capacity: Some(120),
        vessel_id: Some("75".to_owned()),
        vessel_name: None,
    }
}

/// match the actual Sequelize select, direction, range, and sole ordering key.
#[test]
fn query_matches_inert_sequelize_generation() {
    let query =
        build_public_schedule_historical_postgres_query(source_query("5", "14", 123.25, 200.75))
            .unwrap();
    assert_eq!(query.sql, BOTH_BOUNDS_SQL);
    assert_eq!(
        query.binds,
        [
            ForecastPostgresBind::Text("14".to_owned()),
            ForecastPostgresBind::Text("5".to_owned()),
            ForecastPostgresBind::Int4(124),
            ForecastPostgresBind::Int4(201),
        ]
    );
    assert!(query.sql.contains(
        "(\"Crossing\".\"departureTime\" >= $3::int4 AND \"Crossing\".\"departureTime\" < $4::int4)"
    ));
    assert!(
        query
            .sql
            .ends_with("ORDER BY \"Crossing\".\"departureTime\" ASC")
    );
    assert_eq!(query.sql.matches("ORDER BY").count(), 1);
    assert!(!query.sql.contains("\"id\" ASC"));
}

/// retain raw route text only as values behind PostgreSQL int4 casts.
#[test]
fn route_input_never_changes_static_sql() {
    let query = build_public_schedule_historical_postgres_query(source_query(
        "5' OR TRUE --",
        "14; DROP TABLE Crossings",
        100.0,
        200.0,
    ))
    .unwrap();
    assert_eq!(query.sql, BOTH_BOUNDS_SQL);
    assert_eq!(
        query.binds,
        [
            ForecastPostgresBind::Text("14; DROP TABLE Crossings".to_owned()),
            ForecastPostgresBind::Text("5' OR TRUE --".to_owned()),
            ForecastPostgresBind::Int4(100),
            ForecastPostgresBind::Int4(200),
        ]
    );
    assert!(!query.sql.contains("DROP TABLE"));
}

/// preserve every exact int4 boundary branch of the half-open range.
#[test]
fn bounds_cover_all_lower_upper_and_empty_plans() {
    let below = f64::from(i32::MIN) - 1.0;
    let above = f64::from(i32::MAX) + 1.0;
    let all =
        build_public_schedule_historical_postgres_query(source_query("5", "14", below, above))
            .unwrap();
    assert_eq!(all.sql, ALL_NON_NULL_SQL);
    assert_eq!(all.binds.len(), 2);

    let upper =
        build_public_schedule_historical_postgres_query(source_query("5", "14", below, 10.2))
            .unwrap();
    assert_eq!(upper.sql, UPPER_BOUND_SQL);
    assert_eq!(upper.binds[2], ForecastPostgresBind::Int4(11));

    let lower =
        build_public_schedule_historical_postgres_query(source_query("5", "14", 10.2, above))
            .unwrap();
    assert_eq!(lower.sql, LOWER_BOUND_SQL);
    assert_eq!(lower.binds[2], ForecastPostgresBind::Int4(11));

    // each impossible source range retains route coercion
    for (from_seconds, to_seconds) in [
        (above, above + 1.0),
        (below, f64::from(i32::MIN)),
        (20.1, 20.9),
        (30.0, 20.0),
    ] {
        let empty = build_public_schedule_historical_postgres_query(source_query(
            "5",
            "14",
            from_seconds,
            to_seconds,
        ))
        .unwrap();
        assert_eq!(empty.sql, EMPTY_SQL);
        assert_eq!(
            empty.binds,
            [
                ForecastPostgresBind::Text("14".to_owned()),
                ForecastPostgresBind::Text("5".to_owned()),
            ]
        );
    }
}

/// reject each nonfinite bound before transport admission.
#[test]
fn nonfinite_bounds_are_named() {
    assert_eq!(
        build_public_schedule_historical_postgres_query(source_query("5", "14", f64::NAN, 20.0,)),
        Err(PublicScheduleHistoricalPostgresQueryError::NonFinite(
            PublicScheduleHistoricalPostgresNumericField::FromSeconds,
        ))
    );
    assert_eq!(
        build_public_schedule_historical_postgres_query(source_query(
            "5",
            "14",
            10.0,
            f64::INFINITY,
        )),
        Err(PublicScheduleHistoricalPostgresQueryError::NonFinite(
            PublicScheduleHistoricalPostgresNumericField::ToSeconds,
        ))
    );
}

struct Transport {
    query: Option<PublicScheduleHistoricalPostgresQuery>,
    result: Result<Vec<ForecastPostgresCrossingRow>, &'static str>,
}

impl PublicScheduleHistoricalPostgresTransport for Transport {
    type Error = &'static str;

    /// capture one prepared statement and return typed fixture rows.
    async fn read_public_schedule_historical_rows(
        &mut self,
        query: PublicScheduleHistoricalPostgresQuery,
    ) -> Result<Vec<ForecastPostgresCrossingRow>, Self::Error> {
        self.query = Some(query);
        std::mem::replace(&mut self.result, Ok(Vec::new()))
    }
}

#[derive(Default)]
struct Projection {
    cached_ids: Vec<String>,
    wuid_result: Option<Result<String, &'static str>>,
}

impl PublicScheduleHistoricalProjectionDelegate for Projection {
    type Error = &'static str;

    /// record explicit cache access without fabricating a vessel.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel> {
        self.cached_ids.push(id.to_owned());
        None
    }

    /// return the explicit server-local fixture projection.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error> {
        self.wuid_result
            .take()
            .unwrap_or_else(|| Ok(format!("wuid-{departure_seconds:.0}")))
    }
}

/// decode typed rows in database order and forward both projection operations.
#[test]
fn adapter_preserves_rows_and_uses_explicit_projection() {
    let mut transport = Transport {
        query: None,
        result: Ok(vec![row(1, 102), row(2, 101)]),
    };
    let mut projection = Projection::default();
    {
        let mut adapter = PublicScheduleHistoricalPostgres::new(&mut transport, &mut projection);
        let crossings =
            settle(adapter.read_ordered_public_crossings(source_query("5", "14", 100.0, 200.0)))
                .unwrap();
        assert_eq!(
            crossings
                .iter()
                .map(|crossing| crossing.departure_time)
                .collect::<Vec<_>>(),
            [102.0, 101.0]
        );
        assert_eq!(crossings[0].arrival_id, "14");
        assert_eq!(crossings[0].departure_id, "5");
        assert_eq!(crossings[0].drive_up_capacity, Some(31.0));
        assert_eq!(crossings[0].has_drive_up, Some(true));
        assert_eq!(crossings[0].capacity_report_updated_at, Some(Some(101.0)));
        assert_eq!(crossings[0].vessel_id, Some(Some("75".to_owned())));
        assert_eq!(crossings[0].vessel_name, Some(None));
        assert!(adapter.cached_historical_vessel("75").is_none());
        assert_eq!(adapter.historical_wuid(102.0), Ok("wuid-102".to_owned()));
    }
    assert_eq!(projection.cached_ids, ["75"]);
    assert_eq!(transport.query.unwrap().sql, BOTH_BOUNDS_SQL);
}

/// preserve every optional SQL null as a present public null.
#[test]
fn adapter_preserves_all_nullable_row_fields() {
    let mut nullable = row(1, 102);
    nullable.departure_delta = None;
    nullable.drive_up_capacity = None;
    nullable.capacity_report_updated_at = None;
    nullable.capacity_reporting_started_at = None;
    nullable.has_drive_up = None;
    nullable.has_reservations = None;
    nullable.is_cancelled = None;
    nullable.reservable_capacity = None;
    nullable.total_capacity = None;
    nullable.vessel_id = None;
    nullable.vessel_name = None;
    let mut transport = Transport {
        query: None,
        result: Ok(vec![nullable]),
    };
    let mut projection = Projection::default();
    let mut adapter = PublicScheduleHistoricalPostgres::new(&mut transport, &mut projection);
    let crossings =
        settle(adapter.read_ordered_public_crossings(source_query("5", "14", 100.0, 200.0)))
            .unwrap();
    assert_eq!(crossings[0].departure_delta, None);
    assert_eq!(crossings[0].drive_up_capacity, None);
    assert_eq!(crossings[0].capacity_report_updated_at, Some(None));
    assert_eq!(crossings[0].has_drive_up, None);
    assert_eq!(crossings[0].has_reservations, None);
    assert_eq!(crossings[0].is_cancelled, None);
    assert_eq!(crossings[0].reservable_capacity, None);
    assert_eq!(crossings[0].total_capacity, None);
    assert_eq!(crossings[0].vessel_id, Some(None));
    assert_eq!(crossings[0].vessel_name, Some(None));
}

/// keep transport failure separate from local validation and row projection.
#[test]
fn adapter_preserves_driver_error() {
    let mut transport = Transport {
        query: None,
        result: Err("driver"),
    };
    let mut projection = Projection::default();
    let mut adapter = PublicScheduleHistoricalPostgres::new(&mut transport, &mut projection);
    assert_eq!(
        settle(adapter.read_ordered_public_crossings(source_query("5", "14", 100.0, 200.0,))),
        Err(PublicScheduleHistoricalPostgresError::Driver("driver"))
    );
}

/// stop invalid ranges before transport admission.
#[test]
fn adapter_preserves_query_error_without_transport() {
    let mut transport = Transport {
        query: None,
        result: Ok(Vec::new()),
    };
    let mut projection = Projection::default();
    {
        let mut adapter = PublicScheduleHistoricalPostgres::new(&mut transport, &mut projection);
        assert_eq!(
            settle(adapter.read_ordered_public_crossings(source_query(
                "5",
                "14",
                f64::NEG_INFINITY,
                200.0,
            ))),
            Err(PublicScheduleHistoricalPostgresError::Query(
                PublicScheduleHistoricalPostgresQueryError::NonFinite(
                    PublicScheduleHistoricalPostgresNumericField::FromSeconds,
                ),
            ))
        );
    }
    assert!(transport.query.is_none());
}

/// bind a malformed typed row to its original database position.
#[test]
fn adapter_names_crossing_failure_index() {
    let mut malformed = row(2, 101);
    malformed.departure_time = None;
    let mut transport = Transport {
        query: None,
        result: Ok(vec![row(1, 100), malformed]),
    };
    let mut projection = Projection::default();
    let mut adapter = PublicScheduleHistoricalPostgres::new(&mut transport, &mut projection);
    assert_eq!(
        settle(adapter.read_ordered_public_crossings(source_query(
            "5", "14", 100.0, 200.0,
        ))),
        Err(PublicScheduleHistoricalPostgresError::Crossing {
            index: 1,
            source: ForecastPostgresCrossingError::RequiredNull {
                field: super::super::forecast_postgres_crossing::ForecastPostgresCrossingField::DepartureTime,
            },
        })
    );
}

/// keep explicit server-local projection failures in their own boundary.
#[test]
fn adapter_preserves_projection_error() {
    let mut transport = Transport {
        query: None,
        result: Ok(Vec::new()),
    };
    let mut projection = Projection {
        cached_ids: Vec::new(),
        wuid_result: Some(Err("zone")),
    };
    let mut adapter = PublicScheduleHistoricalPostgres::new(&mut transport, &mut projection);
    assert_eq!(
        adapter.historical_wuid(100.0),
        Err(PublicScheduleHistoricalPostgresError::Projection("zone"))
    );
}
