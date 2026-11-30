//! Deterministic drive-up fill timing from one causal observation snapshot.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::cmp::Ordering;
use std::collections::HashSet;

use super::{
    sailing_chance::FillTimingRateDistribution,
    sailing_recommendations::generated_request::{
        FillTimingCapacity, FillTimingCapacityConfidence, FillTimingCapacityFillRange,
        FillTimingCapacityModelVersion, FillTimingCapacityPriorKind, FillTimingCapacityProjection,
        FillTimingCapacityProjectionRate, FillTimingCapacityState,
    },
};

pub const ANCHOR_FRESHNESS_SECONDS: f64 = 180.0;
pub const SEGMENT_GAP_SECONDS: f64 = 5.0 * 60.0;
pub const LIVE_WINDOW_MINUTES: f64 = 15.0;
pub const MIN_LIVE_OBSERVATIONS: usize = 3;
pub const MIN_LIVE_SPAN_MINUTES: f64 = 2.0;
pub const MEDIUM_CONFIDENCE_SPAN_MINUTES: f64 = 5.0;
pub const MAX_LIVE_WEIGHT: f64 = 0.8;
pub const LIVE_FRESHNESS_DECAY_MINUTES: f64 = 5.0;
pub const DEFAULT_FILL_LEAD_MINUTES: f64 = 10.0;
pub const MIN_FILL_HORIZON_MINUTES: f64 = 3.0;
pub const PRIOR_RATE_RANGE_RATIO: f64 = 0.5;
pub const RATE_CAP_MINIMUM: f64 = 1.0;
pub const RATE_CAP_MAXIMUM_FRACTION: f64 = 0.2;

/// Capacity availability state captured with one provider observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityReportingState {
    Active,
    InactiveAllOpen,
    Hidden,
    Unknown,
}

/// Distinguish authoritative provider observations from repaired history rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FillTimingObservationSourceKind {
    WsfDirect,
    RepairDerived,
}

/// Complete immutable observation fields consumed by the fill estimator.
#[derive(Clone, Debug, PartialEq)]
pub struct FillTimingObservation {
    pub allocation_group_id: Option<String>,
    pub departure_time: f64,
    pub drive_up_displayed: bool,
    pub drive_up_spaces: Option<f64>,
    pub is_cancelled: bool,
    pub max_space_count: Option<f64>,
    pub poll_id: Option<String>,
    pub received_at: f64,
    pub reporting_state_at_receipt: CapacityReportingState,
    pub source_kind: FillTimingObservationSourceKind,
    pub usable_for_fill_label: bool,
    pub vessel_id: Option<String>,
}

/// Frozen inputs required by both fill prediction and rate projection.
#[derive(Debug)]
pub struct PredictFillTimingInput<'a> {
    pub arrival_at: f64,
    pub as_of: f64,
    pub departure_estimate: Option<f64>,
    pub observations: Vec<&'a FillTimingObservation>,
    pub projected_departure_at: f64,
}

/// Internal robust rate estimate shared by both exported functions.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RateEstimate {
    confidence: FillTimingCapacityConfidence,
    high: f64,
    low: f64,
    prior_kind: Option<FillTimingCapacityPriorKind>,
    rate: f64,
}

/// Stable identity used by JavaScript `Set` deduplication.
#[derive(Debug, Eq, Hash, PartialEq)]
enum ObservationIdentity {
    Poll(String, String),
    Receipt(u64, String),
}

/// Reproduce two-argument JavaScript `Math.max`, including NaN and signed zero.
fn javascript_max(left: f64, right: f64) -> f64 {
    // JavaScript propagates NaN instead of selecting the other operand
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either positive zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // preserve the greater ordinary or infinite value
    if left > right { left } else { right }
}

/// Reproduce two-argument JavaScript `Math.min`, including NaN and signed zero.
fn javascript_min(left: f64, right: f64) -> f64 {
    // JavaScript propagates NaN instead of selecting the other operand
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either negative zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    // preserve the lesser ordinary or infinite value
    if left < right { left } else { right }
}

/// Clamp one number with JavaScript min/max semantics.
fn clamp(value: f64, minimum: f64, maximum: f64) -> f64 {
    javascript_min(maximum, javascript_max(minimum, value))
}

