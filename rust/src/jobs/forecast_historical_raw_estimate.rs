//! execute the uncached diagnostic historical estimator from paired raw rows

use std::collections::BTreeSet;

use crate::jobs::{
    forecast_demand_shock_cohorts::DemandShockCohortCalendarPort,
    forecast_demand_shock_history::DemandShockPacificProjection,
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_historical_candidate_composition::ForecastHistoricalCandidateEstimate,
    forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
    forecast_historical_estimator_held::{
        ForecastHistoricalAuditSink, ForecastHistoricalDeferredFactorError,
        ForecastHistoricalEstimatorDemandShock, ForecastHistoricalEstimatorFactorExtras,
        ForecastHistoricalEstimatorHeldError, ForecastHistoricalEstimatorHeldInput,
        ForecastHistoricalEstimatorTarget, estimate_historical_held_with_deferred_summary,
    },
    forecast_historical_factors::{
        ForecastHistoricalRecordSummary, ForecastHistoricalRecordSummaryError,
    },
    forecast_historical_raw_estimator_input::{
        ForecastHistoricalExplicitRawContext, ForecastHistoricalExplicitRawRoute,
        ForecastHistoricalRawEstimatorInputError, ForecastHistoricalRawEstimatorPrelude,
        ForecastHistoricalRawOccurrence, ForecastHistoricalRawTargetProfilePort,
        prepare_historical_raw_estimator_input,
    },
    forecast_historical_sample_preparation::{
        ForecastHistoricalWeightOccurrence, ForecastHistoricalWeightProjection,
        ForecastHistoricalWeightScope,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCrossing, ForecastHistoricalSampleWeightTarget,
        ForecastWeightDemandProfile, ForecastWeightHolidayFlags, ForecastWeightLocalTime,
        ForecastWeightTerminalLocation,
    },
    forecast_peak_calibration::ForecastPeakDemandProfile,
    forecast_worker_input::ForecastWorkerRouteIdRef,
};

/// Hold one target profile and derive every overlapping consumer field from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalRawEstimateProfile<'a> {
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

impl ForecastHistoricalRawEstimateProfile<'_> {
    /// Derive the exact uncached target weight scope.
    fn weight_target(&self) -> ForecastHistoricalSampleWeightTarget {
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

    /// Derive numeric peak inputs from the same target profile.
    const fn peak_profile(&self) -> ForecastPeakDemandProfile {
        ForecastPeakDemandProfile {
            calendar_total_pressure: self.calendar_total_pressure,
            days_until_holiday: self.days_until_holiday,
            is_holiday_date: self.is_holiday_date,
            is_holiday_window: self.is_holiday_window,
        }
    }

    /// Derive ordered factor inputs without accepting a second profile.
    fn factor_extras(&self) -> ForecastHistoricalEstimatorFactorExtras<'_> {
        ForecastHistoricalEstimatorFactorExtras {
            holiday_name: self.holiday_name,
            school_break_name: self.school_break_name,
            school_break_pressure: self.school_break_pressure,
            sports_event_pressure: self.sports_event_pressure,
            sports_team_name: self.sports_team_name,
            summer_weekend_pressure: self.summer_weekend_pressure,
        }
    }
}

/// Identify one uncached row projection and its effective raw route context.
#[derive(Clone, Copy)]
pub struct ForecastHistoricalRawWeightRequest<'a, 'r> {
    pub effective_arrival_id: ForecastWorkerRouteIdRef<'r>,
    pub effective_departure_id: ForecastWorkerRouteIdRef<'r>,
    pub occurrence: ForecastHistoricalWeightOccurrence<'a>,
    pub target_departure_time: f64,
}

/// Supply crossing-local held weight fields for every selected raw occurrence.
pub trait ForecastHistoricalRawWeightProjection {
    type Error;

    /// Project one exact selected row without caching or retrying it.
    fn project_raw_weight_crossing(
        &mut self,
        request: ForecastHistoricalRawWeightRequest<'_, '_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error>;
}

/// Hold every option available only to the explicit diagnostic route context.
pub struct ForecastHistoricalRawEstimateExplicit<'r, 'h, 'i, I> {
    pub arrival_id: &'r str,
    pub audit: bool,
    pub demand_shock: Option<ForecastHistoricalEstimatorDemandShock<'h, 'i, I>>,
    pub departure_id: &'r str,
    pub persisted_full_bias: Option<f64>,
    pub record_summary: Option<ForecastHistoricalRecordSummary>,
}

