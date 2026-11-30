//! Pure sailing selection and assessment computation from one frozen schedule snapshot.

use std::{cmp::Ordering, collections::BTreeSet};

use js_number_text::number_to_string;

use super::{
    sailing_chance::{
        EstimateSailingChanceInput, FillTimingRateDistribution, estimate_sailing_chance,
    },
    sailing_recommendations::generated_request::{
        BufferOutcomeBand, FillTimingCapacity, FillTimingCapacityState, RecommendationOutcome,
        RecommendationOutcomeResult, RecommendationOutcomeSkipped, RecommendedSailing,
        RecommendedSailingTimingAssessment, SailingAssessment, SailingAssessmentEligibilityReason,
        SailingSkipReason, TravelMode, TravelUncertainty,
    },
};
use crate::jobs::{
    wsf_capacity_projected_timing::{
        WsfCapacityProjectedTimingClock, WsfCapacityProjectedTimingError,
        wsf_capacity_projected_departure,
    },
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
    wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
};

#[path = "generated_boarding_rules.rs"]
mod generated_boarding_rules;

pub use generated_boarding_rules::{
    BOARDING_ROUTES_SOURCE_SHA256, BOARDING_RULES_SOURCE_SHA256, BoardingRule, boarding_rule,
    is_recommendation_direction,
};

/// Expose only the observation identity needed to isolate one directional sailing.
pub trait SailingRecommendationObservation {
    /// Return the exact scheduled departure epoch carried by this observation.
    fn departure_time(&self) -> f64;
}

/// Inputs passed to the separately owned fill-timing model.
pub struct FillTimingPredictionInput<'a, Observation> {
    pub arrival_at: f64,
    pub as_of: f64,
    pub departure_estimate: Option<f64>,
    pub observations: Vec<&'a Observation>,
    pub projected_departure_at: f64,
}

/// Preserve the fill-timing algorithm as a distinct typed compute owner.
pub trait SailingRecommendationCapacityModel<Observation> {
    type Error;

    /// Predict the capacity state used by sailing selection.
    fn predict_fill_timing(
        &mut self,
        input: FillTimingPredictionInput<'_, Observation>,
    ) -> Result<FillTimingCapacity, Self::Error>;

    /// Return the same causal rate distribution used by probability assessment.
    fn fill_timing_rate_distribution(
        &mut self,
        input: FillTimingPredictionInput<'_, Observation>,
    ) -> Result<Option<FillTimingRateDistribution>, Self::Error>;
}

/// Frozen inputs shared by band selection and neighboring-sailing assessment.
pub struct RecommendationCandidatesInput<'a, Observation> {
    pub arrival_at: f64,
    pub as_of: f64,
    pub mode: TravelMode,
    pub observations: &'a [Observation],
    pub schedule: &'a WsfPublicScheduleRecord,
}

/// Distinguish projection, fill-timing, and ECMAScript-number failures.
#[derive(Debug, PartialEq)]
pub enum SailingRecommendationComputeError<ClockError, CapacityError> {
    Projection(WsfCapacityProjectedTimingError<ClockError>),
    Capacity(CapacityError),
    Number(js_number_text::Error),
}

/// One candidate after timing and capacity are computed from the frozen snapshot.
struct Candidate<'a> {
    sailing_id: String,
    capacity: Option<FillTimingCapacity>,
    departed: bool,
    projected_departure_at: f64,
    slot: &'a WsfPublicScheduleSlot,
}

