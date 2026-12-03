use super::*;

/// Build one row whose required route fields can be selectively invalidated.
fn row() -> ForecastPostgresCrossingRow {
    ForecastPostgresCrossingRow {
        id: 71,
        arrival_id: Some(14),
        departure_delta: None,
        departure_id: Some(5),
        departure_time: Some(100),
        drive_up_capacity: None,
        capacity_report_updated_at: None,
        capacity_reporting_started_at: None,
        has_drive_up: None,
        has_reservations: None,
        is_cancelled: None,
        reservable_capacity: None,
        total_capacity: None,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Prove ordinary provider times use the fast int4 equality statement.
#[test]
fn exact_int4_query_preserves_route_order_and_limit() {
    let query = build_wsf_schedule_provider_postgres_query("5", "14", 100.0).unwrap();
    assert_eq!(query.sql, INT4_TIME_SQL);
    assert_eq!(
        query.binds,
        [
            ForecastPostgresBind::Text("5".to_owned()),
            ForecastPostgresBind::Text("14".to_owned()),
            ForecastPostgresBind::Int4(100),
        ]
    );
    assert!(query.sql.ends_with("LIMIT 1"));
    assert!(!query.sql.contains("ORDER BY"));
}

/// Prove rare finite numbers dispatch without being rounded or clamped.
#[test]
fn finite_non_int4_times_use_numeric_equality() {
    for (value, text) in [(100.5, "100.5"), (f64::from(i32::MAX) + 1.0, "2147483648")] {
        let query = build_wsf_schedule_provider_postgres_query("5", "14", value).unwrap();
        assert_eq!(query.sql, NUMERIC_TIME_SQL);
        assert_eq!(query.binds[2], ForecastPostgresBind::Text(text.to_owned()));
    }
    assert_eq!(
        build_wsf_schedule_provider_postgres_query("5", "14", f64::INFINITY),
        Err(WsfScheduleProviderPostgresQueryError::NonFiniteDepartureTime)
    );
}

/// Keep no-row, driver, and malformed-row settlements observably distinct.
#[test]
fn delivered_row_outcomes_do_not_fabricate_crossings() {
    let decoded = decode_wsf_schedule_provider_postgres_row::<&'static str>(Ok(Some(row())))
        .unwrap()
        .expect("valid row with nullable fields remains present");
    assert_eq!(
        decoded.public().drive_up_capacity,
        crate::jobs::forecast_live_crossing::LiveCrossingValue::Null
    );
    assert_eq!(
        decoded.private().capacity_reporting_started_at,
        crate::jobs::forecast_worker_input::ForecastCapacityReportingStartedAtObservation::Null
    );
    assert!(
        decode_wsf_schedule_provider_postgres_row::<&'static str>(Ok(None))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        decode_wsf_schedule_provider_postgres_row::<&'static str>(Err(
            WsfScheduleProviderPostgresError::Driver("driver")
        )),
        Err(WsfScheduleProviderPostgresError::Driver("driver"))
    );
    let mut malformed = row();
    malformed.arrival_id = None;
    assert_eq!(
        decode_wsf_schedule_provider_postgres_row::<&'static str>(Ok(Some(malformed))),
        Err(WsfScheduleProviderPostgresError::Crossing(
            ForecastPostgresCrossingError::RequiredNull {
                field: crate::jobs::forecast_postgres_crossing::ForecastPostgresCrossingField::ArrivalId,
            }
        ))
    );
}

/// Emit only prepared templates for the installed-source differential gate.
#[test]
fn prepared_query_templates_for_oracle() {
    println!("wsf schedule provider prepared oracle begin");
    println!(
        "{}",
        build_wsf_schedule_provider_postgres_query("17", "11", 100.0)
            .unwrap()
            .sql
    );
    println!(
        "{}",
        build_wsf_schedule_provider_postgres_query("17", "11", 100.5)
            .unwrap()
            .sql
    );
    println!("wsf schedule provider prepared oracle end");
}
