use std::convert::Infallible;

use super::super::sailing_recommendations::generated_request::{
    FillTimingCapacityConfidence, FillTimingCapacityModelVersion, TravelUncertaintyModelVersion,
};
use super::*;
use crate::{contract::CrossingEstimate, jobs::wsf_schedule_pair_refresh::WsfScheduleSlotVessel};

/// One inert observation used to prove exact sailing filtering.
#[derive(Clone, Copy)]
struct Observation {
    departure_time: f64,
}

impl SailingRecommendationObservation for Observation {
    /// Return the fixture's exact scheduled departure.
    fn departure_time(&self) -> f64 {
        self.departure_time
    }
}

/// Deterministic Pacific clock for future fallback-vessel fixtures.
struct Clock;

impl WsfCapacityProjectedTimingClock for Clock {
    type Error = Infallible;
    type PacificServiceDate = &'static str;

    /// Keep every fixture on one current service day.
    fn local_now_seconds(&mut self) -> f64 {
        900.0
    }

    /// Map every fixture epoch to the same service date.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        Ok("2026-01-01")
    }
}

/// Deterministic typed substitute for the separately owned fill-timing model.
#[derive(Default)]
struct CapacityModel {
    predict_calls: usize,
    rate_calls: usize,
}

impl SailingRecommendationCapacityModel<Observation> for CapacityModel {
    type Error = Infallible;

    /// Return unavailable capacity for the first sailing and available capacity later.
    fn predict_fill_timing(
        &mut self,
        input: FillTimingPredictionInput<'_, Observation>,
    ) -> Result<FillTimingCapacity, Self::Error> {
        self.predict_calls += 1;
        assert!(
            input
                .observations
                .iter()
                .all(|observation| observation.departure_time == input.projected_departure_at)
        );
        Ok(capacity(if input.projected_departure_at == 2_000.0 {
            FillTimingCapacityState::Unavailable
        } else {
            FillTimingCapacityState::Available
        }))
    }

    /// Return one transparent rate distribution for assessment tests.
    fn fill_timing_rate_distribution(
        &mut self,
        input: FillTimingPredictionInput<'_, Observation>,
    ) -> Result<Option<FillTimingRateDistribution>, Self::Error> {
        self.rate_calls += 1;
        Ok(Some(FillTimingRateDistribution {
            anchor_at: input.as_of,
            spaces_at_anchor: 20.0,
            minimum: 1.0,
            most_likely: 2.0,
            maximum: 3.0,
        }))
    }
}

/// Construct one canonical fill-timing response state.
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

/// Construct one complete optional forecast projection.
fn estimate(full_probability: Option<f64>) -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity: 5.0,
        factors: None,
        full_probability,
        full_risk: None,
        reservable_capacity: None,
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// Construct one future slot without any live departure observation.
fn slot(time: f64, estimate: Option<CrossingEstimate>) -> WsfPublicScheduleSlot {
    WsfPublicScheduleSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate,
        estimate_capacity: None,
        has_passed: false,
        mate_id: "5".into(),
        time,
        vessel: WsfScheduleSlotVessel::Fallback {
            abbreviation: "SYN".into(),
            id: format!("vessel-{time}"),
            name: format!("Vessel {time}"),
            speed: 0.0,
            tall_vehicle_capacity: 0.0,
            vehicle_capacity: 100.0,
            vessel_watch_url: String::new(),
        },
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: format!("wuid-{time}"),
    }
}

/// Construct one domestic directional schedule.
fn schedule(slots: Vec<WsfPublicScheduleSlot>) -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: "2026-01-01".into(),
        key: "14-5-2026-01-01".into(),
        mate_id: "5".into(),
        terminal_id: "14".into(),
        slots,
        source_updated_at: Some(Some(900.0)),
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Borrow one standard input over observations matching each fixture sailing.
fn input<'a>(
    schedule: &'a WsfPublicScheduleRecord,
    observations: &'a [Observation],
    mode: TravelMode,
) -> RecommendationCandidatesInput<'a, Observation> {
    RecommendationCandidatesInput {
        arrival_at: 1_000.0,
        as_of: 900.0,
        mode,
        observations,
        schedule,
    }
}