/// Build the fixed zero-through-sixty-minute outcome bands.
pub fn build_recommendation_bands<Observation, Clock, Capacity>(
    input: RecommendationCandidatesInput<'_, Observation>,
    include_forecast: bool,
    clock: &mut Clock,
    capacity_model: &mut Capacity,
) -> Result<Vec<BufferOutcomeBand>, SailingRecommendationComputeError<Clock::Error, Capacity::Error>>
where
    Observation: SailingRecommendationObservation,
    Clock: WsfCapacityProjectedTimingClock,
    Capacity: SailingRecommendationCapacityModel<Observation>,
{
    let Some(rule) = boarding_rule(
        &input.schedule.terminal_id,
        &input.schedule.mate_id,
        input.mode,
    ) else {
        return Ok(Vec::new());
    };
    let candidates = recommendation_candidates(&input, clock, capacity_model)?;
    let mut bands: Vec<BufferOutcomeBand> = Vec::new();
    // exhaust the same fixed integer buffer domain without another provider call
    for buffer_minutes in 0..=60 {
        let mut skipped = Vec::new();
        let mut selected = None;
        let mut capacity_fallback = None;
        // choose the earliest eligible projected departure
        for candidate in &candidates {
            let forecast_full_probability = candidate
                .slot
                .estimate
                .as_ref()
                .and_then(|estimate| estimate.full_probability);
            let has_forecast = include_forecast
                && forecast_full_probability
                    .is_some_and(|value| value.is_finite() && (0.0..=1.0).contains(&value));
            let reason = rejection_reason(
                candidate,
                input.mode,
                input.arrival_at,
                f64::from(buffer_minutes),
                rule,
            );
            // retain sanitized explanations for every rejected sailing
            if let Some(reason) = reason {
                skipped.push(RecommendationOutcomeSkipped {
                    departure_at: candidate.slot.time,
                    reason,
                });
                continue;
            }
            let meets_operator_advice =
                input.arrival_at <= candidate.projected_departure_at - rule.advisory_seconds;
            let outcome =
                RecommendationOutcome {
                    reason: None,
                    result: if candidate.capacity.as_ref().is_some_and(|capacity| {
                        capacity.state == FillTimingCapacityState::Unavailable
                    }) || !meets_operator_advice
                    {
                        RecommendationOutcomeResult::TimingOnly
                    } else {
                        RecommendationOutcomeResult::Recommended
                    },
                    sailing: Some(recommended_sailing(candidate, meets_operator_advice, rule)),
                    skipped: skipped.clone(),
                };
            // retain uncertain driver capacity only when no stronger selection exists
            if input.mode == TravelMode::Drive
                && candidate
                    .capacity
                    .as_ref()
                    .is_some_and(|capacity| capacity.state == FillTimingCapacityState::Unavailable)
                && !has_forecast
            {
                if capacity_fallback.is_none() {
                    capacity_fallback = Some(outcome);
                }
                skipped.push(RecommendationOutcomeSkipped {
                    departure_at: candidate.slot.time,
                    reason: SailingSkipReason::CapacityUnavailable,
                });
                continue;
            }
            selected = Some(outcome);
            capacity_fallback = None;
            break;
        }
        let outcome = selected
            .or(capacity_fallback)
            .unwrap_or(RecommendationOutcome {
                reason: None,
                result: RecommendationOutcomeResult::NoCatchableSailing,
                sailing: None,
                skipped,
            });
        let maximum = f64::from(buffer_minutes);
        // compress adjacent outcomes with JavaScript JSON number semantics
        if let Some(previous) = bands.last_mut()
            && outcomes_json_equivalent(&previous.outcome, &outcome)
        {
            previous.maximum_buffer_minutes = maximum;
        } else {
            bands.push(BufferOutcomeBand {
                maximum_buffer_minutes: maximum,
                minimum_buffer_minutes: maximum,
                outcome,
            });
        }
    }
    Ok(bands)
}

