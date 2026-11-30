//! Typed immutable bulk insert planning for WSF capacity observations.

use std::{future::Future, num::TryFromIntError};

use crate::jobs::{
    wsf_capacity_refresh::CapacityReportingState,
    wsf_capacity_transaction::{
        CapacityObservation, CapacityObservationRepairReason, CapacityObservationSourceKind,
    },
};

pub const CAPACITY_OBSERVATION_INSERT_FIELD_COUNT: usize = 27;
pub const CAPACITY_OBSERVATION_INSERT_MAX_ROWS: usize =
    u16::MAX as usize / CAPACITY_OBSERVATION_INSERT_FIELD_COUNT;

const INSERT_PREFIX: &str = r#"INSERT INTO "CapacityObservations" (
  "allocationGroupId", "arrivalId", "departureEstimateDriveUpSpaces",
  "departureId", "departureTime", "driveUpDisplayed", "driveUpSpaces",
  "forecastFullProbability", "forecastFullRisk", "forecastSource",
  "isCancelled", "maxSpaceCount", "modelInputSchemaVersion", "pollId",
  "projectedDepartureAt", "providerReportedAt", "receivedAt", "repairReason",
  "reportingStartedAtReceipt", "reportingStateAtReceipt", "reservableDisplayed",
  "reservableSpaces", "sourceKind", "triggerAllocationGroupId", "triggerPollId",
  "usableForFillLabel", "vesselId"
) VALUES "#;
const INSERT_SUFFIX: &str = " ON CONFLICT DO NOTHING";

/// Name every model-owned insert field in exact Sequelize attribute order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationInsertField {
    AllocationGroupId,
    ArrivalId,
    DepartureEstimateDriveUpSpaces,
    DepartureId,
    DepartureTime,
    DriveUpDisplayed,
    DriveUpSpaces,
    ForecastFullProbability,
    ForecastFullRisk,
    ForecastSource,
    IsCancelled,
    MaxSpaceCount,
    ModelInputSchemaVersion,
    PollId,
    ProjectedDepartureAt,
    ProviderReportedAt,
    ReceivedAt,
    RepairReason,
    ReportingStartedAtReceipt,
    ReportingStateAtReceipt,
    ReservableDisplayed,
    ReservableSpaces,
    SourceKind,
    TriggerAllocationGroupId,
    TriggerPollId,
    UsableForFillLabel,
    VesselId,
}

/// Publish the exact model field order shared by SQL and row-major binds.
pub const CAPACITY_OBSERVATION_INSERT_FIELDS: [CapacityObservationInsertField;
    CAPACITY_OBSERVATION_INSERT_FIELD_COUNT] = [
    CapacityObservationInsertField::AllocationGroupId,
    CapacityObservationInsertField::ArrivalId,
    CapacityObservationInsertField::DepartureEstimateDriveUpSpaces,
    CapacityObservationInsertField::DepartureId,
    CapacityObservationInsertField::DepartureTime,
    CapacityObservationInsertField::DriveUpDisplayed,
    CapacityObservationInsertField::DriveUpSpaces,
    CapacityObservationInsertField::ForecastFullProbability,
    CapacityObservationInsertField::ForecastFullRisk,
    CapacityObservationInsertField::ForecastSource,
    CapacityObservationInsertField::IsCancelled,
    CapacityObservationInsertField::MaxSpaceCount,
    CapacityObservationInsertField::ModelInputSchemaVersion,
    CapacityObservationInsertField::PollId,
    CapacityObservationInsertField::ProjectedDepartureAt,
    CapacityObservationInsertField::ProviderReportedAt,
    CapacityObservationInsertField::ReceivedAt,
    CapacityObservationInsertField::RepairReason,
    CapacityObservationInsertField::ReportingStartedAtReceipt,
    CapacityObservationInsertField::ReportingStateAtReceipt,
    CapacityObservationInsertField::ReservableDisplayed,
    CapacityObservationInsertField::ReservableSpaces,
    CapacityObservationInsertField::SourceKind,
    CapacityObservationInsertField::TriggerAllocationGroupId,
    CapacityObservationInsertField::TriggerPollId,
    CapacityObservationInsertField::UsableForFillLabel,
    CapacityObservationInsertField::VesselId,
];

