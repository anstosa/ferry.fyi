// verify exact historical capacity statistics and explicit quantile domains

use crate::{
    contract::{Crossing, ForecastRouteClass},
    forecast_historical_capacity_statistics::{
        ForecastHistoricalCrossing, HistoricalCapacitySampleInput,
        NormalizedHistoricalCapacitySample, WeightedHistoricalValue, WeightedQuantileError,
        get_route_class, get_weighted_share, normalize_historical_sample, weighted_mean,
        weighted_quantile,
    },
};

/// build one generated crossing carrying only authoritative normalization fields
fn crossing(total_capacity: f64, has_reservations: bool) -> Crossing {
    Crossing {
        arrival_id: "arrival".to_owned(),
        departure_delta: None,
        departure_id: "departure".to_owned(),
        departure_time: 0.0,
        drive_up_capacity: 0.0,
        capacity_report_updated_at: None,
        has_drive_up: false,
        has_reservations,
        is_cancelled: false,
        reservable_capacity: 0.0,
        total_capacity,
        vessel_id: None,
        vessel_name: None,
    }
}

/// normalize one closed fixture without retaining its temporary crossing
fn normalize_case(
    drive_up_capacity: f64,
    reservable_capacity: Option<f64>,
    total_capacity: f64,
    has_reservations: bool,
    weight: f64,
    target_total_capacity: f64,
) -> NormalizedHistoricalCapacitySample {
    let crossing = crossing(total_capacity, has_reservations);
    let historical = ForecastHistoricalCrossing::from(&crossing);
    normalize_historical_sample(
        HistoricalCapacitySampleInput {
            crossing: &historical,
            drive_up_capacity,
            reservable_capacity,
            weight,
        },
        target_total_capacity,
    )
}

/// construct one weighted numeric occurrence
const fn weighted(value: f64, weight: f64) -> WeightedHistoricalValue {
    WeightedHistoricalValue { value, weight }
}

/// construct one normalized predicate fixture
const fn normalized(has_reservations: bool, weight: f64) -> NormalizedHistoricalCapacitySample {
    NormalizedHistoricalCapacitySample {
        drive_up_capacity: 0.0,
        has_reservations,
        reservable_capacity: 0.0,
        weight,
    }
}

/// encode exact binary64 results while normalizing NaN payloads
fn number_token(value: f64) -> String {
    // payload and sign bits are not part of the JavaScript NaN contract
    if value.is_nan() {
        return "nan".to_owned();
    }
    format!("x{:016x}", value.to_bits())
}

/// encode one normalized result in TypeScript field order
fn normalized_token(sample: NormalizedHistoricalCapacitySample) -> String {
    format!(
        "drive={};has={};reserve={};weight={}",
        number_token(sample.drive_up_capacity),
        u8::from(sample.has_reservations),
        number_token(sample.reservable_capacity),
        number_token(sample.weight),
    )
}