/// Build only assessments reachable from selected bands and their immediate neighbors.
pub fn build_sailing_assessments<Observation, Clock, Capacity>(
    input: RecommendationCandidatesInput<'_, Observation>,
    bands: &[BufferOutcomeBand],
    include_forecast: bool,
    travel_uncertainty: &TravelUncertainty,
    clock: &mut Clock,
    capacity_model: &mut Capacity,
) -> Result<Vec<SailingAssessment>, SailingRecommendationComputeError<Clock::Error, Capacity::Error>>
where
    Observation: SailingRecommendationObservation,
    Clock: WsfCapacityProjectedTimingClock,
    Capacity: SailingRecommendationCapacityModel<Observation>,
{
    let Some(rule) = boarding_rule(
        &input.schedule.terminal_id,
        &input.schedule.mate_id,
        input.mode,
    ) else {
        return Ok(Vec::new());
    };
    let candidates = recommendation_candidates(&input, clock, capacity_model)?;
    let mut included = BTreeSet::new();
    // include every selected sailing and its immediate chronological neighbors
    for band in bands {
        let mut center = if let Some(selected) = band.outcome.sailing.as_ref() {
            selected.sailing_id.as_ref().and_then(|sailing_id| {
                candidates
                    .iter()
                    .position(|candidate| &candidate.sailing_id == sailing_id)
            })
        } else {
            let threshold = input.arrival_at + band.minimum_buffer_minutes * 60.0;
            candidates
                .iter()
                .position(|candidate| candidate.projected_departure_at >= threshold)
        };
        // keep the final sailing visible when every remaining departure is too early
        if center.is_none() && !candidates.is_empty() {
            center = Some(candidates.len() - 1);
        }
        // bound each context to the three requested sailings
        if let Some(center) = center {
            for offset in -1_isize..=1 {
                let index = center as isize + offset;
                // omit nonexistent neighbors instead of fabricating a sailing
                if index >= 0 && (index as usize) < candidates.len() {
                    included.insert(index as usize);
                }
            }
        }
    }
    let mut assessments = Vec::with_capacity(included.len());
    // preserve candidate chronology in the response
    for index in included {
        let candidate = &candidates[index];
        let eligibility_reason = structural_eligibility_reason(candidate, input.mode);
        let observations = matching_observations(input.observations, candidate.slot.time);
        let rate_distribution = if input.mode == TravelMode::Drive && eligibility_reason.is_none() {
            capacity_model
                .fill_timing_rate_distribution(FillTimingPredictionInput {
                    arrival_at: input.arrival_at,
                    as_of: input.as_of,
                    departure_estimate: candidate
                        .slot
                        .estimate
                        .as_ref()
                        .map(|estimate| estimate.drive_up_capacity),
                    observations,
                    projected_departure_at: candidate.projected_departure_at,
                })
                .map_err(SailingRecommendationComputeError::Capacity)?
        } else {
            None
        };
        let meets_operator_advice =
            input.arrival_at <= candidate.projected_departure_at - rule.advisory_seconds;
        let forecast_full_probability = if include_forecast {
            candidate
                .slot
                .estimate
                .as_ref()
                .and_then(|estimate| estimate.full_probability)
        } else {
            None
        };
        let estimate = estimate_sailing_chance(EstimateSailingChanceInput {
            arrival_at: input.arrival_at,
            capacity: candidate.capacity.as_ref(),
            eligibility_reason,
            forecast_full_probability,
            latest_arrival_at: candidate.projected_departure_at - rule.cutoff_seconds,
            mode: input.mode,
            rate_distribution,
            travel_uncertainty,
        });
        assessments.push(SailingAssessment {
            sailing_id: candidate.sailing_id.clone(),
            capacity: if eligibility_reason.is_none() {
                candidate.capacity.clone()
            } else {
                None
            },
            meets_operator_advice,
            operator_advice_seconds: rule.advisory_seconds,
            operator_cutoff_seconds: rule.cutoff_seconds,
            projected_departure_at: candidate.projected_departure_at,
            scheduled_departure_at: candidate.slot.time,
            timing_assessment: if meets_operator_advice {
                RecommendedSailingTimingAssessment::Normal
            } else {
                RecommendedSailingTimingAssessment::Tight
            },
            vessel_name: vessel_name(candidate.slot).to_owned(),
            eligibility_reason,
            chance: estimate.chance,
            spaces_at_arrival_range: estimate.spaces_at_arrival_range,
        });
    }
    Ok(assessments)
}