/// Preserve PostgreSQL scalar types and nulls without driver erasure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CapacityObservationInsertBind<'a> {
    Uuid(&'a str),
    NullableUuid(Option<&'a str>),
    Text(&'a str),
    NullableText(Option<&'a str>),
    BigInt(i64),
    NullableBigInt(Option<i64>),
    Integer(i32),
    NullableInteger(Option<i32>),
    DoublePrecision(f64),
    NullableDoublePrecision(Option<f64>),
    Boolean(bool),
}

/// Classify only representability and current schema-integrity failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationInsertInvalidKind {
    InvalidUuid,
    TextTooLong { maximum_characters: usize },
    NonFinite,
    NonInteger,
    IntegerOutOfRange,
    NegativeCount,
    SourceIntegrity,
    LabelIntegrity,
}

/// Locate one rejected field without retaining provider values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapacityObservationInsertInvalidRow {
    pub field: CapacityObservationInsertField,
    pub kind: CapacityObservationInsertInvalidKind,
    pub row_index: usize,
}

/// Reject an invalid row, oversized bind group, or allocation failure before transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationInsertPlanError {
    InvalidRow(CapacityObservationInsertInvalidRow),
    TooManyRows { actual: usize, maximum: usize },
    Allocation,
}

/// Hold one immutable parameterized statement borrowing the original rows.
#[must_use = "a planned capacity-observation insert must be executed or intentionally skipped"]
pub struct CapacityObservationInsertStatement<'a> {
    binds: Vec<CapacityObservationInsertBind<'a>>,
    row_count: usize,
    sql: String,
}

impl<'a> CapacityObservationInsertStatement<'a> {
    /// Return the exact generated parameterized SQL.
    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// Return all `$1` onward binds in row-major model field order.
    pub fn binds(&self) -> &[CapacityObservationInsertBind<'a>] {
        &self.binds
    }

    /// Return the bounded number of immutable source rows.
    pub const fn row_count(&self) -> usize {
        self.row_count
    }
}

/// Keep the source empty-array skip distinct from a database statement.
#[must_use = "a capacity-observation insert plan preserves empty-batch semantics"]
pub enum CapacityObservationInsertPlan<'a> {
    SkipEmpty,
    Statement(CapacityObservationInsertStatement<'a>),
}

/// Report only whether source skipped or submitted the immutable batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationInsertOutcome {
    SkippedEmpty,
    Submitted { attempted_rows: usize },
}

/// Separate local held-boundary rejection from injected transport failure.
#[derive(Debug, Eq, PartialEq)]
pub enum CapacityObservationInsertError<E> {
    Plan(CapacityObservationInsertPlanError),
    Transport(E),
}

/// Execute one already-open transaction statement without owning commit policy.
pub trait CapacityObservationInsertTransport {
    type Error;
    type ExecuteFuture<'a>: Future<Output = Result<(), Self::Error>> + 'a
    where
        Self: 'a;

    /// Submit the exact SQL and ordered binds through the caller-owned transaction.
    fn execute<'a>(
        &'a mut self,
        sql: &'a str,
        binds: &'a [CapacityObservationInsertBind<'a>],
    ) -> Self::ExecuteFuture<'a>;
}

/// Validate and plan one source-compatible bulk insert without database effects.
pub fn plan_capacity_observation_insert(
    rows: &[CapacityObservation],
) -> Result<CapacityObservationInsertPlan<'_>, CapacityObservationInsertPlanError> {
    // source returns before bulkCreate for an empty provider group
    if rows.is_empty() {
        return Ok(CapacityObservationInsertPlan::SkipEmpty);
    }
    // PostgreSQL prepared statements cannot address more than u16::MAX bind positions
    if rows.len() > CAPACITY_OBSERVATION_INSERT_MAX_ROWS {
        return Err(CapacityObservationInsertPlanError::TooManyRows {
            actual: rows.len(),
            maximum: CAPACITY_OBSERVATION_INSERT_MAX_ROWS,
        });
    }
    // validate every row before allocating or exposing a partial statement
    for (row_index, row) in rows.iter().enumerate() {
        validate_row(row_index, row)?;
    }
    let bind_count = rows
        .len()
        .checked_mul(CAPACITY_OBSERVATION_INSERT_FIELD_COUNT)
        .ok_or(CapacityObservationInsertPlanError::Allocation)?;
    let mut binds = Vec::new();
    binds
        .try_reserve_exact(bind_count)
        .map_err(|_| CapacityObservationInsertPlanError::Allocation)?;
    let sql_capacity = INSERT_PREFIX
        .len()
        .checked_add(INSERT_SUFFIX.len())
        .and_then(|size| size.checked_add(bind_count.checked_mul(9)?))
        .ok_or(CapacityObservationInsertPlanError::Allocation)?;
    let mut sql = String::new();
    sql.try_reserve_exact(sql_capacity)
        .map_err(|_| CapacityObservationInsertPlanError::Allocation)?;
    sql.push_str(INSERT_PREFIX);
    // render only fixed row punctuation and monotonically increasing positions
    for (row_index, row) in rows.iter().enumerate() {
        // separate each complete static row shape
        if row_index != 0 {
            sql.push_str(", ");
        }
        sql.push('(');
        // bind all fixed fields before rendering their positions
        append_row_binds(&mut binds, row)?;
        let row_start = row_index * CAPACITY_OBSERVATION_INSERT_FIELD_COUNT;
        // every row owns exactly twenty-seven contiguous bind positions
        for field_index in 0..CAPACITY_OBSERVATION_INSERT_FIELD_COUNT {
            // separate positions after the first field
            if field_index != 0 {
                sql.push_str(", ");
            }
            sql.push('$');
            append_decimal(&mut sql, row_start + field_index + 1);
        }
        sql.push(')');
    }
    sql.push_str(INSERT_SUFFIX);
    debug_assert_eq!(binds.len(), bind_count);
    Ok(CapacityObservationInsertPlan::Statement(
        CapacityObservationInsertStatement {
            binds,
            row_count: rows.len(),
            sql,
        },
    ))
}

