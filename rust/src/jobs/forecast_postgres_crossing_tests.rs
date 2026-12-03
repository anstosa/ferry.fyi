use super::*;
use crate::jobs::{
    forecast_historical_sample_preparation::ForecastHistoricalAuditId,
    forecast_worker_input::ForecastWorkerRawRouteId,
};

/// build one complete database row for focused projection changes.
fn complete_row() -> ForecastPostgresCrossingRow {
    ForecastPostgresCrossingRow {
        id: 17,
        arrival_id: Some(14),
        departure_delta: Some(-45),
        departure_id: Some(5),
        departure_time: Some(1_900_000_123),
        drive_up_capacity: Some(80),
        capacity_report_updated_at: Some(1_900_000_100),
        capacity_reporting_started_at: Some(1_899_999_000),
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(true),
        reservable_capacity: Some(20),
        total_capacity: Some(100),
        vessel_id: Some("124".to_owned()),
        vessel_name: Some("Kaleetan".to_owned()),
    }
}

/// preserve every populated PostgreSQL value in its correct contract layer.
#[test]
fn decodes_complete_row() {
    let decoded = decode_forecast_postgres_crossing(complete_row()).unwrap();
    assert_eq!(decoded.crossing.arrival_id, "14");
    assert_eq!(decoded.crossing.departure_delta, Some(-45.0));
    assert_eq!(decoded.crossing.departure_id, "5");
    assert_eq!(decoded.crossing.departure_time, 1_900_000_123.0);
    assert_eq!(decoded.crossing.drive_up_capacity, 80.0);
    assert_eq!(
        decoded.crossing.capacity_report_updated_at,
        Some(Some(1_900_000_100.0))
    );
    assert!(decoded.crossing.has_drive_up);
    assert!(!decoded.crossing.has_reservations);
    assert!(decoded.crossing.is_cancelled);
    assert_eq!(decoded.crossing.reservable_capacity, 20.0);
    assert_eq!(decoded.crossing.total_capacity, 100.0);
    assert_eq!(decoded.crossing.vessel_id, Some(Some("124".to_owned())));
    assert_eq!(
        decoded.crossing.vessel_name,
        Some(Some("Kaleetan".to_owned()))
    );
    assert_eq!(decoded.capacity_reporting_started_at, Some(1_899_999_000.0));
    assert_eq!(
        decoded.observation.arrival_id,
        ForecastWorkerRawRouteId::Int4(14)
    );
    assert_eq!(
        decoded.observation.departure_id,
        ForecastWorkerRawRouteId::Int4(5)
    );
    assert_eq!(
        decoded.observation.audit_id,
        ForecastHistoricalAuditId::Number(17.0)
    );
    assert_eq!(decoded.observation.capacities.drive_up_capacity, Some(80.0));
    assert_eq!(
        decoded.observation.capacities.reservable_capacity,
        Some(20.0)
    );
    assert_eq!(decoded.observation.capacities.total_capacity, Some(100.0));
}

/// preserve SQL null capacities while matching JavaScript falsy projection.
#[test]
fn decodes_nullable_row_without_erasing_raw_nulls() {
    let mut row = complete_row();
    row.departure_delta = None;
    row.drive_up_capacity = None;
    row.capacity_report_updated_at = None;
    row.capacity_reporting_started_at = None;
    row.has_drive_up = None;
    row.has_reservations = None;
    row.is_cancelled = None;
    row.reservable_capacity = None;
    row.total_capacity = None;
    row.vessel_id = None;
    row.vessel_name = None;
    let decoded = decode_forecast_postgres_crossing(row).unwrap();
    assert_eq!(decoded.crossing.departure_delta, None);
    assert_eq!(decoded.crossing.drive_up_capacity, 0.0);
    assert_eq!(decoded.crossing.reservable_capacity, 0.0);
    assert_eq!(decoded.crossing.total_capacity, 0.0);
    assert_eq!(decoded.crossing.capacity_report_updated_at, Some(None));
    assert!(!decoded.crossing.has_drive_up);
    assert!(!decoded.crossing.has_reservations);
    assert!(!decoded.crossing.is_cancelled);
    assert_eq!(decoded.crossing.vessel_id, Some(None));
    assert_eq!(decoded.crossing.vessel_name, Some(None));
    assert_eq!(decoded.capacity_reporting_started_at, None);
    assert_eq!(decoded.observation.capacities.drive_up_capacity, None);
    assert_eq!(decoded.observation.capacities.reservable_capacity, None);
    assert_eq!(decoded.observation.capacities.total_capacity, None);
}