/// Compute the shared causal candidates before response selection.
fn recommendation_candidates<'a, Observation, Clock, Capacity>(
    input: &RecommendationCandidatesInput<'a, Observation>,
    clock: &mut Clock,
    capacity_model: &mut Capacity,
) -> Result<Vec<Candidate<'a>>, SailingRecommendationComputeError<Clock::Error, Capacity::Error>>
where
    Observation: SailingRecommendationObservation,
    Clock: WsfCapacityProjectedTimingClock,
    Capacity: SailingRecommendationCapacityModel<Observation>,
{
    let mut candidates = Vec::with_capacity(input.schedule.slots.len());
    // project every slot against the same frozen schedule snapshot
    for (index, slot) in input.schedule.slots.iter().enumerate() {
        let projected_departure_at = wsf_capacity_projected_departure(input.schedule, slot, clock)
            .map_err(SailingRecommendationComputeError::Projection)?;
        let capacity = if input.mode == TravelMode::Drive {
            Some(
                capacity_model
                    .predict_fill_timing(FillTimingPredictionInput {
                        arrival_at: input.arrival_at,
                        as_of: input.as_of,
                        departure_estimate: slot
                            .estimate
                            .as_ref()
                            .map(|estimate| estimate.drive_up_capacity),
                        observations: matching_observations(input.observations, slot.time),
                        projected_departure_at,
                    })
                    .map_err(SailingRecommendationComputeError::Capacity)?,
            )
        } else {
            None
        };
        let time =
            number_to_string(slot.time).map_err(SailingRecommendationComputeError::Number)?;
        candidates.push(Candidate {
            sailing_id: format!(
                "{}:{}:{}:{}",
                input.schedule.key,
                time.as_str(),
                vessel_id(slot),
                index
            ),
            capacity,
            departed: has_departed(slot, projected_departure_at, input.as_of),
            projected_departure_at,
            slot,
        });
    }
    // preserve stable JavaScript sort behavior when the comparator is NaN
    candidates.sort_by(|left, right| {
        left.projected_departure_at
            .partial_cmp(&right.projected_departure_at)
            .unwrap_or(Ordering::Equal)
    });
    Ok(candidates)
}

/// Select only observations belonging to one exact scheduled sailing.
fn matching_observations<Observation: SailingRecommendationObservation>(
    observations: &[Observation],
    departure_time: f64,
) -> Vec<&Observation> {
    observations
        .iter()
        .filter(|observation| observation.departure_time() == departure_time)
        .collect()
}

/// Reject only a confirmed departure or elapsed projected sailing.
fn has_departed(slot: &WsfPublicScheduleSlot, projected: f64, as_of: f64) -> bool {
    let (scheduled_departure_time, gps_scheduled_departure_time, departed_time, is_at_dock) =
        match &slot.vessel {
            WsfScheduleSlotVessel::Cached(vessel) => (
                vessel.scheduled_departure_time,
                vessel
                    .gps_delay
                    .as_ref()
                    .map(|delay| delay.signals.scheduled_departure_time),
                vessel.departed_time,
                vessel.is_at_dock,
            ),
            WsfScheduleSlotVessel::Fallback { .. } => (None, None, None, None),
        };
    let matching_live_leg = scheduled_departure_time
        .or(gps_scheduled_departure_time)
        .is_some_and(|scheduled| scheduled == slot.time);
    let observed_departure =
        matching_live_leg && valid_departure_observation(departed_time, slot.time, as_of);
    let left_dock = matching_live_leg
        && is_at_dock == Some(false)
        && (!departed_time.is_some_and(f64::is_finite) || observed_departure);
    let recorded_departure = slot.crossing.as_ref().is_some_and(|crossing| {
        valid_departure_observation(
            crossing.departure_delta.map(|delta| slot.time + delta),
            slot.time,
            as_of,
        )
    });
    observed_departure || left_dock || recorded_departure || projected <= as_of
}