/// Submit one plan through an injected transaction transport.
pub async fn insert_capacity_observations<T: CapacityObservationInsertTransport>(
    rows: &[CapacityObservation],
    transport: &mut T,
) -> Result<CapacityObservationInsertOutcome, CapacityObservationInsertError<T::Error>> {
    let plan =
        plan_capacity_observation_insert(rows).map_err(CapacityObservationInsertError::Plan)?;
    // preserve the source empty-array return without contacting the driver
    let CapacityObservationInsertPlan::Statement(statement) = plan else {
        return Ok(CapacityObservationInsertOutcome::SkippedEmpty);
    };
    transport
        .execute(statement.sql(), statement.binds())
        .await
        .map_err(CapacityObservationInsertError::Transport)?;
    Ok(CapacityObservationInsertOutcome::Submitted {
        attempted_rows: statement.row_count(),
    })
}

/// Validate all current PostgreSQL column and migration check boundaries.
fn validate_row(
    row_index: usize,
    row: &CapacityObservation,
) -> Result<(), CapacityObservationInsertPlanError> {
    validate_nullable_uuid(
        row_index,
        CapacityObservationInsertField::AllocationGroupId,
        row.allocation_group_id.as_deref(),
    )?;
    validate_text(
        row_index,
        CapacityObservationInsertField::ArrivalId,
        &row.arrival_id,
        16,
    )?;
    validate_nullable_count(
        row_index,
        CapacityObservationInsertField::DepartureEstimateDriveUpSpaces,
        row.departure_estimate_drive_up_spaces,
    )?;
    validate_text(
        row_index,
        CapacityObservationInsertField::DepartureId,
        &row.departure_id,
        16,
    )?;
    validate_nullable_count(
        row_index,
        CapacityObservationInsertField::DriveUpSpaces,
        row.drive_up_spaces,
    )?;
    validate_nullable_finite(
        row_index,
        CapacityObservationInsertField::ForecastFullProbability,
        row.forecast_full_probability,
    )?;
    validate_nullable_text(
        row_index,
        CapacityObservationInsertField::ForecastFullRisk,
        row.forecast_full_risk.as_deref(),
        24,
    )?;
    validate_nullable_text(
        row_index,
        CapacityObservationInsertField::ForecastSource,
        row.forecast_source.as_deref(),
        24,
    )?;
    validate_nullable_count(
        row_index,
        CapacityObservationInsertField::MaxSpaceCount,
        row.max_space_count,
    )?;
    validate_text(
        row_index,
        CapacityObservationInsertField::ModelInputSchemaVersion,
        &row.model_input_schema_version,
        32,
    )?;
    validate_uuid(
        row_index,
        CapacityObservationInsertField::PollId,
        &row.poll_id,
    )?;
    validate_bigint_number(
        row_index,
        CapacityObservationInsertField::ProjectedDepartureAt,
        row.projected_departure_at,
    )?;
    validate_nullable_bigint_number(
        row_index,
        CapacityObservationInsertField::ReportingStartedAtReceipt,
        row.reporting_started_at_receipt,
    )?;
    validate_nullable_count(
        row_index,
        CapacityObservationInsertField::ReservableSpaces,
        row.reservable_spaces,
    )?;
    validate_nullable_uuid(
        row_index,
        CapacityObservationInsertField::TriggerAllocationGroupId,
        row.trigger_allocation_group_id.as_deref(),
    )?;
    validate_nullable_uuid(
        row_index,
        CapacityObservationInsertField::TriggerPollId,
        row.trigger_poll_id.as_deref(),
    )?;
    validate_nullable_text(
        row_index,
        CapacityObservationInsertField::VesselId,
        row.vessel_id.as_deref(),
        32,
    )?;
    // mirror only the migration's direct-versus-repair integrity check
    let source_valid = match row.source_kind {
        CapacityObservationSourceKind::WsfDirect => {
            row.allocation_group_id.is_some()
                && row.trigger_poll_id.is_none()
                && row.trigger_allocation_group_id.is_none()
                && row.repair_reason.is_none()
        }
        CapacityObservationSourceKind::RepairDerived => {
            row.allocation_group_id.is_none()
                && row.trigger_poll_id.is_some()
                && row.repair_reason
                    == Some(CapacityObservationRepairReason::DelayedPredecessorMissing)
                && !row.usable_for_fill_label
        }
    };
    // fail before PostgreSQL when the canonical enum combination is malformed
    if !source_valid {
        return invalid(
            row_index,
            CapacityObservationInsertField::SourceKind,
            CapacityObservationInsertInvalidKind::SourceIntegrity,
        );
    }
    // mirror the migration's usable fill-label implication
    if row.usable_for_fill_label
        && (row.source_kind != CapacityObservationSourceKind::WsfDirect
            || !row.drive_up_displayed
            || row.drive_up_spaces.is_none()
            || row.is_cancelled
            || row.reporting_state_at_receipt != CapacityReportingState::Active)
    {
        return invalid(
            row_index,
            CapacityObservationInsertField::UsableForFillLabel,
            CapacityObservationInsertInvalidKind::LabelIntegrity,
        );
    }
    Ok(())
}

