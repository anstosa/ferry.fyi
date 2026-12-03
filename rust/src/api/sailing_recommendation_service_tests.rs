use std::{
    collections::VecDeque,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        fill_timing::{CapacityReportingState, FillTimingObservationSourceKind},
        google_routes_provider::GoogleRouteSuccess,
        sailing_recommendations::generated_request::{
            RecommendationOrigin, SailingRecommendationResponseTrafficLevel,
        },
    },
    contract::CrossingEstimate,
    jobs::{
        wsf_public_schedule_record::WsfPublicScheduleSlot,
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
    persistence::fill_timing_observation_read::FillTimingObservationReadInput,
};

const DEPARTURE_AT: f64 = 2_000_000_000.0;
const NOW: f64 = DEPARTURE_AT - 40.0 * 60.0;

/// Poll only fixture futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// Build the actual route-owned request accepted by the service.
fn input(version: SailingRecommendationProtocolVersion) -> SailingRecommendationComputeRequest {
    SailingRecommendationComputeRequest {
        request: SailingRecommendationRequest {
            arriving_terminal_id: "5".into(),
            buffer_minutes: 0.0,
            departing_terminal_id: "14".into(),
            mode: TravelMode::Drive,
            origin: RecommendationOrigin::Coordinates {
                latitude: 47.6,
                longitude: -122.3,
            },
        },
        version,
    }
}

/// Build one future vehicle sailing with an explicit cold-start capacity prior.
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
            full_probability: Some(0.25),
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
        wuid: "wuid-service".into(),
    }
}

/// Build one canonical schedule on the service date derived by production code.
fn schedule() -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: recommendation_service_date(NOW).expect("fixture service date"),
        key: "14-5-service-date".into(),
        mate_id: "5".into(),
        terminal_id: "14".into(),
        slots: vec![slot()],
        source_updated_at: Some(Some(NOW)),
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Build one exact direct observation consumed by the concrete fill model.
fn observation() -> FillTimingObservation {
    FillTimingObservation {
        allocation_group_id: Some("group".into()),
        departure_time: DEPARTURE_AT,
        drive_up_displayed: true,
        drive_up_spaces: Some(30.0),
        is_cancelled: false,
        max_space_count: Some(120.0),
        poll_id: Some("poll".into()),
        received_at: NOW,
        reporting_state_at_receipt: CapacityReportingState::Active,
        source_kind: FillTimingObservationSourceKind::WsfDirect,
        usable_for_fill_label: true,
        vessel_id: Some("15".into()),
    }
}

/// Identify one injected effect failure without retaining sensitive details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    Access,
    Admission,
    Observations,
    Provider,
}

/// Inert service effects with an exact observable call trace.
struct Effects {
    enabled: bool,
    admitted: bool,
    fault: Option<Fault>,
    schedules: VecDeque<Option<WsfPublicScheduleRecord>>,
    route: Option<GoogleRouteResult>,
    observations: Vec<FillTimingObservation>,
    telemetry: Vec<SailingRecommendationTelemetry>,
    trace: Vec<&'static str>,
}

impl Effects {
    /// Construct one complete successful effect sequence.
    fn successful() -> Self {
        let schedule = schedule();
        Self {
            enabled: true,
            admitted: true,
            fault: None,
            schedules: [
                Some(schedule.clone()),
                Some(schedule.clone()),
                Some(schedule),
            ]
            .into(),
            route: Some(GoogleRouteResult::Completed(GoogleRouteSuccess {
                duration_seconds: 20.0 * 60.0,
                partial_match: false,
                route_requested_at: NOW,
                static_duration_seconds: Some(15.0 * 60.0),
                traffic_aware: true,
                warnings: vec!["fixture warning".into()],
            })),
            observations: vec![observation()],
            telemetry: Vec::new(),
            trace: Vec::new(),
        }
    }
}

impl WsfCapacityProjectedTimingClock for Effects {
    type Error = Infallible;
    type PacificServiceDate = &'static str;

    /// Observe the same causal time as the schedule snapshot.
    fn local_now_seconds(&mut self) -> f64 {
        NOW
    }

    /// Keep all fixture epochs on one service day for projected timing.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        Ok("fixture-date")
    }
}

impl SailingRecommendationServiceEffects for Effects {
    type ServiceError = Fault;

    /// Return the frozen service clock and retain no trace payload.
    fn now_seconds(&mut self) -> f64 {
        self.trace.push("now");
        NOW
    }

    /// Observe the kill switch before all other effects.
    fn routing_enabled(&mut self) -> bool {
        self.trace.push("enabled");
        self.enabled
    }

