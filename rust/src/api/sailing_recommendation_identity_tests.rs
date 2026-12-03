use super::super::sailing_recommendations::generated_request::*;
use super::*;
use crate::{
    contract::{CancellationReason, CrossingEstimate},
    jobs::forecast_live_crossing::ForecastLiveCrossing,
};

/// Return one exact direct-oracle fixture value.
fn fixture_value(name: &str) -> &'static str {
    include_str!("sailing_recommendation_identity_cases.tsv")
        .lines()
        .find_map(|line| line.split_once('\t').filter(|(key, _)| *key == name))
        .map(|(_, value)| value)
        .expect("fixture key")
}

/// Construct one complete forecast estimate used by material identity.
fn estimate() -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity: 8.0,
        factors: None,
        full_probability: Some(0.25),
        full_risk: None,
        reservable_capacity: None,
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// Construct the actual schedule representation mirrored by the TypeScript oracle.
fn schedule() -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: "2026-01-01".into(),
        key: "14-5-\"quoted\"".into(),
        mate_id: "5".into(),
        terminal_id: "14".into(),
        slots: vec![
            WsfPublicScheduleSlot {
                allows_passengers: true,
                allows_vehicles: false,
                arrival_time: Some(2_100.0),
                cancellation_reason: Some(CancellationReason::Tidal),
                crossing: Some(ForecastLiveCrossing {
                    arrival_id: "5".into(),
                    departure_delta: Some(-0.0),
                    departure_id: "14".into(),
                    departure_time: 2_000.0,
                    drive_up_capacity: LiveCrossingValue::Value(12.0),
                    capacity_report_updated_at: Some(Some(50.0)),
                    has_drive_up: LiveCrossingValue::Value(true),
                    has_reservations: LiveCrossingValue::Value(false),
                    is_cancelled: LiveCrossingValue::Value(true),
                    reservable_capacity: LiveCrossingValue::Null,
                    total_capacity: LiveCrossingValue::Value(100.0),
                    vessel_id: None,
                    vessel_name: None,
                }),
                estimate: Some(estimate()),
                estimate_capacity: None,
                has_passed: false,
                mate_id: "5".into(),
                time: 2_000.0,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "ONE".into(),
                    id: "vessel-1".into(),
                    name: "Vessel \"One\"".into(),
                    speed: 0.0,
                    tall_vehicle_capacity: 10.0,
                    vehicle_capacity: 100.0,
                    vessel_watch_url: String::new(),
                },
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "wuid-1".into(),
            },
            WsfPublicScheduleSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: None,
                estimate: None,
                estimate_capacity: None,
                has_passed: false,
                mate_id: "5".into(),
                time: f64::NAN,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "FB".into(),
                    id: "fallback".into(),
                    name: "Fallback".into(),
                    speed: 0.0,
                    tall_vehicle_capacity: 0.0,
                    vehicle_capacity: 80.0,
                    vessel_watch_url: String::new(),
                },
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "wuid-2".into(),
            },
        ],
        source_updated_at: None,
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Construct one capacity carrying the optional v2 projection.
fn projected_capacity() -> FillTimingCapacity {
    FillTimingCapacity {
        anchor_age_seconds: Some(5.0),
        anchor_at: Some(100.0),
        confidence: FillTimingCapacityConfidence::Low,
        fill_at: None,
        fill_range: None,
        model_version: FillTimingCapacityModelVersion::FillLinearV1,
        observed_spaces_at_anchor: Some(20.0),
        predicted_spaces_at_arrival: Some(10.0),
        prior_kind: Some(FillTimingCapacityPriorKind::ZeroPrior),
        projection: Some(FillTimingCapacityProjection {
            rate: FillTimingCapacityProjectionRate {
                maximum: 3.0,
                minimum: 1.0,
                most_likely: 2.0,
            },
            total_spaces: 100.0,
        }),
        state: FillTimingCapacityState::Available,
    }
}

/// Construct one selected sailing with a projected capacity extension.
fn recommended() -> RecommendedSailing {
    RecommendedSailing {
        sailing_id: Some("synthetic".into()),
        capacity: Some(projected_capacity()),
        meets_operator_advice: true,
        operator_advice_seconds: 1_200.0,
        operator_cutoff_seconds: 180.0,
        projected_departure_at: 2_000.0,
        scheduled_departure_at: 1_900.0,
        timing_assessment: RecommendedSailingTimingAssessment::Normal,
        vessel_name: "Synthetic".into(),
    }
}

/// Prove both material fingerprints match the actual TypeScript JSON arrays.
#[test]
fn revisions_match_typescript_json_stringify() {
    let schedule = schedule();
    assert_eq!(
        legacy_sailing_recommendation_revision(&schedule).expect("legacy revision"),
        fixture_value("legacy_revision")
    );
    assert_eq!(
        sailing_recommendation_revision(&schedule).expect("current revision"),
        fixture_value("current_revision")
    );
}

