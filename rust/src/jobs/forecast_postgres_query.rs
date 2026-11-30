//! build static PostgreSQL queries for the forecast schedule read port

use super::forecast_schedule_read_prepare::{
    DemandEventsReadRequest, ForecastCalibrationReadOrder, ForecastCalibrationsReadRequest,
    HistoricalCrossingsReadRequest, RouteHistoryCountReadRequest, RouteHistoryMaximumReadRequest,
    RouteHistoryMinimumReadRequest, RouteHistoryRangeColumn,
};

const HISTORICAL_CROSSINGS_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"departureId\" = $1::text::int4 AND \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" >= $3::int4";
const HISTORICAL_CROSSINGS_ALL_NON_NULL_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"departureId\" = $1::text::int4 AND \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureTime\" IS NOT NULL";
const HISTORICAL_CROSSINGS_EMPTY_SQL: &str = "SELECT \"id\", \"arrivalId\", \"departureDelta\", \"departureId\", \"departureTime\", \"driveUpCapacity\", \"capacityReportUpdatedAt\", \"capacityReportingStartedAt\", \"hasDriveUp\", \"hasReservations\", \"isCancelled\", \"reservableCapacity\", \"totalCapacity\", \"vesselId\", \"vesselName\", \"createdAt\", \"updatedAt\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"departureId\" = $1::text::int4 AND \"Crossing\".\"arrivalId\" = $2::text::int4 AND FALSE";
const HISTORY_COUNT_SQL: &str = "SELECT count(*) AS \"count\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureId\" = $1::text::int4";
const HISTORY_MINIMUM_SQL: &str = "SELECT min(\"departureTime\") AS \"min\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureId\" = $1::text::int4";
const HISTORY_MAXIMUM_SQL: &str = "SELECT max(\"departureTime\") AS \"max\" FROM \"Crossings\" AS \"Crossing\" WHERE \"Crossing\".\"arrivalId\" = $2::text::int4 AND \"Crossing\".\"departureId\" = $1::text::int4";
const DEMAND_EVENTS_SQL: &str = "SELECT \"id\", \"endsAt\", \"eventType\", \"location\", \"pressure\", \"source\", \"sourceId\", \"startsAt\", \"title\", \"createdAt\", \"updatedAt\" FROM \"DemandEvents\" AS \"DemandEvent\" WHERE (\"DemandEvent\".\"startsAt\" >= $1::int4 AND \"DemandEvent\".\"startsAt\" <= $2::int4)";
const DEMAND_EVENTS_LOWER_SQL: &str = "SELECT \"id\", \"endsAt\", \"eventType\", \"location\", \"pressure\", \"source\", \"sourceId\", \"startsAt\", \"title\", \"createdAt\", \"updatedAt\" FROM \"DemandEvents\" AS \"DemandEvent\" WHERE \"DemandEvent\".\"startsAt\" >= $1::int4";
const DEMAND_EVENTS_UPPER_SQL: &str = "SELECT \"id\", \"endsAt\", \"eventType\", \"location\", \"pressure\", \"source\", \"sourceId\", \"startsAt\", \"title\", \"createdAt\", \"updatedAt\" FROM \"DemandEvents\" AS \"DemandEvent\" WHERE \"DemandEvent\".\"startsAt\" <= $1::int4";
const DEMAND_EVENTS_ALL_SQL: &str = "SELECT \"id\", \"endsAt\", \"eventType\", \"location\", \"pressure\", \"source\", \"sourceId\", \"startsAt\", \"title\", \"createdAt\", \"updatedAt\" FROM \"DemandEvents\" AS \"DemandEvent\"";
const DEMAND_EVENTS_EMPTY_SQL: &str = "SELECT \"id\", \"endsAt\", \"eventType\", \"location\", \"pressure\", \"source\", \"sourceId\", \"startsAt\", \"title\", \"createdAt\", \"updatedAt\" FROM \"DemandEvents\" AS \"DemandEvent\" WHERE FALSE";
const CALIBRATIONS_SQL: &str = "SELECT \"id\", \"arrivalId\", \"calculatedAt\", \"daypart\", \"departureId\", \"fullBias\", \"highMissRate\", \"lowMissRate\", \"mae\", \"p90\", \"routeClass\", \"sampleSize\", \"year\", \"createdAt\", \"updatedAt\" FROM \"ForecastCalibrations\" AS \"ForecastCalibration\" WHERE \"ForecastCalibration\".\"arrivalId\" = $2::text AND \"ForecastCalibration\".\"departureId\" = $1::text ORDER BY \"ForecastCalibration\".\"year\" DESC";