/// Append the exact twenty-seven model values in column order.
fn append_row_binds<'a>(
    binds: &mut Vec<CapacityObservationInsertBind<'a>>,
    row: &'a CapacityObservation,
) -> Result<(), CapacityObservationInsertPlanError> {
    binds.push(CapacityObservationInsertBind::NullableUuid(
        row.allocation_group_id.as_deref(),
    ));
    binds.push(CapacityObservationInsertBind::Text(&row.arrival_id));
    binds.push(CapacityObservationInsertBind::NullableInteger(
        optional_i32(row.departure_estimate_drive_up_spaces)?,
    ));
    binds.push(CapacityObservationInsertBind::Text(&row.departure_id));
    binds.push(CapacityObservationInsertBind::BigInt(row.departure_time));
    binds.push(CapacityObservationInsertBind::Boolean(
        row.drive_up_displayed,
    ));
    binds.push(CapacityObservationInsertBind::NullableInteger(
        optional_i32(row.drive_up_spaces)?,
    ));
    binds.push(CapacityObservationInsertBind::NullableDoublePrecision(
        row.forecast_full_probability,
    ));
    binds.push(CapacityObservationInsertBind::NullableText(
        row.forecast_full_risk.as_deref(),
    ));
    binds.push(CapacityObservationInsertBind::NullableText(
        row.forecast_source.as_deref(),
    ));
    binds.push(CapacityObservationInsertBind::Boolean(row.is_cancelled));
    binds.push(CapacityObservationInsertBind::NullableInteger(
        optional_i32(row.max_space_count)?,
    ));
    binds.push(CapacityObservationInsertBind::Text(
        &row.model_input_schema_version,
    ));
    binds.push(CapacityObservationInsertBind::Uuid(&row.poll_id));
    binds.push(CapacityObservationInsertBind::BigInt(exact_i64(
        row.projected_departure_at,
    )?));
    binds.push(CapacityObservationInsertBind::NullableBigInt(
        row.provider_reported_at,
    ));
    binds.push(CapacityObservationInsertBind::BigInt(row.received_at));
    binds.push(CapacityObservationInsertBind::NullableText(
        row.repair_reason.map(repair_reason_text),
    ));
    binds.push(CapacityObservationInsertBind::NullableBigInt(optional_i64(
        row.reporting_started_at_receipt,
    )?));
    binds.push(CapacityObservationInsertBind::Text(reporting_state_text(
        row.reporting_state_at_receipt,
    )));
    binds.push(CapacityObservationInsertBind::Boolean(
        row.reservable_displayed,
    ));
    binds.push(CapacityObservationInsertBind::NullableInteger(
        optional_i32(row.reservable_spaces)?,
    ));
    binds.push(CapacityObservationInsertBind::Text(source_kind_text(
        row.source_kind,
    )));
    binds.push(CapacityObservationInsertBind::NullableUuid(
        row.trigger_allocation_group_id.as_deref(),
    ));
    binds.push(CapacityObservationInsertBind::NullableUuid(
        row.trigger_poll_id.as_deref(),
    ));
    binds.push(CapacityObservationInsertBind::Boolean(
        row.usable_for_fill_label,
    ));
    binds.push(CapacityObservationInsertBind::NullableText(
        row.vessel_id.as_deref(),
    ));
    Ok(())
}

