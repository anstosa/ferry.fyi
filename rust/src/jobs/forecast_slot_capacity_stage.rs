//! Prepare blended, weather-adjusted and rollover capacity before estimate assembly.

use std::future::Future;

use super::{
    forecast_capacity_blend::{
        ForecastCapacityBlend, ForecastCapacityPair, ForecastHistoricalCapacity,
        blend_forecast_capacity, round_forecast_capacity,
    },
    forecast_capacity_reporting::{CapacityReportingCrossing, CapacityReportingGate},
};

/// Bind a reported or deliberately suppressed value to the original slot crossing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastSlotLive<'a> {
    Absent,
    Reported(&'a CapacityReportingCrossing),
    Suppressed(&'a CapacityReportingCrossing),
}

impl<'a> ForecastSlotLive<'a> {
    /// Borrow only an original crossing admitted to the blend.
    fn for_blend(self) -> Option<&'a CapacityReportingCrossing> {
        match self {
            Self::Reported(crossing) => Some(crossing),
            Self::Absent | Self::Suppressed(_) => None,
        }
    }

    /// Keep the original crossing for weather ceilings and cancellation.
    fn original(self) -> Option<&'a CapacityReportingCrossing> {
        match self {
            Self::Reported(crossing) | Self::Suppressed(crossing) => Some(crossing),
            Self::Absent => None,
        }
    }
}

/// Hold one selected forecast slot before weather and cancellation arithmetic.
pub struct ForecastSlotCapacityInput<'a, Historical> {
    pub gate: CapacityReportingGate,
    pub has_passed: bool,
    pub historical: Option<&'a Historical>,
    pub live: ForecastSlotLive<'a>,
    /// Source nullish ceilings are independent from coercion in the blend.
    pub live_drive_up_ceiling: Option<f64>,
    pub live_reservable_ceiling: Option<f64>,
    pub now_milliseconds: f64,
    pub rollover_demand: f64,
    pub slot_time_milliseconds: f64,
    pub total_capacity: f64,
}

/// Carry the exact pair and original live ceilings into one weather call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastSlotWeatherAdjustment {
    pub blended: ForecastCapacityPair,
    pub live_drive_up_capacity: f64,
    pub live_reservable_capacity: f64,
    pub slot_time_milliseconds: f64,
}

/// Provide held weather adjustment without choosing forecast source or rollover.
pub trait ForecastSlotWeatherAdjustmentPort {
    type Error;
    type Adjustment<'a>: Future<Output = Result<ForecastCapacityPair, Self::Error>>
    where
        Self: 'a;

    /// Start the original weather calculation once for an eligible slot.
    fn adjust(&mut self, request: ForecastSlotWeatherAdjustment) -> Self::Adjustment<'_>;
}

/// Retain each capacity projection for factors, rollover and finalization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastSlotCapacityStage {
    pub adjusted: ForecastCapacityPair,
    pub blended: ForecastCapacityPair,
    pub constrained: ForecastCapacityPair,
    pub next_rollover_demand: f64,
    pub rollover_adjusted: ForecastCapacityPair,
}

/// Hold the original ceiling and carry while either weather path is pending.
struct PreparedSlotCapacity {
    weather: ForecastSlotWeatherAdjustment,
    has_passed: bool,
    is_cancelled: bool,
    rollover_demand: f64,
    total_capacity: f64,
}

/// Blend, await eligible weather, constrain and consume active rollover once.
pub async fn prepare_forecast_slot_capacity<Historical, Weather>(
    input: ForecastSlotCapacityInput<'_, Historical>,
    weather: &mut Weather,
) -> Result<Option<ForecastSlotCapacityStage>, Weather::Error>
where
    Historical: ForecastHistoricalCapacity,
    Weather: ForecastSlotWeatherAdjustmentPort,
{
    // an unestimated slot starts no adjustment
    let Some(prepared) = begin_slot_capacity(input) else {
        return Ok(None);
    };
    // passed slots never ask for weather
    let adjusted = if prepared.has_passed {
        prepared.weather.blended
    } else {
        weather.adjust(prepared.weather).await?
    };
    Ok(Some(finish_slot_capacity(prepared, adjusted)))
}

/// Complete a slot with already-held weather without constructing or polling a future.
pub fn prepare_held_forecast_slot_capacity<Historical>(
    input: ForecastSlotCapacityInput<'_, Historical>,
    weather: impl FnOnce(ForecastSlotWeatherAdjustment) -> ForecastCapacityPair,
) -> Option<ForecastSlotCapacityStage>
where
    Historical: ForecastHistoricalCapacity,
{
    let prepared = begin_slot_capacity(input)?;
    // only nonpassed slots use the held weather observations
    let adjusted = if prepared.has_passed {
        prepared.weather.blended
    } else {
        weather(prepared.weather)
    };
    Some(finish_slot_capacity(prepared, adjusted))
}

