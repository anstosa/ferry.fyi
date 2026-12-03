//! Bind one route's canonical history to its raw database observations.

use std::{cell::OnceCell, collections::HashMap};

use crate::{
    contract::Crossing,
    jobs::{
        forecast_demand_shock_history::{DemandShockCrossing, DemandShockRouteId},
        forecast_historical_factors::{ForecastHistoricalCount, ForecastHistoricalRecordSummary},
        forecast_historical_sample_preparation::{
            ForecastHistoricalComparableObservation, ForecastHistoricalComparableOccurrence,
            ForecastHistoricalComparableOccurrenceError,
        },
        forecast_schedule_read_prepare::{ForecastScheduleReadsReady, HistoricalRecordSummary},
        forecast_worker_input::ForecastWorkerRawRouteId,
    },
};

const MAX_SAFE_INTEGER: f64 = ((1_u64 << 53) - 1) as f64;

/// Identify which database count cannot enter historical factor formatting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastScheduleHistoryCountField {
    HistoryYears,
    TotalSailings,
}

/// Reject only malformed alignment, identity, or already-defined occurrence fields.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastScheduleHistoryInputError {
    Count {
        field: ForecastScheduleHistoryCountField,
        source_bits: u64,
    },
    LengthMismatch {
        crossings: usize,
        observations: usize,
    },
    Occurrence {
        index: usize,
        source: ForecastHistoricalComparableOccurrenceError,
    },
    UnknownCrossing,
}

/// Retain validated raw observations beside stable canonical slice identity.
pub struct ForecastScheduleHistoryInputs<'a> {
    crossings: &'a [Crossing],
    demand_shock_crossings: OnceCell<Vec<DemandShockCrossing>>,
    observations: &'a [ForecastHistoricalComparableObservation],
    occurrence_by_identity: HashMap<*const Crossing, usize>,
    record_summary: ForecastHistoricalRecordSummary,
}

impl<'a> ForecastScheduleHistoryInputs<'a> {
    /// Borrow every canonical row in original database order.
    pub const fn crossings(&self) -> &'a [Crossing] {
        self.crossings
    }

    /// Return the exact safe-integer route summary used by historical factors.
    pub const fn record_summary(&self) -> ForecastHistoricalRecordSummary {
        self.record_summary
    }

    /// Project demand-shock history lazily so disabled mode allocates nothing.
    pub fn demand_shock_crossings(&self) -> &[DemandShockCrossing] {
        self.demand_shock_crossings.get_or_init(|| {
            self.crossings
                .iter()
                .zip(self.observations)
                .map(|(crossing, observation)| project_demand_shock_crossing(crossing, observation))
                .collect()
        })
    }

    /// Recreate one owned estimator occurrence from its validated aligned row.
    pub fn comparable(
        &self,
        crossing: &'a Crossing,
    ) -> Result<ForecastHistoricalComparableOccurrence<'a>, ForecastScheduleHistoryInputError> {
        let identity = std::ptr::from_ref(crossing);
        let Some(&index) = self.occurrence_by_identity.get(&identity) else {
            return Err(ForecastScheduleHistoryInputError::UnknownCrossing);
        };
        // immutable canonical rows and stored observations preserve the preparation invariant
        Ok(
            ForecastHistoricalComparableOccurrence::new(crossing, self.observations[index].clone())
                .expect("prepared historical occurrence remains valid"),
        )
    }

    /// Preserve candidate order and duplicate references through constant-time lookup.
    pub fn comparables<I>(
        &self,
        crossings: I,
    ) -> Result<Vec<ForecastHistoricalComparableOccurrence<'a>>, ForecastScheduleHistoryInputError>
    where
        I: IntoIterator<Item = &'a Crossing>,
    {
        let crossings = crossings.into_iter();
        let mut comparable = Vec::with_capacity(crossings.size_hint().0);
        // each candidate is resolved by exact object identity rather than value equality
        for crossing in crossings {
            comparable.push(self.comparable(crossing)?);
        }
        Ok(comparable)
    }
}

