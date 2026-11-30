use super::*;
use crate::{
    contract::{Crossing, ForecastRouteClass},
    jobs::{
        forecast_backtest_invocation_streams::BacktestSha256Stream,
        forecast_demand_shock_history::{DemandShockCrossing, DemandShockRouteId},
        forecast_historical_numeric_pipeline::ForecastHistoricalNumericEstimate,
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditContext, ForecastHistoricalAuditId,
            ForecastHistoricalComparableObservation, ForecastHistoricalComparableOccurrence,
            ForecastHistoricalRawCapacities, ForecastHistoricalWeightOccurrence,
            ForecastHistoricalWeightProjection, ForecastHistoricalWeightScope,
            prepare_historical_samples,
        },
        forecast_historical_sample_weight::{
            ForecastHistoricalSampleWeightCrossing, ForecastHistoricalSampleWeightTarget,
            ForecastWeightDemandProfile, ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        },
        forecast_peak_calibration::{ForecastCapacityPair, ForecastPeakCalibration},
        forecast_worker_input::ForecastWorkerRawRouteId,
    },
};
use std::{cell::RefCell, convert::Infallible, rc::Rc};

/// create one typed source row for an exact direction and timestamp
fn crossing(id: i32, departure: &str, arrival: &str, departure_time: f64) -> BacktestCrossing {
    BacktestCrossing {
        demand_shock: DemandShockCrossing {
            arrival_id: DemandShockRouteId::Text(arrival.to_owned()),
            departure_id: DemandShockRouteId::Text(departure.to_owned()),
            departure_delta: None,
            departure_time,
            drive_up_capacity: 20.0,
            is_cancelled: false,
            reservable_capacity: Some(0.0),
            total_capacity: 100.0,
        },
        has_reservations: false,
        id: ForecastHistoricalAuditId::Number(f64::from(id)),
    }
}

/// extract the numeric identity used by every inert fixture row
fn id(row: &BacktestCrossing) -> i32 {
    // fixtures never use nullable or textual identities
    match row.id {
        ForecastHistoricalAuditId::Number(value) => value as i32,
        _ => panic!("fixture IDs are numeric"),
    }
}

/// map one source route ID into its exact canonical text
fn route_text(route: &DemandShockRouteId) -> String {
    match route {
        DemandShockRouteId::Text(value) => value.clone(),
        DemandShockRouteId::Int4(value) => value.to_string(),
    }
}

/// map one source route ID into its retained raw shape
fn raw_route(route: &DemandShockRouteId) -> ForecastWorkerRawRouteId {
    match route {
        DemandShockRouteId::Text(value) => ForecastWorkerRawRouteId::Text(value.clone()),
        DemandShockRouteId::Int4(value) => ForecastWorkerRawRouteId::Int4(*value),
    }
}

/// provide one inert deterministic weight observation for audit construction
struct Projection;

impl ForecastHistoricalWeightProjection for Projection {
    type Error = Infallible;

    /// return one neutral crossing-local weight input
    fn project_weight_crossing(
        &mut self,
        _target_departure_time: f64,
        _occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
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
                hour: 12.0,
                minute: 0.0,
                month: 8.0,
                ordinal: 240.0,
                utc_offset_minutes: -420.0,
            },
            target_minus_crossing_weeks: 1.0,
        })
    }
}

/// build one inert target weight context for actual sample preparation
const fn weight_target() -> ForecastHistoricalSampleWeightTarget {
    ForecastHistoricalSampleWeightTarget {
        demand: ForecastWeightDemandProfile {
            sports_event_pressure: 0.0,
            total_pressure: 0.0,
        },
        holiday: ForecastWeightHolidayFlags {
            is_date: false,
            is_window: false,
        },
        local: ForecastWeightLocalTime {
            hour: 14.0,
            minute: 0.0,
            month: 8.0,
            ordinal: 243.0,
            utc_offset_minutes: -420.0,
        },
        terminal: None,
    }
}

