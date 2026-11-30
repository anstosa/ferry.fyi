//! established reference and recent-regime cohorts over an accepted history index

use std::collections::BTreeSet;

use crate::jobs::{
    forecast_demand_shock_history::{
        DemandShockHistoryError, DemandShockHistoryIndex, DemandShockHour, DemandShockMonth,
        DemandShockPacificProjection, DemandShockTarget, get_comparable_demand_rows_with_anchor,
        validate_demand_shock_projection_identity,
    },
    forecast_demand_shock_signal::{
        DemandShockCapacityObservation, ForecastDemandShockPow2Port, ForecastDemandShockSignal,
        WeightedShare, get_effective_sample_size, get_half_life_weight,
        get_incremental_regime_signal, get_weighted_mean, normalize_occupied_share,
    },
};

const REFERENCE_HALF_LIFE_SECONDS: f64 = 180.0 * 24.0 * 60.0 * 60.0;
const RECENT_HALF_LIFE_SECONDS: f64 = 7.0 * 24.0 * 60.0 * 60.0;
const FINALIZATION_LAG_SECONDS: f64 = 10.0 * 60.0;
const MIN_REFERENCE_ROWS: usize = 20;
const MIN_REFERENCE_EFFECTIVE_SIZE: f64 = 12.0;
const MIN_RECENT_ROWS: usize = 8;
const MIN_RECENT_EFFECTIVE_SIZE: f64 = 5.0;
const MIN_RECENT_SERVICE_DATES: usize = 2;

/// Hold one already-normalized base estimator sample and its exact weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockBaseSample {
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
    pub weight: f64,
}

/// Seal the target-capacity domain admitted by the source's top-level guard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockCohortTargetCapacity(f64);

impl DemandShockCohortTargetCapacity {
    /// Admit exactly values for which the source `targetCapacity <= 0` guard is false.
    pub fn new(value: f64) -> Option<Self> {
        // zero and negative capacities stop before cohort work in the source
        if value <= 0.0 {
            return None;
        }
        Some(Self(value))
    }

    /// Return the original target capacity including an admitted NaN.
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// Carry the exact Pacific calendar observations needed by one cohort scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockCohortCalendarObservation {
    pub recent_start: f64,
    pub reference_start: f64,
}

/// Extend the accepted Pacific projection authority with calendar window arithmetic.
pub trait DemandShockCohortCalendarPort: DemandShockPacificProjection {
    /// Observe the two-year and twenty-one-day Pacific calendar bounds.
    fn observe_cohort_calendar(
        &mut self,
        as_of: f64,
    ) -> Result<DemandShockCohortCalendarObservation, Self::Error>;
}

/// Preserve one established reference cohort's complete numeric state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandShockReferenceStats {
    pub effective_sample_size: f64,
    pub mean: f64,
    pub sample_size: usize,
}

/// Separate calendar failures from accepted history-index selection failures.
#[derive(Debug, Eq, PartialEq)]
pub enum DemandShockCohortError<E> {
    Calendar(E),
    History(DemandShockHistoryError<E>),
}

/// Calculate the exact weighted occupied share of held base estimator samples.
pub fn get_base_occupied_share(
    samples: &[DemandShockBaseSample],
    target_capacity: DemandShockCohortTargetCapacity,
) -> Option<f64> {
    let target_capacity = target_capacity.value();
    get_weighted_mean(samples.iter().map(|sample| {
        let value = normalize_occupied_share(
            DemandShockCapacityObservation {
                drive_up_capacity: sample.drive_up_capacity,
                reservable_capacity: sample.reservable_capacity,
                total_capacity: target_capacity,
            },
            target_capacity,
        )
        .expect("admitted target capacity remains in the numeric normalization domain");
        WeightedShare {
            value,
            weight: sample.weight,
        }
    }))
}

/// Calculate one established two-year reference cohort for an explicit anchor.
pub fn get_reference_stats<'a, I, P, W>(
    anchor_time: f64,
    as_of: f64,
    history: &DemandShockHistoryIndex<'a, I>,
    target: &DemandShockTarget,
    target_capacity: DemandShockCohortTargetCapacity,
    calendar: &mut P,
    pow2: &mut W,
) -> Result<Option<DemandShockReferenceStats>, DemandShockCohortError<P::Error>>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    validate_demand_shock_projection_identity(history, calendar)
        .map_err(DemandShockCohortError::History)?;
    let observation = calendar.observe_cohort_calendar(as_of);
    validate_demand_shock_projection_identity(history, calendar)
        .map_err(DemandShockCohortError::History)?;
    let observation = observation.map_err(DemandShockCohortError::Calendar)?;
    let selection = get_comparable_demand_rows_with_anchor(
        history,
        target,
        anchor_time,
        observation.reference_start,
        observation.recent_start,
        calendar,
    )
    .map_err(DemandShockCohortError::History)?;
    let anchor_hour = selection.anchor_hour;
    let anchor_month = selection.anchor_month;
    let target_capacity = target_capacity.value();
    let mut weighted_shares = Vec::with_capacity(selection.rows.len());
    // retain the accepted bucket-concatenation order through every accumulation
    for row in selection.rows {
        let crossing = row.crossing();
        let share = normalize_occupied_share(
            DemandShockCapacityObservation {
                drive_up_capacity: crossing.drive_up_capacity,
                reservable_capacity: crossing.reservable_capacity,
                total_capacity: crossing.total_capacity,
            },
            target_capacity,
        );
        // only the source nullable normalization result leaves the cohort
        let Some(share) = share else {
            continue;
        };
        let hour_weight = get_hour_weight(anchor_hour, row.bucket().hour());
        let recency_weight = get_half_life_weight(
            as_of - row.adjusted_departure_time(),
            REFERENCE_HALF_LIFE_SECONDS,
            pow2,
        );
        let season_weight = if get_month_distance(anchor_month, row.month())
            .is_some_and(|distance| distance <= 1)
        {
            1.0
        } else {
            0.5
        };
        weighted_shares.push(WeightedShare {
            value: share,
            weight: hour_weight * recency_weight * season_weight,
        });
    }
    let weights = weighted_shares
        .iter()
        .map(|sample| sample.weight)
        .collect::<Vec<_>>();
    let effective_sample_size = get_effective_sample_size(&weights);
    let mean = get_weighted_mean(weighted_shares.iter().copied());
    // all three established-cohort gates are strict lower bounds
    if weighted_shares.len() < MIN_REFERENCE_ROWS
        || effective_sample_size < MIN_REFERENCE_EFFECTIVE_SIZE
        || mean.is_none()
    {
        return Ok(None);
    }
    Ok(Some(DemandShockReferenceStats {
        effective_sample_size,
        mean: mean.expect("established reference gate retained a mean"),
        sample_size: weighted_shares.len(),
    }))
}