/// Validate one complete ready route read and bind its reusable identities once.
pub fn prepare_forecast_schedule_history_inputs<'a, T, B, D, V>(
    reads: &'a ForecastScheduleReadsReady<T, B, Crossing, D, V>,
    observations: &'a [ForecastHistoricalComparableObservation],
) -> Result<ForecastScheduleHistoryInputs<'a>, ForecastScheduleHistoryInputError> {
    let crossings = reads.crossings.as_slice();
    // aligned raw rows are indivisible from the canonical database result
    if crossings.len() != observations.len() {
        return Err(ForecastScheduleHistoryInputError::LengthMismatch {
            crossings: crossings.len(),
            observations: observations.len(),
        });
    }
    let record_summary = project_record_summary(reads.record_summary)?;
    let mut occurrence_by_identity = HashMap::with_capacity(crossings.len());
    // validate each canonical/raw pair before exposing any partial prepared value
    for (index, (crossing, observation)) in crossings.iter().zip(observations.iter()).enumerate() {
        ForecastHistoricalComparableOccurrence::new(crossing, observation.clone())
            .map_err(|source| ForecastScheduleHistoryInputError::Occurrence { index, source })?;
        occurrence_by_identity.insert(std::ptr::from_ref(crossing), index);
    }
    Ok(ForecastScheduleHistoryInputs {
        crossings,
        demand_shock_crossings: OnceCell::new(),
        observations,
        occurrence_by_identity,
        record_summary,
    })
}

/// Convert one database summary number without rounding or string coercion.
fn project_count(
    field: ForecastScheduleHistoryCountField,
    value: f64,
) -> Result<ForecastHistoricalCount, ForecastScheduleHistoryInputError> {
    // only exact nonnegative JavaScript-safe integers can be represented by the accepted type
    if !value.is_finite()
        || value < 0.0
        || (value == 0.0 && value.is_sign_negative())
        || value.fract() != 0.0
        || value > MAX_SAFE_INTEGER
    {
        return Err(ForecastScheduleHistoryInputError::Count {
            field,
            source_bits: value.to_bits(),
        });
    }
    Ok(ForecastHistoricalCount::new(value as u64)
        .expect("checked JavaScript-safe count remains in the accepted count domain"))
}

/// Convert both exact read summary fields before route estimation starts.
fn project_record_summary(
    summary: HistoricalRecordSummary,
) -> Result<ForecastHistoricalRecordSummary, ForecastScheduleHistoryInputError> {
    Ok(ForecastHistoricalRecordSummary {
        history_years: project_count(
            ForecastScheduleHistoryCountField::HistoryYears,
            summary.history_years,
        )?,
        total_sailings: project_count(
            ForecastScheduleHistoryCountField::TotalSailings,
            summary.total_sailings,
        )?,
    })
}

/// Preserve the database route ID's int4-versus-text shape in demand keys.
fn project_route_id(value: &ForecastWorkerRawRouteId) -> DemandShockRouteId {
    match value {
        ForecastWorkerRawRouteId::Int4(value) => DemandShockRouteId::Int4(*value),
        ForecastWorkerRawRouteId::Text(value) => DemandShockRouteId::Text(value.clone()),
    }
}

/// Project fields read by the actual demand-shock index from the same raw occurrence.
fn project_demand_shock_crossing(
    crossing: &Crossing,
    observation: &ForecastHistoricalComparableObservation,
) -> DemandShockCrossing {
    DemandShockCrossing {
        arrival_id: project_route_id(&observation.arrival_id),
        departure_id: project_route_id(&observation.departure_id),
        departure_delta: crossing.departure_delta,
        departure_time: crossing.departure_time,
        drive_up_capacity: observation.capacities.drive_up_capacity.unwrap_or(0.0),
        is_cancelled: crossing.is_cancelled,
        reservable_capacity: observation.capacities.reservable_capacity,
        total_capacity: observation.capacities.total_capacity.unwrap_or(0.0),
    }
}

#[cfg(test)]
#[path = "forecast_schedule_history_inputs_tests.rs"]
mod tests;