/// emit one real prepared audit from the selected comparable rows
fn emit_actual_audit<S: ForecastHistoricalAuditSink>(
    request: &BacktestSweepEstimateRequest<'_, Vec<i32>>,
    audit: &mut S,
) -> Result<(), S::Error> {
    let shared = request
        .comparable_candidates
        .iter()
        .map(|row| Crossing {
            arrival_id: route_text(&row.demand_shock.arrival_id),
            departure_delta: row.demand_shock.departure_delta,
            departure_id: route_text(&row.demand_shock.departure_id),
            departure_time: row.demand_shock.departure_time,
            drive_up_capacity: row.demand_shock.drive_up_capacity,
            capacity_report_updated_at: None,
            has_drive_up: true,
            has_reservations: row.has_reservations,
            is_cancelled: row.demand_shock.is_cancelled,
            reservable_capacity: row.demand_shock.reservable_capacity.unwrap_or(0.0),
            total_capacity: row.demand_shock.total_capacity,
            vessel_id: None,
            vessel_name: None,
        })
        .collect::<Vec<_>>();
    let occurrences = shared
        .iter()
        .zip(request.comparable_candidates.iter())
        .map(|(shared, row)| {
            ForecastHistoricalComparableOccurrence::new(
                shared,
                ForecastHistoricalComparableObservation {
                    arrival_id: raw_route(&row.demand_shock.arrival_id),
                    audit_id: row.id.clone(),
                    capacities: ForecastHistoricalRawCapacities {
                        drive_up_capacity: Some(row.demand_shock.drive_up_capacity),
                        reservable_capacity: row.demand_shock.reservable_capacity,
                        total_capacity: Some(row.demand_shock.total_capacity),
                    },
                    departure_id: raw_route(&row.demand_shock.departure_id),
                },
            )
            .expect("fixture raw fields bind to the shared crossing")
        })
        .collect::<Vec<_>>();
    let prepared = prepare_historical_samples(
        occurrences,
        request.target.demand_shock.departure_time,
        request.target.demand_shock.total_capacity,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut Projection,
        Some(ForecastHistoricalAuditContext {
            arrival_id: &route_text(&request.target.demand_shock.arrival_id),
            as_of: request.as_of.epoch_seconds(),
            departure_id: &route_text(&request.target.demand_shock.departure_id),
            target_departure_time: request.target.demand_shock.departure_time,
        }),
    )
    .expect("infallible fixture preparation")
    .expect("fixture comparable rows are nonempty");
    audit.emit_historical_audit(prepared.audit().expect("audit context was supplied"))
}

/// retain one estimator invocation for source-order assertions
#[derive(Debug, PartialEq)]
struct Call {
    baseline_probability: Option<f64>,
    candidate: bool,
    comparable_ids: Vec<i32>,
    daypart: ForecastCalibrationDaypart,
    direction_ids: Vec<i32>,
    persisted_full_bias: Option<f64>,
    target_id: i32,
}

/// return deterministic estimates while exercising the actual audit callback
#[derive(Default)]
struct Estimator {
    calls: Vec<Call>,
    prepared: Vec<(String, Vec<i32>)>,
}

impl BacktestSweepEstimator for Estimator {
    type DirectionHistory = Vec<i32>;
    type Error = Infallible;

    /// retain stable full-direction order once per first-seen pair
    fn prepare_direction_history(
        &mut self,
        pair: &str,
        rows: &[&BacktestCrossing],
    ) -> Result<Self::DirectionHistory, Self::Error> {
        let ids = rows.iter().map(|row| id(row)).collect::<Vec<_>>();
        self.prepared.push((pair.to_owned(), ids.clone()));
        Ok(ids)
    }

    /// record exact sweep inputs and emit an actual normalized audit for accepted targets
    fn estimate<S: ForecastHistoricalAuditSink>(
        &mut self,
        request: BacktestSweepEstimateRequest<'_, Self::DirectionHistory>,
        audit: &mut S,
    ) -> Result<
        Option<ForecastHistoricalCandidateEstimate>,
        BacktestSweepEstimateError<Self::Error, S::Error>,
    > {
        let target_id = id(request.target);
        let candidate = request.demand_shock.is_some();
        self.calls.push(Call {
            baseline_probability: request
                .demand_shock
                .as_ref()
                .map(|demand| demand.baseline_full_probability),
            candidate,
            comparable_ids: request
                .comparable_candidates
                .iter()
                .map(|row| id(row))
                .collect(),
            daypart: request.daypart,
            direction_ids: request
                .demand_shock
                .as_ref()
                .map_or_else(Vec::new, |demand| demand.history.clone()),
            persisted_full_bias: request.persisted_full_bias,
            target_id,
        });
        // the middle target exercises baseline skip and paired skip alignment
        if target_id == 2 {
            return Ok(None);
        }
        emit_actual_audit(&request, audit).map_err(BacktestSweepEstimateError::Audit)?;
        Ok(Some(estimate()))
    }
}