/// Validate a nullable count for INTEGER and nonnegative check constraints.
fn validate_nullable_count(
    row: usize,
    field: CapacityObservationInsertField,
    value: Option<f64>,
) -> Result<(), CapacityObservationInsertPlanError> {
    // null remains distinct from every numeric value
    if let Some(value) = value {
        validate_integer_number(row, field, value)?;
        // migration rejects every negative count
        if value < 0.0 {
            return invalid(
                row,
                field,
                CapacityObservationInsertInvalidKind::NegativeCount,
            );
        }
    }
    Ok(())
}

/// Validate one nullable finite double without changing it.
fn validate_nullable_finite(
    row: usize,
    field: CapacityObservationInsertField,
    value: Option<f64>,
) -> Result<(), CapacityObservationInsertPlanError> {
    // source forecast preparation admits only finite probability values
    if value.is_some_and(|value| !value.is_finite()) {
        return invalid(row, field, CapacityObservationInsertInvalidKind::NonFinite);
    }
    Ok(())
}

/// Validate one f64 for an INTEGER column without truncation.
fn validate_integer_number(
    row: usize,
    field: CapacityObservationInsertField,
    value: f64,
) -> Result<(), CapacityObservationInsertPlanError> {
    // reject nonfinite values before integer checks
    if !value.is_finite() {
        return invalid(row, field, CapacityObservationInsertInvalidKind::NonFinite);
    }
    // PostgreSQL INTEGER never accepts a fractional bind
    if value.fract() != 0.0 {
        return invalid(row, field, CapacityObservationInsertInvalidKind::NonInteger);
    }
    // preserve the signed PostgreSQL INTEGER domain exactly
    if value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
        return invalid(
            row,
            field,
            CapacityObservationInsertInvalidKind::IntegerOutOfRange,
        );
    }
    Ok(())
}

/// Validate one f64 for BIGINT without truncation or saturation.
fn validate_bigint_number(
    row: usize,
    field: CapacityObservationInsertField,
    value: f64,
) -> Result<(), CapacityObservationInsertPlanError> {
    // reject nonfinite values before integer checks
    if !value.is_finite() {
        return invalid(row, field, CapacityObservationInsertInvalidKind::NonFinite);
    }
    // preserve only exactly integral numeric source values
    if value.fract() != 0.0 {
        return invalid(row, field, CapacityObservationInsertInvalidKind::NonInteger);
    }
    // the exclusive upper bound avoids i64::MAX rounding to 2^63 as f64
    if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value) {
        return invalid(
            row,
            field,
            CapacityObservationInsertInvalidKind::IntegerOutOfRange,
        );
    }
    Ok(())
}

/// Validate one nullable f64 BIGINT value.
fn validate_nullable_bigint_number(
    row: usize,
    field: CapacityObservationInsertField,
    value: Option<f64>,
) -> Result<(), CapacityObservationInsertPlanError> {
    // validate only present values
    if let Some(value) = value {
        validate_bigint_number(row, field, value)?;
    }
    Ok(())
}

/// Validate one required PostgreSQL UUID in canonical randomUUID form.
fn validate_uuid(
    row: usize,
    field: CapacityObservationInsertField,
    value: &str,
) -> Result<(), CapacityObservationInsertPlanError> {
    // source randomUUID values use four fixed hyphens and hexadecimal digits
    if value.len() != 36
        || !value.bytes().enumerate().all(|(index, byte)| {
            matches!(index, 8 | 13 | 18 | 23)
                .then_some(byte == b'-')
                .unwrap_or_else(|| byte.is_ascii_hexdigit())
        })
    {
        return invalid(
            row,
            field,
            CapacityObservationInsertInvalidKind::InvalidUuid,
        );
    }
    Ok(())
}

/// Validate one nullable UUID without collapsing null into text.
fn validate_nullable_uuid(
    row: usize,
    field: CapacityObservationInsertField,
    value: Option<&str>,
) -> Result<(), CapacityObservationInsertPlanError> {
    // validate only present UUID values
    if let Some(value) = value {
        validate_uuid(row, field, value)?;
    }
    Ok(())
}

/// Validate required VARCHAR character count.
fn validate_text(
    row: usize,
    field: CapacityObservationInsertField,
    value: &str,
    maximum: usize,
) -> Result<(), CapacityObservationInsertPlanError> {
    // PostgreSQL VARCHAR limits Unicode characters rather than UTF-8 bytes
    if value.chars().count() > maximum {
        return invalid(
            row,
            field,
            CapacityObservationInsertInvalidKind::TextTooLong {
                maximum_characters: maximum,
            },
        );
    }
    Ok(())
}