/// Prevent implicit first-row routing from carrying explicit diagnostic controls.
pub enum ForecastHistoricalRawEstimateMode<'r, 'h, 'i, I> {
    Explicit(ForecastHistoricalRawEstimateExplicit<'r, 'h, 'i, I>),
    ExplicitRawRoute {
        controls: ForecastHistoricalRawEstimateExplicit<'r, 'h, 'i, I>,
        route: ForecastHistoricalExplicitRawRoute<'r>,
    },
    Implicit,
}

/// Hold one complete raw diagnostic estimator request.
pub struct ForecastHistoricalRawEstimateInput<'a, 'r, 'h, 'i, I> {
    pub mode: ForecastHistoricalRawEstimateMode<'r, 'h, 'i, I>,
    pub now_epoch_seconds: f64,
    pub occurrences: Vec<ForecastHistoricalRawOccurrence<'a>>,
    pub target_departure_time: f64,
    pub target_total_capacity: f64,
}

/// Preserve raw-prelude or held-estimator failures without reinterpretation.
#[derive(Debug, PartialEq)]
pub enum ForecastHistoricalRawEstimateError<P, L, C, A, F, Q = std::convert::Infallible> {
    Prelude(ForecastHistoricalRawEstimatorInputError<P, L>),
    Estimate(ForecastHistoricalEstimatorHeldError<C, A, F, Q>),
    ImplicitTargetMissing,
}

/// Name the complete raw estimate result across every admitted effect domain.
pub type ForecastHistoricalRawEstimateResult<P, L, C, A, F, Q = std::convert::Infallible> = Result<
    Option<ForecastHistoricalCandidateEstimate>,
    ForecastHistoricalRawEstimateError<P, L, C, A, F, Q>,
>;

/// Name this executable boundary's concrete associated error projection.
pub type ForecastHistoricalRawEstimateExecutionResult<H, C, A> =
    ForecastHistoricalRawEstimateResult<
        <H as ForecastHistoricalRawTargetProfilePort>::Error,
        <C as ForecastLocalCalendarProjection>::Error,
        <C as DemandShockPacificProjection>::Error,
        <A as ForecastHistoricalAuditSink>::Error,
        ForecastHistoricalDeferredFactorError<ForecastHistoricalRecordSummaryError>,
        <H as ForecastHistoricalRawWeightProjection>::Error,
    >;

/// Retain explicit controls after their route context enters the raw prelude.
enum ForecastHistoricalRuntimeControls<'r, 'h, 'i, I> {
    Explicit {
        arrival_id: &'r str,
        audit: bool,
        demand_shock: Option<ForecastHistoricalEstimatorDemandShock<'h, 'i, I>>,
        departure_id: &'r str,
        persisted_full_bias: Option<f64>,
    },
    Implicit,
}

/// Adapt the accepted held weight boundary to the effective raw route.
struct ForecastHistoricalRawWeightAdapter<'a, 'r, H> {
    held: &'a mut H,
    route: &'a crate::jobs::forecast_historical_raw_estimator_input::ForecastHistoricalRawEstimatorRoute<'a, 'r>,
}

impl<H> ForecastHistoricalWeightProjection for ForecastHistoricalRawWeightAdapter<'_, '_, H>
where
    H: ForecastHistoricalRawWeightProjection,
{
    type Error = H::Error;

    /// Forward one selected occurrence with the same effective raw route.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        self.held
            .project_raw_weight_crossing(ForecastHistoricalRawWeightRequest {
                effective_arrival_id: self.route.arrival_id(),
                effective_departure_id: self.route.departure_id(),
                occurrence,
                target_departure_time,
            })
    }
}