/// create one deliberately incoherent estimate for candidate reconciliation proof
fn estimate() -> ForecastHistoricalCandidateEstimate {
    let full_risk = ForecastFullRisk::High;
    ForecastHistoricalCandidateEstimate {
        demand_shock_adjustment: None,
        factors: Vec::new(),
        numeric: ForecastHistoricalNumericEstimate {
            calibration: ForecastPeakCalibration {
                demand_pressure: 0.0,
                full_probability: 0.9,
                full_risk,
                route_class: ForecastRouteClass::Standard,
                should_use_peak_capacity: false,
                weighted_full_share: 0.0,
                weighted_fullish_share: 0.0,
                weighted_quantile: 0.5,
            },
            capacity: ForecastCapacityPair {
                drive_up_capacity: 60.0,
                reservable_capacity: Some(0.0),
            },
            full_probability: 0.9,
            full_risk,
            route_class: ForecastRouteClass::Standard,
            sample_size: 2,
            weight: 2.0,
        },
    }
}

/// collect stream bytes while returning a deterministic inert digest
#[derive(Clone)]
struct Stream(Rc<RefCell<Vec<u8>>>);

type CapturedStreams = [Rc<RefCell<Vec<u8>>>; 3];

impl BacktestSha256Stream for Stream {
    type Error = Infallible;

    /// retain the exact callback fragment order
    fn update(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(())
    }

    /// summarize retained bytes without a cryptographic test dependency
    fn finish(self) -> Result<[u8; 32], Self::Error> {
        let bytes = self.0.borrow();
        let mut digest = [0; 32];
        digest[0] = bytes.len() as u8;
        digest[1] = bytes.iter().fold(0, |sum, byte| sum.wrapping_add(*byte));
        Ok(digest)
    }
}

/// expose all three captured side streams beside their runtime owner
fn streams() -> (BacktestInvocationStreams<Stream>, CapturedStreams) {
    let captured = std::array::from_fn(|_| Rc::new(RefCell::new(Vec::new())));
    (
        BacktestInvocationStreams::new(
            Stream(captured[0].clone()),
            Stream(captured[1].clone()),
            Stream(captured[2].clone()),
        ),
        captured,
    )
}

/// hash exact invocation bytes through one deterministic inert owner
#[derive(Default)]
struct Hasher(Vec<Vec<u8>>);

impl BacktestInvocationSha256 for Hasher {
    type Error = Infallible;

    /// retain each complete invocation and return a content-derived digest
    fn sha256(&mut self, bytes: &[u8]) -> Result<[u8; 32], Self::Error> {
        self.0.push(bytes.to_vec());
        let mut digest = [0; 32];
        digest[0] = bytes.len() as u8;
        digest[1] = bytes.iter().fold(0, |sum, byte| sum.wrapping_add(*byte));
        Ok(digest)
    }
}

