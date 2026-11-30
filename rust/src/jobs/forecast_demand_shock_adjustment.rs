//! full pure demand-shock adjustment composition over raw or accepted indexed history

use crate::jobs::{
    forecast_demand_shock_cohorts::{
        DemandShockBaseSample, DemandShockCohortCalendarPort, DemandShockCohortError,
        DemandShockCohortTargetCapacity, get_recent_regime_signal, get_reference_stats,
    },
    forecast_demand_shock_history::{
        DemandShockCrossing, DemandShockHistoryError, DemandShockHistoryIndex, DemandShockTarget,
        create_demand_shock_history_index, get_eligible_direction_rows_from,
    },
    forecast_demand_shock_signal::{
        DemandShockCapacityObservation, DemandShockSameDaySample, ForecastDemandShockAdjustment,
        ForecastDemandShockPow2Port, ForecastDemandShockSignal, combine_demand_shock_signals,
        get_same_day_signal, normalize_occupied_share,
    },
};

const SAME_DAY_WINDOW_SECONDS: f64 = 4.0 * 60.0 * 60.0;
const MAX_SAME_DAY_ROWS: usize = 5;

/// Preserve whether the source supplied raw crossings or one already-accepted index.
pub enum DemandShockAdjustmentHistory<'a, 'i, I> {
    Raw(&'a [DemandShockCrossing]),
    Indexed(&'i DemandShockHistoryIndex<'a, I>),
}

/// Distinguish index construction, index selection and cohort failures.
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastDemandShockAdjustmentError<E> {
    Cohort(DemandShockCohortError<E>),
    History(DemandShockHistoryError<E>),
    Selection(DemandShockHistoryError<()>),
}

/// Derive the exact same-day signal after selecting the newest five eligible rows.
pub fn get_history_same_day_signal<'a, I, P, W>(
    as_of: f64,
    history: &DemandShockHistoryIndex<'a, I>,
    target: &DemandShockTarget,
    target_capacity: DemandShockCohortTargetCapacity,
    calendar: &mut P,
    pow2: &mut W,
) -> Result<Option<ForecastDemandShockSignal>, ForecastDemandShockAdjustmentError<P::Error>>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    let mut selected =
        get_eligible_direction_rows_from(history, target, as_of, as_of - SAME_DAY_WINDOW_SECONDS)
            .map_err(ForecastDemandShockAdjustmentError::Selection)?;
    // stable descending sorting keeps equal adjusted times in accepted index order
    selected.sort_by(|left, right| {
        right
            .adjusted_departure_time()
            .partial_cmp(&left.adjusted_departure_time())
            .expect("accepted history adjusted times remain non-NaN")
    });
    selected.truncate(MAX_SAME_DAY_ROWS);
    let mut samples = Vec::with_capacity(selected.len());
    // derive residuals only after the fixed newest-five selection
    for row in selected {
        let crossing = row.crossing();
        let observed_occupied_share = normalize_occupied_share(
            DemandShockCapacityObservation {
                drive_up_capacity: crossing.drive_up_capacity,
                reservable_capacity: crossing.reservable_capacity,
                total_capacity: crossing.total_capacity,
            },
            target_capacity.value(),
        );
        let reference = get_reference_stats(
            row.adjusted_departure_time(),
            as_of,
            history,
            target,
            target_capacity,
            calendar,
            pow2,
        )
        .map_err(ForecastDemandShockAdjustmentError::Cohort)?;
        // missing observed or reference state leaves a hole without backfilling
        let (Some(observed_occupied_share), Some(reference)) = (observed_occupied_share, reference)
        else {
            continue;
        };
        samples.push(DemandShockSameDaySample {
            age_minutes: (as_of - row.adjusted_departure_time()) / 60.0,
            observed_occupied_share,
            reference_occupied_share: reference.mean,
        });
    }
    Ok(get_same_day_signal(
        (target.departure_time - as_of) / (60.0 * 60.0),
        &samples,
        pow2,
    ))
}

/// Calculate the complete pure adjustment over raw or preindexed held history.
pub fn get_demand_shock_adjustment<'a, 'i, I, P, W>(
    as_of: f64,
    base_samples: &[DemandShockBaseSample],
    history: DemandShockAdjustmentHistory<'a, 'i, I>,
    target: &DemandShockTarget,
    target_capacity: f64,
    calendar: &mut P,
    pow2: &mut W,
) -> Result<ForecastDemandShockAdjustment, ForecastDemandShockAdjustmentError<P::Error>>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    let Some(target_capacity) = DemandShockCohortTargetCapacity::new(target_capacity) else {
        return Ok(combine_demand_shock_signals(None, None));
    };
    match history {
        DemandShockAdjustmentHistory::Raw(rows) => {
            let index = create_demand_shock_history_index(rows, calendar)
                .map_err(ForecastDemandShockAdjustmentError::History)?;
            get_demand_shock_adjustment_from_index(
                as_of,
                base_samples,
                &index,
                target,
                target_capacity,
                calendar,
                pow2,
            )
        }
        DemandShockAdjustmentHistory::Indexed(index) => get_demand_shock_adjustment_from_index(
            as_of,
            base_samples,
            index,
            target,
            target_capacity,
            calendar,
            pow2,
        ),
    }
}

/// Compose recent and same-day signals once one exact index is held.
fn get_demand_shock_adjustment_from_index<'a, I, P, W>(
    as_of: f64,
    base_samples: &[DemandShockBaseSample],
    history: &DemandShockHistoryIndex<'a, I>,
    target: &DemandShockTarget,
    target_capacity: DemandShockCohortTargetCapacity,
    calendar: &mut P,
    pow2: &mut W,
) -> Result<ForecastDemandShockAdjustment, ForecastDemandShockAdjustmentError<P::Error>>
where
    P: DemandShockCohortCalendarPort<Identity = I>,
    W: ForecastDemandShockPow2Port,
    I: Eq,
{
    let recent_regime = get_recent_regime_signal(
        as_of,
        base_samples,
        history,
        target,
        target_capacity,
        calendar,
        pow2,
    )
    .map_err(ForecastDemandShockAdjustmentError::Cohort)?;
    let same_day =
        get_history_same_day_signal(as_of, history, target, target_capacity, calendar, pow2)?;
    Ok(combine_demand_shock_signals(recent_regime, same_day))
}

#[cfg(test)]
#[path = "forecast_demand_shock_adjustment_tests.rs"]
mod tests;
