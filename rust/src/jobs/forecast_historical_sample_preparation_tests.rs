use super::*;
use crate::jobs::forecast_historical_sample_weight::{
    ForecastWeightDemandProfile, ForecastWeightHolidayFlags, ForecastWeightLocalTime,
};

const ORACLE_BEGIN: &str = "forecast historical preparation oracle begin";
const ORACLE_END: &str = "forecast historical preparation oracle end";

/// Construct one complete canonical crossing occurrence.
fn crossing(
    departure_time: f64,
    drive_up_capacity: f64,
    reservable_capacity: f64,
    total_capacity: f64,
) -> Crossing {
    Crossing {
        arrival_id: "14".to_owned(),
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time,
        drive_up_capacity,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: reservable_capacity > 0.0,
        is_cancelled: false,
        reservable_capacity,
        total_capacity,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Bind one int4-shaped route occurrence and exact audit ID.
fn int4_occurrence<'a>(
    crossing: &'a Crossing,
    audit_id: ForecastHistoricalAuditId,
) -> ForecastHistoricalComparableOccurrence<'a> {
    ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id,
            capacities: raw_capacities(crossing),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .unwrap()
}

/// Bind one text-shaped route occurrence without numeric coercion.
fn text_occurrence<'a>(
    crossing: &'a Crossing,
    audit_id: ForecastHistoricalAuditId,
) -> ForecastHistoricalComparableOccurrence<'a> {
    ForecastHistoricalComparableOccurrence::new(
        crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Text("14".to_owned()),
            audit_id,
            capacities: raw_capacities(crossing),
            departure_id: ForecastWorkerRawRouteId::Text("5".to_owned()),
        },
    )
    .unwrap()
}

/// Preserve every non-null source capacity for an ordinary occurrence.
const fn raw_capacities(crossing: &Crossing) -> ForecastHistoricalRawCapacities {
    ForecastHistoricalRawCapacities {
        drive_up_capacity: Some(crossing.drive_up_capacity),
        reservable_capacity: Some(crossing.reservable_capacity),
        total_capacity: Some(crossing.total_capacity),
    }
}

/// Construct one fixed per-slot target for accepted weight arithmetic.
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
            hour: 8.0,
            minute: 30.0,
            month: 7.0,
            ordinal: 185.0,
            utc_offset_minutes: -420.0,
        },
        terminal: None,
    }
}

/// Construct one fixed crossing-local held weight projection.
const fn weight_crossing() -> ForecastHistoricalSampleWeightCrossing {
    ForecastHistoricalSampleWeightCrossing {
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
    }
}

/// Construct one exact audit header.
const fn audit_context() -> ForecastHistoricalAuditContext<'static> {
    ForecastHistoricalAuditContext {
        arrival_id: "14",
        as_of: 1_782_154_800.0,
        departure_id: "5",
        target_departure_time: 1_782_158_400.0,
    }
}

/// Record only actual lazy weight-projection misses.
#[derive(Default)]
struct RecordingProjection {
    calls: Vec<(usize, u64)>,
}

impl ForecastHistoricalWeightProjection for RecordingProjection {
    type Error = &'static str;

    /// Record exact occurrence position and raw departure-time bits.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        assert_eq!(target_departure_time, audit_context().target_departure_time);
        assert_eq!(occurrence.arrival_id, ForecastWorkerRouteIdRef::Int4(14));
        assert_eq!(occurrence.departure_id, ForecastWorkerRouteIdRef::Int4(5));
        self.calls.push((
            occurrence.occurrence_index,
            occurrence.crossing.departure_time.to_bits(),
        ));
        Ok(weight_crossing())
    }
}

/// Panic if an empty preparation attempts any held weight work.
struct RejectProjection;

impl ForecastHistoricalWeightProjection for RejectProjection {
    type Error = &'static str;

    /// Reject every projection call.
    fn project_weight_crossing(
        &mut self,
        _target_departure_time: f64,
        _occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        panic!("empty preparation projected a weight")
    }
}