/// Validate nullable VARCHAR character count.
fn validate_nullable_text(
    row: usize,
    field: CapacityObservationInsertField,
    value: Option<&str>,
    maximum: usize,
) -> Result<(), CapacityObservationInsertPlanError> {
    // validate only present text
    if let Some(value) = value {
        validate_text(row, field, value, maximum)?;
    }
    Ok(())
}

/// Convert a previously validated nullable INTEGER value exactly.
fn optional_i32(value: Option<f64>) -> Result<Option<i32>, CapacityObservationInsertPlanError> {
    value.map(exact_i32).transpose()
}

/// Convert a previously validated INTEGER value exactly.
fn exact_i32(value: f64) -> Result<i32, CapacityObservationInsertPlanError> {
    i32::try_from(value as i64)
        .map_err(|_error: TryFromIntError| CapacityObservationInsertPlanError::Allocation)
}

/// Convert a previously validated nullable BIGINT value exactly.
fn optional_i64(value: Option<f64>) -> Result<Option<i64>, CapacityObservationInsertPlanError> {
    value.map(exact_i64).transpose()
}

/// Convert a previously validated BIGINT value exactly.
fn exact_i64(value: f64) -> Result<i64, CapacityObservationInsertPlanError> {
    // planning validates finite, integral, in-range values before this conversion
    if value.is_finite()
        && value.fract() == 0.0
        && (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value)
    {
        return Ok(value as i64);
    }
    Err(CapacityObservationInsertPlanError::Allocation)
}

/// Construct one row-local typed validation failure.
fn invalid<T>(
    row_index: usize,
    field: CapacityObservationInsertField,
    kind: CapacityObservationInsertInvalidKind,
) -> Result<T, CapacityObservationInsertPlanError> {
    Err(CapacityObservationInsertPlanError::InvalidRow(
        CapacityObservationInsertInvalidRow {
            field,
            kind,
            row_index,
        },
    ))
}

/// Render one bounded positive bind position without dynamic identifiers.
fn append_decimal(output: &mut String, value: usize) {
    let mut digits = [0_u8; 5];
    let mut remaining = value;
    let mut start = digits.len();
    // emit base-ten digits from least significant to most significant
    while remaining != 0 {
        start -= 1;
        digits[start] = b'0' + (remaining % 10) as u8;
        remaining /= 10;
    }
    output.push_str(std::str::from_utf8(&digits[start..]).expect("decimal digits are UTF-8"));
}

/// Map the accepted reporting enum to current model text.
const fn reporting_state_text(value: CapacityReportingState) -> &'static str {
    match value {
        CapacityReportingState::Active => "active",
        CapacityReportingState::InactiveAllOpen => "inactive-all-open",
        CapacityReportingState::Hidden => "hidden",
        CapacityReportingState::Unknown => "unknown",
    }
}

/// Map the accepted source enum to current model text.
const fn source_kind_text(value: CapacityObservationSourceKind) -> &'static str {
    match value {
        CapacityObservationSourceKind::WsfDirect => "wsf-direct",
        CapacityObservationSourceKind::RepairDerived => "repair-derived",
    }
}

/// Map the accepted repair enum to current model text.
const fn repair_reason_text(value: CapacityObservationRepairReason) -> &'static str {
    match value {
        CapacityObservationRepairReason::DelayedPredecessorMissing => "delayed-predecessor-missing",
    }
}

#[cfg(test)]
mod tests {
    use std::{
        future::Ready,
        pin::Pin,
        task::{Context, Poll, Waker},
    };

    use super::*;

    const SOURCE: &str = include_str!("../../../server/lib/capacityObservations.ts");
    const MODEL: &str = include_str!("../../../server/models/CapacityObservation.ts");
    const MIGRATION: &str =
        include_str!("../../../server/migrations/20261003000100-create-capacity-observations.js");

    /// Build one source-valid direct observation.
    fn direct() -> CapacityObservation {
        CapacityObservation {
            allocation_group_id: Some("123e4567-e89b-12d3-a456-426614174000".to_owned()),
            arrival_id: "2".to_owned(),
            departure_estimate_drive_up_spaces: Some(7.0),
            departure_id: "1".to_owned(),
            departure_time: 2_000,
            drive_up_displayed: true,
            drive_up_spaces: Some(8.0),
            forecast_full_probability: Some(0.75),
            forecast_full_risk: Some("high".to_owned()),
            forecast_source: Some("forecast".to_owned()),
            is_cancelled: false,
            max_space_count: Some(20.0),
            model_input_schema_version: "capacity-input-v1".to_owned(),
            poll_id: "123e4567-e89b-12d3-a456-426614174001".to_owned(),
            projected_departure_at: 2_010.0,
            provider_reported_at: Some(1_990),
            received_at: 2_001,
            repair_reason: None,
            reporting_started_at_receipt: Some(1_980.0),
            reporting_state_at_receipt: CapacityReportingState::Active,
            reservable_displayed: true,
            reservable_spaces: Some(12.0),
            source_kind: CapacityObservationSourceKind::WsfDirect,
            trigger_allocation_group_id: None,
            trigger_poll_id: None,
            usable_for_fill_label: true,
            vessel_id: Some("74".to_owned()),
        }
    }

