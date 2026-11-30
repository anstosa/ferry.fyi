use super::*;

use std::collections::BTreeMap;

use crate::jobs::{
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditId, ForecastHistoricalAuditIdRef, ForecastHistoricalRawCapacities,
    },
    forecast_schedule_read_prepare::{ForecastRouteReadKey, OptionalForecastReadDiagnostic},
    forecast_worker_input::ForecastWorkerRouteIdRef,
};

type Reads = ForecastScheduleReadsReady<(), (), Crossing, (), ()>;

/// Construct one canonical database crossing without discarding binary64 fields.
fn crossing(departure_time: f64) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: Some(-0.0),
        departure_id: "5".to_owned(),
        departure_time,
        drive_up_capacity: 60.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: true,
        is_cancelled: false,
        reservable_capacity: 0.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Bind a raw row to one canonical crossing while retaining nullable reserve.
fn observation(
    audit_id: ForecastHistoricalAuditId,
    arrival_id: ForecastWorkerRawRouteId,
    departure_id: ForecastWorkerRawRouteId,
    reservable_capacity: Option<f64>,
) -> ForecastHistoricalComparableObservation {
    ForecastHistoricalComparableObservation {
        arrival_id,
        audit_id,
        capacities: ForecastHistoricalRawCapacities {
            drive_up_capacity: Some(60.0),
            reservable_capacity,
            total_capacity: Some(100.0),
        },
        departure_id,
    }
}

/// Construct the exact ready-read container accepted by the route bridge.
fn reads(crossings: Vec<Crossing>, summary: HistoricalRecordSummary) -> Reads {
    ForecastScheduleReadsReady {
        terminal: None,
        route: ForecastRouteReadKey {
            departure_id: "5".to_owned(),
            arrival_id: "14".to_owned(),
        },
        start_time: 1_700_000_000.0,
        crossings,
        record_summary: summary,
        demand_events: Vec::new(),
        calibration_by_daypart: BTreeMap::new(),
        diagnostics: Vec::<OptionalForecastReadDiagnostic>::new(),
        calendar_binding: (),
    }
}

/// Preserve occurrence identity and raw shape despite value-equal duplicate rows.
#[test]
fn prepared_inputs_resolve_exact_duplicate_occurrences_in_candidate_order() {
    let rows = reads(
        vec![crossing(1_700_000_100.0), crossing(1_700_000_100.0)],
        HistoricalRecordSummary {
            history_years: 2.0,
            total_sailings: 400.0,
        },
    );
    let observations = [
        observation(
            ForecastHistoricalAuditId::Number(7.0),
            ForecastWorkerRawRouteId::Int4(14),
            ForecastWorkerRawRouteId::Int4(5),
            None,
        ),
        observation(
            ForecastHistoricalAuditId::Text("row-b".to_owned()),
            ForecastWorkerRawRouteId::Text("14".to_owned()),
            ForecastWorkerRawRouteId::Text("5".to_owned()),
            Some(0.0),
        ),
    ];
    let prepared = prepare_forecast_schedule_history_inputs(&rows, &observations)
        .expect("aligned canonical and raw history");
    assert_eq!(prepared.record_summary().history_years.value(), 2);
    assert_eq!(prepared.record_summary().total_sailings.value(), 400);
    let source = prepared.crossings();
    let comparable = prepared
        .comparables([&source[1], &source[0], &source[1]])
        .expect("every candidate came from this exact route read");
    assert!(std::ptr::eq(
        comparable[0].shared().schedule_source().unwrap(),
        &source[1]
    ));
    assert!(std::ptr::eq(
        comparable[1].shared().schedule_source().unwrap(),
        &source[0]
    ));
    assert!(std::ptr::eq(
        comparable[2].shared().schedule_source().unwrap(),
        &source[1]
    ));
    assert_eq!(
        comparable[0].audit_id(),
        ForecastHistoricalAuditIdRef::Text("row-b")
    );
    assert_eq!(
        comparable[1].audit_id(),
        ForecastHistoricalAuditIdRef::Number(7.0)
    );
    assert_eq!(
        comparable[0].arrival_id(),
        ForecastWorkerRouteIdRef::Text("14")
    );
    assert_eq!(
        comparable[1].arrival_id(),
        ForecastWorkerRouteIdRef::Int4(14)
    );
    assert_eq!(
        comparable[0].raw_capacities().reservable_capacity,
        Some(0.0)
    );
    assert_eq!(comparable[1].raw_capacities().reservable_capacity, None);
    let unknown = crossing(1_700_000_100.0);
    assert!(matches!(
        prepared.comparable(&unknown),
        Err(ForecastScheduleHistoryInputError::UnknownCrossing)
    ));
}

