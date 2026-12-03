#![forbid(unsafe_code)]

#[path = "generated_sailing_recommendation_request.rs"]
pub(crate) mod canonical_generated;

mod sailing_recommendations {
    pub(crate) use crate::canonical_generated as generated_request;
}

#[path = "sailing_chance.rs"]
mod sailing_chance;

use canonical_generated::{
    FillTimingCapacity, FillTimingCapacityConfidence, FillTimingCapacityModelVersion,
    FillTimingCapacityState, SailingAssessmentChance, SailingAssessmentChanceBasis,
    SailingAssessmentChanceDepletionRateRange, SailingAssessmentEligibilityReason,
    SailingAssessmentSpacesAtArrivalRange, TravelMode, TravelUncertainty,
    TravelUncertaintyModelVersion,
};
use sailing_chance::{
    CreateTravelUncertaintyInput, EstimateSailingChanceInput, FillTimingRateDistribution,
    SailingChanceEstimate, create_travel_uncertainty, estimate_sailing_chance,
};

/// Encode one binary64 value without decimal formatting ambiguity.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// Encode one nullable binary64 field.
fn optional_bits(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), bits)
}

/// Encode one nullable probability vector.
fn optional_vector(values: &[Option<f64>]) -> String {
    // encode each nullable probability in order
    values
        .iter()
        .map(|value| optional_bits(*value))
        .collect::<Vec<_>>()
        .join(",")
}

/// Encode one required probability vector.
fn required_vector(values: &[f64]) -> String {
    // encode each timing probability in order
    values
        .iter()
        .copied()
        .map(bits)
        .collect::<Vec<_>>()
        .join(",")
}

/// Encode one depletion range in canonical field order.
fn depletion_range(value: Option<&SailingAssessmentChanceDepletionRateRange>) -> String {
    value.map_or_else(
        || "null".to_owned(),
        |range| {
            [
                bits(range.minimum),
                bits(range.most_likely),
                bits(range.maximum),
            ]
            .join(",")
        },
    )
}

/// Encode one spaces range in canonical field order.
fn spaces_range(value: Option<&SailingAssessmentSpacesAtArrivalRange>) -> String {
    value.map_or_else(
        || "null".to_owned(),
        |range| [bits(range.minimum), bits(range.maximum)].join(","),
    )
}

/// Return the canonical chance basis literal.
fn basis(value: SailingAssessmentChanceBasis) -> &'static str {
    value.as_str()
}

/// Encode one chance result in generated response field order.
fn chance_line(name: &str, estimate: &SailingChanceEstimate) -> String {
    let SailingAssessmentChance {
        basis: chance_basis,
        capacity_probability,
        depletion_rate_range,
        forecast_full_probability,
        probabilities,
        timing_probabilities,
        ..
    } = &estimate.chance;
    [
        format!("chance:{name}"),
        basis(*chance_basis).to_owned(),
        optional_bits(*capacity_probability),
        depletion_range(depletion_rate_range.as_ref()),
        optional_bits(*forecast_full_probability),
        optional_vector(probabilities),
        required_vector(timing_probabilities),
        spaces_range(estimate.spaces_at_arrival_range.as_ref()),
    ]
    .join("|")
}

/// Construct the minimal generated capacity value consumed by this module.
fn capacity(state: FillTimingCapacityState) -> FillTimingCapacity {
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
        state,
    }
}

/// Construct one exact point travel prior.
fn point_uncertainty(arrival_at: f64) -> TravelUncertainty {
    TravelUncertainty {
        earliest_arrival_at: arrival_at,
        latest_arrival_at: arrival_at,
        model_version: TravelUncertaintyModelVersion::TriangularTravelV1,
        width_seconds: 0.0,
    }
}