/// identify the exact forecast read represented by one query
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresQueryKind {
    HistoricalCrossings,
    HistoryCount,
    HistoryMinimum,
    HistoryMaximum,
    DemandEvents,
    Calibrations,
    WeatherForecasts,
    WeatherRules,
    TideForecasts,
}

/// identify the PostgreSQL wire type of one parameter
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresType {
    Int4,
    Int4Array,
    Text,
}

/// retain a typed query parameter without interpolating source input
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ForecastPostgresBind {
    Int4(i32),
    Int4Array(Vec<i32>),
    Text(String),
}

impl ForecastPostgresBind {
    /// return the PostgreSQL wire type required by this parameter
    pub const fn postgres_type(&self) -> ForecastPostgresType {
        match self {
            Self::Int4(_) => ForecastPostgresType::Int4,
            Self::Int4Array(_) => ForecastPostgresType::Int4Array,
            Self::Text(_) => ForecastPostgresType::Text,
        }
    }
}

/// carry one static statement and its typed parameters
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastPostgresQuery {
    pub kind: ForecastPostgresQueryKind,
    pub sql: &'static str,
    pub binds: Vec<ForecastPostgresBind>,
}

/// select one of the six independent forecast read requests
#[derive(Clone, Copy, Debug)]
pub enum ForecastPostgresQueryInput<'a> {
    HistoricalCrossings(&'a HistoricalCrossingsReadRequest),
    HistoryCount(&'a RouteHistoryCountReadRequest),
    HistoryMinimum(&'a RouteHistoryMinimumReadRequest),
    HistoryMaximum(&'a RouteHistoryMaximumReadRequest),
    DemandEvents(&'a DemandEventsReadRequest),
    Calibrations(&'a ForecastCalibrationsReadRequest),
}

/// identify the source predicate that contained a nonfinite number
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresNumericField {
    HistoricalDepartureTimeLowerBound,
    DemandStartsAtLowerBound,
    DemandStartsAtUpperBound,
}

/// reject source values that have no PostgreSQL numeric comparison equivalent
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastPostgresQueryError {
    NonFinite(ForecastPostgresNumericField),
}

/// build one static parameterized PostgreSQL read without performing I/O
pub fn build_forecast_postgres_query(
    input: ForecastPostgresQueryInput<'_>,
) -> Result<ForecastPostgresQuery, ForecastPostgresQueryError> {
    match input {
        ForecastPostgresQueryInput::HistoricalCrossings(request) => {
            build_historical_crossings_query(request)
        }
        ForecastPostgresQueryInput::HistoryCount(request) => Ok(ForecastPostgresQuery {
            kind: ForecastPostgresQueryKind::HistoryCount,
            sql: HISTORY_COUNT_SQL,
            binds: route_binds(&request.route.departure_id, &request.route.arrival_id),
        }),
        ForecastPostgresQueryInput::HistoryMinimum(request) => {
            match request.column {
                RouteHistoryRangeColumn::DepartureTime => {}
            }
            Ok(ForecastPostgresQuery {
                kind: ForecastPostgresQueryKind::HistoryMinimum,
                sql: HISTORY_MINIMUM_SQL,
                binds: route_binds(&request.route.departure_id, &request.route.arrival_id),
            })
        }
        ForecastPostgresQueryInput::HistoryMaximum(request) => {
            match request.column {
                RouteHistoryRangeColumn::DepartureTime => {}
            }
            Ok(ForecastPostgresQuery {
                kind: ForecastPostgresQueryKind::HistoryMaximum,
                sql: HISTORY_MAXIMUM_SQL,
                binds: route_binds(&request.route.departure_id, &request.route.arrival_id),
            })
        }
        ForecastPostgresQueryInput::DemandEvents(request) => build_demand_events_query(request),
        ForecastPostgresQueryInput::Calibrations(request) => {
            match request.order {
                ForecastCalibrationReadOrder::YearDescending => {}
            }
            Ok(ForecastPostgresQuery {
                kind: ForecastPostgresQueryKind::Calibrations,
                sql: CALIBRATIONS_SQL,
                binds: route_binds(&request.route.departure_id, &request.route.arrival_id),
            })
        }
    }
}

/// build the historical crossing query with an exact indexed integer cutoff
fn build_historical_crossings_query(
    request: &HistoricalCrossingsReadRequest,
) -> Result<ForecastPostgresQuery, ForecastPostgresQueryError> {
    let cutoff = normalize_lower_bound(
        request.departure_time_gte,
        ForecastPostgresNumericField::HistoricalDepartureTimeLowerBound,
    )?;
    let mut binds = route_binds(&request.route.departure_id, &request.route.arrival_id);
    let sql = match cutoff {
        IntegerLowerBound::All => HISTORICAL_CROSSINGS_ALL_NON_NULL_SQL,
        IntegerLowerBound::Value(value) => {
            binds.push(ForecastPostgresBind::Int4(value));
            HISTORICAL_CROSSINGS_SQL
        }
        IntegerLowerBound::Empty => HISTORICAL_CROSSINGS_EMPTY_SQL,
    };
    Ok(ForecastPostgresQuery {
        kind: ForecastPostgresQueryKind::HistoricalCrossings,
        sql,
        binds,
    })
}

/// build the inclusive demand window with exact indexed integer cutoffs
fn build_demand_events_query(
    request: &DemandEventsReadRequest,
) -> Result<ForecastPostgresQuery, ForecastPostgresQueryError> {
    let lower = normalize_lower_bound(
        request.starts_at_gte,
        ForecastPostgresNumericField::DemandStartsAtLowerBound,
    )?;
    let upper = normalize_upper_bound(
        request.starts_at_lte,
        ForecastPostgresNumericField::DemandStartsAtUpperBound,
    )?;
    let (sql, binds) = match (lower, upper) {
        (IntegerLowerBound::Empty, _) | (_, IntegerUpperBound::Empty) => {
            (DEMAND_EVENTS_EMPTY_SQL, Vec::new())
        }
        (IntegerLowerBound::Value(lower), IntegerUpperBound::Value(upper)) if lower > upper => {
            (DEMAND_EVENTS_EMPTY_SQL, Vec::new())
        }
        (IntegerLowerBound::Value(lower), IntegerUpperBound::Value(upper)) => (
            DEMAND_EVENTS_SQL,
            vec![
                ForecastPostgresBind::Int4(lower),
                ForecastPostgresBind::Int4(upper),
            ],
        ),
        (IntegerLowerBound::Value(lower), IntegerUpperBound::All) => (
            DEMAND_EVENTS_LOWER_SQL,
            vec![ForecastPostgresBind::Int4(lower)],
        ),
        (IntegerLowerBound::All, IntegerUpperBound::Value(upper)) => (
            DEMAND_EVENTS_UPPER_SQL,
            vec![ForecastPostgresBind::Int4(upper)],
        ),
        (IntegerLowerBound::All, IntegerUpperBound::All) => (DEMAND_EVENTS_ALL_SQL, Vec::new()),
    };
    Ok(ForecastPostgresQuery {
        kind: ForecastPostgresQueryKind::DemandEvents,
        sql,
        binds,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IntegerLowerBound {
    All,
    Value(i32),
    Empty,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IntegerUpperBound {
    Empty,
    Value(i32),
    All,
}

/// convert a finite floating lower bound to its exact int4 predicate
fn normalize_lower_bound(
    value: f64,
    field: ForecastPostgresNumericField,
) -> Result<IntegerLowerBound, ForecastPostgresQueryError> {
    // reject values PostgreSQL cannot compare as an int4 cutoff
    if !value.is_finite() {
        return Err(ForecastPostgresQueryError::NonFinite(field));
    }
    let cutoff = value.ceil();
    // every nonnull int4 satisfies this lower bound
    if cutoff <= f64::from(i32::MIN) {
        return Ok(IntegerLowerBound::All);
    }
    // no int4 satisfies this lower bound
    if cutoff > f64::from(i32::MAX) {
        return Ok(IntegerLowerBound::Empty);
    }
    Ok(IntegerLowerBound::Value(cutoff as i32))
}

/// convert a finite floating upper bound to its exact int4 predicate
fn normalize_upper_bound(
    value: f64,
    field: ForecastPostgresNumericField,
) -> Result<IntegerUpperBound, ForecastPostgresQueryError> {
    // reject values PostgreSQL cannot compare as an int4 cutoff
    if !value.is_finite() {
        return Err(ForecastPostgresQueryError::NonFinite(field));
    }
    let cutoff = value.floor();
    // no int4 satisfies this upper bound
    if cutoff < f64::from(i32::MIN) {
        return Ok(IntegerUpperBound::Empty);
    }
    // every int4 satisfies this upper bound
    if cutoff >= f64::from(i32::MAX) {
        return Ok(IntegerUpperBound::All);
    }
    Ok(IntegerUpperBound::Value(cutoff as i32))
}

/// copy the source route as text so PostgreSQL retains crossing cast validation
fn route_binds(departure_id: &str, arrival_id: &str) -> Vec<ForecastPostgresBind> {
    vec![
        ForecastPostgresBind::Text(departure_id.to_owned()),
        ForecastPostgresBind::Text(arrival_id.to_owned()),
    ]
}