/// prove paired order, calibration, skip, report, coherence and audit-stream behavior together
#[test]
fn paired_sweep_preserves_source_order_and_actual_audit_streams() {
    let midday = 1_788_210_000.0;
    let history = vec![
        crossing(11, "5", "14", midday - 86_400.0),
        crossing(20, "7", "8", midday - 86_400.0),
        crossing(10, "5", "14", midday - 172_800.0),
    ];
    let targets = vec![
        crossing(1, "5", "14", midday),
        crossing(2, "7", "8", midday),
        crossing(3, "5", "14", midday + 86_400.0),
    ];
    let calibrations = [
        BacktestSweepCalibration {
            pair: "5-14",
            daypart: ForecastCalibrationDaypart::All,
            full_bias: 1.1,
        },
        BacktestSweepCalibration {
            pair: "5-14",
            daypart: ForecastCalibrationDaypart::Midday,
            full_bias: 1.2,
        },
        BacktestSweepCalibration {
            pair: "7-8",
            daypart: ForecastCalibrationDaypart::All,
            full_bias: 1.4,
        },
        BacktestSweepCalibration {
            pair: "5-14",
            daypart: ForecastCalibrationDaypart::Midday,
            full_bias: 1.3,
        },
    ];
    let (baseline_streams, baseline_bytes) = streams();
    let (candidate_streams, candidate_bytes) = streams();
    let mut estimator = Estimator::default();
    let mut hasher = Hasher::default();
    let result = run_backtest_sweep(
        BacktestSweepInput {
            calibrations: &calibrations,
            history: &history,
            options: BacktestSweepOptions {
                compare_demand_shock: true,
                comparison_slice: BacktestComparisonSlice {
                    pair: None,
                    from_iso_date: "2026-08-31",
                    to_inclusive_iso_date: "2026-09-01",
                },
                lead_minutes: 30.0,
                max_candidates: 5.0,
                year: 2026,
            },
            targets: &targets,
        },
        &mut estimator,
        &mut hasher,
        baseline_streams,
        candidate_streams,
    )
    .expect("paired inert sweep");
    let BacktestSweepResult::Paired(comparison) = result else {
        panic!("paired mode returns a comparison")
    };

    assert_eq!(
        estimator.prepared,
        [("5-14".into(), vec![10, 11]), ("7-8".into(), vec![20])]
    );
    assert_eq!(
        estimator
            .calls
            .iter()
            .map(|call| (call.target_id, call.candidate, call.persisted_full_bias))
            .collect::<Vec<_>>(),
        [
            (1, false, Some(1.3)),
            (1, true, Some(1.3)),
            (2, false, Some(1.4)),
            (3, false, Some(1.3)),
            (3, true, Some(1.3))
        ]
    );
    assert_eq!(estimator.calls[1].direction_ids, vec![10, 11]);
    assert_eq!(estimator.calls[1].baseline_probability, Some(0.9));
    assert_eq!(comparison.baseline.overall.count, 2.0);
    assert_eq!(comparison.baseline.overall.skipped, 1.0);
    assert_eq!(comparison.baseline.overall.mae, 40.0);
    assert_eq!(comparison.baseline.overall.high_full, 2.0);
    assert_eq!(comparison.candidate.overall.count, 2.0);
    assert_eq!(comparison.candidate.overall.skipped, 1.0);
    assert_eq!(comparison.candidate.overall.high_full, 0.0);
    assert_eq!(comparison.candidate.overall.coherence_violation_rate, 0.0);
    assert_eq!(
        comparison
            .baseline
            .routes
            .iter()
            .map(|report| report.pair.as_str())
            .collect::<Vec<_>>(),
        ["5-14", "7-8"]
    );
    assert!(comparison.invariants.as_of_match);
    assert!(comparison.invariants.base_comparable_digest_match);
    assert!(comparison.invariants.target_capacity_match);
    assert!(comparison.invariants.target_count_match);
    assert_eq!(hasher.0.len(), 4);
    assert_eq!(hasher.0[0], hasher.0[1]);
    assert_eq!(hasher.0[2], hasher.0[3]);
    assert_eq!(*baseline_bytes[0].borrow(), *candidate_bytes[0].borrow());
    assert_eq!(&*baseline_bytes[1].borrow(), b"1788208200|1788294600|");
    assert_eq!(*baseline_bytes[1].borrow(), *candidate_bytes[1].borrow());
    assert_eq!(&*baseline_bytes[2].borrow(), b"100|100|");
    assert_eq!(*baseline_bytes[2].borrow(), *candidate_bytes[2].borrow());
}

/// prove baseline-only mode does not prepare or invoke candidate work
#[test]
fn baseline_only_sweep_stops_before_direction_and_candidate_work() {
    let target_time = 1_788_210_000.0;
    let history = vec![crossing(10, "5", "14", target_time - 86_400.0)];
    let targets = vec![crossing(1, "5", "14", target_time)];
    let (baseline_streams, _) = streams();
    let (candidate_streams, _) = streams();
    let mut estimator = Estimator::default();
    let mut hasher = Hasher::default();
    let result = run_backtest_sweep(
        BacktestSweepInput {
            calibrations: &[],
            history: &history,
            options: BacktestSweepOptions {
                compare_demand_shock: false,
                comparison_slice: BacktestComparisonSlice {
                    pair: None,
                    from_iso_date: "2026-08-31",
                    to_inclusive_iso_date: "2026-08-31",
                },
                lead_minutes: 30.0,
                max_candidates: 5.0,
                year: 2026,
            },
            targets: &targets,
        },
        &mut estimator,
        &mut hasher,
        baseline_streams,
        candidate_streams,
    )
    .expect("baseline inert sweep");
    let BacktestSweepResult::Baseline(report) = result else {
        panic!("baseline mode returns one report set")
    };

    assert!(estimator.prepared.is_empty());
    assert_eq!(estimator.calls.len(), 1);
    assert!(!estimator.calls[0].candidate);
    assert_eq!(report.overall.count, 1.0);
}
