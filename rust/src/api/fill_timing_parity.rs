#![forbid(unsafe_code)]

#[path = "generated_sailing_recommendation_request.rs"]
pub(crate) mod canonical_generated;

mod sailing_recommendations {
    pub(crate) use crate::canonical_generated as generated_request;
}

#[path = "fill_timing.rs"]
mod fill_timing;
#[allow(
    dead_code,
    reason = "the standalone fill parity runner imports only the shared rate projection"
)]
#[path = "sailing_chance.rs"]
mod sailing_chance;

use canonical_generated::{
    FillTimingCapacity, FillTimingCapacityConfidence, FillTimingCapacityPriorKind,
    FillTimingCapacityState,
};
use fill_timing::{
    CapacityReportingState, FillTimingObservation, FillTimingObservationSourceKind,
    PredictFillTimingInput, get_fill_timing_rate_distribution, predict_fill_timing,
};
use sailing_chance::FillTimingRateDistribution;

const DEPARTURE_AT: f64 = 2_000_000_000.0;
const ANCHOR_AT: f64 = DEPARTURE_AT - 40.0 * 60.0;

/// Encode one binary64 value without decimal formatting ambiguity.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Encode one optional binary64 field.
fn optional_bits(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), bits)
}

/// Return the generated capacity state literal.
fn state(value: FillTimingCapacityState) -> &'static str {
    value.as_str()
}

/// Return the generated confidence literal.
fn confidence(value: FillTimingCapacityConfidence) -> &'static str {
    value.as_str()
}

/// Return the generated prior literal or null.
fn prior(value: Option<FillTimingCapacityPriorKind>) -> &'static str {
    value.map_or("null", FillTimingCapacityPriorKind::as_str)
}

/// Encode every generated capacity and causal rate field.
fn result_line(
    name: &str,
    capacity: &FillTimingCapacity,
    distribution: Option<FillTimingRateDistribution>,
) -> String {
    let (earliest, latest) = capacity
        .fill_range
        .as_ref()
        .map_or((None, None), |range| (range.earliest, range.latest));
    let (rate_maximum, rate_minimum, rate_most_likely, total_spaces) = capacity
        .projection
        .as_ref()
        .map_or((None, None, None, None), |projection| {
            (
                Some(projection.rate.maximum),
                Some(projection.rate.minimum),
                Some(projection.rate.most_likely),
                Some(projection.total_spaces),
            )
        });
    let (anchor_at, spaces_at_anchor, minimum, most_likely, maximum) =
        distribution.map_or((None, None, None, None, None), |distribution| {
            (
                Some(distribution.anchor_at),
                Some(distribution.spaces_at_anchor),
                Some(distribution.minimum),
                Some(distribution.most_likely),
                Some(distribution.maximum),
            )
        });
    [
        name.to_owned(),
        state(capacity.state).to_owned(),
        optional_bits(capacity.anchor_age_seconds),
        optional_bits(capacity.anchor_at),
        confidence(capacity.confidence).to_owned(),
        optional_bits(capacity.fill_at),
        optional_bits(earliest),
        optional_bits(latest),
        optional_bits(capacity.observed_spaces_at_anchor),
        optional_bits(capacity.predicted_spaces_at_arrival),
        prior(capacity.prior_kind).to_owned(),
        optional_bits(rate_maximum),
        optional_bits(rate_minimum),
        optional_bits(rate_most_likely),
        optional_bits(total_spaces),
        optional_bits(anchor_at),
        optional_bits(spaces_at_anchor),
        optional_bits(minimum),
        optional_bits(most_likely),
        optional_bits(maximum),
    ]
    .join("|")
}

