//! bind the public historical schedule read to typed prepared PostgreSQL rows.

use std::future::Future;

use crate::{
    contract::Vessel,
    jobs::{
        forecast_postgres_crossing::{ForecastPostgresCrossingError, ForecastPostgresCrossingRow},
        forecast_postgres_query::ForecastPostgresBind,
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        },
        wsf_owned_schedule_crossing::decode_schedule_postgres_crossing,
    },
};

const BOTH_BOUNDS_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $1::text::int4 AND \"Crossing\".\"departureId\" = $2::text::int4 AND (\"Crossing\".\"departureTime\" >= $3::int4 AND \"Crossing\".\"departureTime\" < $4::int4) ORDER BY \"Crossing\".\"departureTime\" ASC";
const LOWER_BOUND_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $1::text::int4 AND \"Crossing\".\"departureId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" >= $3::int4 ORDER BY \"Crossing\".\"departureTime\" ASC";
const UPPER_BOUND_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $1::text::int4 AND \"Crossing\".\"departureId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" < $3::int4 ORDER BY \"Crossing\".\"departureTime\" ASC";
const ALL_NON_NULL_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $1::text::int4 AND \"Crossing\".\"departureId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" IS NOT NULL ORDER BY \"Crossing\".\"departureTime\" ASC";
const EMPTY_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $1::text::int4 AND \"Crossing\".\"departureId\" = $2::text::int4 AND FALSE ORDER BY \"Crossing\".\"departureTime\" ASC";

/// identify one source range value that cannot participate in PostgreSQL comparison.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicScheduleHistoricalPostgresNumericField {
    FromSeconds,
    ToSeconds,
}

/// reject a nonfinite source range before starting PostgreSQL work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicScheduleHistoricalPostgresQueryError {
    NonFinite(PublicScheduleHistoricalPostgresNumericField),
}

/// carry one static prepared statement and its typed values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicScheduleHistoricalPostgresQuery {
    pub sql: &'static str,
    pub binds: Vec<ForecastPostgresBind>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IntegerBoundary {
    All,
    Value(i32),
    Empty,
}

/// build the exact directional `[from, to)` public history read.
pub fn build_public_schedule_historical_postgres_query(
    query: PublicScheduleHistoricalQuery<'_>,
) -> Result<PublicScheduleHistoricalPostgresQuery, PublicScheduleHistoricalPostgresQueryError> {
    let lower = normalize_lower_bound(query.from_seconds)?;
    let upper = normalize_exclusive_upper_bound(query.to_seconds)?;
    let mut binds = vec![
        ForecastPostgresBind::Text(query.arriving_id.to_owned()),
        ForecastPostgresBind::Text(query.departing_id.to_owned()),
    ];
    // select one exact integer predicate
    let sql = match (lower, upper) {
        (IntegerBoundary::Empty, _) | (_, IntegerBoundary::Empty) => EMPTY_SQL,
        (IntegerBoundary::Value(lower), IntegerBoundary::Value(upper)) if lower >= upper => {
            EMPTY_SQL
        }
        (IntegerBoundary::Value(lower), IntegerBoundary::Value(upper)) => {
            binds.push(ForecastPostgresBind::Int4(lower));
            binds.push(ForecastPostgresBind::Int4(upper));
            BOTH_BOUNDS_SQL
        }
        (IntegerBoundary::Value(lower), IntegerBoundary::All) => {
            binds.push(ForecastPostgresBind::Int4(lower));
            LOWER_BOUND_SQL
        }
        (IntegerBoundary::All, IntegerBoundary::Value(upper)) => {
            binds.push(ForecastPostgresBind::Int4(upper));
            UPPER_BOUND_SQL
        }
        (IntegerBoundary::All, IntegerBoundary::All) => ALL_NON_NULL_SQL,
    };
    Ok(PublicScheduleHistoricalPostgresQuery { sql, binds })
}

/// normalize a floating lower comparison to exact int4 semantics.
fn normalize_lower_bound(
    value: f64,
) -> Result<IntegerBoundary, PublicScheduleHistoricalPostgresQueryError> {
    // reject non-comparable bounds
    if !value.is_finite() {
        return Err(PublicScheduleHistoricalPostgresQueryError::NonFinite(
            PublicScheduleHistoricalPostgresNumericField::FromSeconds,
        ));
    }
    // every nonnull int4 satisfies this bound
    if value <= f64::from(i32::MIN) {
        return Ok(IntegerBoundary::All);
    }
    // no int4 satisfies this bound
    if value > f64::from(i32::MAX) {
        return Ok(IntegerBoundary::Empty);
    }
    Ok(IntegerBoundary::Value(value.ceil() as i32))
}

