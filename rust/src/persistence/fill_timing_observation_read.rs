//! Typed causal capacity-observation reads for sailing recommendation fill timing.

use std::future::Future;

use crate::api::fill_timing::{
    CapacityReportingState, FillTimingObservation, FillTimingObservationSourceKind,
};

pub const FILL_TIMING_OBSERVATION_READ_SQL: &str = r#"SELECT "allocationGroupId","departureTime","driveUpDisplayed","driveUpSpaces","isCancelled","maxSpaceCount","pollId","receivedAt","reportingStateAtReceipt","sourceKind","usableForFillLabel","vesselId" FROM "CapacityObservations" WHERE "arrivalId"=$1 AND "departureId"=$2 AND "departureTime" = ANY($3::bigint[]) AND "receivedAt" <= $4 ORDER BY "departureTime" ASC,"receivedAt" ASC,"id" ASC"#;
pub const FILL_TIMING_OBSERVATION_READ_UNBOUNDED_SQL: &str = r#"SELECT "allocationGroupId","departureTime","driveUpDisplayed","driveUpSpaces","isCancelled","maxSpaceCount","pollId","receivedAt","reportingStateAtReceipt","sourceKind","usableForFillLabel","vesselId" FROM "CapacityObservations" WHERE "arrivalId"=$1 AND "departureId"=$2 AND "departureTime" = ANY($3::bigint[]) ORDER BY "departureTime" ASC,"receivedAt" ASC,"id" ASC"#;

const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// Borrow one service request without retaining rider or provider data.
pub struct FillTimingObservationReadInput<'a> {
    pub arrival_id: &'a str,
    pub as_of: f64,
    pub departure_id: &'a str,
    pub departure_times: &'a [f64],
}

/// Bind only values accepted by the installed PostgreSQL schema.
pub struct FillTimingObservationReadPlan<'a> {
    pub arrival_id: &'a str,
    pub as_of: Option<i64>,
    pub departure_id: &'a str,
    pub departure_times: Vec<i64>,
}

/// Preserve raw decoded values until source-compatible safe-integer normalization.
#[derive(Clone, Debug, PartialEq)]
pub struct FillTimingObservationRow {
    pub allocation_group_id: Option<String>,
    pub departure_time: i64,
    pub drive_up_displayed: bool,
    pub drive_up_spaces: Option<i32>,
    pub is_cancelled: bool,
    pub max_space_count: Option<i32>,
    pub poll_id: String,
    pub received_at: i64,
    pub reporting_state_at_receipt: String,
    pub source_kind: String,
    pub usable_for_fill_label: bool,
    pub vessel_id: Option<String>,
}

/// Separate source empty/invalid short-circuit from one executable read.
pub enum FillTimingObservationReadSelection<'a> {
    Empty,
    Query(FillTimingObservationReadPlan<'a>),
}

/// Read exact ordered rows through the future PostgreSQL driver owner.
pub trait FillTimingObservationReadTransport {
    type Error;

    /// Execute one immutable select with ordered typed binds.
    fn read<'a>(
        &'a mut self,
        sql: &'static str,
        plan: &'a FillTimingObservationReadPlan<'a>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservationRow>, Self::Error>> + Send + 'a;
}

/// Preserve only transport failure; malformed rows are skipped like unsafe epochs in TypeScript.
#[derive(Debug, Eq, PartialEq)]
pub enum FillTimingObservationReadError<E> {
    Transport(E),
}