/// Build one authoritative active observation.
fn observation(received_at: f64, drive_up_spaces: f64) -> FillTimingObservation {
    FillTimingObservation {
        allocation_group_id: Some(format!("group-{received_at}")),
        departure_time: DEPARTURE_AT,
        drive_up_displayed: true,
        drive_up_spaces: Some(drive_up_spaces),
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

/// Execute and print both exported functions for one causal fixture.
fn print_case(
    name: &str,
    arrival_at: f64,
    as_of: f64,
    departure_estimate: Option<f64>,
    observations: &[FillTimingObservation],
) {
    let capacity = predict_fill_timing(PredictFillTimingInput {
        arrival_at,
        as_of,
        departure_estimate,
        observations: observations.iter().collect(),
        projected_departure_at: DEPARTURE_AT,
    });
    let distribution = get_fill_timing_rate_distribution(PredictFillTimingInput {
        arrival_at,
        as_of,
        departure_estimate,
        observations: observations.iter().collect(),
        projected_departure_at: DEPARTURE_AT,
    });
    println!("{}", result_line(name, &capacity, distribution));
}

/// Print the canonical TypeScript differential corpus.
fn main() {
    let _unselected_reporting_states = [
        CapacityReportingState::InactiveAllOpen,
        CapacityReportingState::Hidden,
    ];
    print_case(
        "cold-zero-prior",
        DEPARTURE_AT - 20.0 * 60.0,
        ANCHOR_AT,
        Some(0.0),
        &[observation(ANCHOR_AT, 30.0)],
    );
    let anchor_twenty = DEPARTURE_AT - 20.0 * 60.0;
    print_case(
        "positive-departure",
        DEPARTURE_AT - 5.0 * 60.0,
        anchor_twenty,
        Some(10.0),
        &[observation(anchor_twenty, 30.0)],
    );
    let direct_zero = observation(ANCHOR_AT, 0.0);
    print_case(
        "direct-zero",
        ANCHOR_AT + 5.0 * 60.0,
        ANCHOR_AT,
        Some(0.0),
        &[observation(ANCHOR_AT - 60.0, 3.0), direct_zero.clone()],
    );
    let mut tied_repair = observation(ANCHOR_AT, 120.0);
    tied_repair.allocation_group_id = direct_zero.allocation_group_id.clone();
    tied_repair.poll_id = direct_zero.poll_id.clone();
    tied_repair.reporting_state_at_receipt = CapacityReportingState::Unknown;
    tied_repair.source_kind = FillTimingObservationSourceKind::RepairDerived;
    tied_repair.usable_for_fill_label = false;
    print_case(
        "tied-direct-authority",
        ANCHOR_AT + 5.0 * 60.0,
        ANCHOR_AT,
        Some(0.0),
        &[tied_repair, direct_zero],
    );
    print_case(
        "live-only",
        ANCHOR_AT + 5.0 * 60.0,
        ANCHOR_AT,
        Some(40.0),
        &[
            observation(ANCHOR_AT - 120.0, 40.0),
            observation(ANCHOR_AT - 60.0, 35.0),
            observation(ANCHOR_AT, 30.0),
        ],
    );
    print_case(
        "blended-live",
        DEPARTURE_AT - 20.0 * 60.0,
        ANCHOR_AT,
        Some(0.0),
        &[
            observation(ANCHOR_AT - 900.0, 60.0),
            observation(ANCHOR_AT - 600.0, 50.0),
            observation(ANCHOR_AT - 300.0, 40.0),
            observation(ANCHOR_AT, 30.0),
        ],
    );
    let predicted_anchor = DEPARTURE_AT - 10.0 * 60.0;
    print_case(
        "predicted-full",
        predicted_anchor + 120.0,
        predicted_anchor + 60.0,
        None,
        &[
            observation(predicted_anchor - 270.0, 10.0),
            observation(predicted_anchor - 120.0, 5.0),
            observation(predicted_anchor, 1.0),
        ],
    );
    let mut repair = observation(ANCHOR_AT + 1.0, 120.0);
    repair.source_kind = FillTimingObservationSourceKind::RepairDerived;
    print_case(
        "repair-boundary",
        ANCHOR_AT + 300.0,
        ANCHOR_AT + 1.0,
        Some(0.0),
        &[observation(ANCHOR_AT, 30.0), repair],
    );
    print_case(
        "stale",
        DEPARTURE_AT - 20.0 * 60.0,
        ANCHOR_AT + 181.0,
        Some(0.0),
        &[observation(ANCHOR_AT, 30.0)],
    );
    let mut invalid_projection = observation(ANCHOR_AT, 30.0);
    invalid_projection.max_space_count = Some(29.0);
    print_case(
        "invalid-projection",
        DEPARTURE_AT - 20.0 * 60.0,
        ANCHOR_AT,
        Some(0.0),
        &[invalid_projection],
    );
}