/// Expose a capacity denominator only when it contains the live anchor.
fn capacity_projection(
    anchor: &FillTimingObservation,
    spaces_at_anchor: f64,
    rate: RateEstimate,
) -> Option<FillTimingCapacityProjection> {
    let total_spaces = anchor.max_space_count?;
    // reject nonfinite, nonpositive, or contradictory provider totals
    if !total_spaces.is_finite() || total_spaces <= 0.0 || total_spaces < spaces_at_anchor {
        return None;
    }
    Some(FillTimingCapacityProjection {
        rate: FillTimingCapacityProjectionRate {
            maximum: rate.high,
            minimum: rate.low,
            most_likely: rate.rate,
        },
        total_spaces,
    })
}

/// Build the stable unavailable generated response.
fn unavailable_result() -> FillTimingCapacity {
    FillTimingCapacity {
        anchor_age_seconds: None,
        anchor_at: None,
        confidence: FillTimingCapacityConfidence::Low,
        fill_at: None,
        fill_range: None,
        model_version: FillTimingCapacityModelVersion::FillLinearV1,
        observed_spaces_at_anchor: None,
        predicted_spaces_at_arrival: None,
        prior_kind: None,
        projection: None,
        state: FillTimingCapacityState::Unavailable,
    }
}

/// Compute a numeric median after JavaScript-compatible numeric sorting.
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    // preserve stable order whenever a subtraction comparator yields NaN
    sorted.sort_by(|left, right| left.partial_cmp(right).unwrap_or(Ordering::Equal));
    let middle = sorted.len() / 2;
    // average the middle pair for an even sample count
    if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
}

/// Determine whether one observation may anchor a causal direct segment.
fn is_usable_direct_observation(observation: &FillTimingObservation) -> bool {
    observation.source_kind == FillTimingObservationSourceKind::WsfDirect
        && observation.drive_up_displayed
        && observation.drive_up_spaces.is_some_and(f64::is_finite)
        && observation
            .drive_up_spaces
            .is_some_and(|spaces| spaces >= 0.0)
        && !observation.is_cancelled
        && matches!(
            observation.reporting_state_at_receipt,
            CapacityReportingState::Active | CapacityReportingState::InactiveAllOpen
        )
}

/// Match JavaScript truthiness for the two optional identity strings.
fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// Normalize signed zero for JavaScript `Set` SameValueZero identity.
fn same_value_zero_bits(value: f64) -> u64 {
    // positive and negative zero identify the same receipt
    if value == 0.0 {
        0.0_f64.to_bits()
    } else {
        value.to_bits()
    }
}

/// Identify one physical poll allocation exactly as the TypeScript key does.
fn observation_identity(observation: &FillTimingObservation) -> ObservationIdentity {
    let poll_id = nonempty(observation.poll_id.as_deref());
    let allocation_group_id = nonempty(observation.allocation_group_id.as_deref());
    // prefer the opaque poll and allocation identity only when both are truthy
    if let (Some(poll_id), Some(allocation_group_id)) = (poll_id, allocation_group_id) {
        ObservationIdentity::Poll(poll_id.to_owned(), allocation_group_id.to_owned())
    } else {
        ObservationIdentity::Receipt(
            same_value_zero_bits(observation.received_at),
            observation
                .allocation_group_id
                .as_deref()
                .unwrap_or("none")
                .to_owned(),
        )
    }
}

/// Return the source precedence used by the first direct-authority sort.
fn direct_first_rank(source: FillTimingObservationSourceKind) -> u8 {
    match source {
        FillTimingObservationSourceKind::WsfDirect => 0,
        FillTimingObservationSourceKind::RepairDerived => 1,
    }
}

/// Return the source precedence used by the causal-boundary sort.
fn repair_first_rank(source: FillTimingObservationSourceKind) -> u8 {
    match source {
        FillTimingObservationSourceKind::RepairDerived => 0,
        FillTimingObservationSourceKind::WsfDirect => 1,
    }
}