/// Prove watermark and Pacific service-day projection match the source oracle.
#[test]
fn source_identity_scalars_match_typescript() {
    assert_eq!(capacity_watermark(&schedule()), Some(50.0));
    assert_eq!(fixture_value("watermark"), "50");
    assert_eq!(
        recommendation_service_date(1_772_963_999.0).as_deref(),
        Ok(fixture_value("service_date_before"))
    );
    assert_eq!(
        recommendation_service_date(1_772_964_000.0).as_deref(),
        Ok(fixture_value("service_date_at"))
    );
}

/// Prove unavailable response fields retain present-null and present-empty values.
#[test]
fn unavailable_response_matches_generated_wire_contract() {
    let schedule = unavailable_recommendation(
        TravelMode::Drive,
        RecommendationFailureReason::ScheduleUnavailable,
        123.5,
    );
    let provider = unavailable_recommendation(
        TravelMode::Drive,
        RecommendationFailureReason::ProviderTimeout,
        123.5,
    );
    assert_eq!(
        schedule.outcome.result,
        RecommendationOutcomeResult::ScheduleUnavailable
    );
    assert_eq!(
        provider.outcome.result,
        RecommendationOutcomeResult::RoutingUnavailable
    );
    assert_eq!(schedule.sailing_assessments, Some(Vec::new()));
    assert_eq!(schedule.static_duration_seconds, Some(None));
    assert_eq!(schedule.traffic_delay_seconds, Some(None));
    assert_eq!(schedule.traffic_level, Some(None));
    assert_eq!(schedule.travel_uncertainty, Some(None));
    assert_eq!(schedule.valid_until, 123.5);
    assert_eq!(
        fixture_value("unavailable"),
        "schedule-unavailable,schedule-unavailable,true,true,true,true,true,0,123.5|provider-timeout,routing-unavailable,true,true,true,true,true,0,123.5"
    );
}

/// Prove v1 projection removes only forecast and capacity extensions.
#[test]
fn legacy_projection_removes_only_v2_nested_fields() {
    let outcome = RecommendationOutcome {
        reason: None,
        result: RecommendationOutcomeResult::Recommended,
        sailing: Some(recommended()),
        skipped: Vec::new(),
    };
    let mut response = unavailable_recommendation(
        TravelMode::Drive,
        RecommendationFailureReason::ProviderTimeout,
        900.0,
    );
    response.outcome = outcome.clone();
    response.buffer_outcome_bands = vec![BufferOutcomeBand {
        maximum_buffer_minutes: 60.0,
        minimum_buffer_minutes: 0.0,
        outcome,
    }];
    response.sailing_assessments = Some(vec![SailingAssessment {
        sailing_id: "synthetic".into(),
        capacity: Some(projected_capacity()),
        meets_operator_advice: true,
        operator_advice_seconds: 1_200.0,
        operator_cutoff_seconds: 180.0,
        projected_departure_at: 2_000.0,
        scheduled_departure_at: 1_900.0,
        timing_assessment: RecommendedSailingTimingAssessment::Normal,
        vessel_name: "Synthetic".into(),
        eligibility_reason: None,
        chance: SailingAssessmentChance {
            basis: SailingAssessmentChanceBasis::TimingAndCapacity,
            capacity_probability: Some(0.75),
            depletion_rate_range: Some(SailingAssessmentChanceDepletionRateRange {
                minimum: 1.0,
                most_likely: 2.0,
                maximum: 3.0,
            }),
            forecast_full_probability: Some(0.25),
            model_version: SailingAssessmentChanceModelVersion::JointTriangularV1,
            probabilities: vec![Some(0.75)],
            timing_probabilities: vec![1.0],
        },
        spaces_at_arrival_range: Some(SailingAssessmentSpacesAtArrivalRange {
            minimum: 10.0,
            maximum: 20.0,
        }),
    }]);
    let legacy = into_legacy_sailing_recommendation_response(response);
    assert!(
        legacy
            .outcome
            .sailing
            .as_ref()
            .and_then(|sailing| sailing.capacity.as_ref())
            .is_some_and(|capacity| capacity.projection.is_none())
    );
    assert!(
        legacy.buffer_outcome_bands[0]
            .outcome
            .sailing
            .as_ref()
            .and_then(|sailing| sailing.capacity.as_ref())
            .is_some_and(|capacity| capacity.projection.is_none())
    );
    let assessment = &legacy.sailing_assessments.as_ref().expect("present")[0];
    assert!(
        assessment
            .capacity
            .as_ref()
            .is_some_and(|capacity| capacity.projection.is_none())
    );
    assert_eq!(assessment.chance.forecast_full_probability, None);
    assert_eq!(assessment.chance.capacity_probability, Some(0.75));
    assert_eq!(fixture_value("legacy"), "false,false,false,false,0.75");
}
