//! prepare one production per-slot baseline and an explicit candidate continuation

use std::convert::Infallible;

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
    forecast_historical_capacity_statistics::NormalizedHistoricalCapacitySample,
    forecast_historical_factors::{
        ForecastHistoricalFactorError, ForecastHistoricalFactorProfile,
        ForecastHistoricalRecordSummary, get_historical_forecast_factors,
    },
    forecast_historical_sample_preparation::{
        ForecastHistoricalComparableOccurrence, ForecastHistoricalSamplePreparationError,
        ForecastHistoricalWeightProjection, ForecastHistoricalWeightScope,
        prepare_historical_samples,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCache, ForecastHistoricalSampleWeightTarget,
        ForecastWeightDemandProfile, ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        ForecastWeightTerminalLocation,
    },
    forecast_peak_calibration::ForecastPeakDemandProfile,
};

/// Hold one immutable per-slot profile shared by weight, numeric and factor phases.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalScheduledProfile<'a> {
    pub calendar_total_pressure: f64,
    pub days_until_holiday: Option<f64>,
    pub holiday_name: Option<&'a str>,
    pub is_holiday_date: bool,
    pub is_holiday_window: bool,
    pub local: ForecastWeightLocalTime,
    pub school_break_name: Option<&'a str>,
    pub school_break_pressure: f64,
    pub sports_event_pressure: f64,
    pub sports_team_name: Option<&'a str>,
    pub summer_weekend_pressure: f64,
    pub terminal: Option<ForecastWeightTerminalLocation>,
}

impl<'a> ForecastHistoricalScheduledProfile<'a> {
    /// Derive the only per-slot weight-cache target.
    fn weight_target(self) -> ForecastHistoricalSampleWeightTarget {
        ForecastHistoricalSampleWeightTarget {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: self.sports_event_pressure,
                total_pressure: self.calendar_total_pressure,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: self.is_holiday_date,
                is_window: self.is_holiday_window,
            },
            local: self.local,
            terminal: self.terminal,
        }
    }

    /// Derive peak inputs from the same immutable profile.
    const fn peak_profile(self) -> ForecastPeakDemandProfile {
        ForecastPeakDemandProfile {
            calendar_total_pressure: self.calendar_total_pressure,
            days_until_holiday: self.days_until_holiday,
            is_holiday_date: self.is_holiday_date,
            is_holiday_window: self.is_holiday_window,
        }
    }

    /// Derive factor inputs without accepting a contradictory second profile.
    const fn factor_profile(self) -> ForecastHistoricalFactorProfile<'a> {
        ForecastHistoricalFactorProfile {
            days_until_holiday: self.days_until_holiday,
            holiday_name: self.holiday_name,
            is_holiday_date: self.is_holiday_date,
            is_holiday_window: self.is_holiday_window,
            school_break_name: self.school_break_name,
            school_break_pressure: self.school_break_pressure,
            sports_event_pressure: self.sports_event_pressure,
            sports_team_name: self.sports_team_name,
            summer_weekend_pressure: self.summer_weekend_pressure,
        }
    }
}

/// Preserve composition failures and impossible prepared-state loss without fallback.
#[derive(Debug, PartialEq)]
pub enum ForecastHistoricalScheduledPairError<C, Q = Infallible> {
    WeightProjection(ForecastHistoricalSamplePreparationError<Q>),
    Composition(ForecastHistoricalCandidateCompositionError<C, ForecastHistoricalFactorError>),
    PreparedEstimateMissing,
}

/// Hold one complete production per-slot historical input.
pub struct ForecastHistoricalScheduledPairInput<'a, 'r, 'p> {
    pub comparable: Vec<ForecastHistoricalComparableOccurrence<'a>>,
    pub now_epoch_seconds: f64,
    pub persisted_full_bias: Option<f64>,
    pub profile: ForecastHistoricalScheduledProfile<'p>,
    pub record_summary: ForecastHistoricalRecordSummary,
    pub route_arrival_id: &'r str,
    pub route_departure_id: &'r str,
    pub target_departure_time: f64,
    pub target_total_capacity: f64,
}

/// Return the immediate baseline and one caller-controlled candidate continuation.
pub struct ForecastHistoricalScheduledPair<'r, 'p> {
    baseline: ForecastHistoricalCandidateEstimate,
    candidate: ForecastHistoricalScheduledCandidate<'r, 'p>,
}

impl<'r, 'p> ForecastHistoricalScheduledPair<'r, 'p> {
    /// Borrow the already-evaluated production baseline.
    pub const fn baseline(&self) -> &ForecastHistoricalCandidateEstimate {
        &self.baseline
    }

    /// Separate the evaluated baseline from its unstarted candidate continuation.
    pub fn into_parts(
        self,
    ) -> (
        ForecastHistoricalCandidateEstimate,
        ForecastHistoricalScheduledCandidate<'r, 'p>,
    ) {
        (self.baseline, self.candidate)
    }
}

/// Retain immutable normalized samples and exact baseline authority for one candidate.
pub struct ForecastHistoricalScheduledCandidate<'r, 'p> {
    baseline_full_probability: f64,
    normalized: Vec<NormalizedHistoricalCapacitySample>,
    now_epoch_seconds: f64,
    numeric: ForecastHistoricalCandidateNumericInput,
    profile: ForecastHistoricalFactorProfile<'p>,
    record_summary: ForecastHistoricalRecordSummary,
    route_arrival_id: &'r str,
    route_departure_id: &'r str,
    target_departure_time: f64,
}