/// Validate a departure observation against its exact scheduled sailing.
fn valid_departure_observation(
    departed_time: Option<f64>,
    scheduled_time: f64,
    observed_at: f64,
) -> bool {
    departed_time.is_some_and(|departed| {
        departed.is_finite()
            && departed > 0.0
            && departed >= scheduled_time - 300.0
            && departed <= observed_at
    })
}

/// Determine one sailing rejection before response construction.
fn rejection_reason(
    candidate: &Candidate<'_>,
    mode: TravelMode,
    arrival_at: f64,
    buffer_minutes: f64,
    rule: BoardingRule,
) -> Option<SailingSkipReason> {
    let slot = candidate.slot;
    // cancellations are never eligible
    if slot
        .crossing
        .as_ref()
        .is_some_and(|crossing| crossing.is_cancelled.is_truthy())
        || slot.cancellation_reason.is_some()
    {
        return Some(SailingSkipReason::Cancelled);
    }
    // ignore confirmed or elapsed departures
    if candidate.departed {
        return Some(SailingSkipReason::Departed);
    }
    // require the matching boarding category
    if if mode == TravelMode::Drive {
        !slot.allows_vehicles
    } else {
        !slot.allows_passengers
    } {
        return Some(SailingSkipReason::ModeIneligible);
    }
    // apply only the separate departure-readiness boundary
    if arrival_at + buffer_minutes * 60.0 > candidate.projected_departure_at - rule.cutoff_seconds {
        return Some(SailingSkipReason::TooLate);
    }
    // known vehicle fullness does not affect non-drivers
    if mode == TravelMode::Drive
        && candidate
            .capacity
            .as_ref()
            .is_some_and(|capacity| capacity.predicted_spaces_at_arrival == Some(0.0))
    {
        return Some(SailingSkipReason::DriveUpFull);
    }
    None
}

/// Return structural eligibility for probability assessment.
fn structural_eligibility_reason(
    candidate: &Candidate<'_>,
    mode: TravelMode,
) -> Option<SailingAssessmentEligibilityReason> {
    let slot = candidate.slot;
    // cancellations remain impossible under any uncertainty sample
    if slot
        .crossing
        .as_ref()
        .is_some_and(|crossing| crossing.is_cancelled.is_truthy())
        || slot.cancellation_reason.is_some()
    {
        return Some(SailingAssessmentEligibilityReason::Cancelled);
    }
    // confirmed departures cannot be boarded now
    if candidate.departed {
        return Some(SailingAssessmentEligibilityReason::Departed);
    }
    // preserve the matching boarding category
    if if mode == TravelMode::Drive {
        !slot.allows_vehicles
    } else {
        !slot.allows_passengers
    } {
        return Some(SailingAssessmentEligibilityReason::ModeIneligible);
    }
    None
}

/// Construct one selected sailing from canonical generated response types.
fn recommended_sailing(
    candidate: &Candidate<'_>,
    meets_operator_advice: bool,
    rule: BoardingRule,
) -> RecommendedSailing {
    RecommendedSailing {
        sailing_id: Some(candidate.sailing_id.clone()),
        capacity: candidate.capacity.clone(),
        meets_operator_advice,
        operator_advice_seconds: rule.advisory_seconds,
        operator_cutoff_seconds: rule.cutoff_seconds,
        projected_departure_at: candidate.projected_departure_at,
        scheduled_departure_at: candidate.slot.time,
        timing_assessment: if meets_operator_advice {
            RecommendedSailingTimingAssessment::Normal
        } else {
            RecommendedSailingTimingAssessment::Tight
        },
        vessel_name: vessel_name(candidate.slot).to_owned(),
    }
}