/// Compare observations by receipt time and one explicit source precedence.
fn observation_order(
    left: &&FillTimingObservation,
    right: &&FillTimingObservation,
    rank: fn(FillTimingObservationSourceKind) -> u8,
) -> Ordering {
    left.received_at
        .partial_cmp(&right.received_at)
        .unwrap_or(Ordering::Equal)
        .then_with(|| rank(left.source_kind).cmp(&rank(right.source_kind)))
}

/// Select the latest uninterrupted causal availability segment.
fn select_valid_segment<'a>(
    observations: &[&'a FillTimingObservation],
    as_of: f64,
    projected_departure_at: f64,
) -> Vec<&'a FillTimingObservation> {
    // discard noncausal and nonfinite receipts before ordering
    let mut ordered: Vec<_> = observations
        .iter()
        .copied()
        .filter(|observation| {
            observation.received_at.is_finite()
                && observation.received_at <= as_of
                && observation.received_at < projected_departure_at
        })
        .collect();
    // prefer direct observations before deduplicating tied allocations
    ordered.sort_by(|left, right| observation_order(left, right, direct_first_rank));
    let mut seen = HashSet::new();
    // keep only the first row for each physical allocation
    ordered.retain(|observation| seen.insert(observation_identity(observation)));
    // expose unmatched repairs before same-time direct causal replacements
    ordered.sort_by(|left, right| observation_order(left, right, repair_first_rank));
    let mut segment = Vec::new();
    // reset across every invalid observation or causal discontinuity
    for observation in ordered {
        // invalid rows terminate the current usable segment
        if !is_usable_direct_observation(observation) {
            segment.clear();
            continue;
        }
        let Some(previous) = segment.last().copied() else {
            segment.push(observation);
            continue;
        };
        let changed_vessel = previous.vessel_id != observation.vessel_id;
        let changed_capacity = previous.max_space_count != observation.max_space_count;
        let exceeded_gap = observation.received_at - previous.received_at > SEGMENT_GAP_SECONDS;
        let reopened = observation.drive_up_spaces.expect("usable spaces")
            > previous.drive_up_spaces.expect("usable spaces");
        // restart after any segment boundary
        if changed_vessel || changed_capacity || exceeded_gap || reopened {
            segment.clear();
        }
        segment.push(observation);
    }
    segment
}

/// Compute all positive-duration pairwise depletion rates.
fn pairwise_rates(observations: &[&FillTimingObservation]) -> Vec<f64> {
    let mut rates = Vec::new();
    // compare each older observation with every later receipt
    for older_index in 0..observations.len() {
        // build every distinct ordered pair once
        for newer_index in (older_index + 1)..observations.len() {
            let older = observations[older_index];
            let newer = observations[newer_index];
            let minutes = (newer.received_at - older.received_at) / 60.0;
            // ignore coincident receipts after allocation deduplication
            if minutes <= 0.0 {
                continue;
            }
            rates.push(
                (older.drive_up_spaces.expect("usable spaces")
                    - newer.drive_up_spaces.expect("usable spaces"))
                    / minutes,
            );
        }
    }
    rates
}