/// reject every required route or time null despite query-level guarantees.
#[test]
fn rejects_required_nulls() {
    let cases = [
        (
            ForecastPostgresCrossingField::ArrivalId,
            ForecastPostgresCrossingRow {
                arrival_id: None,
                ..complete_row()
            },
        ),
        (
            ForecastPostgresCrossingField::DepartureId,
            ForecastPostgresCrossingRow {
                departure_id: None,
                ..complete_row()
            },
        ),
        (
            ForecastPostgresCrossingField::DepartureTime,
            ForecastPostgresCrossingRow {
                departure_time: None,
                ..complete_row()
            },
        ),
    ];
    // prove each query invariant fails closed at the typed boundary
    for (field, row) in cases {
        assert_eq!(
            decode_forecast_postgres_crossing(row),
            Err(ForecastPostgresCrossingError::RequiredNull { field })
        );
    }
}

/// retain duplicate occurrences and exact database order.
#[test]
fn batch_preserves_occurrence_order_and_duplicates() {
    let first = complete_row();
    let mut second = complete_row();
    second.id = 8;
    second.departure_time = Some(1_800_000_111);
    let decoded = decode_forecast_postgres_crossings([first.clone(), second, first]).unwrap();
    // read ids without changing occurrence order
    let audit_ids = decoded
        .iter()
        .map(|occurrence| occurrence.observation.audit_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        audit_ids,
        vec![
            ForecastHistoricalAuditId::Number(17.0),
            ForecastHistoricalAuditId::Number(8.0),
            ForecastHistoricalAuditId::Number(17.0),
        ]
    );
    assert_eq!(decoded[0].crossing.departure_time, 1_900_000_123.0);
    assert_eq!(decoded[1].crossing.departure_time, 1_800_000_111.0);
    assert_eq!(decoded[2].crossing.departure_time, 1_900_000_123.0);
}

/// report the exact stable position of one malformed row.
#[test]
fn batch_reports_required_null_position() {
    let malformed = ForecastPostgresCrossingRow {
        departure_time: None,
        ..complete_row()
    };
    assert_eq!(
        decode_forecast_postgres_crossings([complete_row(), malformed, complete_row()]),
        Err(ForecastPostgresCrossingBatchError {
            occurrence_index: 1,
            source: ForecastPostgresCrossingError::RequiredNull {
                field: ForecastPostgresCrossingField::DepartureTime,
            },
        })
    );
}

/// emit the source-fixture protocol only for the isolated checker.
#[test]
fn closed_source_protocol() {
    let decoded = decode_forecast_postgres_crossing(complete_row()).unwrap();
    let mut nullable = complete_row();
    nullable.drive_up_capacity = None;
    nullable.reservable_capacity = None;
    nullable.total_capacity = None;
    nullable.has_drive_up = None;
    nullable.has_reservations = None;
    nullable.is_cancelled = None;
    nullable.capacity_report_updated_at = None;
    nullable.capacity_reporting_started_at = None;
    nullable.vessel_id = None;
    nullable.vessel_name = None;
    let nullable = decode_forecast_postgres_crossing(nullable).unwrap();
    let protocol = format!(
        "complete=arrival={};departure={};time={};audit={:?};drive={};reserve={};total={};flags={}/{}/{};report={:?};started={:?};vessel={:?}/{:?}\nnullable=drive={};reserve={};total={};raw={:?}/{:?}/{:?};flags={}/{}/{};report={:?};started={:?};vessel={:?}/{:?}",
        decoded.crossing.arrival_id,
        decoded.crossing.departure_id,
        decoded.crossing.departure_time,
        decoded.observation.audit_id,
        decoded.crossing.drive_up_capacity,
        decoded.crossing.reservable_capacity,
        decoded.crossing.total_capacity,
        decoded.crossing.has_drive_up,
        decoded.crossing.has_reservations,
        decoded.crossing.is_cancelled,
        decoded.crossing.capacity_report_updated_at,
        decoded.capacity_reporting_started_at,
        decoded.crossing.vessel_id,
        decoded.crossing.vessel_name,
        nullable.crossing.drive_up_capacity,
        nullable.crossing.reservable_capacity,
        nullable.crossing.total_capacity,
        nullable.observation.capacities.drive_up_capacity,
        nullable.observation.capacities.reservable_capacity,
        nullable.observation.capacities.total_capacity,
        nullable.crossing.has_drive_up,
        nullable.crossing.has_reservations,
        nullable.crossing.is_cancelled,
        nullable.crossing.capacity_report_updated_at,
        nullable.capacity_reporting_started_at,
        nullable.crossing.vessel_id,
        nullable.crossing.vessel_name,
    );
    // keep ordinary test output quiet outside checker protocol capture
    if std::env::var_os("FORECAST_POSTGRES_CROSSING_EMIT_ORACLE").is_some() {
        println!("forecast postgres crossing oracle begin");
        println!("{protocol}");
        println!("forecast postgres crossing oracle end");
    }
}
