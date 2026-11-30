//! Causal sailing-recommendation service orchestration over typed runtime effects.

use std::{cmp::Ordering, future::Future};

use super::{
    fill_timing::FillTimingObservation,
    fill_timing_adapter::FillTimingModel,
    google_routes_provider::{
        GoogleRouteDestination, GoogleRouteResult, classify_google_routes_sku,
    },
    sailing_chance::{CreateTravelUncertaintyInput, create_travel_uncertainty},
    sailing_recommendation_compute::{
        RecommendationCandidatesInput, build_recommendation_bands, build_sailing_assessments,
    },
    sailing_recommendation_identity::{
        capacity_watermark, into_legacy_sailing_recommendation_response,
        legacy_sailing_recommendation_revision, recommendation_service_date,
        sailing_recommendation_revision, unavailable_recommendation,
    },
    sailing_recommendations::{
        SailingRecommendationComputeRequest, SailingRecommendationProtocolVersion,
        generated_request::{
            FillTimingCapacityConfidence, FillTimingCapacityModelVersion,
            FillTimingCapacityPriorKind, FillTimingCapacityState, RecommendationFailureReason,
            RecommendationOutcomeResult, SailingRecommendationRequest,
            SailingRecommendationResponse, SailingRecommendationResponseAttribution,
            SailingRecommendationResponseSource, SailingRecommendationResponseTrafficLevel,
            TravelMode,
        },
    },
};
use crate::jobs::{
    google_routes_usage_export::GoogleRoutesSku,
    wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
    wsf_public_schedule_record::WsfPublicScheduleRecord,
};
use crate::persistence::fill_timing_observation_read::FillTimingObservationReadInput;

/// Name whether provider work was attempted and how it concluded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SailingRecommendationProviderOutcome {
    NotCalled,
    Success,
    Failure,
}

/// Identify the internal stage that rejected unexpectedly without retaining error metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SailingRecommendationFailureStage {
    Configuration,
    Schedule,
    Provider,
    Observations,
    Selection,
}

/// Hide process-admission failure details behind the service's caught boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SailingProviderAdmissionError;

/// Privacy-safe telemetry emitted after every service result.
#[derive(Clone, Debug, PartialEq)]
pub struct SailingRecommendationTelemetry {
    pub schema_version: u8,
    pub mode: TravelMode,
    pub sku: GoogleRoutesSku,
    pub result: RecommendationOutcomeResult,
    pub reason: Option<RecommendationFailureReason>,
    pub capacity_state: Option<FillTimingCapacityState>,
    pub prior_kind: Option<FillTimingCapacityPriorKind>,
    pub confidence: Option<FillTimingCapacityConfidence>,
    pub model_version: Option<FillTimingCapacityModelVersion>,
    pub provider_outcome: SailingRecommendationProviderOutcome,
    pub provider_latency_ms: Option<f64>,
    pub failure_stage: Option<SailingRecommendationFailureStage>,
}

/// Runtime-owned effects required by one recommendation call.
pub trait SailingRecommendationServiceEffects: WsfCapacityProjectedTimingClock {
    type ServiceError;

    /// Sample the same service wall clock used by the TypeScript source.
    fn now_seconds(&mut self) -> f64;

    /// Read the default-off routing feature boundary before every other effect.
    fn routing_enabled(&mut self) -> bool;