/// Encode one Rust band family in the exact differential fixture shape.
fn band_rows(name: &str, bands: &[BufferOutcomeBand]) -> Vec<String> {
    bands
        .iter()
        .map(|band| {
            let sailing_id = band
                .outcome
                .sailing
                .as_ref()
                .and_then(|sailing| sailing.sailing_id.as_deref())
                .unwrap_or("-");
            let capacity = match band.outcome.sailing.as_ref() {
                Some(sailing) => sailing
                    .capacity
                    .as_ref()
                    .map(|capacity| capacity.state.as_str())
                    .unwrap_or("null"),
                None => "-",
            };
            let skipped = if band.outcome.skipped.is_empty() {
                "-".to_owned()
            } else {
                band.outcome
                    .skipped
                    .iter()
                    .map(|entry| format!("{}:{}", entry.departure_at, entry.reason.as_str()))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            format!(
                "{name}\t{}\t{}\t{}\t{sailing_id}\t{capacity}\t{skipped}",
                band.minimum_buffer_minutes,
                band.maximum_buffer_minutes,
                band.outcome.result.as_str(),
            )
        })
        .collect()
}

/// Prove the generated boarding policy preserves direction, mode, and provenance.
#[test]
fn generated_boarding_rules_match_canonical_policy() {
    let drive = boarding_rule("14", "5", TravelMode::Drive).expect("domestic drive rule");
    let bicycle = boarding_rule("14", "5", TravelMode::Bicycle).expect("domestic bicycle rule");
    assert_eq!(drive.advisory_seconds, 1_200.0);
    assert_eq!(drive.cutoff_seconds, 180.0);
    assert_eq!(drive.verified_at, "2026-10-03");
    assert!(drive.source_url.ends_with("/first-time-riders"));
    assert!(bicycle.source_url.ends_with("/bicycles"));
    assert!(!is_recommendation_direction("14", "14"));
    assert!(boarding_rule("14", "999", TravelMode::Walk).is_none());
    assert_eq!(BOARDING_RULES_SOURCE_SHA256.len(), 64);
    assert_eq!(BOARDING_ROUTES_SOURCE_SHA256.len(), 64);
}

/// Prove uncertain vehicle capacity falls through to the first stronger sailing.
#[test]
fn bands_retain_capacity_fallback_but_select_stronger_candidate() {
    let schedule = schedule(vec![slot(2_000.0, None), slot(2_600.0, None)]);
    let observations = [
        Observation {
            departure_time: 2_000.0,
        },
        Observation {
            departure_time: 2_600.0,
        },
    ];
    let mut clock = Clock;
    let mut model = CapacityModel::default();
    let bands = build_recommendation_bands(
        input(&schedule, &observations, TravelMode::Drive),
        true,
        &mut clock,
        &mut model,
    )
    .expect("selection succeeds");
    assert_eq!(model.predict_calls, 2);
    assert_eq!(bands[0].minimum_buffer_minutes, 0.0);
    assert_eq!(bands[0].maximum_buffer_minutes, 13.0);
    assert_eq!(
        bands[0].outcome.result,
        RecommendationOutcomeResult::Recommended
    );
    assert_eq!(
        bands[0]
            .outcome
            .sailing
            .as_ref()
            .and_then(|sailing| sailing.sailing_id.as_deref()),
        Some("14-5-2026-01-01:2600:vessel-2600:1")
    );
    assert_eq!(
        bands[0].outcome.skipped[0].reason,
        SailingSkipReason::CapacityUnavailable
    );
}

/// Prove a calibrated forecast permits the earliest timing-only vehicle choice.
#[test]
fn forecast_allows_unavailable_capacity_candidate() {
    let schedule = schedule(vec![
        slot(2_000.0, Some(estimate(Some(0.25)))),
        slot(2_600.0, None),
    ]);
    let observations = [Observation {
        departure_time: 2_000.0,
    }];
    let mut clock = Clock;
    let mut model = CapacityModel::default();
    let bands = build_recommendation_bands(
        input(&schedule, &observations, TravelMode::Drive),
        true,
        &mut clock,
        &mut model,
    )
    .expect("selection succeeds");
    assert_eq!(
        bands[0].outcome.result,
        RecommendationOutcomeResult::TimingOnly
    );
    assert!(bands[0].outcome.skipped.is_empty());
    assert_eq!(
        bands[0]
            .outcome
            .sailing
            .as_ref()
            .and_then(|sailing| sailing.sailing_id.as_deref()),
        Some("14-5-2026-01-01:2000:vessel-2000:0")
    );
}

/// Prove non-driving modes never invoke or expose the vehicle-capacity model.
#[test]
fn walking_selection_ignores_vehicle_capacity() {
    let schedule = schedule(vec![slot(2_000.0, None)]);
    let observations = [];
    let mut clock = Clock;
    let mut model = CapacityModel::default();
    let bands = build_recommendation_bands(
        input(&schedule, &observations, TravelMode::Walk),
        true,
        &mut clock,
        &mut model,
    )
    .expect("selection succeeds");
    assert_eq!(model.predict_calls, 0);
    assert_eq!(
        bands[0].outcome.result,
        RecommendationOutcomeResult::Recommended
    );
    assert!(
        bands[0]
            .outcome
            .sailing
            .as_ref()
            .is_some_and(|sailing| sailing.capacity.is_none())
    );
}

/// Prove the complete compressed bands match the actual TypeScript source oracle.
#[test]
fn compressed_bands_match_typescript_differential_fixture() {
    let observations = [
        Observation {
            departure_time: 2_000.0,
        },
        Observation {
            departure_time: 2_600.0,
        },
    ];
    let cases = [
        (
            "drive_no_forecast",
            TravelMode::Drive,
            schedule(vec![slot(2_000.0, None), slot(2_600.0, None)]),
        ),
        (
            "drive_forecast",
            TravelMode::Drive,
            schedule(vec![
                slot(2_000.0, Some(estimate(Some(0.25)))),
                slot(2_600.0, None),
            ]),
        ),
        (
            "walk",
            TravelMode::Walk,
            schedule(vec![slot(2_000.0, None), slot(2_600.0, None)]),
        ),
    ];
    let mut actual =
        vec!["case\tminimum\tmaximum\tresult\tsailing_id\tcapacity\tskipped".to_owned()];
    // Execute every bounded oracle case through the Rust implementation.
    for (name, mode, schedule) in cases {
        let mut clock = Clock;
        let mut model = CapacityModel::default();
        let bands = build_recommendation_bands(
            input(&schedule, &observations, mode),
            true,
            &mut clock,
            &mut model,
        )
        .expect("selection succeeds");
        actual.extend(band_rows(name, &bands));
    }
    assert_eq!(
        format!("{}\n", actual.join("\n")),
        include_str!("sailing_recommendation_compute_cases.tsv")
    );
}

/// Prove assessment scope is bounded to selected sailings and their neighbors.
#[test]
fn assessments_reuse_the_exact_chance_model_and_context_scope() {
    let schedule = schedule(vec![
        slot(2_000.0, None),
        slot(2_600.0, None),
        slot(3_200.0, None),
        slot(3_800.0, None),
    ]);
    let observations = [
        Observation {
            departure_time: 2_000.0,
        },
        Observation {
            departure_time: 2_600.0,
        },
        Observation {
            departure_time: 3_200.0,
        },
        Observation {
            departure_time: 3_800.0,
        },
    ];
    let mut band_clock = Clock;
    let mut band_model = CapacityModel::default();
    let bands = build_recommendation_bands(
        input(&schedule, &observations, TravelMode::Drive),
        true,
        &mut band_clock,
        &mut band_model,
    )
    .expect("selection succeeds");
    let uncertainty = TravelUncertainty {
        earliest_arrival_at: 900.0,
        latest_arrival_at: 1_100.0,
        model_version: TravelUncertaintyModelVersion::TriangularTravelV1,
        width_seconds: 100.0,
    };
    let mut assessment_clock = Clock;
    let mut assessment_model = CapacityModel::default();
    let assessments = build_sailing_assessments(
        input(&schedule, &observations, TravelMode::Drive),
        &bands,
        true,
        &uncertainty,
        &mut assessment_clock,
        &mut assessment_model,
    )
    .expect("assessment succeeds");
    assert!(!assessments.is_empty());
    assert!(assessments.len() <= schedule.slots.len());
    assert_eq!(assessment_model.predict_calls, schedule.slots.len());
    assert_eq!(assessment_model.rate_calls, assessments.len());
    assert!(
        assessments
            .iter()
            .all(|assessment| assessment.chance.timing_probabilities.len() == 61)
    );
}
