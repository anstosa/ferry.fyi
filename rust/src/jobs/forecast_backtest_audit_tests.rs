use super::*;
use crate::jobs::forecast_demand_shock_history::DemandShockCrossing;

/// construct one canonical typed history row without external effects
fn crossing(id: ForecastHistoricalAuditId, reservable_capacity: Option<f64>) -> BacktestCrossing {
    BacktestCrossing {
        demand_shock: DemandShockCrossing {
            arrival_id: DemandShockRouteId::Text("14".into()),
            departure_id: DemandShockRouteId::Int4(5),
            departure_delta: None,
            departure_time: 90.0,
            drive_up_capacity: 20.0,
            is_cancelled: false,
            reservable_capacity,
            total_capacity: 120.0,
        },
        has_reservations: false,
        id,
    }
}

/// preserve source row order, exact interpolations and null Array.join fields
#[test]
fn comparable_history_fingerprint_preserves_row_values_and_order() {
    let first = crossing(ForecastHistoricalAuditId::Number(1.0), Some(0.0));
    let second = crossing(ForecastHistoricalAuditId::Null, None);
    let rows = [&first, &second];
    let expected = b"1:5:14:90:120:20:0|:5:14:90:120:20:";
    assert_eq!(comparable_history_bytes(rows).unwrap(), expected);
    assert_eq!(
        comparable_history_bytes([&second, &first]).unwrap(),
        b":5:14:90:120:20:|1:5:14:90:120:20:0"
    );
    assert_eq!(comparable_history_bytes([]).unwrap(), b"");
    assert_eq!(
        get_comparable_history_digest(rows, |bytes| {
            assert_eq!(bytes, expected);
            Ok::<_, ()>([0x3a; 32])
        })
        .unwrap(),
        "3a".repeat(32)
    );
    assert_eq!(
        get_comparable_history_digest(rows, |_| Err::<[u8; 32], _>("unavailable")),
        Err(ForecastBacktestDigestError::Digest("unavailable"))
    );
}

/// construct source fixture matching the canonical backtest estimator audit test
fn audit_sample() -> AuditSample<'static> {
    AuditSample {
        arrival_id: ForecastWorkerRouteIdRef::Text("14"),
        departure_id: ForecastWorkerRouteIdRef::Text("5"),
        departure_time: 90.0,
        drive_up_capacity: Some(20.0),
        id: ForecastHistoricalAuditIdRef::Number(1.0),
        normalized_drive_up_capacity: 20.0,
        normalized_reservable_capacity: 0.0,
        reservable_capacity: Some(0.0),
        total_capacity: Some(120.0),
        weight: 0.75,
    }
}

