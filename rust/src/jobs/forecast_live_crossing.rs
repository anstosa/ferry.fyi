//! Preserve raw live crossing fields until their specific TypeScript use.

use crate::contract::Crossing;

/// Keep a source property's absence, explicit null, and present value distinct.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveCrossingValue<T> {
    Missing,
    Null,
    Value(T),
}

impl<T> LiveCrossingValue<T> {
    /// Decode an existing SQL field, which is present even when its value is null.
    pub fn from_nullable(value: Option<T>) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None => Self::Null,
        }
    }
}

impl<T: Copy> LiveCrossingValue<T> {
    /// Return a value for an explicit source nullish-coalescing expression.
    pub const fn non_null(self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Missing | Self::Null => None,
        }
    }
}

impl LiveCrossingValue<f64> {
    /// Reproduce numeric JavaScript operators, not wire or storage representation.
    pub const fn as_js_number(self) -> f64 {
        match self {
            Self::Value(value) => value,
            Self::Null => 0.0,
            Self::Missing => f64::NAN,
        }
    }
}

impl LiveCrossingValue<bool> {
    /// Reproduce a source guard without turning null into a serialized false.
    pub const fn is_truthy(self) -> bool {
        matches!(self, Self::Value(true))
    }
}

/// Own source live crossing fields without changing the canonical generated contract.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastLiveCrossing {
    pub arrival_id: String,
    pub departure_delta: Option<f64>,
    pub departure_id: String,
    pub departure_time: f64,
    pub drive_up_capacity: LiveCrossingValue<f64>,
    pub capacity_report_updated_at: Option<Option<f64>>,
    pub has_drive_up: LiveCrossingValue<bool>,
    pub has_reservations: LiveCrossingValue<bool>,
    pub is_cancelled: LiveCrossingValue<bool>,
    pub reservable_capacity: LiveCrossingValue<f64>,
    pub total_capacity: LiveCrossingValue<f64>,
    pub vessel_id: Option<Option<String>>,
    pub vessel_name: Option<Option<String>>,
}

/// Retain source cancellation assignment where the generated estimate cannot carry presence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastEstimateCapacity {
    pub drive_up: LiveCrossingValue<f64>,
    pub reservable: LiveCrossingValue<f64>,
}

impl ForecastLiveCrossing {
    /// Capture only cancelled results that require a distinct public property shape.
    pub const fn cancelled_estimate_capacity(&self) -> Option<ForecastEstimateCapacity> {
        // other estimates already publish the constrained canonical capacity pair
        if self.is_cancelled.is_truthy()
            && (!matches!(self.drive_up_capacity, LiveCrossingValue::Value(_))
                || matches!(self.reservable_capacity, LiveCrossingValue::Missing))
        {
            return Some(ForecastEstimateCapacity {
                drive_up: self.drive_up_capacity,
                reservable: self.reservable_capacity,
            });
        }
        None
    }
}

impl From<Crossing> for ForecastLiveCrossing {
    /// Move the already-materialized contract into the wider runtime shape.
    fn from(value: Crossing) -> Self {
        Self {
            arrival_id: value.arrival_id,
            departure_delta: value.departure_delta,
            departure_id: value.departure_id,
            departure_time: value.departure_time,
            drive_up_capacity: LiveCrossingValue::Value(value.drive_up_capacity),
            capacity_report_updated_at: value.capacity_report_updated_at,
            has_drive_up: LiveCrossingValue::Value(value.has_drive_up),
            has_reservations: LiveCrossingValue::Value(value.has_reservations),
            is_cancelled: LiveCrossingValue::Value(value.is_cancelled),
            reservable_capacity: LiveCrossingValue::Value(value.reservable_capacity),
            total_capacity: LiveCrossingValue::Value(value.total_capacity),
            vessel_id: value.vessel_id,
            vessel_name: value.vessel_name,
        }
    }
}