    /// Poll one immediately ready synthetic transport future.
    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = Box::pin(future);
        let mut context = Context::from_waker(Waker::noop());
        match Pin::new(&mut future).poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("synthetic future must be ready"),
        }
    }

    struct Transport {
        calls: usize,
        fail: bool,
    }

    impl CapacityObservationInsertTransport for Transport {
        type Error = &'static str;
        type ExecuteFuture<'a> = Ready<Result<(), Self::Error>>;

        /// Verify immutable statement shape before returning an inert result.
        fn execute<'a>(
            &'a mut self,
            sql: &'a str,
            binds: &'a [CapacityObservationInsertBind<'a>],
        ) -> Self::ExecuteFuture<'a> {
            self.calls += 1;
            assert!(sql.starts_with("INSERT INTO \"CapacityObservations\""));
            assert!(sql.ends_with("ON CONFLICT DO NOTHING"));
            assert_eq!(binds.len(), CAPACITY_OBSERVATION_INSERT_FIELD_COUNT);
            std::future::ready(if self.fail { Err("driver") } else { Ok(()) })
        }
    }

    /// Empty source groups skip transport exactly like bulkCreate ownership.
    #[test]
    fn empty_batch_skips_transport() {
        let mut transport = Transport {
            calls: 0,
            fail: false,
        };
        assert_eq!(
            block_on(insert_capacity_observations(&[], &mut transport)),
            Ok(CapacityObservationInsertOutcome::SkippedEmpty)
        );
        assert_eq!(transport.calls, 0);
        assert!(SOURCE.contains("if (!rows.length)"));
    }

    /// One complete row preserves all twenty-seven bind positions and scalar types.
    #[test]
    fn complete_row_has_exact_bind_order() {
        let row = direct();
        let rows = [row];
        let CapacityObservationInsertPlan::Statement(statement) =
            plan_capacity_observation_insert(&rows).unwrap()
        else {
            panic!("statement")
        };
        assert_eq!(statement.row_count(), 1);
        assert_eq!(statement.binds().len(), 27);
        assert_eq!(CAPACITY_OBSERVATION_INSERT_FIELDS.len(), 27);
        assert_eq!(
            statement.binds()[0],
            CapacityObservationInsertBind::NullableUuid(Some(
                "123e4567-e89b-12d3-a456-426614174000"
            ))
        );
        assert_eq!(
            statement.binds()[1],
            CapacityObservationInsertBind::Text("2")
        );
        assert_eq!(
            statement.binds()[2],
            CapacityObservationInsertBind::NullableInteger(Some(7))
        );
        assert_eq!(
            statement.binds()[4],
            CapacityObservationInsertBind::BigInt(2_000)
        );
        assert_eq!(
            statement.binds()[7],
            CapacityObservationInsertBind::NullableDoublePrecision(Some(0.75))
        );
        assert_eq!(
            statement.binds()[13],
            CapacityObservationInsertBind::Uuid("123e4567-e89b-12d3-a456-426614174001")
        );
        assert_eq!(
            statement.binds()[14],
            CapacityObservationInsertBind::BigInt(2_010)
        );
        assert_eq!(
            statement.binds()[17],
            CapacityObservationInsertBind::NullableText(None)
        );
        assert_eq!(
            statement.binds()[19],
            CapacityObservationInsertBind::Text("active")
        );
        assert_eq!(
            statement.binds()[22],
            CapacityObservationInsertBind::Text("wsf-direct")
        );
        assert_eq!(
            statement.binds()[26],
            CapacityObservationInsertBind::NullableText(Some("74"))
        );
        assert!(statement.sql().contains("($1, $2, $3"));
        assert!(!statement.sql().contains("DEFAULT"));
    }

    /// Multiple rows retain one fixed shape and contiguous parameters.
    #[test]
    fn multiple_rows_use_contiguous_parameter_groups() {
        let rows = [direct(), direct()];
        let CapacityObservationInsertPlan::Statement(statement) =
            plan_capacity_observation_insert(&rows).unwrap()
        else {
            panic!("statement")
        };
        assert_eq!(statement.binds().len(), 54);
        assert!(statement.sql().contains("$27), ($28"));
        assert!(statement.sql().contains("$54) ON CONFLICT DO NOTHING"));
        assert!(SOURCE.contains("ignoreDuplicates: true"));
        assert!(MODEL.contains("timestamps: false"));
        assert!(MIGRATION.contains("Capacity observations are immutable"));
    }

    /// Nulls and repair enum text remain distinct from concrete values.
    #[test]
    fn repair_row_preserves_nullable_binds() {
        let mut row = direct();
        row.allocation_group_id = None;
        row.departure_estimate_drive_up_spaces = None;
        row.drive_up_spaces = Some(0.0);
        row.forecast_full_probability = None;
        row.forecast_full_risk = None;
        row.forecast_source = None;
        row.max_space_count = None;
        row.provider_reported_at = None;
        row.repair_reason = Some(CapacityObservationRepairReason::DelayedPredecessorMissing);
        row.reporting_started_at_receipt = None;
        row.reservable_spaces = Some(0.0);
        row.source_kind = CapacityObservationSourceKind::RepairDerived;
        row.trigger_allocation_group_id = Some("123e4567-e89b-12d3-a456-426614174002".to_owned());
        row.trigger_poll_id = Some("123e4567-e89b-12d3-a456-426614174003".to_owned());
        row.usable_for_fill_label = false;
        let rows = [row];
        let CapacityObservationInsertPlan::Statement(statement) =
            plan_capacity_observation_insert(&rows).unwrap()
        else {
            panic!("statement")
        };
        assert_eq!(
            statement.binds()[0],
            CapacityObservationInsertBind::NullableUuid(None)
        );
        assert_eq!(
            statement.binds()[17],
            CapacityObservationInsertBind::NullableText(Some("delayed-predecessor-missing"))
        );
        assert_eq!(
            statement.binds()[18],
            CapacityObservationInsertBind::NullableBigInt(None)
        );
        assert_eq!(
            statement.binds()[22],
            CapacityObservationInsertBind::Text("repair-derived")
        );
    }

    /// Fractional, nonfinite, out-of-range, negative, and malformed values fail closed.
    #[test]
    fn invalid_values_are_typed_before_transport() {
        let cases = [
            (
                CapacityObservationInsertField::DriveUpSpaces,
                1.5,
                CapacityObservationInsertInvalidKind::NonInteger,
            ),
            (
                CapacityObservationInsertField::DriveUpSpaces,
                f64::NAN,
                CapacityObservationInsertInvalidKind::NonFinite,
            ),
            (
                CapacityObservationInsertField::DriveUpSpaces,
                f64::from(i32::MAX) + 1.0,
                CapacityObservationInsertInvalidKind::IntegerOutOfRange,
            ),
            (
                CapacityObservationInsertField::DriveUpSpaces,
                -1.0,
                CapacityObservationInsertInvalidKind::NegativeCount,
            ),
        ];
        // validate each numeric boundary independently
        for (field, value, kind) in cases {
            let mut row = direct();
            row.drive_up_spaces = Some(value);
            assert_eq!(
                plan_capacity_observation_insert(&[row]).err(),
                Some(CapacityObservationInsertPlanError::InvalidRow(
                    CapacityObservationInsertInvalidRow {
                        field,
                        kind,
                        row_index: 0
                    }
                ))
            );
        }
        let mut uuid = direct();
        uuid.poll_id = "not-a-uuid".to_owned();
        assert!(matches!(
            plan_capacity_observation_insert(&[uuid]),
            Err(CapacityObservationInsertPlanError::InvalidRow(
                CapacityObservationInsertInvalidRow {
                    field: CapacityObservationInsertField::PollId,
                    kind: CapacityObservationInsertInvalidKind::InvalidUuid,
                    ..
                }
            ))
        ));
        let mut source = direct();
        source.trigger_poll_id = Some("123e4567-e89b-12d3-a456-426614174003".to_owned());
        assert!(matches!(
            plan_capacity_observation_insert(&[source]),
            Err(CapacityObservationInsertPlanError::InvalidRow(
                CapacityObservationInsertInvalidRow {
                    kind: CapacityObservationInsertInvalidKind::SourceIntegrity,
                    ..
                }
            ))
        ));
    }

    /// Async submission reports source count and preserves transport failure.
    #[test]
    fn async_transport_is_injected_and_typed() {
        let rows = [direct()];
        let mut transport = Transport {
            calls: 0,
            fail: false,
        };
        assert_eq!(
            block_on(insert_capacity_observations(&rows, &mut transport)),
            Ok(CapacityObservationInsertOutcome::Submitted { attempted_rows: 1 })
        );
        let mut failing = Transport {
            calls: 0,
            fail: true,
        };
        assert_eq!(
            block_on(insert_capacity_observations(&rows, &mut failing)),
            Err(CapacityObservationInsertError::Transport("driver"))
        );
    }
}