/// Select exact blend and original ceilings before touching weather.
fn begin_slot_capacity<Historical>(
    input: ForecastSlotCapacityInput<'_, Historical>,
) -> Option<PreparedSlotCapacity>
where
    Historical: ForecastHistoricalCapacity,
{
    let blended = match blend_forecast_capacity(
        input.historical,
        input.live.for_blend(),
        input.slot_time_milliseconds,
        input.now_milliseconds,
        input.total_capacity,
        input.gate,
    ) {
        ForecastCapacityBlend::Historical(estimate) => ForecastCapacityPair {
            drive_up_capacity: estimate.drive_up_capacity(),
            reservable_capacity: estimate.reservable_capacity(),
        },
        ForecastCapacityBlend::Blended(pair) | ForecastCapacityBlend::Live(pair) => pair,
        // the source does not ask for weather without a live or historical estimate
        ForecastCapacityBlend::None => return None,
    };
    let original = input.live.original();
    let live_drive_up_capacity = input.live_drive_up_ceiling.unwrap_or(input.total_capacity);
    let live_reservable_capacity = input
        .live_reservable_ceiling
        .unwrap_or(input.total_capacity);
    Some(PreparedSlotCapacity {
        weather: ForecastSlotWeatherAdjustment {
            blended,
            live_drive_up_capacity,
            live_reservable_capacity,
            slot_time_milliseconds: input.slot_time_milliseconds,
        },
        has_passed: input.has_passed,
        is_cancelled: original.is_some_and(|crossing| crossing.is_cancelled),
        rollover_demand: input.rollover_demand,
        total_capacity: input.total_capacity,
    })
}

/// Complete original ceilings and active rollover with the chosen adjusted pair.
fn finish_slot_capacity(
    prepared: PreparedSlotCapacity,
    adjusted: ForecastCapacityPair,
) -> ForecastSlotCapacityStage {
    let constrained = constrain_capacity(
        adjusted,
        prepared.weather.live_drive_up_capacity,
        prepared.weather.live_reservable_capacity,
        prepared.total_capacity,
    );
    // only a noncancelled slot consumes positive incoming demand
    let (rollover_adjusted, next_rollover_demand) =
        if prepared.rollover_demand > 0.0 && !prepared.is_cancelled {
            (
                remove_rollover_capacity(constrained, prepared.rollover_demand),
                0.0,
            )
        } else {
            (constrained, prepared.rollover_demand)
        };
    ForecastSlotCapacityStage {
        adjusted,
        blended: prepared.weather.blended,
        constrained,
        next_rollover_demand,
        rollover_adjusted,
    }
}

/// Constrain reservable first and use its remainder as the total drive-up limit.
fn constrain_capacity(
    capacity: ForecastCapacityPair,
    max_drive_up: f64,
    max_reservable: f64,
    max_total: f64,
) -> ForecastCapacityPair {
    let reservable = js_min(
        js_max_zero(capacity.reservable_capacity.unwrap_or(0.0)),
        max_reservable,
    );
    ForecastCapacityPair {
        drive_up_capacity: js_min(
            js_max_zero(capacity.drive_up_capacity),
            js_min(max_drive_up, max_total - reservable),
        ),
        reservable_capacity: Some(reservable),
    }
}

/// Consume occupied demand from drive-up first and then reservations.
fn remove_rollover_capacity(capacity: ForecastCapacityPair, demand: f64) -> ForecastCapacityPair {
    let demand = js_max_zero(round_forecast_capacity(demand));
    let drive_up_reduction = js_min(capacity.drive_up_capacity, demand);
    let reservable = capacity.reservable_capacity.unwrap_or(0.0);
    let reservable_reduction = js_min(reservable, demand - drive_up_reduction);
    ForecastCapacityPair {
        drive_up_capacity: capacity.drive_up_capacity - drive_up_reduction,
        reservable_capacity: Some(reservable - reservable_reduction),
    }
}

/// Match Math.min for NaN and negative zero as well as ordered values.
fn js_min(left: f64, right: f64) -> f64 {
    // unlike f64::min the source propagates an unordered operand
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // Math.min retains either negative zero
    if left == 0.0 && right == 0.0 && (left.is_sign_negative() || right.is_sign_negative()) {
        return -0.0;
    }
    left.min(right)
}

/// Match Math.max with positive zero and unchanged NaN.
fn js_max_zero(value: f64) -> f64 {
    // comparison keeps an unordered operand and promotes either zero
    if value <= 0.0 { 0.0 } else { value }
}
