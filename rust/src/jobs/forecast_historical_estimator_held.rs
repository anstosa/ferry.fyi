//! complete held historical estimator execution for already-comparable occurrences

use crate::contract::ForecastFactor;
use crate::jobs::{
    forecast_demand_shock_adjustment::DemandShockAdjustmentHistory,
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_history::DemandShockTarget,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_candidate_composition::{
        ForecastHistoricalCandidateCompositionError, ForecastHistoricalCandidateEstimate,
        ForecastHistoricalCandidateNumericInput, ForecastHistoricalDemandShockContext,
        compose_historical_candidate,
    },
    forecast_historical_factors::{
        ForecastHistoricalFactorError, ForecastHistoricalFactorProfile,
        ForecastHistoricalRecordSummary, get_historical_forecast_factors,
    },
    forecast_historical_numeric_pipeline::ForecastHistoricalNumericEstimate,
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditContext, ForecastHistoricalAuditRef,
        ForecastHistoricalComparableOccurrence, ForecastHistoricalSamplePreparationError,
        ForecastHistoricalWeightProjection, ForecastHistoricalWeightScope,
        prepare_historical_samples,
    },
};

/// Hold one route and slot identity shared by audit and demand-shock work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalEstimatorTarget<'a> {
    pub arrival_id: &'a str,
    pub departure_id: &'a str,
    pub departure_time: f64,
}

/// Hold only demand-shock fields independent from the shared target identity.
pub struct ForecastHistoricalEstimatorDemandShock<'h, 'i, I> {
    pub as_of: f64,
    pub baseline_full_probability: f64,
    pub history: DemandShockAdjustmentHistory<'h, 'i, I>,
}

/// Hold factor-only fields not already present in the numeric demand profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalEstimatorFactorExtras<'a> {
    pub holiday_name: Option<&'a str>,
    pub school_break_name: Option<&'a str>,
    pub school_break_pressure: f64,
    pub sports_event_pressure: f64,
    pub sports_team_name: Option<&'a str>,
    pub summer_weekend_pressure: f64,
}

/// Hold every pure input shared by baseline or explicit candidate execution.
pub struct ForecastHistoricalEstimatorHeldInput<'a, 'h, 'i, I, R = ForecastHistoricalRecordSummary>
{
    pub audit_as_of: Option<f64>,
    pub comparable: Vec<ForecastHistoricalComparableOccurrence<'a>>,
    pub demand_shock: Option<ForecastHistoricalEstimatorDemandShock<'h, 'i, I>>,
    pub factor_extras: ForecastHistoricalEstimatorFactorExtras<'a>,
    pub numeric: ForecastHistoricalCandidateNumericInput,
    pub record_summary: R,
    pub target: ForecastHistoricalEstimatorTarget<'a>,
}

/// Emit one exact normalized audit before candidate or numeric estimation work.
pub trait ForecastHistoricalAuditSink {
    type Error;

    /// Consume a read-only audit view during its prepared occurrence custody.
    fn emit_historical_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error>;
}

/// Preserve audit or accepted composition failures without fallback.
#[derive(Debug, PartialEq)]
pub enum ForecastHistoricalEstimatorHeldError<
    C,
    A,
    F = ForecastHistoricalFactorError,
    Q = std::convert::Infallible,
> {
    WeightProjection(ForecastHistoricalSamplePreparationError<Q>),
    Audit(A),
    Composition(ForecastHistoricalCandidateCompositionError<C, F>),
}

/// Keep deferred record failures distinct from historical factor failures.
#[derive(Debug, PartialEq)]
pub enum ForecastHistoricalDeferredFactorError<R> {
    RecordSummary(R),
    Factors(ForecastHistoricalFactorError),
}

/// Return an estimate or the phase-specific failure.
pub type ForecastHistoricalEstimatorResult<
    C,
    A,
    F = ForecastHistoricalFactorError,
    Q = std::convert::Infallible,
> = Result<
    Option<ForecastHistoricalCandidateEstimate>,
    ForecastHistoricalEstimatorHeldError<C, A, F, Q>,
>;

/// Execute the scheduled path with its already held historical summary.
pub fn estimate_historical_held<'a, 'h, 'i, I, P, W, Q, S>(
    input: ForecastHistoricalEstimatorHeldInput<'a, 'h, 'i, I>,
    weight_scope: ForecastHistoricalWeightScope<'_>,
    weight_projection: &mut Q,
    calendar: &mut P,
    pow2: &mut W,
    audit_sink: &mut S,
) -> ForecastHistoricalEstimatorResult<P::Error, S::Error, ForecastHistoricalFactorError, Q::Error>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    Q: ForecastHistoricalWeightProjection,
    S: ForecastHistoricalAuditSink,
    I: Eq,
{
    estimate_historical_held_using(
        input,
        weight_scope,
        weight_projection,
        calendar,
        pow2,
        audit_sink,
        get_historical_forecast_factors,
    )
}

