//! Keep a WSF schedule crossing and its actual private model observation together.

use crate::contract::Crossing;

use super::{
    forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
    forecast_postgres_crossing::{
        ForecastPostgresCrossingError, ForecastPostgresCrossingField, ForecastPostgresCrossingRow,
    },
    forecast_worker_input::{
        ForecastCapacityReportingStartedAtObservation, ForecastWorkerPrivateCrossingObservation,
        ForecastWorkerRawRouteId,
    },
    public_schedule_historical_read::PublicHistoricalCrossing,
};

/// Own both projections of one observed crossing without putting private fields on the wire.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfOwnedScheduleCrossing {
    physical: Option<WsfOwnedSchedulePhysicalCrossing>,
    public: ForecastLiveCrossing,
    private: ForecastWorkerPrivateCrossingObservation,
}

/// Retain the exact database identity and nullable delta of one selected Crossing row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfOwnedSchedulePhysicalCrossing {
    pub departure_delta: Option<i32>,
    pub row_id: i32,
}

/// Distinguish a mismatch on either raw route ID.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfOwnedScheduleCrossingError {
    PrivateArrivalMismatch,
    PrivateDepartureMismatch,
}

impl WsfOwnedScheduleCrossing {
    /// Take both projections from the single selected row used by the provider slot.
    pub fn from_postgres_row(
        row: ForecastPostgresCrossingRow,
    ) -> Result<Self, ForecastPostgresCrossingError> {
        let physical = WsfOwnedSchedulePhysicalCrossing {
            departure_delta: row.departure_delta,
            row_id: row.id,
        };
        let (public, private) = decode_schedule_postgres_crossing(row)?;
        Ok(Self {
            physical: Some(physical),
            public: Self::live_from_decoded(public),
            private,
        })
    }

    /// Admit typed rows without substituting numbers or flags for a SQL NULL.
    pub fn from_decoded_row(
        row: PublicHistoricalCrossing,
        private: ForecastWorkerPrivateCrossingObservation,
    ) -> Result<Self, WsfOwnedScheduleCrossingError> {
        Self::from_live(Self::live_from_decoded(row), private)
    }

    /// Translate SQL columns into the public live value model.
    fn live_from_decoded(row: PublicHistoricalCrossing) -> ForecastLiveCrossing {
        ForecastLiveCrossing {
            arrival_id: row.arrival_id,
            departure_delta: row.departure_delta,
            departure_id: row.departure_id,
            departure_time: row.departure_time,
            drive_up_capacity: LiveCrossingValue::from_nullable(row.drive_up_capacity),
            capacity_report_updated_at: row.capacity_report_updated_at,
            has_drive_up: LiveCrossingValue::from_nullable(row.has_drive_up),
            has_reservations: LiveCrossingValue::from_nullable(row.has_reservations),
            is_cancelled: LiveCrossingValue::from_nullable(row.is_cancelled),
            reservable_capacity: LiveCrossingValue::from_nullable(row.reservable_capacity),
            total_capacity: LiveCrossingValue::from_nullable(row.total_capacity),
            vessel_id: row.vessel_id,
            vessel_name: row.vessel_name,
        }
    }

    /// Admit a live crossing only when both raw IDs name the same directed route.
    pub fn from_live(
        public: ForecastLiveCrossing,
        private: ForecastWorkerPrivateCrossingObservation,
    ) -> Result<Self, WsfOwnedScheduleCrossingError> {
        // reject an observation from a different arrival
        if !private.arrival_id.matches_canonical(&public.arrival_id) {
            return Err(WsfOwnedScheduleCrossingError::PrivateArrivalMismatch);
        }
        // verify the departure before publishing private metadata
        if !private.departure_id.matches_canonical(&public.departure_id) {
            return Err(WsfOwnedScheduleCrossingError::PrivateDepartureMismatch);
        }
        Ok(Self {
            physical: None,
            public,
            private,
        })
    }

    /// Preserve the unsaved crossing authored by the source's tidal merge.
    pub(crate) fn from_unsaved_tidal(crossing: Crossing) -> Self {
        // Crossing.build receives provider strings and does not populate the reporting stamp
        let private = ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Text(crossing.arrival_id.clone()),
            departure_id: ForecastWorkerRawRouteId::Text(crossing.departure_id.clone()),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Absent,
        };
        Self {
            physical: None,
            public: crossing.into(),
            private,
        }
    }

    /// Inspect only the crossing fields applicable to published schedule data.
    pub fn public(&self) -> &ForecastLiveCrossing {
        &self.public
    }

    /// Inspect the associated raw driver identity and reporting field.
    pub(crate) fn private(&self) -> &ForecastWorkerPrivateCrossingObservation {
        &self.private
    }

    /// Inspect the exact selected physical row when this crossing came from PostgreSQL.
    pub fn physical(&self) -> Option<WsfOwnedSchedulePhysicalCrossing> {
        self.physical
    }

    /// Move both owned projections into their associated slot and observation index.
    pub(crate) fn into_parts(
        self,
    ) -> (
        ForecastLiveCrossing,
        ForecastWorkerPrivateCrossingObservation,
        Option<WsfOwnedSchedulePhysicalCrossing>,
    ) {
        (self.public, self.private, self.physical)
    }
}
/// Decode one physical row for either schedule path without replacing SQL nulls.
pub(super) fn decode_schedule_postgres_crossing(
    row: ForecastPostgresCrossingRow,
) -> Result<
    (
        PublicHistoricalCrossing,
        ForecastWorkerPrivateCrossingObservation,
    ),
    ForecastPostgresCrossingError,
> {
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
    let public = PublicHistoricalCrossing {
        arrival_id: arrival_id.to_string(),
        departure_delta: row.departure_delta.map(f64::from),
        departure_id: departure_id.to_string(),
        departure_time: f64::from(departure_time),
        drive_up_capacity: row.drive_up_capacity.map(f64::from),
        capacity_report_updated_at: Some(row.capacity_report_updated_at.map(f64::from)),
        has_drive_up: row.has_drive_up,
        has_reservations: row.has_reservations,
        is_cancelled: row.is_cancelled,
        reservable_capacity: row.reservable_capacity.map(f64::from),
        total_capacity: row.total_capacity.map(f64::from),
        vessel_id: Some(row.vessel_id),
        vessel_name: Some(row.vessel_name),
    };
    // nullable INTEGER fields on a selected row are present even when NULL
    let private = ForecastWorkerPrivateCrossingObservation {
        arrival_id: ForecastWorkerRawRouteId::Int4(arrival_id),
        departure_id: ForecastWorkerRawRouteId::Int4(departure_id),
        capacity_reporting_started_at: row.capacity_reporting_started_at.map_or(
            ForecastCapacityReportingStartedAtObservation::Null,
            |value| ForecastCapacityReportingStartedAtObservation::Number(f64::from(value)),
        ),
    };
    Ok((public, private))
}