/// Plan the same finite causal query while removing bigint-impossible values.
pub fn plan_fill_timing_observation_read(
    input: FillTimingObservationReadInput<'_>,
) -> FillTimingObservationReadSelection<'_> {
    // source returns before Sequelize for empty or nonfinite input.
    if input.departure_times.is_empty()
        || !input.as_of.is_finite()
        || input.departure_times.iter().any(|value| !value.is_finite())
    {
        return FillTimingObservationReadSelection::Empty;
    }
    let mut departure_times = Vec::with_capacity(input.departure_times.len());
    // fractional and out-of-bigint values cannot equal an installed BIGINT departure.
    for value in input.departure_times {
        if let Some(value) = exact_bigint(*value) {
            departure_times.push(value);
        }
    }
    if departure_times.is_empty() {
        return FillTimingObservationReadSelection::Empty;
    }
    // integer database epochs make a fractional upper bound equivalent to its floor.
    let Some(as_of) = causal_upper_bound(input.as_of) else {
        return FillTimingObservationReadSelection::Empty;
    };
    FillTimingObservationReadSelection::Query(FillTimingObservationReadPlan {
        arrival_id: input.arrival_id,
        as_of,
        departure_id: input.departure_id,
        departure_times,
    })
}

/// Read and normalize one causal sailing snapshot in database order.
pub async fn read_fill_timing_observations<T: FillTimingObservationReadTransport>(
    transport: &mut T,
    input: FillTimingObservationReadInput<'_>,
) -> Result<Vec<FillTimingObservation>, FillTimingObservationReadError<T::Error>> {
    let FillTimingObservationReadSelection::Query(plan) = plan_fill_timing_observation_read(input)
    else {
        return Ok(Vec::new());
    };
    let sql = if plan.as_of.is_some() {
        FILL_TIMING_OBSERVATION_READ_SQL
    } else {
        FILL_TIMING_OBSERVATION_READ_UNBOUNDED_SQL
    };
    let rows = transport
        .read(sql, &plan)
        .await
        .map_err(FillTimingObservationReadError::Transport)?;
    Ok(rows.into_iter().filter_map(normalize_row).collect())
}

/// Match `Number.isSafeInteger(Number(bigint))` and closed source enums.
fn normalize_row(row: FillTimingObservationRow) -> Option<FillTimingObservation> {
    if row.departure_time.unsigned_abs() > MAX_SAFE_INTEGER as u64
        || row.received_at.unsigned_abs() > MAX_SAFE_INTEGER as u64
    {
        return None;
    }
    let reporting_state_at_receipt = match row.reporting_state_at_receipt.as_str() {
        "active" => CapacityReportingState::Active,
        "inactive-all-open" => CapacityReportingState::InactiveAllOpen,
        "hidden" => CapacityReportingState::Hidden,
        "unknown" => CapacityReportingState::Unknown,
        _ => return None,
    };
    let source_kind = match row.source_kind.as_str() {
        "wsf-direct" => FillTimingObservationSourceKind::WsfDirect,
        "repair-derived" => FillTimingObservationSourceKind::RepairDerived,
        _ => return None,
    };
    Some(FillTimingObservation {
        allocation_group_id: row.allocation_group_id,
        departure_time: row.departure_time as f64,
        drive_up_displayed: row.drive_up_displayed,
        drive_up_spaces: row.drive_up_spaces.map(f64::from),
        is_cancelled: row.is_cancelled,
        max_space_count: row.max_space_count.map(f64::from),
        poll_id: Some(row.poll_id),
        received_at: row.received_at as f64,
        reporting_state_at_receipt,
        source_kind,
        usable_for_fill_label: row.usable_for_fill_label,
        vessel_id: row.vessel_id,
    })
}

/// Convert an exact finite JavaScript integer to PostgreSQL BIGINT.
fn exact_bigint(value: f64) -> Option<i64> {
    if value.fract() != 0.0 || value < i64::MIN as f64 || value >= i64::MAX as f64 {
        return None;
    }
    Some(value as i64)
}

/// Convert a finite causal upper bound to an exact BIGINT predicate policy.
fn causal_upper_bound(value: f64) -> Option<Option<i64>> {
    let value = value.floor();
    // a bound below every BIGINT can match no installed observation.
    if value < i64::MIN as f64 {
        return None;
    }
    // JavaScript cannot distinguish `i64::MAX` from 2^63; either matches all BIGINT rows.
    if value >= i64::MAX as f64 {
        return Some(None);
    }
    Some(Some(value as i64))
}

#[cfg(test)]
#[path = "fill_timing_observation_read_tests.rs"]
mod tests;
