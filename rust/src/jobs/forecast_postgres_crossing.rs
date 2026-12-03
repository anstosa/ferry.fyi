//! typed PostgreSQL crossing projection with raw historical audit custody

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_sample_preparation::{
            ForecastHistoricalAuditId, ForecastHistoricalComparableObservation,
            ForecastHistoricalRawCapacities,
        },
        forecast_worker_input::ForecastWorkerRawRouteId,
    },
};

/// hold one PostgreSQL `Crossings` row without erasing nullable SQL values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastPostgresCrossingRow {
    pub id: i32,
    pub arrival_id: Option<i32>,
    pub departure_delta: Option<i32>,
    pub departure_id: Option<i32>,
    pub departure_time: Option<i32>,
    pub drive_up_capacity: Option<i32>,
    pub capacity_report_updated_at: Option<i32>,
    pub capacity_reporting_started_at: Option<i32>,
    pub has_drive_up: Option<bool>,
    pub has_reservations: Option<bool>,
    pub is_cancelled: Option<bool>,
    pub reservable_capacity: Option<i32>,
    pub total_capacity: Option<i32>,
    pub vessel_id: Option<String>,
    pub vessel_name: Option<String>,
}

/// identify a field guaranteed nonnull by the bounded historical query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresCrossingField {
    ArrivalId,
    DepartureId,
    DepartureTime,
}

/// reject query or transport drift instead of fabricating required crossing data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresCrossingError {
    RequiredNull {
        field: ForecastPostgresCrossingField,
    },
}

/// own the canonical crossing beside its exact raw PostgreSQL observation.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastPostgresCrossingOccurrence {
    pub crossing: Crossing,
    pub observation: ForecastHistoricalComparableObservation,
    pub capacity_reporting_started_at: Option<f64>,
}

/// preserve the exact source position of a failed batch row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastPostgresCrossingBatchError {
    pub occurrence_index: usize,
    pub source: ForecastPostgresCrossingError,
}

/// decode one bounded PostgreSQL history row without losing raw audit values.
pub fn decode_forecast_postgres_crossing(
    row: ForecastPostgresCrossingRow,
) -> Result<ForecastPostgresCrossingOccurrence, ForecastPostgresCrossingError> {
    let arrival_id = row
        .arrival_id
        .ok_or(ForecastPostgresCrossingError::RequiredNull {
            field: ForecastPostgresCrossingField::ArrivalId,
        })?;
    let departure_id = row
        .departure_id
        .ok_or(ForecastPostgresCrossingError::RequiredNull {
            field: ForecastPostgresCrossingField::DepartureId,
        })?;
    let departure_time = row
        .departure_time
        .ok_or(ForecastPostgresCrossingError::RequiredNull {
            field: ForecastPostgresCrossingField::DepartureTime,
        })?;
    let observation = ForecastHistoricalComparableObservation {
        arrival_id: ForecastWorkerRawRouteId::Int4(arrival_id),
        audit_id: ForecastHistoricalAuditId::Number(f64::from(row.id)),
        capacities: ForecastHistoricalRawCapacities {
            drive_up_capacity: row.drive_up_capacity.map(f64::from),
            reservable_capacity: row.reservable_capacity.map(f64::from),
            total_capacity: row.total_capacity.map(f64::from),
        },
        departure_id: ForecastWorkerRawRouteId::Int4(departure_id),
    };
    let crossing = Crossing {
        arrival_id: arrival_id.to_string(),
        departure_delta: row.departure_delta.map(f64::from),
        departure_id: departure_id.to_string(),
        departure_time: f64::from(departure_time),
        drive_up_capacity: row.drive_up_capacity.map_or(0.0, f64::from),
        capacity_report_updated_at: Some(row.capacity_report_updated_at.map(f64::from)),
        has_drive_up: row.has_drive_up.unwrap_or(false),
        has_reservations: row.has_reservations.unwrap_or(false),
        is_cancelled: row.is_cancelled.unwrap_or(false),
        reservable_capacity: row.reservable_capacity.map_or(0.0, f64::from),
        total_capacity: row.total_capacity.map_or(0.0, f64::from),
        vessel_id: Some(row.vessel_id),
        vessel_name: Some(row.vessel_name),
    };
    Ok(ForecastPostgresCrossingOccurrence {
        crossing,
        observation,
        capacity_reporting_started_at: row.capacity_reporting_started_at.map(f64::from),
    })
}

/// decode rows in source order without sorting, deduplicating or partial return.
pub fn decode_forecast_postgres_crossings(
    rows: impl IntoIterator<Item = ForecastPostgresCrossingRow>,
) -> Result<Vec<ForecastPostgresCrossingOccurrence>, ForecastPostgresCrossingBatchError> {
    let mut occurrences = Vec::new();
    // retain every source occurrence at its original stable position
    for (occurrence_index, row) in rows.into_iter().enumerate() {
        // bind the first failure to its exact source position
        let occurrence = decode_forecast_postgres_crossing(row).map_err(|source| {
            ForecastPostgresCrossingBatchError {
                occurrence_index,
                source,
            }
        })?;
        occurrences.push(occurrence);
    }
    Ok(occurrences)
}

#[cfg(test)]
#[path = "forecast_postgres_crossing_tests.rs"]
mod tests;