/// Calculate the established recent-regime signal against one reference cohort.
pub fn get_recent_regime_signal<'a, I, P, W>(
    as_of: f64,
    base_samples: &[DemandShockBaseSample],
    history: &DemandShockHistoryIndex<'a, I>,
    target: &DemandShockTarget,
    target_capacity: DemandShockCohortTargetCapacity,
    calendar: &mut P,
    pow2: &mut W,
) -> Result<Option<ForecastDemandShockSignal>, DemandShockCohortError<P::Error>>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    let reference = get_reference_stats(
        target.departure_time,
        as_of,
        history,
        target,
        target_capacity,
        calendar,
        pow2,
    )?;
    let base_occupied_share = get_base_occupied_share(base_samples, target_capacity);
    // recent work requires both an established reference and exact base state
    let (Some(reference), Some(base_occupied_share)) = (reference, base_occupied_share) else {
        return Ok(None);
    };
    validate_demand_shock_projection_identity(history, calendar)
        .map_err(DemandShockCohortError::History)?;
    let observation = calendar.observe_cohort_calendar(as_of);
    validate_demand_shock_projection_identity(history, calendar)
        .map_err(DemandShockCohortError::History)?;
    let observation = observation.map_err(DemandShockCohortError::Calendar)?;
    let selection = get_comparable_demand_rows_with_anchor(
        history,
        target,
        target.departure_time,
        observation.recent_start,
        as_of - FINALIZATION_LAG_SECONDS,
        calendar,
    )
    .map_err(DemandShockCohortError::History)?;
    let anchor_hour = selection.anchor_hour;
    let target_capacity = target_capacity.value();
    let mut weighted_shares = Vec::with_capacity(selection.rows.len());
    let mut service_dates = BTreeSet::new();
    // preserve bucket and row order while retaining distinct service-date evidence
    for row in selection.rows {
        let crossing = row.crossing();
        let share = normalize_occupied_share(
            DemandShockCapacityObservation {
                drive_up_capacity: crossing.drive_up_capacity,
                reservable_capacity: crossing.reservable_capacity,
                total_capacity: crossing.total_capacity,
            },
            target_capacity,
        );
        // null normalized rows contribute neither count nor service-date evidence
        let Some(share) = share else {
            continue;
        };
        let hour_weight = get_hour_weight(anchor_hour, row.bucket().hour());
        let recency_weight = get_half_life_weight(
            as_of - row.adjusted_departure_time(),
            RECENT_HALF_LIFE_SECONDS,
            pow2,
        );
        service_dates.insert(row.bucket().service_date());
        weighted_shares.push(WeightedShare {
            value: share,
            weight: hour_weight * recency_weight,
        });
    }
    let weights = weighted_shares
        .iter()
        .map(|sample| sample.weight)
        .collect::<Vec<_>>();
    let effective_sample_size = get_effective_sample_size(&weights);
    let observed_occupied_share = get_weighted_mean(weighted_shares.iter().copied());
    // recent evidence must pass row, effective-size, service-date and mean gates
    if weighted_shares.len() < MIN_RECENT_ROWS
        || effective_sample_size < MIN_RECENT_EFFECTIVE_SIZE
        || service_dates.len() < MIN_RECENT_SERVICE_DATES
        || observed_occupied_share.is_none()
    {
        return Ok(None);
    }
    Ok(Some(get_incremental_regime_signal(
        base_occupied_share,
        effective_sample_size,
        observed_occupied_share.expect("established recent gate retained a mean"),
        reference.mean,
        weighted_shares.len(),
    )))
}

/// Map exact circular local-hour distance to the source cohort weight.
fn get_hour_weight(anchor: DemandShockHour, candidate: DemandShockHour) -> f64 {
    let distance = match (anchor, candidate) {
        (DemandShockHour::Valid(left), DemandShockHour::Valid(right))
            if left < 24 && right < 24 =>
        {
            let direct = left.abs_diff(right);
            Some(direct.min(24 - direct))
        }
        _ => None,
    };
    match distance {
        Some(0) => 1.0,
        Some(1) => 0.75,
        Some(2) => 0.5,
        _ => 0.0,
    }
}

/// Calculate circular month distance over valid Pacific month fields.
fn get_month_distance(left: DemandShockMonth, right: DemandShockMonth) -> Option<u8> {
    match (left, right) {
        (DemandShockMonth::Valid(left), DemandShockMonth::Valid(right))
            if (1..=12).contains(&left) && (1..=12).contains(&right) =>
        {
            let direct = left.abs_diff(right);
            Some(direct.min(12 - direct))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "forecast_demand_shock_cohorts_tests.rs"]
mod tests;
