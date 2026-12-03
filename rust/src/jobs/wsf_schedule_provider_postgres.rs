//! Bind one WSF schedule crossing lookup to a prepared PostgreSQL row.

use std::future::Future;

use super::{
    forecast_postgres_crossing::{ForecastPostgresCrossingError, ForecastPostgresCrossingRow},
    forecast_postgres_query::ForecastPostgresBind,
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_schedule_pair_refresh::WsfScheduleCrossingToken,
};

const INT4_TIME_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"departureId\" = $1::text::int4 AND \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" = $3::int4 LIMIT 1";
const NUMERIC_TIME_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"departureId\" = $1::text::int4 AND \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" = $3::text::numeric LIMIT 1";

/// Carry the static statement and typed values for one source `findOne`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfScheduleProviderPostgresQuery {
    pub sql: &'static str,
    pub binds: [ForecastPostgresBind; 3],
}

/// Reject source numbers that cannot form a PostgreSQL numeric predicate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfScheduleProviderPostgresQueryError {
    NonFiniteDepartureTime,
}

/// Build the exact directed equality read without rounding the source number.
pub fn build_wsf_schedule_provider_postgres_query(
    terminal_id: &str,
    mate_id: &str,
    departure_time: f64,
) -> Result<WsfScheduleProviderPostgresQuery, WsfScheduleProviderPostgresQueryError> {
    // the source emits invalid bare tokens for nonfinite numbers, so fail before transport
    if !departure_time.is_finite() {
        return Err(WsfScheduleProviderPostgresQueryError::NonFiniteDepartureTime);
    }
    // ordinary WSF timestamps use the model column's exact int4 representation
    let (sql, time_bind) = if departure_time.fract() == 0.0
        && departure_time >= f64::from(i32::MIN)
        && departure_time <= f64::from(i32::MAX)
    {
        (
            INT4_TIME_SQL,
            ForecastPostgresBind::Int4(departure_time as i32),
        )
    } else {
        // rare finite values still dispatch and let PostgreSQL evaluate source equality
        (
            NUMERIC_TIME_SQL,
            ForecastPostgresBind::Text(departure_time.to_string()),
        )
    };
    Ok(WsfScheduleProviderPostgresQuery {
        sql,
        binds: [
            ForecastPostgresBind::Text(terminal_id.to_owned()),
            ForecastPostgresBind::Text(mate_id.to_owned()),
            time_bind,
        ],
    })
}

/// Start and later finish prepared reads without selecting a concrete driver here.
pub trait WsfScheduleProviderPostgresTransport {
    type Pending;
    type Error;

    /// Start one prepared lookup while the provider map initiates its siblings.
    fn start_wsf_schedule_crossing(
        &mut self,
        query: WsfScheduleProviderPostgresQuery,
    ) -> Result<Self::Pending, Self::Error>;

    /// Await the optional row returned by the statement's `LIMIT 1`.
    fn finish_wsf_schedule_crossing<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = Result<Option<ForecastPostgresCrossingRow>, Self::Error>> + 'a
    where
        Self::Pending: 'a;
}

/// Preserve a pair token across either a prepared start or local query rejection.
pub enum WsfScheduleProviderPostgresStart<H, E> {
    Pending {
        token: WsfScheduleCrossingToken,
        handle: H,
    },
    QueryRejected {
        token: WsfScheduleCrossingToken,
        source: WsfScheduleProviderPostgresQueryError,
    },
    DriverRejected {
        token: WsfScheduleCrossingToken,
        source: E,
    },
}

/// Keep local query, driver and delivered-row failures distinguishable.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfScheduleProviderPostgresError<E> {
    Query(WsfScheduleProviderPostgresQueryError),
    Driver(E),
    Crossing(ForecastPostgresCrossingError),
}

/// Return the original pair token beside its decoded optional crossing outcome.
pub struct WsfScheduleProviderPostgresCompletion<E> {
    pub token: WsfScheduleCrossingToken,
    pub result: Result<Option<WsfOwnedScheduleCrossing>, WsfScheduleProviderPostgresError<E>>,
}

/// Start one lookup without awaiting it or changing sibling initiation order.
pub fn start_wsf_schedule_provider_postgres_lookup<T: WsfScheduleProviderPostgresTransport>(
    transport: &mut T,
    terminal_id: &str,
    mate_id: &str,
    departure_time: f64,
    token: WsfScheduleCrossingToken,
) -> WsfScheduleProviderPostgresStart<T::Pending, T::Error> {
    // retain a rejected query as this token's eventual promise-style failure
    let query =
        match build_wsf_schedule_provider_postgres_query(terminal_id, mate_id, departure_time) {
            Ok(query) => query,
            Err(source) => {
                return WsfScheduleProviderPostgresStart::QueryRejected { token, source };
            }
        };
    match transport.start_wsf_schedule_crossing(query) {
        Ok(handle) => WsfScheduleProviderPostgresStart::Pending { token, handle },
        Err(source) => WsfScheduleProviderPostgresStart::DriverRejected { token, source },
    }
}

/// Finish one prepared lookup and decode both views of the delivered row once.
pub async fn finish_wsf_schedule_provider_postgres_lookup<
    T: WsfScheduleProviderPostgresTransport,
>(
    transport: &mut T,
    started: WsfScheduleProviderPostgresStart<T::Pending, T::Error>,
) -> WsfScheduleProviderPostgresCompletion<T::Error> {
    let (token, row) = match started {
        WsfScheduleProviderPostgresStart::Pending { token, handle } => {
            let row = transport
                .finish_wsf_schedule_crossing(handle)
                .await
                .map_err(WsfScheduleProviderPostgresError::Driver);
            (token, row)
        }
        WsfScheduleProviderPostgresStart::QueryRejected { token, source } => {
            (token, Err(WsfScheduleProviderPostgresError::Query(source)))
        }
        WsfScheduleProviderPostgresStart::DriverRejected { token, source } => {
            (token, Err(WsfScheduleProviderPostgresError::Driver(source)))
        }
    };
    let result = decode_wsf_schedule_provider_postgres_row(row);
    WsfScheduleProviderPostgresCompletion { token, result }
}

/// Decode an optional delivered row while retaining driver and row failure kinds.
fn decode_wsf_schedule_provider_postgres_row<E>(
    row: Result<Option<ForecastPostgresCrossingRow>, WsfScheduleProviderPostgresError<E>>,
) -> Result<Option<WsfOwnedScheduleCrossing>, WsfScheduleProviderPostgresError<E>> {
    // a missing row remains a fulfilled null rather than an adapter error
    row.and_then(|row| {
        row.map(WsfOwnedScheduleCrossing::from_postgres_row)
            .transpose()
            .map_err(WsfScheduleProviderPostgresError::Crossing)
    })
}

#[cfg(test)]
#[path = "wsf_schedule_provider_postgres_tests.rs"]
mod tests;