/// Derive the prior and robust live depletion rate.
fn estimate_rate(
    segment: &[&FillTimingObservation],
    anchor: &FillTimingObservation,
    as_of: f64,
    departure_estimate: Option<f64>,
    projected_departure_at: f64,
) -> Option<RateEstimate> {
    let anchor_spaces = anchor.drive_up_spaces.expect("usable anchor spaces");
    // retain the maximum observed space count across the selected segment
    let segment_maximum = segment.iter().fold(anchor_spaces, |maximum, observation| {
        javascript_max(maximum, observation.drive_up_spaces.expect("usable spaces"))
    });
    let rate_cap = javascript_max(
        RATE_CAP_MINIMUM,
        RATE_CAP_MAXIMUM_FRACTION * segment_maximum,
    );
    let departure_minutes = (projected_departure_at - anchor.received_at) / 60.0;
    let mut prior_rate = None;
    let mut prior_kind = None;
    // accept only a causal finite departure point no greater than the fresh anchor
    if departure_estimate.is_some_and(|estimate| {
        estimate.is_finite()
            && estimate >= 0.0
            && estimate <= anchor_spaces
            && departure_minutes > 0.0
    }) {
        let departure_estimate = departure_estimate.expect("validated departure estimate");
        // use a positive departure point directly
        if departure_estimate > 0.0 {
            prior_rate = Some(javascript_max(
                0.0,
                (anchor_spaces - departure_estimate) / departure_minutes,
            ));
            prior_kind = Some(FillTimingCapacityPriorKind::DeparturePoint);
        } else {
            let prior_fill_at = javascript_min(
                projected_departure_at,
                javascript_max(
                    projected_departure_at - DEFAULT_FILL_LEAD_MINUTES * 60.0,
                    anchor.received_at + MIN_FILL_HORIZON_MINUTES * 60.0,
                ),
            );
            let prior_minutes = (prior_fill_at - anchor.received_at) / 60.0;
            prior_rate = Some(clamp(anchor_spaces / prior_minutes, 0.0, rate_cap));
            prior_kind = Some(FillTimingCapacityPriorKind::ZeroPrior);
        }
    }
    let live_window_start = anchor.received_at - LIVE_WINDOW_MINUTES * 60.0;
    // retain only recent active observations behind an active anchor
    let live_observations: Vec<_> =
        if anchor.reporting_state_at_receipt == CapacityReportingState::Active {
            segment
                .iter()
                .copied()
                .filter(|observation| {
                    observation.reporting_state_at_receipt == CapacityReportingState::Active
                        && observation.received_at >= live_window_start
                })
                .collect()
        } else {
            Vec::new()
        };
    // count distinct receipt times with JavaScript SameValueZero semantics
    let distinct_receipts: HashSet<_> = live_observations
        .iter()
        .map(|observation| same_value_zero_bits(observation.received_at))
        .collect();
    let live_span_minutes = live_observations
        .first()
        .map_or(0.0, |first| (anchor.received_at - first.received_at) / 60.0);
    let has_live_rate = distinct_receipts.len() >= MIN_LIVE_OBSERVATIONS
        && live_span_minutes >= MIN_LIVE_SPAN_MINUTES;
    let mut live_rate = None;
    let mut live_mad = 0.0;
    // compute the robust slope only with enough active evidence
    if has_live_rate {
        let rates = pairwise_rates(&live_observations);
        let raw_live_rate = median(&rates);
        live_rate = Some(clamp(raw_live_rate, 0.0, rate_cap));
        // measure robust dispersion around the unbounded median slope
        let deviations: Vec<_> = rates
            .iter()
            .map(|rate| (*rate - raw_live_rate).abs())
            .collect();
        live_mad = median(&deviations);
    }
    // require at least one causal prior or live component
    if prior_rate.is_none() && live_rate.is_none() {
        return None;
    }
    let freshness_minutes = (as_of - anchor.received_at) / 60.0;
    let live_weight = live_rate.map_or(0.0, |_| {
        javascript_min(MAX_LIVE_WEIGHT, live_span_minutes / LIVE_WINDOW_MINUTES)
            * (-freshness_minutes / LIVE_FRESHNESS_DECAY_MINUTES).exp()
    });
    let rate = match (live_rate, prior_rate) {
        (None, Some(prior)) => prior,
        (Some(live), None) => live,
        (Some(live), Some(prior)) => live_weight * live + (1.0 - live_weight) * prior,
        (None, None) => unreachable!("causal component checked above"),
    };
    let uncertainty = match (live_rate, prior_rate) {
        (None, Some(_)) => rate.abs() * PRIOR_RATE_RANGE_RATIO,
        (Some(_), None) => live_mad,
        (Some(_), Some(prior)) => {
            live_weight * live_mad + (1.0 - live_weight) * prior.abs() * PRIOR_RATE_RANGE_RATIO
        }
        (None, None) => unreachable!("causal component checked above"),
    };
    // raise confidence only after the reviewed live span threshold
    let confidence = if has_live_rate && live_span_minutes >= MEDIUM_CONFIDENCE_SPAN_MINUTES {
        FillTimingCapacityConfidence::Medium
    } else {
        FillTimingCapacityConfidence::Low
    };
    // label a result live-only exactly when no prior contributed
    let prior_kind = if prior_rate.is_none() {
        Some(FillTimingCapacityPriorKind::LiveOnly)
    } else {
        prior_kind
    };
    Some(RateEstimate {
        confidence,
        high: clamp(rate + uncertainty, 0.0, rate_cap),
        low: clamp(rate - uncertainty, 0.0, rate_cap),
        prior_kind,
        rate: clamp(rate, 0.0, rate_cap),
    })
}