/// normalize a floating strict upper comparison to exact int4 semantics.
fn normalize_exclusive_upper_bound(
    value: f64,
) -> Result<IntegerBoundary, PublicScheduleHistoricalPostgresQueryError> {
    // reject non-comparable bounds
    if !value.is_finite() {
        return Err(PublicScheduleHistoricalPostgresQueryError::NonFinite(
            PublicScheduleHistoricalPostgresNumericField::ToSeconds,
        ));
    }
    // no int4 satisfies this strict bound
    if value <= f64::from(i32::MIN) {
        return Ok(IntegerBoundary::Empty);
    }
    // every nonnull int4 satisfies this strict bound
    if value > f64::from(i32::MAX) {
        return Ok(IntegerBoundary::All);
    }
    Ok(IntegerBoundary::Value(value.ceil() as i32))
}

/// supply typed rows for one prepared public history statement.
pub trait PublicScheduleHistoricalPostgresTransport {
    type Error;

    /// execute one static statement without changing row order.
    fn read_public_schedule_historical_rows<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalPostgresQuery,
    ) -> impl Future<Output = Result<Vec<ForecastPostgresCrossingRow>, Self::Error>> + 'a;
}

/// supply cache and server-local projections without ambient process access.
pub trait PublicScheduleHistoricalProjectionDelegate {
    type Error;

    /// return one complete cached public vessel when still available.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel>;

    /// format the source server-local weekly sailing identifier.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error>;
}

/// keep query, wire, row, and projection failures distinguishable.
#[derive(Debug, PartialEq)]
pub enum PublicScheduleHistoricalPostgresError<T, D> {
    Query(PublicScheduleHistoricalPostgresQueryError),
    Driver(T),
    Crossing {
        index: usize,
        source: ForecastPostgresCrossingError,
    },
    Projection(D),
}

/// bind an explicit PostgreSQL transport to explicit public projections.
pub struct PublicScheduleHistoricalPostgres<'a, T, D> {
    transport: &'a mut T,
    projection: &'a mut D,
}

impl<'a, T, D> PublicScheduleHistoricalPostgres<'a, T, D> {
    /// construct the adapter without reading process or network state.
    pub fn new(transport: &'a mut T, projection: &'a mut D) -> Self {
        Self {
            transport,
            projection,
        }
    }
}

impl<T, D> PublicScheduleHistoricalPort for PublicScheduleHistoricalPostgres<'_, T, D>
where
    T: PublicScheduleHistoricalPostgresTransport,
    D: PublicScheduleHistoricalProjectionDelegate,
{
    type Error = PublicScheduleHistoricalPostgresError<T::Error, D::Error>;

    /// read prepared typed rows and retain their database order.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        query: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        let query = build_public_schedule_historical_postgres_query(query)
            .map_err(PublicScheduleHistoricalPostgresError::Query)?;
        let rows = self
            .transport
            .read_public_schedule_historical_rows(query)
            .await
            .map_err(PublicScheduleHistoricalPostgresError::Driver)?;
        let mut crossings = Vec::with_capacity(rows.len());
        // preserve exact database occurrence order
        for (index, row) in rows.into_iter().enumerate() {
            let (crossing, _) = decode_schedule_postgres_crossing(row).map_err(|source| {
                PublicScheduleHistoricalPostgresError::Crossing { index, source }
            })?;
            crossings.push(crossing);
        }
        Ok(crossings)
    }

    /// delegate cached vessel projection explicitly.
    fn cached_historical_vessel(&mut self, id: &str) -> Option<Vessel> {
        self.projection.cached_historical_vessel(id)
    }

    /// delegate server-local WUID projection explicitly.
    fn historical_wuid(&mut self, departure_seconds: f64) -> Result<String, Self::Error> {
        self.projection
            .historical_wuid(departure_seconds)
            .map_err(PublicScheduleHistoricalPostgresError::Projection)
    }
}

#[cfg(test)]
#[path = "public_schedule_historical_postgres_tests.rs"]
mod tests;