/// Validate route shapes before allowing one canonical occurrence into preparation.
#[test]
fn comparable_occurrence_binds_raw_shapes_and_rejects_mismatch() {
    let crossing = crossing(1.0, 50.0, 20.0, 100.0);
    let int4 = int4_occurrence(&crossing, ForecastHistoricalAuditId::Number(7.0));
    assert_eq!(int4.arrival_id(), ForecastWorkerRouteIdRef::Int4(14));
    assert_eq!(int4.departure_id(), ForecastWorkerRouteIdRef::Int4(5));
    assert_eq!(int4.audit_id(), ForecastHistoricalAuditIdRef::Number(7.0));

    let text = text_occurrence(
        &crossing,
        ForecastHistoricalAuditId::Text("row-7".to_owned()),
    );
    assert_eq!(text.arrival_id(), ForecastWorkerRouteIdRef::Text("14"));
    assert_eq!(text.departure_id(), ForecastWorkerRouteIdRef::Text("5"));
    assert_eq!(text.audit_id(), ForecastHistoricalAuditIdRef::Text("row-7"));

    let mismatch = ForecastHistoricalComparableOccurrence::new(
        &crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(99),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: raw_capacities(&crossing),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    );
    assert_eq!(
        mismatch.err(),
        Some(ForecastHistoricalComparableOccurrenceError::RouteId(
            ForecastHistoricalRouteIdMismatch {
                canonical: "14".to_owned(),
                field: ForecastHistoricalRouteIdField::ArrivalId,
                observed: ForecastWorkerRawRouteId::Int4(99),
            }
        ))
    );

    let capacity_mismatch = ForecastHistoricalComparableOccurrence::new(
        &crossing,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: None,
                reservable_capacity: Some(20.0),
                total_capacity: Some(100.0),
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    );
    assert_eq!(
        capacity_mismatch.err(),
        Some(ForecastHistoricalComparableOccurrenceError::Capacity(
            ForecastHistoricalCapacityMismatch {
                canonical: 50.0,
                field: ForecastHistoricalCapacityField::DriveUpCapacity,
                observed: None,
            }
        ))
    );
}

/// Preserve SameValueZero hits and one optional cache across baseline and candidate passes.
#[test]
fn per_slot_cache_reuses_zero_key_across_two_preparations() {
    let positive_zero = crossing(0.0, 50.0, 20.0, 100.0);
    let negative_zero = crossing(-0.0, 60.0, 10.0, 100.0);
    let mut cache = ForecastHistoricalSampleWeightCache::new(weight_target());
    let mut projection = RecordingProjection::default();
    let baseline = prepare_historical_samples(
        vec![
            int4_occurrence(&positive_zero, ForecastHistoricalAuditId::Number(1.0)),
            int4_occurrence(&negative_zero, ForecastHistoricalAuditId::Null),
        ],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut projection,
        Some(audit_context()),
    )
    .unwrap()
    .unwrap();
    let candidate = prepare_historical_samples(
        vec![
            int4_occurrence(&positive_zero, ForecastHistoricalAuditId::Number(1.0)),
            int4_occurrence(&negative_zero, ForecastHistoricalAuditId::Null),
        ],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut projection,
        None,
    )
    .unwrap()
    .unwrap();

    assert_eq!(projection.calls, vec![(0, 0.0_f64.to_bits())]);
    assert_eq!(cache.len(), 1);
    assert_eq!(baseline.len(), 2);
    assert_eq!(candidate.len(), 2);
    assert!(baseline.audit().is_some());
    assert!(candidate.audit().is_none());
    let baseline_weights = baseline
        .occurrences()
        .map(|occurrence| occurrence.normalized().weight.to_bits())
        .collect::<Vec<_>>();
    let candidate_weights = candidate
        .occurrences()
        .map(|occurrence| occurrence.normalized().weight.to_bits())
        .collect::<Vec<_>>();
    assert_eq!(baseline_weights, candidate_weights);
}

/// Preserve canonical NaN cache identity while retaining stable occurrences.
#[test]
fn per_slot_cache_reuses_distinct_nan_payloads() {
    let first = crossing(f64::NAN, 50.0, 20.0, 100.0);
    let second = crossing(f64::from_bits(0x7ff8_0000_0000_1234), 40.0, 30.0, 100.0);
    let mut cache = ForecastHistoricalSampleWeightCache::new(weight_target());
    let mut projection = RecordingProjection::default();
    let prepared = prepare_historical_samples(
        vec![
            int4_occurrence(&first, ForecastHistoricalAuditId::Null),
            int4_occurrence(&second, ForecastHistoricalAuditId::Null),
        ],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut projection,
        None,
    )
    .unwrap()
    .unwrap();

    assert_eq!(prepared.len(), 2);
    assert_eq!(projection.calls.len(), 1);
    assert_eq!(cache.len(), 1);
}

/// Compute every uncached duplicate while preserving original occurrence order.
#[test]
fn uncached_scope_projects_each_stable_occurrence() {
    let first = crossing(10.0, 50.0, 20.0, 100.0);
    let second = crossing(10.0, 40.0, 30.0, 100.0);
    let mut projection = RecordingProjection::default();
    let prepared = prepare_historical_samples(
        vec![
            int4_occurrence(&first, ForecastHistoricalAuditId::Null),
            int4_occurrence(&second, ForecastHistoricalAuditId::Null),
        ],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        None,
    )
    .unwrap()
    .unwrap();

    assert_eq!(
        projection.calls,
        vec![(0, 10.0_f64.to_bits()), (1, 10.0_f64.to_bits())]
    );
    let sources = prepared
        .occurrences()
        .map(|occurrence| occurrence.shared().drive_up_capacity)
        .collect::<Vec<_>>();
    assert_eq!(sources, vec![50.0, 40.0]);
}