impl ForecastHistoricalScheduledCandidate<'_, '_> {
    /// Return the exact evaluated baseline probability retained for candidate regularization.
    pub const fn baseline_full_probability(&self) -> f64 {
        self.baseline_full_probability
    }

    /// Return the authoritative production now observation retained for demand shock.
    pub const fn now_epoch_seconds(&self) -> f64 {
        self.now_epoch_seconds
    }

    /// Borrow the retained production route arrival ID.
    pub const fn route_arrival_id(&self) -> &str {
        self.route_arrival_id
    }

    /// Borrow the retained production route departure ID.
    pub const fn route_departure_id(&self) -> &str {
        self.route_departure_id
    }
}

impl<'r, 'p> ForecastHistoricalScheduledCandidate<'r, 'p> {
    /// Consume the continuation only when the external mode controller requests it.
    pub fn estimate<'h, 'i, I, C, W>(
        self,
        history: DemandShockAdjustmentHistory<'h, 'i, I>,
        calendar: &mut C,
        pow2: &mut W,
    ) -> Result<ForecastHistoricalCandidateEstimate, ForecastHistoricalScheduledPairError<C::Error>>
    where
        C: DemandShockCohortCalendarPort<Identity = I>,
        W: ForecastDemandShockPow2Port,
        I: Eq,
    {
        let target = DemandShockTarget {
            arrival_id: self.route_arrival_id.to_owned(),
            departure_id: self.route_departure_id.to_owned(),
            departure_time: self.target_departure_time,
        };
        let demand_shock = ForecastHistoricalDemandShockContext {
            as_of: self.now_epoch_seconds,
            baseline_full_probability: self.baseline_full_probability,
            history,
            target: &target,
        };
        compose_historical_candidate(
            &self.normalized,
            self.numeric,
            Some(demand_shock),
            calendar,
            pow2,
            |numeric| {
                get_historical_forecast_factors(
                    numeric,
                    self.profile,
                    self.numeric.persisted_full_bias,
                    self.record_summary,
                )
            },
        )
        .map_err(ForecastHistoricalScheduledPairError::Composition)?
        .ok_or(ForecastHistoricalScheduledPairError::PreparedEstimateMissing)
    }
}

/// Prepare normalized samples once and evaluate only the production baseline.
pub fn prepare_historical_scheduled_pair<'a, 'r, 'p, I, C, W, Q>(
    input: ForecastHistoricalScheduledPairInput<'a, 'r, 'p>,
    weight_projection: &mut Q,
    calendar: &mut C,
    pow2: &mut W,
) -> Result<
    Option<ForecastHistoricalScheduledPair<'r, 'p>>,
    ForecastHistoricalScheduledPairError<C::Error, Q::Error>,
>
where
    C: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    Q: ForecastHistoricalWeightProjection,
    I: Eq,
{
    let ForecastHistoricalScheduledPairInput {
        comparable,
        now_epoch_seconds,
        persisted_full_bias,
        profile,
        record_summary,
        route_arrival_id,
        route_departure_id,
        target_departure_time,
        target_total_capacity,
    } = input;
    // empty admitted history skips even eager per-slot daylight classification
    if comparable.is_empty() {
        return Ok(None);
    }
    let mut weight_cache = ForecastHistoricalSampleWeightCache::new(profile.weight_target());
    let prepared = prepare_historical_samples(
        comparable,
        target_departure_time,
        target_total_capacity,
        ForecastHistoricalWeightScope::Cached(&mut weight_cache),
        weight_projection,
        None,
    )
    .map_err(ForecastHistoricalScheduledPairError::WeightProjection)?;
    // preparation stays fallible at its owning boundary even after the local empty guard
    let Some(prepared) = prepared else {
        return Err(ForecastHistoricalScheduledPairError::PreparedEstimateMissing);
    };
    let normalized = prepared
        .occurrences()
        .map(|occurrence| occurrence.normalized())
        .collect::<Vec<_>>();
    let numeric = ForecastHistoricalCandidateNumericInput {
        persisted_full_bias,
        profile: profile.peak_profile(),
        target_total_capacity,
    };
    let factor_profile = profile.factor_profile();
    let baseline =
        compose_historical_candidate(&normalized, numeric, None, calendar, pow2, |numeric| {
            get_historical_forecast_factors(
                numeric,
                factor_profile,
                persisted_full_bias,
                record_summary,
            )
        })
        .map_err(ForecastHistoricalScheduledPairError::Composition)?
        .ok_or(ForecastHistoricalScheduledPairError::PreparedEstimateMissing)?;
    let baseline_full_probability = baseline.numeric.full_probability;
    Ok(Some(ForecastHistoricalScheduledPair {
        baseline,
        candidate: ForecastHistoricalScheduledCandidate {
            baseline_full_probability,
            normalized,
            now_epoch_seconds,
            numeric,
            profile: factor_profile,
            record_summary,
            route_arrival_id,
            route_departure_id,
            target_departure_time,
        },
    }))
}

#[cfg(test)]
#[path = "forecast_historical_scheduled_pair_tests.rs"]
mod tests;