/// Print the canonical TypeScript differential corpus.
fn main() {
    let uncertainty_cases = [
        (
            "drive-no-traffic",
            CreateTravelUncertaintyInput {
                duration_seconds: 600.0,
                mode: TravelMode::Drive,
                route_requested_at: 1_000.0,
                static_duration_seconds: Some(300.0),
                traffic_aware: false,
            },
        ),
        (
            "walk-traffic",
            CreateTravelUncertaintyInput {
                duration_seconds: 600.0,
                mode: TravelMode::Walk,
                route_requested_at: 1_000.0,
                static_duration_seconds: None,
                traffic_aware: true,
            },
        ),
        (
            "invalid",
            CreateTravelUncertaintyInput {
                duration_seconds: f64::NAN,
                mode: TravelMode::Walk,
                route_requested_at: f64::INFINITY,
                static_duration_seconds: Some(-1.0),
                traffic_aware: true,
            },
        ),
    ];
    // print every travel-time prior before chance cases
    for (name, input) in uncertainty_cases {
        let value = create_travel_uncertainty(input);
        println!(
            "uncertainty:{name}|{}|{}|{}|{}",
            bits(value.earliest_arrival_at),
            bits(value.latest_arrival_at),
            value.model_version.as_str(),
            bits(value.width_seconds),
        );
    }

    let point = point_uncertainty(1_060.0);
    let spread = create_travel_uncertainty(CreateTravelUncertaintyInput {
        duration_seconds: 600.0,
        mode: TravelMode::Drive,
        route_requested_at: 1_000.0,
        static_duration_seconds: Some(480.0),
        traffic_aware: true,
    });
    let available = capacity(FillTimingCapacityState::Available);
    let already_full = capacity(FillTimingCapacityState::AlreadyFull);
    let chance_cases = [
        (
            "ineligible",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: Some(&available),
                eligibility_reason: Some(SailingAssessmentEligibilityReason::Cancelled),
                forecast_full_probability: None,
                latest_arrival_at: 2_000.0,
                mode: TravelMode::Drive,
                rate_distribution: Some(FillTimingRateDistribution {
                    anchor_at: 1_000.0,
                    spaces_at_anchor: 2.0,
                    minimum: 1.0,
                    most_likely: 1.0,
                    maximum: 1.0,
                }),
                travel_uncertainty: &point,
            },
        ),
        (
            "already-full",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: Some(&already_full),
                eligibility_reason: None,
                forecast_full_probability: None,
                latest_arrival_at: 2_000.0,
                mode: TravelMode::Drive,
                rate_distribution: None,
                travel_uncertainty: &point,
            },
        ),
        (
            "walk",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: Some(&already_full),
                eligibility_reason: None,
                forecast_full_probability: Some(1.0),
                latest_arrival_at: 1_060.0,
                mode: TravelMode::Walk,
                rate_distribution: None,
                travel_uncertainty: &point,
            },
        ),
        (
            "unknown",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: None,
                eligibility_reason: None,
                forecast_full_probability: None,
                latest_arrival_at: 2_000.0,
                mode: TravelMode::Drive,
                rate_distribution: None,
                travel_uncertainty: &point,
            },
        ),
        (
            "forecast",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: None,
                eligibility_reason: None,
                forecast_full_probability: Some(0.25),
                latest_arrival_at: 1_060.0,
                mode: TravelMode::Drive,
                rate_distribution: None,
                travel_uncertainty: &point,
            },
        ),
        (
            "point-equal",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: Some(&available),
                eligibility_reason: None,
                forecast_full_probability: None,
                latest_arrival_at: 2_000.0,
                mode: TravelMode::Drive,
                rate_distribution: Some(FillTimingRateDistribution {
                    anchor_at: 1_000.0,
                    spaces_at_anchor: 1.0,
                    minimum: 1.0,
                    most_likely: 1.0,
                    maximum: 1.0,
                }),
                travel_uncertainty: &point,
            },
        ),
        (
            "point-above",
            EstimateSailingChanceInput {
                arrival_at: 1_060.0,
                capacity: Some(&available),
                eligibility_reason: None,
                forecast_full_probability: None,
                latest_arrival_at: 2_000.0,
                mode: TravelMode::Drive,
                rate_distribution: Some(FillTimingRateDistribution {
                    anchor_at: 1_000.0,
                    spaces_at_anchor: 2.0,
                    minimum: 1.0,
                    most_likely: 1.0,
                    maximum: 1.0,
                }),
                travel_uncertainty: &point,
            },
        ),
        (
            "triangular",
            EstimateSailingChanceInput {
                arrival_at: 1_600.0,
                capacity: Some(&available),
                eligibility_reason: None,
                forecast_full_probability: None,
                latest_arrival_at: 1_900.0,
                mode: TravelMode::Drive,
                rate_distribution: Some(FillTimingRateDistribution {
                    anchor_at: 1_300.0,
                    spaces_at_anchor: 20.0,
                    minimum: 1.0,
                    most_likely: 2.0,
                    maximum: 4.0,
                }),
                travel_uncertainty: &spread,
            },
        ),
    ];
    // print every result branch and strict depletion-rate boundary
    for (name, input) in chance_cases {
        println!("{}", chance_line(name, &estimate_sailing_chance(input)));
    }
}