/// Return no samples and perform no weight or audit preparation for empty input.
#[test]
fn empty_comparable_input_stops_before_all_preparation() {
    let mut cache = ForecastHistoricalSampleWeightCache::new(weight_target());
    let result = prepare_historical_samples(
        Vec::new(),
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut RejectProjection,
        Some(audit_context()),
    );

    assert!(matches!(result, Ok(None)));
    assert!(cache.is_empty());
}

/// Fail one cache miss, then prove retry insertion and the following duplicate hit.
#[test]
fn failed_weight_projection_does_not_poison_the_cache() {
    struct FailOnce {
        calls: usize,
    }

    impl ForecastHistoricalWeightProjection for FailOnce {
        type Error = &'static str;

        /// Fail the first projection and return the held crossing on retry.
        fn project_weight_crossing(
            &mut self,
            target_departure_time: f64,
            _: ForecastHistoricalWeightOccurrence<'_>,
        ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
            assert_eq!(target_departure_time, audit_context().target_departure_time);
            self.calls += 1;
            // the first miss must remain retryable
            if self.calls == 1 {
                return Err("calendar evidence unavailable");
            }
            Ok(weight_crossing())
        }
    }

    let source = crossing(123.0, 50.0, 20.0, 100.0);
    let mut cache = ForecastHistoricalSampleWeightCache::new(weight_target());
    let mut projection = FailOnce { calls: 0 };
    let first = prepare_historical_samples(
        vec![int4_occurrence(&source, ForecastHistoricalAuditId::Null)],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut projection,
        None,
    );
    assert!(matches!(
        first,
        Err(ForecastHistoricalSamplePreparationError::WeightProjection {
            occurrence_index: 0,
            source: "calendar evidence unavailable",
        })
    ));
    assert!(cache.is_empty());

    let retried = prepare_historical_samples(
        vec![
            int4_occurrence(&source, ForecastHistoricalAuditId::Null),
            int4_occurrence(&source, ForecastHistoricalAuditId::Null),
        ],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut projection,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(retried.len(), 2);
    assert_eq!(projection.calls, 2);
    assert_eq!(cache.len(), 1);
}

/// Project normalized and original audit fields from the same owned occurrence.
#[test]
fn audit_view_preserves_original_and_normalized_fields() {
    let source = crossing(123.0, 50.0, 20.0, 100.0);
    let mut projection = RecordingProjection::default();
    let prepared = prepare_historical_samples(
        vec![int4_occurrence(
            &source,
            ForecastHistoricalAuditId::Number(7.0),
        )],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        Some(audit_context()),
    )
    .unwrap()
    .unwrap();
    let audit = prepared.audit().unwrap();
    let sample = audit.samples().next().unwrap();

    assert_eq!(audit.arrival_id(), "14");
    assert_eq!(audit.departure_id(), "5");
    assert_eq!(audit.as_of(), 1_782_154_800.0);
    assert_eq!(audit.target_capacity(), 120.0);
    assert_eq!(audit.target_departure_time(), 1_782_158_400.0);
    assert_eq!(sample.arrival_id(), ForecastWorkerRouteIdRef::Int4(14));
    assert_eq!(sample.departure_id(), ForecastWorkerRouteIdRef::Int4(5));
    assert_eq!(sample.id(), ForecastHistoricalAuditIdRef::Number(7.0));
    assert_eq!(sample.departure_time(), 123.0);
    assert_eq!(sample.drive_up_capacity(), Some(50.0));
    assert_eq!(sample.reservable_capacity(), Some(20.0));
    assert_eq!(sample.total_capacity(), Some(100.0));
    assert_eq!(sample.normalized_drive_up_capacity(), 64.0);
    assert_eq!(sample.normalized_reservable_capacity(), 26.0);
    assert_eq!(sample.weight().to_bits(), 1.2375_f64.to_bits());
    assert!(std::ptr::eq(
        prepared
            .occurrences()
            .next()
            .unwrap()
            .shared()
            .schedule_source()
            .unwrap(),
        &source
    ));
}

/// Preserve nullable raw capacities while normalizing null and numeric zero equally.
#[test]
fn nullable_raw_capacities_remain_distinct_in_audit() {
    let null_source = crossing(1.0, 0.0, 0.0, 0.0);
    let zero_source = crossing(2.0, 0.0, 0.0, 0.0);
    let null_occurrence = ForecastHistoricalComparableOccurrence::new(
        &null_source,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: None,
                reservable_capacity: None,
                total_capacity: None,
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .unwrap();
    let zero_occurrence = int4_occurrence(&zero_source, ForecastHistoricalAuditId::Null);
    let mut projection = RecordingProjection::default();
    let prepared = prepare_historical_samples(
        vec![null_occurrence, zero_occurrence],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        Some(audit_context()),
    )
    .unwrap()
    .unwrap();
    let audit = prepared.audit().unwrap();
    let mut samples = audit.samples();
    let null = samples.next().unwrap();
    let zero = samples.next().unwrap();

    assert_eq!(null.drive_up_capacity(), None);
    assert_eq!(null.reservable_capacity(), None);
    assert_eq!(null.total_capacity(), None);
    assert_eq!(zero.drive_up_capacity(), Some(0.0));
    assert_eq!(zero.reservable_capacity(), Some(0.0));
    assert_eq!(zero.total_capacity(), Some(0.0));
    assert_eq!(null.normalized_drive_up_capacity(), 120.0);
    assert_eq!(zero.normalized_drive_up_capacity(), 120.0);
    assert_eq!(null.normalized_reservable_capacity(), 0.0);
    assert_eq!(zero.normalized_reservable_capacity(), 0.0);
}

/// Encode one numeric value while normalizing NaN payloads.
fn number_token(value: f64) -> String {
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("x{:016x}", value.to_bits())
    }
}

/// Encode one nullable original capacity without conflating zero and null.
fn optional_number_token(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), number_token)
}