/// Project demand history only on request with raw route and nullable capacity shape.
#[test]
fn demand_projection_retains_raw_shape_and_source_order() {
    let mut first = crossing(1_700_000_100.0);
    first.departure_delta = None;
    let mut second = crossing(1_700_000_200.0);
    second.departure_delta = Some(90.0);
    second.is_cancelled = true;
    let rows = reads(
        vec![first, second],
        HistoricalRecordSummary {
            history_years: 0.0,
            total_sailings: 0.0,
        },
    );
    let observations = [
        observation(
            ForecastHistoricalAuditId::Null,
            ForecastWorkerRawRouteId::Int4(14),
            ForecastWorkerRawRouteId::Int4(5),
            None,
        ),
        observation(
            ForecastHistoricalAuditId::Null,
            ForecastWorkerRawRouteId::Text("14".to_owned()),
            ForecastWorkerRawRouteId::Text("5".to_owned()),
            Some(0.0),
        ),
    ];
    let prepared = prepare_forecast_schedule_history_inputs(&rows, &observations)
        .expect("valid route history");
    assert_eq!(prepared.record_summary().history_years.value(), 0);
    let demand = prepared.demand_shock_crossings();
    let demand_identity = demand.as_ptr();
    assert_eq!(demand.len(), 2);
    assert_eq!(demand[0].arrival_id, DemandShockRouteId::Int4(14));
    assert_eq!(demand[0].departure_id, DemandShockRouteId::Int4(5));
    assert_eq!(demand[0].reservable_capacity, None);
    assert_eq!(demand[0].departure_delta, None);
    assert_eq!(
        demand[1].arrival_id,
        DemandShockRouteId::Text("14".to_owned())
    );
    assert_eq!(
        demand[1].departure_id,
        DemandShockRouteId::Text("5".to_owned())
    );
    assert_eq!(demand[1].reservable_capacity, Some(0.0));
    assert_eq!(demand[1].departure_delta, Some(90.0));
    assert!(demand[1].is_cancelled);
    assert_eq!(prepared.demand_shock_crossings().as_ptr(), demand_identity);
}

/// Fail before exposing partial inputs when alignment or a raw pair is invalid.
#[test]
fn preparation_rejects_misalignment_and_the_first_invalid_occurrence() {
    let rows = reads(
        vec![crossing(1_700_000_100.0)],
        HistoricalRecordSummary {
            history_years: 1.0,
            total_sailings: 1.0,
        },
    );
    assert!(matches!(
        prepare_forecast_schedule_history_inputs(&rows, &[]),
        Err(ForecastScheduleHistoryInputError::LengthMismatch {
            crossings: 1,
            observations: 0
        })
    ));
    let invalid = [observation(
        ForecastHistoricalAuditId::Null,
        ForecastWorkerRawRouteId::Int4(99),
        ForecastWorkerRawRouteId::Int4(5),
        Some(0.0),
    )];
    assert!(matches!(
        prepare_forecast_schedule_history_inputs(&rows, &invalid),
        Err(ForecastScheduleHistoryInputError::Occurrence { index: 0, .. })
    ));
}

/// Reject every count that would require rounding, saturation, or nonfinite fallback.
#[test]
fn record_summary_requires_exact_nonnegative_safe_integers() {
    let rows = |summary| reads(Vec::new(), summary);
    let invalid_history = rows(HistoricalRecordSummary {
        history_years: 1.5,
        total_sailings: 0.0,
    });
    assert!(matches!(
        prepare_forecast_schedule_history_inputs(&invalid_history, &[]),
        Err(ForecastScheduleHistoryInputError::Count {
            field: ForecastScheduleHistoryCountField::HistoryYears,
            ..
        })
    ));
    let signed_zero = rows(HistoricalRecordSummary {
        history_years: -0.0,
        total_sailings: 0.0,
    });
    assert!(matches!(
        prepare_forecast_schedule_history_inputs(&signed_zero, &[]),
        Err(ForecastScheduleHistoryInputError::Count {
            field: ForecastScheduleHistoryCountField::HistoryYears,
            source_bits: 0x8000_0000_0000_0000,
        })
    ));
    let invalid_total = rows(HistoricalRecordSummary {
        history_years: 0.0,
        total_sailings: f64::INFINITY,
    });
    assert!(matches!(
        prepare_forecast_schedule_history_inputs(&invalid_total, &[]),
        Err(ForecastScheduleHistoryInputError::Count {
            field: ForecastScheduleHistoryCountField::TotalSailings,
            ..
        })
    ));
    let too_large = rows(HistoricalRecordSummary {
        history_years: 0.0,
        total_sailings: 9_007_199_254_740_992.0,
    });
    assert!(matches!(
        prepare_forecast_schedule_history_inputs(&too_large, &[]),
        Err(ForecastScheduleHistoryInputError::Count {
            field: ForecastScheduleHistoryCountField::TotalSailings,
            ..
        })
    ));
}
