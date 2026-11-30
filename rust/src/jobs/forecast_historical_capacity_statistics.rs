//! preserve TypeScript historical capacity statistics over explicit numeric domains

use std::{borrow::Cow, cmp::Ordering};

use crate::contract::{Crossing, ForecastRouteClass};

const RESERVATION_ROUTE_SHARE: f64 = 0.25;
const SCARCE_ROUTE_SHARE: f64 = 0.25;

/// Retain only crossing fields read by historical selection, weighting, normalization, and audit.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastHistoricalCrossing<'a> {
    pub arrival_id: Cow<'a, str>,
    pub departure_id: Cow<'a, str>,
    pub departure_time: f64,
    pub drive_up_capacity: f64,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
    schedule_source: Option<&'a Crossing>,
    pub total_capacity: f64,
}

/// Carry the exact reduced fields selected by the direct backtest query.
pub struct ForecastHistoricalDirectCrossing<'a> {
    pub arrival_id: Cow<'a, str>,
    pub departure_id: Cow<'a, str>,
    pub departure_time: f64,
    pub drive_up_capacity: f64,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: f64,
}

impl<'a> ForecastHistoricalCrossing<'a> {
    /// Construct the exact reduced row returned by the direct backtest query.
    pub fn direct(input: ForecastHistoricalDirectCrossing<'a>) -> Self {
        Self {
            arrival_id: input.arrival_id,
            departure_id: input.departure_id,
            departure_time: input.departure_time,
            drive_up_capacity: input.drive_up_capacity,
            has_reservations: input.has_reservations,
            is_cancelled: input.is_cancelled,
            reservable_capacity: input.reservable_capacity,
            schedule_source: None,
            total_capacity: input.total_capacity,
        }
    }

    /// Recover the original full schedule crossing only when this view borrowed one.
    pub const fn schedule_source(&self) -> Option<&'a Crossing> {
        self.schedule_source
    }
}

impl<'a> From<&'a Crossing> for ForecastHistoricalCrossing<'a> {
    /// Borrow the exact historical fields from one full schedule crossing.
    fn from(crossing: &'a Crossing) -> Self {
        Self {
            arrival_id: Cow::Borrowed(&crossing.arrival_id),
            departure_id: Cow::Borrowed(&crossing.departure_id),
            departure_time: crossing.departure_time,
            drive_up_capacity: crossing.drive_up_capacity,
            has_reservations: crossing.has_reservations,
            is_cancelled: crossing.is_cancelled,
            reservable_capacity: Some(crossing.reservable_capacity),
            schedule_source: Some(crossing),
            total_capacity: crossing.total_capacity,
        }
    }
}

/// retain one weighted numeric occurrence in source order
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeightedHistoricalValue {
    pub value: f64,
    pub weight: f64,
}

/// borrow the canonical crossing fields beside one computed capacity sample
#[derive(Clone, Copy, Debug)]
pub struct HistoricalCapacitySampleInput<'a> {
    pub crossing: &'a ForecastHistoricalCrossing<'a>,
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
    pub weight: f64,
}

/// preserve every field consumed by later historical statistics
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizedHistoricalCapacitySample {
    pub drive_up_capacity: f64,
    pub has_reservations: bool,
    pub reservable_capacity: f64,
    pub weight: f64,
}

/// refuse the one comparator domain whose JavaScript ordering is inconsistent
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WeightedQuantileError {
    NaNValue { index: usize },
}

/// normalize one historical observation to the target vessel capacity
pub fn normalize_historical_sample(
    sample: HistoricalCapacitySampleInput<'_>,
    target_total_capacity: f64,
) -> NormalizedHistoricalCapacitySample {
    let reservable_capacity = sample.reservable_capacity.unwrap_or(0.0);
    let total_available = sample.drive_up_capacity + reservable_capacity;
    let occupied_spaces = js_constrain(
        sample.crossing.total_capacity - total_available,
        0.0,
        sample.crossing.total_capacity,
    );
    let target_available = js_constrain(
        target_total_capacity - occupied_spaces,
        0.0,
        target_total_capacity,
    );
    // JavaScript treats zero, signed zero and NaN as a false denominator
    let reservable_share = if js_truthy_number(total_available) {
        reservable_capacity / total_available
    } else {
        0.0
    };
    let normalized_reservable_capacity = js_round(target_available * reservable_share);
    NormalizedHistoricalCapacitySample {
        drive_up_capacity: target_available - normalized_reservable_capacity,
        has_reservations: sample.crossing.has_reservations,
        reservable_capacity: normalized_reservable_capacity,
        weight: sample.weight,
    }
}