/// execute every supported differential fixture in declaration order
fn protocol_lines() -> Vec<String> {
    let normalize_cases = [
        (
            "normal",
            normalize_case(20.0, Some(30.0), 100.0, true, 2.0, 80.0),
        ),
        (
            "null-reserve",
            normalize_case(20.0, None, 100.0, false, -0.0, 80.0),
        ),
        (
            "zero-denominator",
            normalize_case(-0.0, None, 100.0, false, 1.0, 80.0),
        ),
        (
            "nan-drive",
            normalize_case(f64::NAN, Some(5.0), 100.0, false, 1.0, 80.0),
        ),
        (
            "half-round",
            normalize_case(5.0, Some(5.0), 100.0, false, 1.0, 95.0),
        ),
        (
            "negative-half",
            normalize_case(0.0, Some(1.0), 0.0, false, 1.0, -0.5),
        ),
    ];
    let mean_cases: [(&str, &[WeightedHistoricalValue]); 7] = [
        ("empty", &[]),
        ("normal", &[weighted(2.0, 1.0), weighted(4.0, 3.0)]),
        (
            "order-a",
            &[
                weighted(1e16, 1.0),
                weighted(1.0, 1.0),
                weighted(-1e16, 1.0),
            ],
        ),
        (
            "order-b",
            &[
                weighted(1e16, 1.0),
                weighted(-1e16, 1.0),
                weighted(1.0, 1.0),
            ],
        ),
        (
            "zero-denominator",
            &[weighted(2.0, 1.0), weighted(4.0, -1.0)],
        ),
        ("nan-denominator", &[weighted(2.0, f64::NAN)]),
        ("infinite-denominator", &[weighted(2.0, f64::INFINITY)]),
    ];
    let quantile_cases: [(&str, &[WeightedHistoricalValue], f64); 9] = [
        ("empty", &[], 0.5),
        (
            "median",
            &[weighted(3.0, 1.0), weighted(1.0, 1.0), weighted(2.0, 1.0)],
            0.5,
        ),
        ("inclusive", &[weighted(1.0, 1.0), weighted(2.0, 1.0)], 0.5),
        ("fallback", &[weighted(1.0, 1.0), weighted(2.0, 1.0)], 1.5),
        (
            "negative-zero-first",
            &[weighted(-0.0, 1.0), weighted(0.0, 1.0)],
            0.5,
        ),
        (
            "positive-zero-first",
            &[weighted(0.0, 1.0), weighted(-0.0, 1.0)],
            0.5,
        ),
        (
            "nan-weight",
            &[
                weighted(1.0, 1.0),
                weighted(2.0, f64::NAN),
                weighted(3.0, 1.0),
            ],
            0.5,
        ),
        (
            "nan-quantile",
            &[weighted(1.0, 1.0), weighted(2.0, 1.0)],
            f64::NAN,
        ),
        (
            "infinite-values",
            &[
                weighted(f64::INFINITY, 1.0),
                weighted(2.0, 1.0),
                weighted(f64::NEG_INFINITY, 1.0),
            ],
            0.5,
        ),
    ];
    let share_cases: [(&str, &[NormalizedHistoricalCapacitySample]); 4] = [
        ("empty", &[]),
        ("quarter", &[normalized(true, 1.0), normalized(false, 3.0)]),
        (
            "zero-denominator",
            &[normalized(true, 1.0), normalized(false, -1.0)],
        ),
        ("nan-denominator", &[normalized(true, f64::NAN)]),
    ];
    let route_cases: [(&str, &[NormalizedHistoricalCapacitySample], f64); 5] = [
        (
            "reservation-threshold",
            &[normalized(true, 1.0), normalized(false, 3.0)],
            0.0,
        ),
        (
            "scarce-threshold",
            &[normalized(true, 0.0), normalized(false, 1.0)],
            0.25,
        ),
        (
            "reservation-priority",
            &[normalized(true, 1.0), normalized(false, 3.0)],
            1.0,
        ),
        ("standard", &[normalized(false, 1.0)], 0.249999999999),
        ("nan-scarce", &[normalized(false, 1.0)], f64::NAN),
    ];
    let mut lines = Vec::new();
    // preserve normalization fixture order
    for (name, sample) in normalize_cases {
        lines.push(format!(
            "supported/normalize/{name}={}",
            normalized_token(sample)
        ));
    }
    // preserve mean fixture order
    for (name, values) in mean_cases {
        lines.push(format!(
            "supported/mean/{name}={}",
            number_token(weighted_mean(values))
        ));
    }
    // preserve finite and infinite sortable quantile fixture order
    for (name, values, quantile) in quantile_cases {
        lines.push(format!(
            "supported/quantile/{name}={}",
            number_token(weighted_quantile(values, quantile).unwrap())
        ));
    }
    // preserve weighted share fixture order
    for (name, samples) in share_cases {
        lines.push(format!(
            "supported/share/{name}={}",
            number_token(get_weighted_share(samples, |sample| sample.has_reservations))
        ));
    }
    // preserve route classification fixture order
    for (name, samples, scarce_share) in route_cases {
        lines.push(format!(
            "supported/route/{name}={}",
            get_route_class(samples, scarce_share).as_str()
        ));
    }
    lines
}

/// match every supported exact TypeScript oracle vector
#[test]
fn closed_oracle_vectors() {
    let lines = protocol_lines();
    assert_eq!(lines.len(), 31);
    // emit only when the differential checker requests the protocol
    if std::env::var_os("FORECAST_HISTORICAL_CAPACITY_EMIT_ORACLE").is_some() {
        println!("forecast historical capacity oracle begin");
        // retain one complete case per line
        for line in lines {
            println!("{line}");
        }
        println!("forecast historical capacity oracle end");
    }
}

/// normalization preserves occupancy, null, rounding and source fields
#[test]
fn normalization_preserves_capacity_projection() {
    assert_eq!(
        normalize_case(20.0, Some(30.0), 100.0, true, 2.0, 80.0),
        NormalizedHistoricalCapacitySample {
            drive_up_capacity: 12.0,
            has_reservations: true,
            reservable_capacity: 18.0,
            weight: 2.0,
        }
    );
    assert_eq!(
        normalize_case(5.0, Some(5.0), 100.0, false, 1.0, 95.0),
        NormalizedHistoricalCapacitySample {
            drive_up_capacity: 2.0,
            has_reservations: false,
            reservable_capacity: 3.0,
            weight: 1.0,
        }
    );
}

