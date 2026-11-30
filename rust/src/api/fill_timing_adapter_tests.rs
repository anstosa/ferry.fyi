use core::convert::Infallible;

use super::*;
use crate::{
    api::{
        sailing_recommendation_compute::{
            RecommendationCandidatesInput, build_recommendation_bands, build_sailing_assessments,
        },
        sailing_recommendations::generated_request::{
            FillTimingCapacityPriorKind, FillTimingCapacityState, RecommendationOutcomeResult,
            TravelMode, TravelUncertainty, TravelUncertaintyModelVersion,
        },
    },
    contract::CrossingEstimate,
    jobs::{
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

const DEPARTURE_AT: f64 = 2_000_000_000.0;
const ANCHOR_AT: f64 = DEPARTURE_AT - 40.0 * 60.0;

/// Deterministic Pacific clock for the actual fallback-vessel projection.
struct Clock;

impl WsfCapacityProjectedTimingClock for Clock {
    type Error = Infallible;
    type PacificServiceDate = &'static str;

    /// Keep the fixture clock at the causal capacity snapshot.
    fn local_now_seconds(&mut self) -> f64 {
        ANCHOR_AT
    }

    /// Map the schedule and clock to the same service day.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        Ok("2033-05-18")
    }
}

/// Construct the actual cold-start fill observation from the TypeScript fixture.
fn observation() -> FillTimingObservation {
    FillTimingObservation {
        allocation_group_id: Some("group-anchor".to_owned()),
        departure_time: DEPARTURE_AT,
        drive_up_displayed: true,
        drive_up_spaces: Some(30.0),
        is_cancelled: false,
        max_space_count: Some(120.0),
        poll_id: Some("poll-anchor".to_owned()),
        received_at: ANCHOR_AT,
        reporting_state_at_receipt: crate::api::fill_timing::CapacityReportingState::Active,
        source_kind: crate::api::fill_timing::FillTimingObservationSourceKind::WsfDirect,
        usable_for_fill_label: true,
        vessel_id: Some("15".to_owned()),
    }
}

/// Construct one future vehicle sailing with the TypeScript zero departure prior.
fn slot() -> WsfPublicScheduleSlot {
    WsfPublicScheduleSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: Some(CrossingEstimate {
            confidence: None,
            drive_up_capacity: 0.0,
            factors: None,
            full_probability: None,
            full_risk: None,
            reservable_capacity: None,
            route_class: None,
            sample_size: None,
            source: None,
        }),
        estimate_capacity: None,
        has_passed: false,
        mate_id: "5".into(),
        time: DEPARTURE_AT,
        vessel: WsfScheduleSlotVessel::Fallback {
            abbreviation: "SYN".into(),
            id: "15".into(),
            name: "Fixture Vessel".into(),
            speed: 0.0,
            tall_vehicle_capacity: 0.0,
            vehicle_capacity: 120.0,
            vessel_watch_url: String::new(),
        },
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: "wuid-cold-start".into(),
    }
}

/// Construct one canonical domestic schedule around the actual source slot.
fn schedule() -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: "2033-05-18".into(),
        key: "14-5-2033-05-18".into(),
        mate_id: "5".into(),
        terminal_id: "14".into(),
        slots: vec![slot()],
        source_updated_at: Some(Some(ANCHOR_AT)),
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Borrow the same frozen actual schedule and capacity snapshot for each stage.
fn input<'a>(
    schedule: &'a WsfPublicScheduleRecord,
    observations: &'a [FillTimingObservation],
) -> RecommendationCandidatesInput<'a, FillTimingObservation> {
    RecommendationCandidatesInput {
        arrival_at: DEPARTURE_AT - 20.0 * 60.0,
        as_of: ANCHOR_AT,
        mode: TravelMode::Drive,
        observations,
        schedule,
    }
}

/// Prove the real fill model drives both actual selection and probability assessment.
#[test]
fn actual_fill_model_composes_through_bands_and_assessments() {
    let schedule = schedule();
    let observations = [observation()];
    let mut band_clock = Clock;
    let mut band_model = FillTimingModel;
    let bands = build_recommendation_bands(
        input(&schedule, &observations),
        true,
        &mut band_clock,
        &mut band_model,
    )
    .expect("actual band selection");
    let selected = bands[0].outcome.sailing.as_ref().expect("selected sailing");
    let capacity = selected.capacity.as_ref().expect("driver capacity");
    assert_eq!(
        bands[0].outcome.result,
        RecommendationOutcomeResult::Recommended
    );
    assert_eq!(capacity.state, FillTimingCapacityState::Available);
    assert_eq!(capacity.fill_at, Some(DEPARTURE_AT - 10.0 * 60.0));
    assert_eq!(capacity.predicted_spaces_at_arrival, Some(10.0));
    assert_eq!(
        capacity.prior_kind,
        Some(FillTimingCapacityPriorKind::ZeroPrior)
    );
    let projection = capacity.projection.as_ref().expect("capacity projection");
    assert_eq!(projection.rate.minimum, 0.5);
    assert_eq!(projection.rate.most_likely, 1.0);
    assert_eq!(projection.rate.maximum, 1.5);

    let uncertainty = TravelUncertainty {
        earliest_arrival_at: DEPARTURE_AT - 20.0 * 60.0,
        latest_arrival_at: DEPARTURE_AT - 20.0 * 60.0,
        model_version: TravelUncertaintyModelVersion::TriangularTravelV1,
        width_seconds: 0.0,
    };
    let mut assessment_clock = Clock;
    let mut assessment_model = FillTimingModel;
    let assessments = build_sailing_assessments(
        input(&schedule, &observations),
        &bands,
        true,
        &uncertainty,
        &mut assessment_clock,
        &mut assessment_model,
    )
    .expect("actual probability assessment");
    assert_eq!(assessments.len(), 1);
    let assessment = &assessments[0];
    assert_eq!(assessment.capacity.as_ref(), Some(capacity));
    assert_eq!(assessment.chance.capacity_probability, Some(1.0));
    assert_eq!(assessment.chance.probabilities[0], Some(1.0));
    assert_eq!(
        assessment
            .chance
            .depletion_rate_range
            .as_ref()
            .map(|rate| rate.minimum),
        Some(0.5)
    );
    assert_eq!(
        assessment.spaces_at_arrival_range,
        Some(
            crate::api::sailing_recommendations::generated_request::SailingAssessmentSpacesAtArrivalRange {
                minimum: 0.0,
                maximum: 20.0,
            }
        )
    );
}