/// compute the source-ordered JavaScript weighted average
pub fn weighted_mean(values: &[WeightedHistoricalValue]) -> f64 {
    let mut weighted_total = 0.0;
    let mut total_weight = 0.0;
    // retain left-to-right binary64 accumulation
    for value in values {
        weighted_total += value.value * value.weight;
        total_weight += value.weight;
    }
    // preserve the exact JavaScript denominator short circuit
    if js_truthy_number(total_weight) {
        weighted_total / total_weight
    } else {
        0.0
    }
}

/// compute a stable finite-value weighted quantile
pub fn weighted_quantile(
    values: &[WeightedHistoricalValue],
    quantile: f64,
) -> Result<f64, WeightedQuantileError> {
    // NaN compares equal to every value in JavaScript and is not a portable sort domain
    if let Some(index) = values.iter().position(|entry| entry.value.is_nan()) {
        return Err(WeightedQuantileError::NaNValue { index });
    }
    let mut sorted_values = values.to_vec();
    // stable sorting preserves signed-zero and equal-value occurrence order
    sorted_values.sort_by(|left, right| {
        left.value
            .partial_cmp(&right.value)
            .expect("non-NaN values have a total partial comparison")
    });
    let mut total_weight = 0.0;
    // match reduce from the numeric zero initializer
    for value in &sorted_values {
        total_weight += value.weight;
    }
    let threshold = total_weight * quantile;
    let mut accumulated_weight = 0.0;
    // return the first sorted value whose source weight reaches the threshold
    for value in &sorted_values {
        accumulated_weight += value.weight;
        // NaN thresholds and accumulators compare false like JavaScript
        if accumulated_weight >= threshold {
            return Ok(value.value);
        }
    }
    Ok(sorted_values.last().map_or(0.0, |entry| entry.value))
}

/// compute one source-ordered weighted predicate share
pub fn get_weighted_share(
    samples: &[NormalizedHistoricalCapacitySample],
    mut predicate: impl FnMut(&NormalizedHistoricalCapacitySample) -> bool,
) -> f64 {
    let mut matching_weight = 0.0;
    let mut total_weight = 0.0;
    // accumulate every sample before applying the predicate branch
    for sample in samples {
        total_weight += sample.weight;
        // matching samples contribute the same unnormalized weight
        if predicate(sample) {
            matching_weight += sample.weight;
        }
    }
    // preserve the exact JavaScript denominator short circuit
    if js_truthy_number(total_weight) {
        matching_weight / total_weight
    } else {
        0.0
    }
}

/// infer the canonical weighted route class with reservation priority
pub fn get_route_class(
    samples: &[NormalizedHistoricalCapacitySample],
    scarce_share: f64,
) -> ForecastRouteClass {
    let reservation_share = get_weighted_share(samples, |sample| sample.has_reservations);
    // reservation share takes priority at the inclusive threshold
    if reservation_share >= RESERVATION_ROUTE_SHARE {
        return ForecastRouteClass::Reservation;
    }
    // scarcity is the second inclusive classification threshold
    if scarce_share >= SCARCE_ROUTE_SHARE {
        return ForecastRouteClass::HighVariance;
    }
    ForecastRouteClass::Standard
}

/// match JavaScript number truthiness for denominator branches
fn js_truthy_number(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// match two-argument JavaScript `Math.max`
fn js_math_max(left: f64, right: f64) -> f64 {
    // any NaN poisons JavaScript Math.max
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zeros choose positive zero when either input is positive
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // ordinary ordered inputs use the greater value
    match left.partial_cmp(&right).expect("non-NaN values compare") {
        Ordering::Less => right,
        Ordering::Equal | Ordering::Greater => left,
    }
}

/// match two-argument JavaScript `Math.min`
fn js_math_min(left: f64, right: f64) -> f64 {
    // any NaN poisons JavaScript Math.min
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // equal zeros choose negative zero when either input is negative
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // ordinary ordered inputs use the lesser value
    match left.partial_cmp(&right).expect("non-NaN values compare") {
        Ordering::Less | Ordering::Equal => left,
        Ordering::Greater => right,
    }
}

/// match the shared TypeScript constrain helper
fn js_constrain(input: f64, minimum: f64, maximum: f64) -> f64 {
    js_math_min(js_math_max(input, minimum), maximum)
}

/// match JavaScript `Math.round` including its negative-zero interval
fn js_math_round(value: f64) -> f64 {
    // exceptional values and signed zero return unchanged
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let floor = value.floor();
    let fraction = value - floor;
    let rounded = if fraction < 0.5 { floor } else { floor + 1.0 };
    // results between negative one-half and zero retain a negative sign
    if rounded == 0.0 && value < 0.0 {
        -0.0
    } else {
        rounded
    }
}

/// match the shared zero-decimal round helper
fn js_round(input: f64) -> f64 {
    js_math_round(input + f64::EPSILON)
}