/// Resolve raw record history only when the final historical factors need it.
pub fn estimate_historical_held_with_deferred_summary<'a, 'h, 'i, I, P, W, Q, S, R, E>(
    input: ForecastHistoricalEstimatorHeldInput<'a, 'h, 'i, I, R>,
    weight_scope: ForecastHistoricalWeightScope<'_>,
    weight_projection: &mut Q,
    calendar: &mut P,
    pow2: &mut W,
    audit_sink: &mut S,
) -> ForecastHistoricalEstimatorResult<
    P::Error,
    S::Error,
    ForecastHistoricalDeferredFactorError<E>,
    Q::Error,
>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    Q: ForecastHistoricalWeightProjection,
    S: ForecastHistoricalAuditSink,
    I: Eq,
    R: FnOnce() -> Result<ForecastHistoricalRecordSummary, E>,
{
    estimate_historical_held_using(
        input,
        weight_scope,
        weight_projection,
        calendar,
        pow2,
        audit_sink,
        // consume the resolver once after numeric estimation
        |numeric, profile, bias, resolve| {
            let summary =
                resolve().map_err(ForecastHistoricalDeferredFactorError::RecordSummary)?;
            get_historical_forecast_factors(numeric, profile, bias, summary)
                .map_err(ForecastHistoricalDeferredFactorError::Factors)
        },
    )
}

/// Run one common preparation, audit, numeric and factor sequence.
fn estimate_historical_held_using<'a, 'h, 'i, I, P, W, Q, S, R, F>(
    input: ForecastHistoricalEstimatorHeldInput<'a, 'h, 'i, I, R>,
    weight_scope: ForecastHistoricalWeightScope<'_>,
    weight_projection: &mut Q,
    calendar: &mut P,
    pow2: &mut W,
    audit_sink: &mut S,
    historical_factors: impl FnOnce(
        ForecastHistoricalNumericEstimate,
        ForecastHistoricalFactorProfile<'a>,
        Option<f64>,
        R,
    ) -> Result<Vec<ForecastFactor>, F>,
) -> ForecastHistoricalEstimatorResult<P::Error, S::Error, F, Q::Error>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    Q: ForecastHistoricalWeightProjection,
    S: ForecastHistoricalAuditSink,
    I: Eq,
{
    let ForecastHistoricalEstimatorHeldInput {
        audit_as_of,
        comparable,
        demand_shock,
        factor_extras,
        numeric,
        record_summary,
        target,
    } = input;
    let audit = audit_as_of.map(|as_of| ForecastHistoricalAuditContext {
        arrival_id: target.arrival_id,
        as_of,
        departure_id: target.departure_id,
        target_departure_time: target.departure_time,
    });
    let prepared = prepare_historical_samples(
        comparable,
        target.departure_time,
        numeric.target_total_capacity,
        weight_scope,
        weight_projection,
        audit,
    )
    .map_err(ForecastHistoricalEstimatorHeldError::WeightProjection)?;
    // empty comparable history stops before audit and every estimator phase
    let Some(prepared) = prepared else {
        return Ok(None);
    };
    // source audit observes normalized rows before any demand candidate work
    if let Some(audit) = prepared.audit() {
        audit_sink
            .emit_historical_audit(audit)
            .map_err(ForecastHistoricalEstimatorHeldError::Audit)?;
    }
    let normalized_samples = prepared
        .occurrences()
        .map(|occurrence| occurrence.normalized())
        .collect::<Vec<_>>();
    let demand_target;
    let demand_shock = match demand_shock {
        // one present context owns exactly one shared target projection
        Some(demand_shock) => {
            demand_target = DemandShockTarget {
                arrival_id: target.arrival_id.to_owned(),
                departure_id: target.departure_id.to_owned(),
                departure_time: target.departure_time,
            };
            Some(ForecastHistoricalDemandShockContext {
                as_of: demand_shock.as_of,
                baseline_full_probability: demand_shock.baseline_full_probability,
                history: demand_shock.history,
                target: &demand_target,
            })
        }
        // baseline execution carries no synthetic demand target
        None => None,
    };
    let factor_profile = ForecastHistoricalFactorProfile {
        days_until_holiday: numeric.profile.days_until_holiday,
        holiday_name: factor_extras.holiday_name,
        is_holiday_date: numeric.profile.is_holiday_date,
        is_holiday_window: numeric.profile.is_holiday_window,
        school_break_name: factor_extras.school_break_name,
        school_break_pressure: factor_extras.school_break_pressure,
        sports_event_pressure: factor_extras.sports_event_pressure,
        sports_team_name: factor_extras.sports_team_name,
        summer_weekend_pressure: factor_extras.summer_weekend_pressure,
    };
    let persisted_full_bias = numeric.persisted_full_bias;
    compose_historical_candidate(
        &normalized_samples,
        numeric,
        demand_shock,
        calendar,
        pow2,
        // settle the summary authority inside the composed factor phase
        |numeric| historical_factors(numeric, factor_profile, persisted_full_bias, record_summary),
    )
    .map_err(ForecastHistoricalEstimatorHeldError::Composition)
}

#[cfg(test)]
#[path = "forecast_historical_estimator_held_tests.rs"]
mod tests;