    /// Resolve only the configured booth or one injected storage fault.
    fn access_point(
        &mut self,
        terminal_id: &str,
        mode: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_ {
        assert_eq!(terminal_id, "14");
        assert_eq!(mode, TravelMode::Drive);
        self.trace.push("booth");
        ready(if self.fault == Some(Fault::Access) {
            Err(Fault::Access)
        } else {
            Ok(Some(GoogleRouteDestination {
                latitude: 47.6,
                longitude: -122.3,
            }))
        })
    }

    /// Return each exact schedule read in source order.
    fn schedule(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        _date: &str,
    ) -> impl Future<Output = Result<Option<WsfPublicScheduleRecord>, Self::ServiceError>> + '_
    {
        assert_eq!((departure_id, arrival_id), ("14", "5"));
        self.trace.push("schedule");
        ready(Ok(self.schedules.pop_front().flatten()))
    }

    /// Admit the provider only after the initial schedule exists.
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError> {
        self.trace.push("admit");
        if self.fault == Some(Fault::Admission) {
            Err(SailingProviderAdmissionError)
        } else {
            Ok(self.admitted)
        }
    }

    /// Return the already-normalized provider result once.
    fn route(
        &mut self,
        _request: &SailingRecommendationRequest,
        _destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_ {
        self.trace.push("provider");
        ready(if self.fault == Some(Fault::Provider) {
            Err(Fault::Provider)
        } else {
            Ok(self.route.take().expect("one provider result"))
        })
    }

    /// Verify the causal query and return only typed observations.
    fn observations(
        &mut self,
        input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_ {
        assert_eq!((input.departure_id, input.arrival_id), ("14", "5"));
        assert_eq!(input.departure_times, &[DEPARTURE_AT]);
        assert_eq!(input.as_of, NOW);
        self.trace.push("observations");
        ready(if self.fault == Some(Fault::Observations) {
            Err(Fault::Observations)
        } else {
            Ok(self.observations.clone())
        })
    }

    /// Retain only the sanitized aggregate event.
    fn emit_telemetry(
        &mut self,
        event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError> {
        self.trace.push("telemetry");
        self.telemetry.push(event);
        Ok(())
    }
}

/// The default-off boundary performs no booth, schedule, provider, or observation work.
#[test]
fn disabled_service_stops_before_every_external_effect() {
    let mut effects = Effects::successful();
    effects.enabled = false;
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ConfigurationUnavailable)
    );
    assert_eq!(effects.trace, ["now", "enabled", "telemetry"]);
    assert_eq!(
        effects.telemetry[0].provider_outcome,
        SailingRecommendationProviderOutcome::NotCalled
    );
}

/// A booth storage fault is configuration failure and cannot reach paid work.
#[test]
fn booth_fault_is_sanitized_before_schedule_or_provider_work() {
    let mut effects = Effects::successful();
    effects.fault = Some(Fault::Access);
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ConfigurationUnavailable)
    );
    assert_eq!(
        effects.telemetry[0].failure_stage,
        Some(SailingRecommendationFailureStage::Configuration)
    );
    assert!(!effects.trace.contains(&"schedule"));
    assert!(!effects.trace.contains(&"provider"));
}

/// Local provider quota rejection occurs after schedule availability but before paid work.
#[test]
fn provider_admission_rejects_without_opening_route_effect() {
    let mut effects = Effects::successful();
    effects.admitted = false;
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ProviderQuotaUnavailable)
    );
    assert_eq!(effects.telemetry[0].failure_stage, None);
    assert_eq!(
        effects.telemetry[0].provider_outcome,
        SailingRecommendationProviderOutcome::NotCalled
    );
    assert!(!effects.trace.contains(&"provider"));
}

/// A poisoned admission owner follows the surrounding caught-failure boundary.
#[test]
fn provider_admission_failure_is_not_downgraded_to_quota() {
    let mut effects = Effects::successful();
    effects.fault = Some(Fault::Admission);
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ScheduleUnavailable)
    );
    assert_eq!(
        effects.telemetry[0].failure_stage,
        Some(SailingRecommendationFailureStage::Schedule)
    );
    assert!(!effects.trace.contains(&"provider"));
}