/// preserve the complete callback order and append target identity at the same position
#[test]
fn estimator_audit_canonical_json_matches_source() {
    let header = AuditHeader {
        arrival_id: ForecastWorkerRouteIdRef::Text("14"),
        as_of: 100.0,
        departure_id: ForecastWorkerRouteIdRef::Text("5"),
        target_capacity: 120.0,
        target_departure_time: 130.0,
        source_target_departure_time: 130.0,
        target_id: ForecastHistoricalAuditIdRef::Number(999.0),
    };
    assert_eq!(audit_bytes(header, [audit_sample()].into_iter()).unwrap(), br#"{"arrivalId":"14","asOf":100,"departureId":"5","samples":[{"arrivalId":"14","departureId":"5","departureTime":90,"driveUpCapacity":20,"id":1,"normalizedDriveUpCapacity":20,"normalizedReservableCapacity":0,"reservableCapacity":0,"totalCapacity":120,"weight":0.75}],"targetCapacity":120,"targetDepartureTime":130,"targetId":999}"#);
}

/// preserve raw nulls, numeric identities, escaped strings and fallback target identity
#[test]
fn estimator_audit_preserves_raw_shapes_and_nullish_target_fallback() {
    let header = AuditHeader {
        arrival_id: ForecastWorkerRouteIdRef::Text("14"),
        as_of: 100.0,
        departure_id: ForecastWorkerRouteIdRef::Text("5"),
        target_capacity: 120.0,
        target_departure_time: 130.0,
        source_target_departure_time: 130.0,
        target_id: ForecastHistoricalAuditIdRef::Null,
    };
    let sample = AuditSample {
        arrival_id: ForecastWorkerRouteIdRef::Int4(14),
        departure_id: ForecastWorkerRouteIdRef::Text("5"),
        drive_up_capacity: None,
        id: ForecastHistoricalAuditIdRef::Text("row\"\\\n"),
        normalized_reservable_capacity: f64::NAN,
        reservable_capacity: None,
        total_capacity: Some(f64::NAN),
        weight: -0.0,
        ..audit_sample()
    };
    assert_eq!(audit_bytes(header, [sample].into_iter()).unwrap(), br#"{"arrivalId":"14","asOf":100,"departureId":"5","samples":[{"arrivalId":14,"departureId":"5","departureTime":90,"driveUpCapacity":null,"id":"row\"\\\n","normalizedDriveUpCapacity":20,"normalizedReservableCapacity":null,"reservableCapacity":null,"totalCapacity":null,"weight":0}],"targetCapacity":120,"targetDepartureTime":130,"targetId":"5-14-130"}"#);
}

/// prove the digest owner receives bytes from the actual prepared estimator sample
#[test]
fn actual_prepared_estimator_audit_is_passed_to_digest_owner() {
    use crate::{
        contract::Crossing,
        jobs::{
            forecast_historical_sample_preparation::{
                ForecastHistoricalAuditContext, ForecastHistoricalComparableObservation,
                ForecastHistoricalComparableOccurrence, ForecastHistoricalRawCapacities,
                ForecastHistoricalWeightOccurrence, ForecastHistoricalWeightProjection,
                ForecastHistoricalWeightScope, prepare_historical_samples,
            },
            forecast_historical_sample_weight::{
                ForecastHistoricalSampleWeightCrossing, ForecastHistoricalSampleWeightTarget,
                ForecastWeightDemandProfile, ForecastWeightHolidayFlags, ForecastWeightLocalTime,
            },
            forecast_worker_input::ForecastWorkerRawRouteId,
        },
    };

    struct Projection;
    impl ForecastHistoricalWeightProjection for Projection {
        type Error = ();
        /// provide one inert fixed weight observation for the exact crossing
        fn project_weight_crossing(
            &mut self,
            _target_departure_time: f64,
            _occurrence: ForecastHistoricalWeightOccurrence<'_>,
        ) -> Result<ForecastHistoricalSampleWeightCrossing, ()> {
            Ok(ForecastHistoricalSampleWeightCrossing {
                demand: ForecastWeightDemandProfile {
                    sports_event_pressure: 0.0,
                    total_pressure: 0.0,
                },
                holiday: ForecastWeightHolidayFlags {
                    is_date: false,
                    is_window: false,
                },
                local: ForecastWeightLocalTime {
                    hour: 8.0,
                    minute: 0.0,
                    month: 7.0,
                    ordinal: 185.0,
                    utc_offset_minutes: -420.0,
                },
                target_minus_crossing_weeks: 2.0,
            })
        }
    }
    let crossing = Crossing {
        arrival_id: "14".into(),
        departure_id: "5".into(),
        departure_delta: None,
        departure_time: 90.0,
        drive_up_capacity: 20.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: 0.0,
        total_capacity: 120.0,
        vessel_id: None,
        vessel_name: None,
    };
    let occurrence = ForecastHistoricalComparableOccurrence::new(
        &crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Text("14".into()),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
            audit_id: ForecastHistoricalAuditId::Number(1.0),
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: Some(20.0),
                reservable_capacity: Some(0.0),
                total_capacity: Some(120.0),
            },
        },
    )
    .unwrap();
    let weight_target = ForecastHistoricalSampleWeightTarget {
        demand: ForecastWeightDemandProfile {
            sports_event_pressure: 0.0,
            total_pressure: 0.0,
        },
        holiday: ForecastWeightHolidayFlags {
            is_date: false,
            is_window: false,
        },
        local: ForecastWeightLocalTime {
            hour: 8.0,
            minute: 0.0,
            month: 7.0,
            ordinal: 185.0,
            utc_offset_minutes: -420.0,
        },
        terminal: None,
    };
    let prepared = prepare_historical_samples(
        vec![occurrence],
        130.0,
        120.0,
        ForecastHistoricalWeightScope::Uncached(weight_target),
        &mut Projection,
        Some(ForecastHistoricalAuditContext {
            arrival_id: "14",
            as_of: 100.0,
            departure_id: "5",
            target_departure_time: 130.0,
        }),
    )
    .unwrap()
    .unwrap();
    let audit = prepared.audit().unwrap();
    let sample = audit.samples().next().unwrap();
    let weight = js_number_text::number_to_string(sample.weight()).unwrap();
    let mut target = self::crossing(ForecastHistoricalAuditId::Number(999.0), Some(0.0));
    target.demand_shock.departure_time = 130.0;
    let expected = format!(
        "{{\"arrivalId\":\"14\",\"asOf\":100,\"departureId\":5,\"samples\":[{{\"arrivalId\":\"14\",\"departureId\":5,\"departureTime\":90,\"driveUpCapacity\":20,\"id\":1,\"normalizedDriveUpCapacity\":20,\"normalizedReservableCapacity\":0,\"reservableCapacity\":0,\"totalCapacity\":120,\"weight\":{}}}],\"targetCapacity\":120,\"targetDepartureTime\":130,\"targetId\":999}}",
        weight.as_str()
    );
    let digest = get_backtest_estimator_input_digest(&audit, &target, |bytes| {
        assert_eq!(bytes, expected.as_bytes());
        Ok::<_, ()>([0x42; 32])
    })
    .unwrap();
    assert_eq!(digest, "42".repeat(32));
    use crate::jobs::{
        forecast_backtest_comparison::BacktestInvocationDigests,
        forecast_backtest_invocation_streams::{
            BacktestInvocationAuditError, BacktestInvocationAuditSink, BacktestInvocationSha256,
            BacktestInvocationStreamCompletionError, BacktestInvocationStreams,
            BacktestSha256Stream,
        },
        forecast_historical_estimator_held::ForecastHistoricalAuditSink,
    };
    struct Hasher<'a>(&'a [u8]);
    impl BacktestInvocationSha256 for Hasher<'_> {
        type Error = ();
        /// prove the real prepared audit reaches the digest owner unchanged
        fn sha256(&mut self, bytes: &[u8]) -> Result<[u8; 32], ()> {
            assert_eq!(bytes, self.0);
            Ok([0x42; 32])
        }
    }
    struct Stream {
        expected: Vec<u8>,
        actual: Vec<u8>,
        result: [u8; 32],
        fail: bool,
    }
    impl BacktestSha256Stream for Stream {
        type Error = ();
        /// retain only inert fragments for exact stream verification
        fn update(&mut self, bytes: &[u8]) -> Result<(), ()> {
            if self.fail {
                return Err(());
            }
            self.actual.extend_from_slice(bytes);
            Ok(())
        }
        /// check the source order and separators before returning the fixture digest
        fn finish(self) -> Result<[u8; 32], ()> {
            assert_eq!(self.actual, self.expected);
            Ok(self.result)
        }
    }
    let stream = |expected: Vec<u8>, result: u8, fail| Stream {
        expected,
        actual: Vec::new(),
        result: [result; 32],
        fail,
    };
    let make_streams = |fail| {
        BacktestInvocationStreams::new(
            stream(format!("{digest}|{digest}|").into_bytes(), 1, false),
            stream(b"100|100|".to_vec(), 2, false),
            stream(b"120|120|".to_vec(), 3, fail),
        )
    };
    let mut hasher = Hasher(expected.as_bytes());
    let mut streams = make_streams(false);
    let mut sink = BacktestInvocationAuditSink::new(&target, &mut hasher, &mut streams);
    sink.emit_historical_audit(prepared.audit().unwrap())
        .unwrap();
    sink.emit_historical_audit(prepared.audit().unwrap())
        .unwrap();
    assert_eq!(
        streams.finish().unwrap(),
        BacktestInvocationDigests {
            comparable: [1; 32],
            as_of: [2; 32],
            capacity: [3; 32]
        }
    );
    let mut failed_streams = make_streams(true);
    let mut failed_sink =
        BacktestInvocationAuditSink::new(&target, &mut hasher, &mut failed_streams);
    assert_eq!(
        failed_sink.emit_historical_audit(prepared.audit().unwrap()),
        Err(BacktestInvocationAuditError::Stream(()))
    );
    assert_eq!(
        failed_sink.emit_historical_audit(prepared.audit().unwrap()),
        Err(BacktestInvocationAuditError::Poisoned)
    );
    assert_eq!(
        failed_streams.finish(),
        Err(BacktestInvocationStreamCompletionError::FailedAudit)
    );
    // an unrelated target must not reach the digest provider
    target.demand_shock.departure_id = DemandShockRouteId::Int4(7);
    assert_eq!(
        get_backtest_estimator_input_digest(&audit, &target, |_| -> Result<[u8; 32], ()> {
            panic!("unbound target reached digest owner")
        }),
        Err(ForecastBacktestDigestError::MismatchedTarget)
    );
}