/// Map one rate to a bounded pre-departure fill time.
fn fill_at_for_rate(
    anchor_at: f64,
    spaces: f64,
    rate: f64,
    projected_departure_at: f64,
) -> Option<f64> {
    // reject flat and negative curves
    if rate <= 0.0 {
        return None;
    }
    let fill_at = anchor_at + spaces / rate * 60.0;
    // expose only a fill no later than projected departure
    if fill_at <= projected_departure_at {
        Some(fill_at)
    } else {
        None
    }
}

/// Validate the shared finite and future-departure input boundary.
fn valid_prediction_input(input: &PredictFillTimingInput<'_>) -> bool {
    input.as_of.is_finite()
        && input.arrival_at.is_finite()
        && input.projected_departure_at.is_finite()
        && input.projected_departure_at > input.as_of
}

/// Return the same causal rate distribution used by fill prediction.
pub fn get_fill_timing_rate_distribution(
    input: PredictFillTimingInput<'_>,
) -> Option<FillTimingRateDistribution> {
    // reject invalid or departed prediction inputs
    if !valid_prediction_input(&input) {
        return None;
    }
    let segment = select_valid_segment(
        &input.observations,
        input.as_of,
        input.projected_departure_at,
    );
    let anchor = segment.last().copied()?;
    let anchor_age_seconds = input.as_of - anchor.received_at;
    // reject stale or future evidence
    if !(0.0..=ANCHOR_FRESHNESS_SECONDS).contains(&anchor_age_seconds) {
        return None;
    }
    let spaces_at_anchor = anchor.drive_up_spaces.expect("usable anchor spaces");
    // leave observed zero to the deterministic already-full state
    if spaces_at_anchor == 0.0 {
        return None;
    }
    let estimate = estimate_rate(
        &segment,
        anchor,
        input.as_of,
        input.departure_estimate,
        input.projected_departure_at,
    )?;
    Some(FillTimingRateDistribution {
        anchor_at: anchor.received_at,
        spaces_at_anchor,
        minimum: estimate.low,
        most_likely: estimate.rate,
        maximum: estimate.high,
    })
}