/// A complete call preserves causal effect ordering and actual compute composition.
#[test]
fn successful_service_uses_fenced_snapshot_and_concrete_fill_model() {
    let mut effects = Effects::successful();
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.result,
        RecommendationOutcomeResult::Recommended
    );
    assert_eq!(response.arrival_at, Some(NOW + 20.0 * 60.0));
    assert_eq!(response.valid_until, NOW + 120.0);
    assert_eq!(response.traffic_delay_seconds, Some(Some(300.0)));
    assert_eq!(
        response.traffic_level,
        Some(Some(SailingRecommendationResponseTrafficLevel::Moderate))
    );
    assert_eq!(response.warnings, ["fixture warning"]);
    assert_eq!(effects.telemetry.len(), 1);
    assert_eq!(
        effects.telemetry[0].provider_outcome,
        SailingRecommendationProviderOutcome::Success
    );
    assert_eq!(effects.telemetry[0].failure_stage, None);
    assert_eq!(
        effects.telemetry[0].capacity_state,
        Some(FillTimingCapacityState::Available)
    );
    let sequence: Vec<_> = effects
        .trace
        .iter()
        .copied()
        .filter(|entry| !matches!(*entry, "now"))
        .collect();
    assert_eq!(
        sequence,
        [
            "enabled",
            "booth",
            "schedule",
            "admit",
            "provider",
            "schedule",
            "observations",
            "schedule",
            "telemetry",
        ]
    );
}

/// Legacy delivery removes only v2 nested projection and forecast fields.
#[test]
fn legacy_service_reuses_legacy_revision_and_projection() {
    let mut effects = Effects::successful();
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V1),
    ));
    let capacity = response
        .outcome
        .sailing
        .as_ref()
        .and_then(|sailing| sailing.capacity.as_ref())
        .expect("selected capacity");
    assert_eq!(capacity.projection, None);
    assert!(
        response
            .sailing_assessments
            .as_ref()
            .expect("assessments")
            .iter()
            .all(|assessment| assessment.chance.forecast_full_probability.is_none())
    );
}

/// One typed provider rejection preserves its public reason without becoming an internal fault.
#[test]
fn provider_rejection_preserves_reason_and_received_latency() {
    let mut effects = Effects::successful();
    effects.route = Some(GoogleRouteResult::Failed(
        RecommendationFailureReason::ProviderTimeout,
    ));
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ProviderTimeout)
    );
    assert_eq!(effects.telemetry[0].failure_stage, None);
    assert_eq!(effects.telemetry[0].provider_latency_ms, Some(0.0));
    assert_eq!(
        effects.telemetry[0].provider_outcome,
        SailingRecommendationProviderOutcome::Failure
    );
}

/// A malformed decoded response follows the caught provider path without latency sampling.
#[test]
fn unexpected_provider_normalization_preserves_caught_stage_and_time_order() {
    let mut effects = Effects::successful();
    effects.fault = Some(Fault::Provider);
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ProviderUnavailable)
    );
    assert_eq!(
        effects.telemetry[0].failure_stage,
        Some(SailingRecommendationFailureStage::Provider)
    );
    assert_eq!(effects.telemetry[0].provider_latency_ms, None);
    assert_eq!(
        effects.telemetry[0].provider_outcome,
        SailingRecommendationProviderOutcome::Failure
    );
    assert_eq!(
        effects.trace,
        [
            "now",
            "enabled",
            "booth",
            "schedule",
            "admit",
            "now",
            "provider",
            "now",
            "telemetry",
        ]
    );
}

/// A material reread change invalidates the frozen observation snapshot.
#[test]
fn changed_revision_is_rejected_after_observation_read() {
    let mut effects = Effects::successful();
    effects
        .schedules
        .back_mut()
        .expect("third schedule slot")
        .as_mut()
        .expect("third schedule")
        .key = "changed-material-key".into();
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::StaleResult)
    );
    assert_eq!(effects.telemetry[0].failure_stage, None);
    assert!(effects.trace.contains(&"observations"));
}

/// Internal observation faults map to schedule unavailability without error data.
#[test]
fn observation_fault_emits_only_its_fixed_stage() {
    let mut effects = Effects::successful();
    effects.fault = Some(Fault::Observations);
    let response = settle(serve_sailing_recommendation(
        &mut effects,
        &input(SailingRecommendationProtocolVersion::V2),
    ));
    assert_eq!(
        response.outcome.reason,
        Some(RecommendationFailureReason::ScheduleUnavailable)
    );
    assert_eq!(
        effects.telemetry[0].failure_stage,
        Some(SailingRecommendationFailureStage::Observations)
    );
    assert_eq!(
        effects.telemetry[0].provider_outcome,
        SailingRecommendationProviderOutcome::Success
    );
}

/// The local bucket admits thirty immediate calls and exactly one two-second refill.
#[test]
fn local_provider_bucket_matches_thirty_call_source_limit() {
    let mut limiter = RecommendationCallLimiter::new(NOW);
    assert_eq!((0..50).filter(|_| limiter.admit(NOW)).count(), 30);
    assert!(limiter.admit(NOW + 2.0));
    assert!(!limiter.admit(NOW + 2.0));
    assert!(!limiter.admit(f64::NAN));
}