/// normalization retains NaN propagation and negative zero rounding
#[test]
fn normalization_preserves_exceptional_number_behavior() {
    let nan = normalize_case(f64::NAN, Some(5.0), 100.0, false, 1.0, 80.0);
    assert!(nan.drive_up_capacity.is_nan());
    assert!(nan.reservable_capacity.is_nan());
    let negative = normalize_case(0.0, Some(1.0), 0.0, false, 1.0, -0.5);
    assert_eq!(negative.drive_up_capacity, -0.5);
    assert_eq!(negative.reservable_capacity.to_bits(), (-0.0_f64).to_bits());
}

/// weighted mean retains addition order and falsy denominator behavior
#[test]
fn mean_preserves_source_order_and_denominator_short_circuit() {
    assert_eq!(
        weighted_mean(&[
            weighted(1e16, 1.0),
            weighted(1.0, 1.0),
            weighted(-1e16, 1.0),
        ]),
        0.0
    );
    assert_eq!(
        weighted_mean(&[
            weighted(1e16, 1.0),
            weighted(-1e16, 1.0),
            weighted(1.0, 1.0),
        ]),
        1.0 / 3.0
    );
    assert_eq!(weighted_mean(&[weighted(2.0, f64::NAN)]), 0.0);
}

/// quantile uses stable ordering, inclusive mass and last-value fallback
#[test]
fn quantile_preserves_supported_sort_and_threshold_behavior() {
    assert_eq!(
        weighted_quantile(&[weighted(-0.0, 1.0), weighted(0.0, 1.0)], 0.5)
            .unwrap()
            .to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(
        weighted_quantile(&[weighted(0.0, 1.0), weighted(-0.0, 1.0)], 0.5)
            .unwrap()
            .to_bits(),
        0.0_f64.to_bits()
    );
    assert_eq!(
        weighted_quantile(&[weighted(1.0, 1.0), weighted(2.0, 1.0)], 0.5),
        Ok(1.0)
    );
    assert_eq!(
        weighted_quantile(&[weighted(1.0, 1.0), weighted(2.0, 1.0)], 1.5),
        Ok(2.0)
    );
}

/// quantile admits infinities but rejects mixed NaN value ordering
#[test]
fn quantile_marks_only_nan_values_unsupported() {
    assert_eq!(
        weighted_quantile(
            &[
                weighted(f64::INFINITY, 1.0),
                weighted(2.0, 1.0),
                weighted(f64::NEG_INFINITY, 1.0),
            ],
            0.5,
        ),
        Ok(2.0)
    );
    assert_eq!(
        weighted_quantile(
            &[
                weighted(2.0, 1.0),
                weighted(f64::NAN, 1.0),
                weighted(1.0, 1.0),
            ],
            0.5,
        ),
        Err(WeightedQuantileError::NaNValue { index: 1 })
    );
    assert_eq!(
        weighted_quantile(
            &[
                weighted(1.0, 1.0),
                weighted(2.0, f64::NAN),
                weighted(3.0, 1.0),
            ],
            0.5,
        ),
        Ok(3.0)
    );
}

/// weighted share retains predicate order and falsy denominators
#[test]
fn weighted_share_preserves_source_accumulation() {
    let quarter = [normalized(true, 1.0), normalized(false, 3.0)];
    assert_eq!(
        get_weighted_share(&quarter, |sample| sample.has_reservations),
        0.25
    );
    let zero = [normalized(true, 1.0), normalized(false, -1.0)];
    assert_eq!(
        get_weighted_share(&zero, |sample| sample.has_reservations),
        0.0
    );
    assert_eq!(
        get_weighted_share(&[normalized(true, f64::NAN)], |sample| sample
            .has_reservations),
        0.0
    );
}

/// reservation threshold has priority over the scarce route class
#[test]
fn route_class_preserves_inclusive_priority() {
    let reservation = [normalized(true, 1.0), normalized(false, 3.0)];
    assert_eq!(
        get_route_class(&reservation, 1.0),
        ForecastRouteClass::Reservation
    );
    assert_eq!(
        get_route_class(&[normalized(false, 1.0)], 0.25),
        ForecastRouteClass::HighVariance
    );
    assert_eq!(
        get_route_class(&[normalized(false, 1.0)], f64::NAN),
        ForecastRouteClass::Standard
    );
}