    /// Resolve only the configured booth for the selected departure terminal.
    fn access_point(
        &mut self,
        terminal_id: &str,
        mode: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_;

    /// Read one current directed schedule snapshot by its exact service date.
    fn schedule(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        date: &str,
    ) -> impl Future<Output = Result<Option<WsfPublicScheduleRecord>, Self::ServiceError>> + '_;

    /// Admit aggregate local paid-provider work before opening provider usage.
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError>;

    /// Execute the already-accounted provider request through its typed adapter.
    fn route(
        &mut self,
        request: &SailingRecommendationRequest,
        destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_;

    /// Read capacity observations only after the post-provider schedule is frozen.
    fn observations(
        &mut self,
        input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_;

    /// Emit fixed aggregate diagnostics; failure never changes the service response.
    fn emit_telemetry(
        &mut self,
        event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError>;
}

/// Local thirty-call token bucket used before any paid provider effect.
#[derive(Clone, Copy, Debug)]
pub struct RecommendationCallLimiter {
    tokens: f64,
    previous: f64,
}

impl RecommendationCallLimiter {
    /// Initialize the full process-local bucket at the first clock observation.
    pub const fn new(now_seconds: f64) -> Self {
        Self {
            tokens: 30.0,
            previous: now_seconds,
        }
    }

    /// Admit one call after the exact half-token-per-second refill.
    pub fn admit(&mut self, now_seconds: f64) -> bool {
        self.tokens = javascript_min(
            30.0,
            self.tokens + javascript_max(0.0, now_seconds - self.previous) / 2.0,
        );
        self.previous = now_seconds;
        // production supplies a finite monotonic wall clock; an invalid trusted clock is outside
        // that supported domain and fails closed instead of creating paid-provider capacity
        if !matches!(
            self.tokens.partial_cmp(&1.0),
            Some(Ordering::Equal | Ordering::Greater)
        ) {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// Execute the route-owned typed compute request without introducing another request parser.
pub async fn serve_sailing_recommendation<E>(
    effects: &mut E,
    input: &SailingRecommendationComputeRequest,
) -> SailingRecommendationResponse
where
    E: SailingRecommendationServiceEffects,
{
    let request = &input.request;
    let version = input.version;
    let requested_at = effects.now_seconds();
    let mut state = ServiceState::default();
    // keep the disabled feature free of booth, schedule, and provider work
    if !effects.routing_enabled() {
        return finish(
            effects,
            request,
            version,
            unavailable_recommendation(
                request.mode,
                RecommendationFailureReason::ConfigurationUnavailable,
                requested_at,
            ),
            state,
        );
    }

    let destination = match effects
        .access_point(&request.departing_terminal_id, request.mode)
        .await
    {
        Ok(Some(destination)) => destination,
        Ok(None) => {
            return finish(
                effects,
                request,
                version,
                unavailable_recommendation(
                    request.mode,
                    RecommendationFailureReason::ConfigurationUnavailable,
                    requested_at,
                ),
                state,
            );
        }
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Configuration);
            return caught_failure(effects, request, version, state);
        }
    };

    let date = match recommendation_service_date(requested_at) {
        Ok(date) => date,
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    };
    let initial = match effects
        .schedule(
            &request.departing_terminal_id,
            &request.arriving_terminal_id,
            &date,
        )
        .await
    {
        Ok(Some(schedule)) if !schedule.slots.is_empty() => schedule,
        Ok(_) => {
            return finish(
                effects,
                request,
                version,
                unavailable_recommendation(
                    request.mode,
                    RecommendationFailureReason::ScheduleUnavailable,
                    requested_at,
                ),
                state,
            );
        }
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    };
    // retain the initial read only as the pre-provider availability gate
    drop(initial);
    match effects.admit_provider_call() {
        Ok(true) => {}
        Ok(false) => {
            return finish(
                effects,
                request,
                version,
                unavailable_recommendation(
                    request.mode,
                    RecommendationFailureReason::ProviderQuotaUnavailable,
                    requested_at,
                ),
                state,
            );
        }
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    }

    let provider_started_at = effects.now_seconds();
    let route = match effects.route(request, destination).await {
        Ok(result) => result,
        Err(_) => {
            state.provider_outcome = SailingRecommendationProviderOutcome::Failure;
            state.failure_stage = Some(SailingRecommendationFailureStage::Provider);
            return caught_failure(effects, request, version, state);
        }
    };
    state.provider_latency_ms = Some(javascript_max(
        0.0,
        (effects.now_seconds() - provider_started_at) * 1000.0,
    ));
    let route = match route {
        GoogleRouteResult::Completed(route) => {
            state.provider_outcome = SailingRecommendationProviderOutcome::Success;
            route
        }
        GoogleRouteResult::Failed(reason) => {
            state.provider_outcome = SailingRecommendationProviderOutcome::Failure;
            let now = effects.now_seconds();
            return finish(
                effects,
                request,
                version,
                unavailable_recommendation(request.mode, reason, now),
                state,
            );
        }
    };

    let snapshot_date = match recommendation_service_date(effects.now_seconds()) {
        Ok(date) => date,
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    };
    let schedule = match effects
        .schedule(
            &request.departing_terminal_id,
            &request.arriving_terminal_id,
            &snapshot_date,
        )
        .await
    {
        Ok(Some(schedule)) => schedule,
        Ok(None) => {
            let now = effects.now_seconds();
            return finish(
                effects,
                request,
                version,
                unavailable_recommendation(
                    request.mode,
                    RecommendationFailureReason::ScheduleUnavailable,
                    now,
                ),
                state,
            );
        }
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    };
    let as_of = effects.now_seconds();
    let as_of_date = match recommendation_service_date(as_of) {
        Ok(date) => date,
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    };
    if schedule.date != date || as_of_date != date {
        return finish(
            effects,
            request,
            version,
            unavailable_recommendation(
                request.mode,
                RecommendationFailureReason::ScheduleUnavailable,
                as_of,
            ),
            state,
        );
    }
    let revision = match material_revision(&schedule, version) {
        Ok(revision) => revision,
        Err(()) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Schedule);
            return caught_failure(effects, request, version, state);
        }
    };
    let departure_times: Vec<f64> = schedule.slots.iter().map(|slot| slot.time).collect();
    let observations = if request.mode == TravelMode::Drive {
        match effects
            .observations(FillTimingObservationReadInput {
                arrival_id: &request.arriving_terminal_id,
                departure_id: &request.departing_terminal_id,
                departure_times: &departure_times,
                as_of,
            })
            .await
        {
            Ok(observations) => observations,
            Err(_) => {
                state.failure_stage = Some(SailingRecommendationFailureStage::Observations);
                return caught_failure(effects, request, version, state);
            }
        }
    } else {
        Vec::new()
    };
    let current = match effects
        .schedule(
            &request.departing_terminal_id,
            &request.arriving_terminal_id,
            &date,
        )
        .await
    {
        Ok(Some(schedule)) => schedule,
        Ok(None) => {
            let now = effects.now_seconds();
            return finish(
                effects,
                request,
                version,
                unavailable_recommendation(
                    request.mode,
                    RecommendationFailureReason::StaleResult,
                    now,
                ),
                state,
            );
        }
        Err(_) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Observations);
            return caught_failure(effects, request, version, state);
        }
    };
    let current_revision = match material_revision(&current, version) {
        Ok(revision) => revision,
        Err(()) => {
            state.failure_stage = Some(SailingRecommendationFailureStage::Observations);
            return caught_failure(effects, request, version, state);
        }
    };
    if current_revision != revision {
        let now = effects.now_seconds();
        return finish(
            effects,
            request,
            version,
            unavailable_recommendation(request.mode, RecommendationFailureReason::StaleResult, now),
            state,
        );
    }

    state.failure_stage = Some(SailingRecommendationFailureStage::Selection);
    let include_forecast = version == SailingRecommendationProtocolVersion::V2;
    let arrival_at = route.route_requested_at + route.duration_seconds;
    let mut model = FillTimingModel;
    let bands = match build_recommendation_bands(
        RecommendationCandidatesInput {
            arrival_at,
            as_of,
            mode: request.mode,
            observations: &observations,
            schedule: &schedule,
        },
        include_forecast,
        effects,
        &mut model,
    ) {
        Ok(bands) => bands,
        Err(_) => return caught_failure(effects, request, version, state),
    };
    let uncertainty = create_travel_uncertainty(CreateTravelUncertaintyInput {
        duration_seconds: route.duration_seconds,
        mode: request.mode,
        route_requested_at: route.route_requested_at,
        static_duration_seconds: route.static_duration_seconds,
        traffic_aware: route.traffic_aware,
    });
    let mut model = FillTimingModel;
    let assessments = match build_sailing_assessments(
        RecommendationCandidatesInput {
            arrival_at,
            as_of,
            mode: request.mode,
            observations: &observations,
            schedule: &schedule,
        },
        &bands,
        include_forecast,
        &uncertainty,
        effects,
        &mut model,
    ) {
        Ok(assessments) => assessments,
        Err(_) => return caught_failure(effects, request, version, state),
    };
    let mut valid_until = route.route_requested_at + 120.0;
    // expire displayed neighbors and selected outcomes with the same inventory anchors
    for anchor in bands
        .iter()
        .filter_map(|band| band.outcome.sailing.as_ref()?.capacity.as_ref()?.anchor_at)
    {
        valid_until = javascript_min(valid_until, anchor + 180.0);
    }
    for anchor in assessments
        .iter()
        .filter_map(|assessment| assessment.capacity.as_ref()?.anchor_at)
    {
        valid_until = javascript_min(valid_until, anchor + 180.0);
    }
    let selected = bands.iter().find(|band| {
        request.buffer_minutes >= band.minimum_buffer_minutes
            && request.buffer_minutes <= band.maximum_buffer_minutes
    });
    if valid_until <= effects.now_seconds() || selected.is_none() {
        let now = effects.now_seconds();
        return finish(
            effects,
            request,
            version,
            unavailable_recommendation(request.mode, RecommendationFailureReason::StaleResult, now),
            state.without_failure(),
        );
    }
    let (traffic_delay_seconds, traffic_level) = traffic(
        request.mode,
        route.duration_seconds,
        route.static_duration_seconds,
        route.traffic_aware,
    );
    let selected_outcome = selected.expect("selected checked above").outcome.clone();
    let response = SailingRecommendationResponse {
        arrival_at: Some(arrival_at),
        attribution: SailingRecommendationResponseAttribution::GoogleMaps,
        buffer_outcome_bands: bands,
        capacity_watermark: capacity_watermark(&schedule),
        duration_seconds: Some(route.duration_seconds),
        mode: request.mode,
        outcome: selected_outcome,
        partial_match: route.partial_match,
        recommendation_as_of: as_of,
        revision: Some(revision),
        route_requested_at: route.route_requested_at,
        source: SailingRecommendationResponseSource::GoogleRoutes,
        sailing_assessments: Some(assessments),
        static_duration_seconds: Some(route.static_duration_seconds),
        traffic_aware: Some(route.traffic_aware),
        traffic_delay_seconds: Some(traffic_delay_seconds),
        traffic_level: Some(traffic_level),
        travel_uncertainty: Some(Some(uncertainty)),
        valid_until,
        warnings: route.warnings,
    };
    finish(effects, request, version, response, state.without_failure())
}

#[derive(Clone, Copy, Debug)]
struct ServiceState {
    provider_outcome: SailingRecommendationProviderOutcome,
    provider_latency_ms: Option<f64>,
    failure_stage: Option<SailingRecommendationFailureStage>,
}

impl Default for ServiceState {
    /// Start before any provider or failed internal stage.
    fn default() -> Self {
        Self {
            provider_outcome: SailingRecommendationProviderOutcome::NotCalled,
            provider_latency_ms: None,
            failure_stage: None,
        }
    }
}

impl ServiceState {
    /// Clear the provisional selection stage after normal or explicit outcomes.
    const fn without_failure(mut self) -> Self {
        self.failure_stage = None;
        self
    }
}

/// Normalize one caught internal failure according to the active source stage.
fn caught_failure<E: SailingRecommendationServiceEffects>(
    effects: &mut E,
    request: &SailingRecommendationRequest,
    version: SailingRecommendationProtocolVersion,
    state: ServiceState,
) -> SailingRecommendationResponse {
    let reason = match state.failure_stage {
        Some(SailingRecommendationFailureStage::Configuration) => {
            RecommendationFailureReason::ConfigurationUnavailable
        }
        Some(SailingRecommendationFailureStage::Provider) => {
            RecommendationFailureReason::ProviderUnavailable
        }
        _ => RecommendationFailureReason::ScheduleUnavailable,
    };
    let now = effects.now_seconds();
    finish(
        effects,
        request,
        version,
        unavailable_recommendation(request.mode, reason, now),
        state,
    )
}

/// Apply protocol compatibility and emit only aggregate telemetry.
fn finish<E: SailingRecommendationServiceEffects>(
    effects: &mut E,
    request: &SailingRecommendationRequest,
    version: SailingRecommendationProtocolVersion,
    response: SailingRecommendationResponse,
    state: ServiceState,
) -> SailingRecommendationResponse {
    let delivered = if version == SailingRecommendationProtocolVersion::V1 {
        into_legacy_sailing_recommendation_response(response)
    } else {
        response
    };
    let capacity = delivered
        .outcome
        .sailing
        .as_ref()
        .and_then(|sailing| sailing.capacity.as_ref());
    let event = SailingRecommendationTelemetry {
        schema_version: 1,
        mode: request.mode,
        sku: classify_google_routes_sku(request.mode),
        result: delivered.outcome.result,
        reason: delivered.outcome.reason,
        capacity_state: capacity.map(|value| value.state),
        prior_kind: capacity.and_then(|value| value.prior_kind),
        confidence: capacity.map(|value| value.confidence),
        model_version: capacity.map(|value| value.model_version),
        provider_outcome: state.provider_outcome,
        provider_latency_ms: state.provider_latency_ms,
        failure_stage: state.failure_stage,
    };
    // diagnostics are observational and cannot change availability
    let _ = effects.emit_telemetry(event);
    delivered
}

/// Select the exact material revision for the registered protocol alias.
fn material_revision(
    schedule: &WsfPublicScheduleRecord,
    version: SailingRecommendationProtocolVersion,
) -> Result<String, ()> {
    match version {
        SailingRecommendationProtocolVersion::V1 => {
            legacy_sailing_recommendation_revision(schedule).map_err(|_| ())
        }
        SailingRecommendationProtocolVersion::V2 => {
            sailing_recommendation_revision(schedule).map_err(|_| ())
        }
    }
}

/// Derive public traffic delay and level without enterprise segment data.
fn traffic(
    mode: TravelMode,
    duration_seconds: f64,
    static_duration_seconds: Option<f64>,
    traffic_aware: bool,
) -> (
    Option<f64>,
    Option<SailingRecommendationResponseTrafficLevel>,
) {
    let delay = if mode == TravelMode::Drive
        && traffic_aware
        && static_duration_seconds.is_some_and(|value| value > 0.0)
    {
        Some(javascript_max(
            0.0,
            duration_seconds - static_duration_seconds.unwrap_or_default(),
        ))
    } else {
        None
    };
    let Some(delay) = delay else {
        return (None, None);
    };
    let baseline = static_duration_seconds.expect("positive baseline checked above");
    let ratio = delay / baseline;
    let level = if delay < 120.0 || ratio < 0.15 {
        SailingRecommendationResponseTrafficLevel::Light
    } else if delay < 600.0 && ratio < 0.4 {
        SailingRecommendationResponseTrafficLevel::Moderate
    } else {
        SailingRecommendationResponseTrafficLevel::Heavy
    };
    (Some(delay), Some(level))
}

/// Reproduce JavaScript `Math.max` including NaN and signed zero.
fn javascript_max(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // a positive zero wins an equal zero comparison
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    if left > right { left } else { right }
}

/// Reproduce JavaScript `Math.min` including NaN and signed zero.
fn javascript_min(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // a negative zero wins an equal zero comparison
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    if left < right { left } else { right }
}

#[cfg(test)]
#[path = "sailing_recommendation_service_tests.rs"]
mod tests;