/// Predict literal-zero drive-up timing from one causal snapshot.
pub fn predict_fill_timing(input: PredictFillTimingInput<'_>) -> FillTimingCapacity {
    // reject invalid or departed prediction inputs
    if !valid_prediction_input(&input) {
        return unavailable_result();
    }
    let segment = select_valid_segment(
        &input.observations,
        input.as_of,
        input.projected_departure_at,
    );
    let Some(anchor) = segment.last().copied() else {
        return unavailable_result();
    };
    let anchor_age_seconds = input.as_of - anchor.received_at;
    // enforce causal freshness
    if !(0.0..=ANCHOR_FRESHNESS_SECONDS).contains(&anchor_age_seconds) {
        return unavailable_result();
    }
    let anchor_spaces = anchor.drive_up_spaces.expect("usable anchor spaces");
    // trust zero only during active direct reporting
    if anchor_spaces == 0.0
        && anchor.reporting_state_at_receipt == CapacityReportingState::Active
        && anchor.usable_for_fill_label
    {
        let zero_rate = RateEstimate {
            confidence: FillTimingCapacityConfidence::Low,
            high: 0.0,
            low: 0.0,
            prior_kind: None,
            rate: 0.0,
        };
        let last_positive_at = segment[..segment.len() - 1]
            .iter()
            .rev()
            .find(|previous| previous.drive_up_spaces.expect("usable spaces") > 0.0)
            .map(|previous| previous.received_at);
        return FillTimingCapacity {
            anchor_age_seconds: Some(anchor_age_seconds),
            anchor_at: Some(anchor.received_at),
            confidence: FillTimingCapacityConfidence::Low,
            fill_at: None,
            fill_range: Some(FillTimingCapacityFillRange {
                earliest: last_positive_at,
                latest: Some(anchor.received_at),
            }),
            model_version: FillTimingCapacityModelVersion::FillLinearV1,
            observed_spaces_at_anchor: Some(anchor_spaces),
            predicted_spaces_at_arrival: Some(0.0),
            prior_kind: None,
            projection: capacity_projection(anchor, anchor_spaces, zero_rate),
            state: FillTimingCapacityState::AlreadyFull,
        };
    }
    // reject placeholder zeroes outside the active label boundary
    if anchor_spaces == 0.0 {
        return unavailable_result();
    }
    let Some(rate_estimate) = estimate_rate(
        &segment,
        anchor,
        input.as_of,
        input.departure_estimate,
        input.projected_departure_at,
    ) else {
        return unavailable_result();
    };
    let fill_at = fill_at_for_rate(
        anchor.received_at,
        anchor_spaces,
        rate_estimate.rate,
        input.projected_departure_at,
    );
    let predicted_spaces_at_arrival = javascript_max(
        0.0,
        anchor_spaces
            - rate_estimate.rate
                * (javascript_max(anchor.received_at, input.arrival_at) - anchor.received_at)
                / 60.0,
    );
    // expose a range only when JavaScript treats the fill time as truthy
    let fill_range = fill_at
        .filter(|fill_at| *fill_at != 0.0 && !fill_at.is_nan())
        .map(|_| FillTimingCapacityFillRange {
            earliest: fill_at_for_rate(
                anchor.received_at,
                anchor_spaces,
                rate_estimate.high,
                input.projected_departure_at,
            ),
            latest: fill_at_for_rate(
                anchor.received_at,
                anchor_spaces,
                rate_estimate.low,
                input.projected_departure_at,
            ),
        });
    let projection = capacity_projection(anchor, anchor_spaces, rate_estimate);
    let base = FillTimingCapacity {
        anchor_age_seconds: Some(anchor_age_seconds),
        anchor_at: Some(anchor.received_at),
        confidence: rate_estimate.confidence,
        fill_at,
        fill_range,
        model_version: FillTimingCapacityModelVersion::FillLinearV1,
        observed_spaces_at_anchor: Some(anchor_spaces),
        predicted_spaces_at_arrival: Some(predicted_spaces_at_arrival),
        prior_kind: rate_estimate.prior_kind,
        projection,
        state: FillTimingCapacityState::Available,
    };
    // distinguish extrapolated exhaustion from observed zero
    if fill_at.is_some_and(|fill_at| fill_at <= input.as_of) {
        return FillTimingCapacity {
            predicted_spaces_at_arrival: Some(0.0),
            state: FillTimingCapacityState::PredictedFullByNow,
            ..base
        };
    }
    // report curves that stay positive through departure
    if fill_at.is_none() {
        return FillTimingCapacity {
            fill_range: None,
            state: FillTimingCapacityState::NotExpectedBeforeDeparture,
            ..base
        };
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPARTURE_AT: f64 = 2_000_000_000.0;
    const ANCHOR_AT: f64 = DEPARTURE_AT - 40.0 * 60.0;
    const TYPESCRIPT_SOURCE: &str = include_str!("../../../server/lib/fillTiming.ts");

    /// Construct one direct active observation.
    fn observation(received_at: f64, spaces: f64) -> FillTimingObservation {
        FillTimingObservation {
            allocation_group_id: Some(format!("group-{received_at}")),
            departure_time: DEPARTURE_AT,
            drive_up_displayed: true,
            drive_up_spaces: Some(spaces),
            is_cancelled: false,
            max_space_count: Some(120.0),
            poll_id: Some(format!("poll-{received_at}")),
            received_at,
            reporting_state_at_receipt: CapacityReportingState::Active,
            source_kind: FillTimingObservationSourceKind::WsfDirect,
            usable_for_fill_label: true,
            vessel_id: Some("15".to_owned()),
        }
    }

    /// Construct one common prediction input from borrowed observations.
    fn input<'a>(observations: &'a [FillTimingObservation]) -> PredictFillTimingInput<'a> {
        PredictFillTimingInput {
            arrival_at: DEPARTURE_AT - 20.0 * 60.0,
            as_of: ANCHOR_AT,
            departure_estimate: Some(0.0),
            observations: observations.iter().collect(),
            projected_departure_at: DEPARTURE_AT,
        }
    }

    /// Bind the source constants and segment boundaries to canonical TypeScript.
    #[test]
    fn source_contract_preserves_fill_model_boundaries() {
        assert!(TYPESCRIPT_SOURCE.contains("export const ANCHOR_FRESHNESS_SECONDS = 180"));
        assert!(TYPESCRIPT_SOURCE.contains("export const SEGMENT_GAP_SECONDS = 5 * 60"));
        assert!(TYPESCRIPT_SOURCE.contains("const selectValidSegment"));
        assert!(TYPESCRIPT_SOURCE.contains("export const predictFillTiming"));
        assert!(TYPESCRIPT_SOURCE.contains("export const getFillTimingRateDistribution"));
        let reporting_states = [
            CapacityReportingState::Active,
            CapacityReportingState::InactiveAllOpen,
            CapacityReportingState::Hidden,
            CapacityReportingState::Unknown,
        ];
        assert_eq!(reporting_states.len(), 4);
    }

    /// Preserve the reviewed cold-start zero-prior example.
    #[test]
    fn cold_start_zero_prior_matches_reviewed_example() {
        let observations = [observation(ANCHOR_AT, 30.0)];
        let result = predict_fill_timing(input(&observations));
        assert_eq!(result.fill_at, Some(DEPARTURE_AT - 10.0 * 60.0));
        assert_eq!(result.predicted_spaces_at_arrival, Some(10.0));
        assert_eq!(
            result.prior_kind,
            Some(FillTimingCapacityPriorKind::ZeroPrior)
        );
        assert_eq!(result.state, FillTimingCapacityState::Available);
        assert_eq!(result.projection.expect("projection").rate.most_likely, 1.0);
    }

    /// Preserve the direct positive-to-zero censoring interval.
    #[test]
    fn direct_zero_retains_last_positive_bound() {
        let observations = [
            observation(ANCHOR_AT - 60.0, 3.0),
            observation(ANCHOR_AT, 0.0),
        ];
        let mut prediction = input(&observations);
        prediction.arrival_at = ANCHOR_AT + 300.0;
        let result = predict_fill_timing(prediction);
        assert_eq!(result.state, FillTimingCapacityState::AlreadyFull);
        assert_eq!(
            result.fill_range,
            Some(FillTimingCapacityFillRange {
                earliest: Some(ANCHOR_AT - 60.0),
                latest: Some(ANCHOR_AT),
            })
        );
    }

    /// Preserve live-only recovery when a departure prior contradicts the anchor.
    #[test]
    fn contradicted_prior_uses_live_only_rate() {
        let observations = [
            observation(ANCHOR_AT - 120.0, 40.0),
            observation(ANCHOR_AT - 60.0, 35.0),
            observation(ANCHOR_AT, 30.0),
        ];
        let mut prediction = input(&observations);
        prediction.arrival_at = ANCHOR_AT + 300.0;
        prediction.departure_estimate = Some(40.0);
        let result = predict_fill_timing(prediction);
        assert_eq!(result.predicted_spaces_at_arrival, Some(5.0));
        assert_eq!(
            result.prior_kind,
            Some(FillTimingCapacityPriorKind::LiveOnly)
        );
        let mut rate_input = input(&observations);
        rate_input.departure_estimate = Some(40.0);
        assert_eq!(
            get_fill_timing_rate_distribution(rate_input)
                .expect("rate")
                .most_likely,
            5.0
        );
    }

    /// Preserve repair precedence as a hard causal segment boundary.
    #[test]
    fn unmatched_repair_ends_direct_segment() {
        let direct = observation(ANCHOR_AT, 30.0);
        let mut repair = observation(ANCHOR_AT + 1.0, 120.0);
        repair.source_kind = FillTimingObservationSourceKind::RepairDerived;
        let observations = [direct, repair];
        let mut prediction = input(&observations);
        prediction.as_of = ANCHOR_AT + 1.0;
        assert_eq!(
            predict_fill_timing(prediction).state,
            FillTimingCapacityState::Unavailable
        );
    }
}