/// Execute raw selection, uncached preparation, audit, numeric and factor phases.
pub fn estimate_historical_raw<'a, 'r, 'h, 'i, 'p, I, H, C, W, A>(
    input: ForecastHistoricalRawEstimateInput<'a, 'r, 'h, 'i, I>,
    holidays: &BTreeSet<ForecastLocalDate>,
    held: &mut H,
    calendar: &mut C,
    pow2: &mut W,
    audit: &mut A,
) -> ForecastHistoricalRawEstimateExecutionResult<H, C, A>
where
    H: ForecastHistoricalRawTargetProfilePort<Profile = ForecastHistoricalRawEstimateProfile<'p>>
        + ForecastHistoricalRawWeightProjection,
    C: ForecastLocalCalendarProjection + DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    A: ForecastHistoricalAuditSink,
    I: Eq,
{
    let ForecastHistoricalRawEstimateInput {
        mode,
        now_epoch_seconds,
        occurrences,
        target_departure_time,
        target_total_capacity,
    } = input;
    let implicit_target = occurrences.first().map(|occurrence| {
        let crossing = occurrence.shared();
        (
            crossing.arrival_id.clone().into_owned(),
            crossing.departure_id.clone().into_owned(),
        )
    });
    // only explicit mode can introduce route, audit, candidate or calibration controls
    let (explicit_context, controls) = match mode {
        ForecastHistoricalRawEstimateMode::Explicit(explicit) => (
            Some(ForecastHistoricalExplicitRawContext {
                record_summary: explicit.record_summary,
                route: ForecastHistoricalExplicitRawRoute {
                    arrival_id: ForecastWorkerRouteIdRef::Text(explicit.arrival_id),
                    departure_id: ForecastWorkerRouteIdRef::Text(explicit.departure_id),
                },
            }),
            ForecastHistoricalRuntimeControls::Explicit {
                arrival_id: explicit.arrival_id,
                audit: explicit.audit,
                demand_shock: explicit.demand_shock,
                departure_id: explicit.departure_id,
                persisted_full_bias: explicit.persisted_full_bias,
            },
        ),
        ForecastHistoricalRawEstimateMode::ExplicitRawRoute { controls, route } => (
            Some(ForecastHistoricalExplicitRawContext {
                record_summary: controls.record_summary,
                route,
            }),
            ForecastHistoricalRuntimeControls::Explicit {
                arrival_id: controls.arrival_id,
                audit: controls.audit,
                demand_shock: controls.demand_shock,
                departure_id: controls.departure_id,
                persisted_full_bias: controls.persisted_full_bias,
            },
        ),
        ForecastHistoricalRawEstimateMode::Implicit => {
            (None, ForecastHistoricalRuntimeControls::Implicit)
        }
    };
    let raw = prepare_historical_raw_estimator_input(
        ForecastHistoricalRawEstimatorPrelude {
            explicit_context,
            now_epoch_seconds,
            occurrences,
            target_departure_time,
        },
        holidays,
        held,
        calendar,
    )
    .map_err(ForecastHistoricalRawEstimateError::Prelude)?;
    // no raw selection stops before weight, audit, summary or candidate work
    let Some(raw) = raw else {
        return Ok(None);
    };
    let (comparable, profile, route, deferred_summary, target_departure_time, now_epoch_seconds) =
        raw.into_parts();
    // retain explicit controls or the exact first-raw implicit target authority
    let (target_arrival_id, target_departure_id, audit_as_of, demand_shock, persisted_full_bias) =
        match controls {
            ForecastHistoricalRuntimeControls::Explicit {
                arrival_id,
                audit,
                demand_shock,
                departure_id,
                persisted_full_bias,
            } => (
                arrival_id,
                departure_id,
                audit.then_some(now_epoch_seconds),
                demand_shock,
                persisted_full_bias,
            ),
            // implicit target identity remains the first raw row even when filtered
            ForecastHistoricalRuntimeControls::Implicit => {
                let Some(target) = implicit_target.as_ref() else {
                    return Err(ForecastHistoricalRawEstimateError::ImplicitTargetMissing);
                };
                (target.0.as_str(), target.1.as_str(), None, None, None)
            }
        };
    let weight_target = profile.weight_target();
    let factor_extras = profile.factor_extras();
    let numeric_profile = profile.peak_profile();
    let mut weight_projection = ForecastHistoricalRawWeightAdapter {
        held,
        route: &route,
    };
    estimate_historical_held_with_deferred_summary(
        ForecastHistoricalEstimatorHeldInput {
            audit_as_of,
            comparable,
            demand_shock,
            factor_extras,
            numeric: crate::jobs::forecast_historical_candidate_composition::ForecastHistoricalCandidateNumericInput {
                persisted_full_bias,
                profile: numeric_profile,
                target_total_capacity,
            },
            // summary evaluation remains inside the accepted final factor callback
            record_summary: move || deferred_summary.resolve(),
            target: ForecastHistoricalEstimatorTarget {
                arrival_id: target_arrival_id,
                departure_id: target_departure_id,
                departure_time: target_departure_time,
            },
        },
        ForecastHistoricalWeightScope::Uncached(weight_target),
        &mut weight_projection,
        calendar,
        pow2,
        audit,
    )
    .map_err(ForecastHistoricalRawEstimateError::Estimate)
}

#[cfg(test)]
#[path = "forecast_historical_raw_estimate_tests.rs"]
mod tests;