/// Emit exact normalization, audit and cache vectors for the isolated checker.
#[test]
fn closed_oracle_vectors() {
    let source = crossing(123.0, 50.0, 20.0, 100.0);
    let mut projection = RecordingProjection::default();
    let prepared = prepare_historical_samples(
        vec![int4_occurrence(
            &source,
            ForecastHistoricalAuditId::Number(7.0),
        )],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut projection,
        Some(audit_context()),
    )
    .unwrap()
    .unwrap();
    let audit = prepared.audit().unwrap();
    let sample = audit.samples().next().unwrap();
    let null_source = crossing(1.0, 0.0, 0.0, 0.0);
    let null_occurrence = ForecastHistoricalComparableOccurrence::new(
        &null_source,
        ForecastHistoricalComparableObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            audit_id: ForecastHistoricalAuditId::Null,
            capacities: ForecastHistoricalRawCapacities {
                drive_up_capacity: None,
                reservable_capacity: None,
                total_capacity: None,
            },
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        },
    )
    .unwrap();
    let mut null_projection = RecordingProjection::default();
    let null_prepared = prepare_historical_samples(
        vec![null_occurrence],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Uncached(weight_target()),
        &mut null_projection,
        Some(audit_context()),
    )
    .unwrap()
    .unwrap();
    let null_audit = null_prepared.audit().unwrap();
    let null = null_audit.samples().next().unwrap();
    let zero_a = crossing(0.0, 50.0, 20.0, 100.0);
    let zero_b = crossing(-0.0, 60.0, 10.0, 100.0);
    let mut cache = ForecastHistoricalSampleWeightCache::new(weight_target());
    let mut cache_projection = RecordingProjection::default();
    let cached = prepare_historical_samples(
        vec![
            int4_occurrence(&zero_a, ForecastHistoricalAuditId::Null),
            int4_occurrence(&zero_b, ForecastHistoricalAuditId::Null),
        ],
        audit_context().target_departure_time,
        120.0,
        ForecastHistoricalWeightScope::Cached(&mut cache),
        &mut cache_projection,
        None,
    )
    .unwrap()
    .unwrap();
    let lines = [
        format!(
            "normalized=drive={};reserve={};weight={}",
            number_token(sample.normalized_drive_up_capacity()),
            number_token(sample.normalized_reservable_capacity()),
            number_token(sample.weight()),
        ),
        format!(
            "audit=arrival={:?};departure={:?};id={:?};raw-drive={};raw-reserve={};total={}",
            sample.arrival_id(),
            sample.departure_id(),
            sample.id(),
            optional_number_token(sample.drive_up_capacity()),
            optional_number_token(sample.reservable_capacity()),
            optional_number_token(sample.total_capacity()),
        ),
        format!(
            "nullable=raw-drive={};raw-reserve={};total={};normalized-drive={};normalized-reserve={}",
            optional_number_token(null.drive_up_capacity()),
            optional_number_token(null.reservable_capacity()),
            optional_number_token(null.total_capacity()),
            number_token(null.normalized_drive_up_capacity()),
            number_token(null.normalized_reservable_capacity()),
        ),
        format!(
            "cache=entries={};projections={};samples={}",
            cache.len(),
            cache_projection.calls.len(),
            cached.len(),
        ),
    ];

    assert_eq!(lines.len(), 4);
    // checker-only output keeps ordinary tests quiet
    if std::env::var_os("FORECAST_HISTORICAL_PREPARATION_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}");
        // preserve exact protocol order across normalize, audit and cache branches
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