/// Return the exact vessel identity from either schedule representation.
fn vessel_id(slot: &WsfPublicScheduleSlot) -> &str {
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.id,
        WsfScheduleSlotVessel::Fallback { id, .. } => id,
    }
}

/// Return the exact vessel name from either schedule representation.
fn vessel_name(slot: &WsfPublicScheduleSlot) -> &str {
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.name,
        WsfScheduleSlotVessel::Fallback { name, .. } => name,
    }
}

/// Compare one JSON number after JavaScript converts nonfinite values to null.
fn json_number_equivalent(left: f64, right: f64) -> bool {
    (!left.is_finite() && !right.is_finite()) || left == right
}

/// Compare nullable JSON number fields.
fn optional_number_equivalent(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => json_number_equivalent(left, right),
        (None, None) => true,
        _ => false,
    }
}

/// Compare fill-timing capacity using JSON serialization semantics.
fn capacities_json_equivalent(left: &FillTimingCapacity, right: &FillTimingCapacity) -> bool {
    optional_number_equivalent(left.anchor_age_seconds, right.anchor_age_seconds)
        && optional_number_equivalent(left.anchor_at, right.anchor_at)
        && left.confidence == right.confidence
        && optional_number_equivalent(left.fill_at, right.fill_at)
        && match (&left.fill_range, &right.fill_range) {
            (Some(left), Some(right)) => {
                optional_number_equivalent(left.earliest, right.earliest)
                    && optional_number_equivalent(left.latest, right.latest)
            }
            (None, None) => true,
            _ => false,
        }
        && left.model_version == right.model_version
        && optional_number_equivalent(
            left.observed_spaces_at_anchor,
            right.observed_spaces_at_anchor,
        )
        && optional_number_equivalent(
            left.predicted_spaces_at_arrival,
            right.predicted_spaces_at_arrival,
        )
        && left.prior_kind == right.prior_kind
        && match (&left.projection, &right.projection) {
            (Some(left), Some(right)) => {
                json_number_equivalent(left.rate.maximum, right.rate.maximum)
                    && json_number_equivalent(left.rate.minimum, right.rate.minimum)
                    && json_number_equivalent(left.rate.most_likely, right.rate.most_likely)
                    && json_number_equivalent(left.total_spaces, right.total_spaces)
            }
            (None, None) => true,
            _ => false,
        }
        && left.state == right.state
}

/// Compare generated outcomes exactly as `JSON.stringify` does for compression.
fn outcomes_json_equivalent(left: &RecommendationOutcome, right: &RecommendationOutcome) -> bool {
    left.reason == right.reason
        && left.result == right.result
        && match (&left.sailing, &right.sailing) {
            (Some(left), Some(right)) => {
                left.sailing_id == right.sailing_id
                    && match (&left.capacity, &right.capacity) {
                        (Some(left), Some(right)) => capacities_json_equivalent(left, right),
                        (None, None) => true,
                        _ => false,
                    }
                    && left.meets_operator_advice == right.meets_operator_advice
                    && json_number_equivalent(
                        left.operator_advice_seconds,
                        right.operator_advice_seconds,
                    )
                    && json_number_equivalent(
                        left.operator_cutoff_seconds,
                        right.operator_cutoff_seconds,
                    )
                    && json_number_equivalent(
                        left.projected_departure_at,
                        right.projected_departure_at,
                    )
                    && json_number_equivalent(
                        left.scheduled_departure_at,
                        right.scheduled_departure_at,
                    )
                    && left.timing_assessment == right.timing_assessment
                    && left.vessel_name == right.vessel_name
            }
            (None, None) => true,
            _ => false,
        }
        && left.skipped.len() == right.skipped.len()
        && left
            .skipped
            .iter()
            .zip(&right.skipped)
            .all(|(left, right)| {
                json_number_equivalent(left.departure_at, right.departure_at)
                    && left.reason == right.reason
            })
}

#[cfg(test)]
#[path = "sailing_recommendation_compute_tests.rs"]
mod tests;
