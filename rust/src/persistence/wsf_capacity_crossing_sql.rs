//! Typed SQL for the legacy Crossing projection updated by WSF capacity refreshes.

use std::future::Future;

const RETURNING_COLUMNS: &str = r#""id", "arrivalId", "departureDelta", "departureId", "departureTime", "driveUpCapacity", "capacityReportUpdatedAt", "capacityReportingStartedAt", "hasDriveUp", "hasReservations", "isCancelled", "reservableCapacity", "totalCapacity", "vesselId", "vesselName", "createdAt", "updatedAt""#;

/// Select the same first nonunique route row used by `Crossing.findOrCreate`.
pub const WSF_CAPACITY_CROSSING_FIND_SQL: &str = r#"
SELECT
  "id", "arrivalId", "departureDelta", "departureId", "departureTime",
  "driveUpCapacity", "capacityReportUpdatedAt", "capacityReportingStartedAt",
  "hasDriveUp", "hasReservations", "isCancelled", "reservableCapacity",
  "totalCapacity", "vesselId", "vesselName", "createdAt", "updatedAt"
FROM "Crossings"
WHERE "arrivalId" = $1
  AND "departureId" = $2
  AND "departureTime" = $3
LIMIT 1
"#;

/// Apply the source's mass predecessor repair to every duplicate route row.
pub const WSF_CAPACITY_CROSSING_REPAIR_SQL: &str = r#"
UPDATE "Crossings"
SET
  "driveUpCapacity" = 0,
  "reservableCapacity" = 0,
  "updatedAt" = $4
WHERE "arrivalId" = $1
  AND "departureId" = $2
  AND "departureTime" = $3
"#;

/// Name a value that must fit the nullable PostgreSQL `INTEGER` model columns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityCrossingIntegerField {
    ArrivalId,
    CapacityReportUpdatedAt,
    CapacityReportingStartedAt,
    DepartureDelta,
    DepartureId,
    DepartureTime,
    DriveUpCapacity,
    ReservableCapacity,
    TotalCapacity,
}

/// Preserve whether an invalid integer originated as an integer or provider number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WsfCapacityCrossingInvalidNumber {
    Integer(i64),
    Number(f64),
}

/// Reject nonfinite, fractional, or out-of-range values instead of truncating them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfCapacityCrossingNumericError {
    pub field: WsfCapacityCrossingIntegerField,
    pub value: WsfCapacityCrossingInvalidNumber,
}

/// Bind one database timestamp without selecting a PostgreSQL driver representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingTimestamp {
    pub unix_micros: i64,
}

/// Supply the two Sequelize-managed timestamps for a created row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingCreateTimestamps {
    pub created_at: WsfCapacityCrossingTimestamp,
    pub updated_at: WsfCapacityCrossingTimestamp,
}

/// Identify one nonunique route lookup key after exact integer validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingRouteKey {
    pub arrival_id: i32,
    pub departure_id: i32,
    pub departure_time: i32,
}

impl WsfCapacityCrossingRouteKey {
    /// Validate the three predicates used by the source lookup.
    pub fn try_new(
        arrival_id: i64,
        departure_id: i64,
        departure_time: i64,
    ) -> Result<Self, WsfCapacityCrossingNumericError> {
        Ok(Self {
            arrival_id: exact_i64(WsfCapacityCrossingIntegerField::ArrivalId, arrival_id)?,
            departure_id: exact_i64(WsfCapacityCrossingIntegerField::DepartureId, departure_id)?,
            departure_time: exact_i64(
                WsfCapacityCrossingIntegerField::DepartureTime,
                departure_time,
            )?,
        })
    }

    /// Return the exact three positional lookup binds.
    pub const fn params(self) -> WsfCapacityCrossingRouteParams {
        WsfCapacityCrossingRouteParams {
            arrival_id: self.arrival_id,
            departure_id: self.departure_id,
            departure_time: self.departure_time,
        }
    }
}

/// Bind the route lookup without suggesting that the predicates are unique.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingRouteParams {
    pub arrival_id: i32,
    pub departure_id: i32,
    pub departure_time: i32,
}

/// Accept the source model values before exact PostgreSQL integer validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfCapacityCrossingModelInput<'a> {
    pub route: WsfCapacityCrossingRouteKey,
    pub departure_delta: Option<f64>,
    pub drive_up_capacity: Option<f64>,
    pub capacity_report_updated_at: i64,
    pub capacity_reporting_started_at: Option<f64>,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: f64,
    pub vessel_id: Option<&'a str>,
    pub vessel_name: Option<&'a str>,
}

/// Carry one fully validated create or update decision from the actor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfCapacityCrossingAcceptedModel<'a> {
    pub route: WsfCapacityCrossingRouteKey,
    pub departure_delta: Option<i32>,
    pub drive_up_capacity: Option<i32>,
    pub capacity_report_updated_at: i32,
    pub capacity_reporting_started_at: Option<i32>,
    pub has_drive_up: bool,
    pub has_reservations: bool,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<i32>,
    pub total_capacity: i32,
    pub vessel_id: Option<&'a str>,
    pub vessel_name: Option<&'a str>,
}

/// Validate all number-backed `INTEGER` values without silent casts.
pub fn prepare_wsf_capacity_crossing_model(
    input: WsfCapacityCrossingModelInput<'_>,
) -> Result<WsfCapacityCrossingAcceptedModel<'_>, WsfCapacityCrossingNumericError> {
    Ok(WsfCapacityCrossingAcceptedModel {
        route: input.route,
        departure_delta: exact_optional_number(
            WsfCapacityCrossingIntegerField::DepartureDelta,
            input.departure_delta,
        )?,
        drive_up_capacity: exact_optional_number(
            WsfCapacityCrossingIntegerField::DriveUpCapacity,
            input.drive_up_capacity,
        )?,
        capacity_report_updated_at: exact_i64(
            WsfCapacityCrossingIntegerField::CapacityReportUpdatedAt,
            input.capacity_report_updated_at,
        )?,
        capacity_reporting_started_at: exact_optional_number(
            WsfCapacityCrossingIntegerField::CapacityReportingStartedAt,
            input.capacity_reporting_started_at,
        )?,
        has_drive_up: input.has_drive_up,
        has_reservations: input.has_reservations,
        is_cancelled: input.is_cancelled,
        reservable_capacity: exact_optional_number(
            WsfCapacityCrossingIntegerField::ReservableCapacity,
            input.reservable_capacity,
        )?,
        total_capacity: exact_number(
            WsfCapacityCrossingIntegerField::TotalCapacity,
            input.total_capacity,
        )?,
        vessel_id: input.vessel_id,
        vessel_name: input.vessel_name,
    })
}

/// Preserve every nullable database column returned by the real Crossing schema.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingRow {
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
    pub created_at: WsfCapacityCrossingTimestamp,
    pub updated_at: WsfCapacityCrossingTimestamp,
}

/// Preserve one positional SQL value without a driver or string coercion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfCapacityCrossingSqlBind<'a> {
    Integer(i32),
    NullableInteger(Option<i32>),
    Boolean(bool),
    NullableText(Option<&'a str>),
    Timestamp(WsfCapacityCrossingTimestamp),
}

/// Own one statement assembled only from closed column identifiers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingStatement<'a> {
    pub sql: String,
    pub binds: Vec<WsfCapacityCrossingSqlBind<'a>>,
}

/// Distinguish a found legacy row from one created inside the current savepoint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfCapacityCrossingFindOrCreate {
    Found(WsfCapacityCrossingRow),
    Created(WsfCapacityCrossingRow),
}

/// Preserve command metadata for the nonunique predecessor mass update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingCommandResult {
    pub affected_rows: u64,
}

/// Reject impossible driver cardinality independently of transport failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityCrossingPolicyError {
    FindReturnedMultipleRows { rows: usize },
    InsertDidNotReturnOneRow { rows: usize },
    UpdateDidNotReturnOneRow { rows: usize },
}

/// Name the exact persistence phase that failed without string inspection.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCapacityCrossingSqlError<E> {
    Savepoint(E),
    Find(E),
    Insert(E),
    Update(E),
    Repair(E),
    Policy(WsfCapacityCrossingPolicyError),
}

/// Execute only typed Crossing SQL inside an actor-owned physical-group transaction.
pub trait WsfCapacityCrossingSqlTransport {
    type Error;
    type Transaction;
    type SavepointFuture<'a>: Future<Output = Result<(), Self::Error>> + 'a
    where
        Self: 'a,
        Self::Transaction: 'a;
    type FindFuture<'a>: Future<Output = Result<Vec<WsfCapacityCrossingRow>, Self::Error>> + 'a
    where
        Self: 'a,
        Self::Transaction: 'a;
    type InsertFuture<'a>: Future<Output = Result<Vec<WsfCapacityCrossingRow>, Self::Error>> + 'a
    where
        Self: 'a,
        Self::Transaction: 'a;
    type UpdateFuture<'a>: Future<Output = Result<Vec<WsfCapacityCrossingRow>, Self::Error>> + 'a
    where
        Self: 'a,
        Self::Transaction: 'a;
    type RepairFuture<'a>: Future<Output = Result<WsfCapacityCrossingCommandResult, Self::Error>>
        + 'a
    where
        Self: 'a,
        Self::Transaction: 'a;

    /// Start the nested savepoint created by the installed Sequelize `findOrCreate`.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
    ) -> Self::SavepointFuture<'a>;

    /// Select at most the first row for the nonunique route predicates.
    fn find_crossing<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        params: WsfCapacityCrossingRouteParams,
    ) -> Self::FindFuture<'a>;

    /// Insert one row without an upsert or route uniqueness assumption.
    fn insert_crossing<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::InsertFuture<'a>;

    /// Update one previously selected model by its primary key.
    fn update_crossing_by_id<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::UpdateFuture<'a>;

    /// Update every cached-predecessor key match without querying for that predecessor.
    fn repair_predecessors<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        params: WsfCapacityCrossingRepairParams,
    ) -> Self::RepairFuture<'a>;
}

/// Bind one mass predecessor repair in source predicate order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCapacityCrossingRepairParams {
    pub arrival_id: i32,
    pub departure_id: i32,
    pub departure_time: i32,
    pub updated_at: WsfCapacityCrossingTimestamp,
}

/// Reproduce find-or-create inside the caller's existing physical-group transaction.
pub async fn find_or_create_wsf_capacity_crossing<T, C>(
    transport: &mut T,
    transaction: &mut T::Transaction,
    model: &WsfCapacityCrossingAcceptedModel<'_>,
    create_timestamps: C,
) -> Result<WsfCapacityCrossingFindOrCreate, WsfCapacityCrossingSqlError<T::Error>>
where
    T: WsfCapacityCrossingSqlTransport,
    C: FnOnce(&mut T) -> WsfCapacityCrossingCreateTimestamps,
{
    transport
        .begin_find_or_create_savepoint(transaction)
        .await
        .map_err(WsfCapacityCrossingSqlError::Savepoint)?;
    let rows = transport
        .find_crossing(
            transaction,
            WSF_CAPACITY_CROSSING_FIND_SQL,
            model.route.params(),
        )
        .await
        .map_err(WsfCapacityCrossingSqlError::Find)?;
    // the LIMIT clause makes any larger result invalid transport evidence
    if rows.len() > 1 {
        return Err(WsfCapacityCrossingSqlError::Policy(
            WsfCapacityCrossingPolicyError::FindReturnedMultipleRows { rows: rows.len() },
        ));
    }
    // preserve the first arbitrary matching row without an invented ordering
    if let Some(row) = rows.into_iter().next() {
        return Ok(WsfCapacityCrossingFindOrCreate::Found(row));
    }
    let timestamps = create_timestamps(transport);
    let statement = insert_statement(model, timestamps);
    let mut rows = transport
        .insert_crossing(transaction, &statement)
        .await
        .map_err(WsfCapacityCrossingSqlError::Insert)?;
    // the single VALUES row must return exactly one created model
    if rows.len() != 1 {
        return Err(WsfCapacityCrossingSqlError::Policy(
            WsfCapacityCrossingPolicyError::InsertDidNotReturnOneRow { rows: rows.len() },
        ));
    }
    Ok(WsfCapacityCrossingFindOrCreate::Created(rows.remove(0)))
}

/// Apply only fields that Sequelize would mark changed on the selected instance.
pub async fn update_existing_wsf_capacity_crossing<T, C>(
    transport: &mut T,
    transaction: &mut T::Transaction,
    existing: &WsfCapacityCrossingRow,
    model: &WsfCapacityCrossingAcceptedModel<'_>,
    sample_updated_at: C,
) -> Result<WsfCapacityCrossingRow, WsfCapacityCrossingSqlError<T::Error>>
where
    T: WsfCapacityCrossingSqlTransport,
    C: FnOnce(&mut T) -> WsfCapacityCrossingTimestamp,
{
    let Some(draft) = update_draft(existing, model) else {
        return Ok(existing.clone());
    };
    let updated_at = sample_updated_at(transport);
    let statement = update_statement(draft, existing.id, updated_at);
    let mut rows = transport
        .update_crossing_by_id(transaction, &statement)
        .await
        .map_err(WsfCapacityCrossingSqlError::Update)?;
    // a primary-key instance update must return exactly one current row
    if rows.len() != 1 {
        return Err(WsfCapacityCrossingSqlError::Policy(
            WsfCapacityCrossingPolicyError::UpdateDidNotReturnOneRow { rows: rows.len() },
        ));
    }
    Ok(rows.remove(0))
}

/// Mark all rows matching the actor-supplied cached predecessor key full.
pub async fn mark_wsf_capacity_predecessors_full<T>(
    transport: &mut T,
    transaction: &mut T::Transaction,
    route: WsfCapacityCrossingRouteKey,
    updated_at: WsfCapacityCrossingTimestamp,
) -> Result<u64, WsfCapacityCrossingSqlError<T::Error>>
where
    T: WsfCapacityCrossingSqlTransport,
{
    transport
        .repair_predecessors(
            transaction,
            WSF_CAPACITY_CROSSING_REPAIR_SQL,
            WsfCapacityCrossingRepairParams {
                arrival_id: route.arrival_id,
                departure_id: route.departure_id,
                departure_time: route.departure_time,
                updated_at,
            },
        )
        .await
        .map(|result| result.affected_rows)
        .map_err(WsfCapacityCrossingSqlError::Repair)
}

/// Build a create statement whose absent counts are absent columns, not `NULL` writes.
fn insert_statement<'a>(
    model: &'a WsfCapacityCrossingAcceptedModel<'a>,
    timestamps: WsfCapacityCrossingCreateTimestamps,
) -> WsfCapacityCrossingStatement<'a> {
    let mut columns = Vec::with_capacity(16);
    let mut binds = Vec::with_capacity(16);
    push_bind(
        &mut columns,
        &mut binds,
        "arrivalId",
        WsfCapacityCrossingSqlBind::Integer(model.route.arrival_id),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "capacityReportingStartedAt",
        WsfCapacityCrossingSqlBind::NullableInteger(model.capacity_reporting_started_at),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "departureId",
        WsfCapacityCrossingSqlBind::Integer(model.route.departure_id),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "departureTime",
        WsfCapacityCrossingSqlBind::Integer(model.route.departure_time),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "capacityReportUpdatedAt",
        WsfCapacityCrossingSqlBind::Integer(model.capacity_report_updated_at),
    );
    // omit undefined provider drive-up capacity on create
    if let Some(value) = model.drive_up_capacity {
        push_bind(
            &mut columns,
            &mut binds,
            "driveUpCapacity",
            WsfCapacityCrossingSqlBind::Integer(value),
        );
    }
    push_bind(
        &mut columns,
        &mut binds,
        "hasDriveUp",
        WsfCapacityCrossingSqlBind::Boolean(model.has_drive_up),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "hasReservations",
        WsfCapacityCrossingSqlBind::Boolean(model.has_reservations),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "isCancelled",
        WsfCapacityCrossingSqlBind::Boolean(model.is_cancelled),
    );
    // omit undefined provider reservable capacity on create
    if let Some(value) = model.reservable_capacity {
        push_bind(
            &mut columns,
            &mut binds,
            "reservableCapacity",
            WsfCapacityCrossingSqlBind::Integer(value),
        );
    }
    push_bind(
        &mut columns,
        &mut binds,
        "totalCapacity",
        WsfCapacityCrossingSqlBind::Integer(model.total_capacity),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "vesselId",
        WsfCapacityCrossingSqlBind::NullableText(model.vessel_id),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "vesselName",
        WsfCapacityCrossingSqlBind::NullableText(model.vessel_name),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "departureDelta",
        WsfCapacityCrossingSqlBind::NullableInteger(model.departure_delta),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "createdAt",
        WsfCapacityCrossingSqlBind::Timestamp(timestamps.created_at),
    );
    push_bind(
        &mut columns,
        &mut binds,
        "updatedAt",
        WsfCapacityCrossingSqlBind::Timestamp(timestamps.updated_at),
    );
    let placeholders = (1..=binds.len())
        .map(|index| format!("${index}"))
        .collect::<Vec<_>>()
        .join(", ");
    WsfCapacityCrossingStatement {
        sql: format!(
            "INSERT INTO \"Crossings\" ({}) VALUES ({placeholders}) RETURNING {RETURNING_COLUMNS}",
            columns.join(", ")
        ),
        binds,
    }
}

/// Build a primary-key update only when at least one supplied model field changed.
struct WsfCapacityCrossingUpdateDraft<'a> {
    assignments: Vec<String>,
    binds: Vec<WsfCapacityCrossingSqlBind<'a>>,
}

/// Collect changed model fields without sampling the update timestamp.
fn update_draft<'a>(
    existing: &WsfCapacityCrossingRow,
    model: &'a WsfCapacityCrossingAcceptedModel<'a>,
) -> Option<WsfCapacityCrossingUpdateDraft<'a>> {
    let mut assignments = Vec::with_capacity(15);
    let mut binds = Vec::with_capacity(16);
    push_changed_integer(
        &mut assignments,
        &mut binds,
        "arrivalId",
        existing.arrival_id,
        model.route.arrival_id,
    );
    push_changed_nullable_integer(
        &mut assignments,
        &mut binds,
        "capacityReportingStartedAt",
        existing.capacity_reporting_started_at,
        model.capacity_reporting_started_at,
    );
    push_changed_integer(
        &mut assignments,
        &mut binds,
        "departureId",
        existing.departure_id,
        model.route.departure_id,
    );
    push_changed_integer(
        &mut assignments,
        &mut binds,
        "departureTime",
        existing.departure_time,
        model.route.departure_time,
    );
    push_changed_integer(
        &mut assignments,
        &mut binds,
        "capacityReportUpdatedAt",
        existing.capacity_report_updated_at,
        model.capacity_report_updated_at,
    );
    // undefined drive-up capacity is omitted even when the stored value differs
    if let Some(value) = model.drive_up_capacity {
        push_changed_integer(
            &mut assignments,
            &mut binds,
            "driveUpCapacity",
            existing.drive_up_capacity,
            value,
        );
    }
    push_changed_boolean(
        &mut assignments,
        &mut binds,
        "hasDriveUp",
        existing.has_drive_up,
        model.has_drive_up,
    );
    push_changed_boolean(
        &mut assignments,
        &mut binds,
        "hasReservations",
        existing.has_reservations,
        model.has_reservations,
    );
    push_changed_boolean(
        &mut assignments,
        &mut binds,
        "isCancelled",
        existing.is_cancelled,
        model.is_cancelled,
    );
    // undefined reservable capacity is omitted even when the stored value differs
    if let Some(value) = model.reservable_capacity {
        push_changed_integer(
            &mut assignments,
            &mut binds,
            "reservableCapacity",
            existing.reservable_capacity,
            value,
        );
    }
    push_changed_integer(
        &mut assignments,
        &mut binds,
        "totalCapacity",
        existing.total_capacity,
        model.total_capacity,
    );
    push_changed_nullable_text(
        &mut assignments,
        &mut binds,
        "vesselId",
        existing.vessel_id.as_deref(),
        model.vessel_id,
    );
    push_changed_nullable_text(
        &mut assignments,
        &mut binds,
        "vesselName",
        existing.vessel_name.as_deref(),
        model.vessel_name,
    );
    push_changed_nullable_integer(
        &mut assignments,
        &mut binds,
        "departureDelta",
        existing.departure_delta,
        model.departure_delta,
    );
    // Sequelize skips both SQL and updatedAt when no model field changed
    if assignments.is_empty() {
        return None;
    }
    Some(WsfCapacityCrossingUpdateDraft { assignments, binds })
}

/// Add the lazily sampled timestamp and primary-key predicate to a changed draft.
fn update_statement(
    mut draft: WsfCapacityCrossingUpdateDraft<'_>,
    id: i32,
    updated_at: WsfCapacityCrossingTimestamp,
) -> WsfCapacityCrossingStatement<'_> {
    push_assignment(
        &mut draft.assignments,
        &mut draft.binds,
        "updatedAt",
        WsfCapacityCrossingSqlBind::Timestamp(updated_at),
    );
    draft.binds.push(WsfCapacityCrossingSqlBind::Integer(id));
    let id_bind = draft.binds.len();
    WsfCapacityCrossingStatement {
        sql: format!(
            "UPDATE \"Crossings\" SET {} WHERE \"id\" = ${id_bind} RETURNING {RETURNING_COLUMNS}",
            draft.assignments.join(", ")
        ),
        binds: draft.binds,
    }
}

/// Append one insert column and its positional bind.
fn push_bind<'a>(
    columns: &mut Vec<String>,
    binds: &mut Vec<WsfCapacityCrossingSqlBind<'a>>,
    column: &'static str,
    bind: WsfCapacityCrossingSqlBind<'a>,
) {
    columns.push(format!("\"{column}\""));
    binds.push(bind);
}

/// Append one update assignment and its positional bind.
fn push_assignment<'a>(
    assignments: &mut Vec<String>,
    binds: &mut Vec<WsfCapacityCrossingSqlBind<'a>>,
    column: &'static str,
    bind: WsfCapacityCrossingSqlBind<'a>,
) {
    binds.push(bind);
    assignments.push(format!("\"{column}\" = ${}", binds.len()));
}

/// Append one nonnullable integer only when the selected row differs.
fn push_changed_integer<'a>(
    assignments: &mut Vec<String>,
    binds: &mut Vec<WsfCapacityCrossingSqlBind<'a>>,
    column: &'static str,
    current: Option<i32>,
    desired: i32,
) {
    // nullable storage still differs from every accepted nonnull model value
    if current != Some(desired) {
        push_assignment(
            assignments,
            binds,
            column,
            WsfCapacityCrossingSqlBind::Integer(desired),
        );
    }
}

/// Append one nullable integer only when its exact option differs.
fn push_changed_nullable_integer<'a>(
    assignments: &mut Vec<String>,
    binds: &mut Vec<WsfCapacityCrossingSqlBind<'a>>,
    column: &'static str,
    current: Option<i32>,
    desired: Option<i32>,
) {
    // explicit null remains a real update decision for nullable model fields
    if current != desired {
        push_assignment(
            assignments,
            binds,
            column,
            WsfCapacityCrossingSqlBind::NullableInteger(desired),
        );
    }
}

/// Append one boolean only when the nullable stored value differs.
fn push_changed_boolean<'a>(
    assignments: &mut Vec<String>,
    binds: &mut Vec<WsfCapacityCrossingSqlBind<'a>>,
    column: &'static str,
    current: Option<bool>,
    desired: bool,
) {
    // nullable storage still differs from every accepted nonnull model value
    if current != Some(desired) {
        push_assignment(
            assignments,
            binds,
            column,
            WsfCapacityCrossingSqlBind::Boolean(desired),
        );
    }
}

/// Append one nullable string only when its exact option differs.
fn push_changed_nullable_text<'a>(
    assignments: &mut Vec<String>,
    binds: &mut Vec<WsfCapacityCrossingSqlBind<'a>>,
    column: &'static str,
    current: Option<&str>,
    desired: Option<&'a str>,
) {
    // compare contents without allocating the actor's borrowed source value
    if current != desired {
        push_assignment(
            assignments,
            binds,
            column,
            WsfCapacityCrossingSqlBind::NullableText(desired),
        );
    }
}

/// Convert one integer source value only when PostgreSQL can represent it exactly.
fn exact_i64(
    field: WsfCapacityCrossingIntegerField,
    value: i64,
) -> Result<i32, WsfCapacityCrossingNumericError> {
    i32::try_from(value).map_err(|_| WsfCapacityCrossingNumericError {
        field,
        value: WsfCapacityCrossingInvalidNumber::Integer(value),
    })
}

/// Convert one provider number only when it is finite, integral, and in range.
fn exact_number(
    field: WsfCapacityCrossingIntegerField,
    value: f64,
) -> Result<i32, WsfCapacityCrossingNumericError> {
    // reject every value that an `as` cast would round or saturate
    if !value.is_finite()
        || value.fract() != 0.0
        || value < f64::from(i32::MIN)
        || value > f64::from(i32::MAX)
    {
        return Err(WsfCapacityCrossingNumericError {
            field,
            value: WsfCapacityCrossingInvalidNumber::Number(value),
        });
    }
    Ok(value as i32)
}

/// Validate one optional provider number without inventing a null for absence.
fn exact_optional_number(
    field: WsfCapacityCrossingIntegerField,
    value: Option<f64>,
) -> Result<Option<i32>, WsfCapacityCrossingNumericError> {
    value.map(|value| exact_number(field, value)).transpose()
}

#[cfg(test)]
mod tests {
    use std::{
        future::{Future, Ready, ready},
        task::{Context, Poll, Waker},
    };

    use super::*;

    /// Return one stable timestamp fixture.
    const fn timestamp(value: i64) -> WsfCapacityCrossingTimestamp {
        WsfCapacityCrossingTimestamp { unix_micros: value }
    }

    /// Return one validated source model fixture.
    fn model<'a>(
        drive_up_capacity: Option<f64>,
        reservable_capacity: Option<f64>,
    ) -> WsfCapacityCrossingAcceptedModel<'a> {
        prepare_wsf_capacity_crossing_model(WsfCapacityCrossingModelInput {
            route: WsfCapacityCrossingRouteKey::try_new(7, 3, 1_800_000_000).expect("route"),
            departure_delta: Some(30.0),
            drive_up_capacity,
            capacity_report_updated_at: 1_799_999_000,
            capacity_reporting_started_at: Some(1_799_998_000.0),
            has_drive_up: true,
            has_reservations: true,
            is_cancelled: false,
            reservable_capacity,
            total_capacity: 200.0,
            vessel_id: Some("42"),
            vessel_name: Some("Fixture"),
        })
        .expect("valid model")
    }

    /// Return one complete nullable database row matching the fixture model.
    fn row(id: i32) -> WsfCapacityCrossingRow {
        WsfCapacityCrossingRow {
            id,
            arrival_id: Some(7),
            departure_delta: Some(30),
            departure_id: Some(3),
            departure_time: Some(1_800_000_000),
            drive_up_capacity: Some(80),
            capacity_report_updated_at: Some(1_799_999_000),
            capacity_reporting_started_at: Some(1_799_998_000),
            has_drive_up: Some(true),
            has_reservations: Some(true),
            is_cancelled: Some(false),
            reservable_capacity: Some(20),
            total_capacity: Some(200),
            vessel_id: Some("42".into()),
            vessel_name: Some("Fixture".into()),
            created_at: timestamp(100),
            updated_at: timestamp(200),
        }
    }

    /// Poll one ready-only async adapter fixture without an executor dependency.
    fn run<F: Future>(future: F) -> F::Output {
        let mut future = Box::pin(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("ready fixture remained pending"),
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Event {
        Savepoint,
        Find,
        Clock,
        Insert,
        Update,
        Repair,
    }

    #[derive(Default)]
    struct Transport {
        events: Vec<Event>,
        find_rows: Vec<WsfCapacityCrossingRow>,
        insert_rows: Vec<WsfCapacityCrossingRow>,
        update_rows: Vec<WsfCapacityCrossingRow>,
        insert_statement: Option<CapturedStatement>,
        update_statement: Option<CapturedStatement>,
        repair: Option<(&'static str, WsfCapacityCrossingRepairParams)>,
        repair_count: u64,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct CapturedStatement {
        sql: String,
        binds: Vec<String>,
    }

    /// Own borrowed test statements because fixture strings are static.
    fn own_statement(statement: &WsfCapacityCrossingStatement<'_>) -> CapturedStatement {
        CapturedStatement {
            sql: statement.sql.clone(),
            binds: statement
                .binds
                .iter()
                .map(|bind| format!("{bind:?}"))
                .collect(),
        }
    }

    impl WsfCapacityCrossingSqlTransport for Transport {
        type Error = &'static str;
        type Transaction = ();
        type SavepointFuture<'a> = Ready<Result<(), Self::Error>>;
        type FindFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
        type InsertFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
        type UpdateFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
        type RepairFuture<'a> = Ready<Result<WsfCapacityCrossingCommandResult, Self::Error>>;

        /// Record the source nested savepoint boundary.
        fn begin_find_or_create_savepoint<'a>(
            &'a mut self,
            _transaction: &'a mut Self::Transaction,
        ) -> Self::SavepointFuture<'a> {
            self.events.push(Event::Savepoint);
            ready(Ok(()))
        }

        /// Return scripted first-row lookup evidence.
        fn find_crossing<'a>(
            &'a mut self,
            _transaction: &'a mut Self::Transaction,
            sql: &'static str,
            params: WsfCapacityCrossingRouteParams,
        ) -> Self::FindFuture<'a> {
            assert_eq!(sql, WSF_CAPACITY_CROSSING_FIND_SQL);
            assert_eq!(
                params,
                WsfCapacityCrossingRouteParams {
                    arrival_id: 7,
                    departure_id: 3,
                    departure_time: 1_800_000_000,
                }
            );
            self.events.push(Event::Find);
            ready(Ok(std::mem::take(&mut self.find_rows)))
        }

        /// Capture one source-compatible plain insert.
        fn insert_crossing<'a>(
            &'a mut self,
            _transaction: &'a mut Self::Transaction,
            statement: &'a WsfCapacityCrossingStatement<'a>,
        ) -> Self::InsertFuture<'a> {
            self.events.push(Event::Insert);
            self.insert_statement = Some(own_statement(statement));
            ready(Ok(std::mem::take(&mut self.insert_rows)))
        }

        /// Capture one changed-field primary-key update.
        fn update_crossing_by_id<'a>(
            &'a mut self,
            _transaction: &'a mut Self::Transaction,
            statement: &'a WsfCapacityCrossingStatement<'a>,
        ) -> Self::UpdateFuture<'a> {
            self.events.push(Event::Update);
            self.update_statement = Some(own_statement(statement));
            ready(Ok(std::mem::take(&mut self.update_rows)))
        }

        /// Capture the cached-predecessor mass repair without a lookup.
        fn repair_predecessors<'a>(
            &'a mut self,
            _transaction: &'a mut Self::Transaction,
            sql: &'static str,
            params: WsfCapacityCrossingRepairParams,
        ) -> Self::RepairFuture<'a> {
            self.events.push(Event::Repair);
            self.repair = Some((sql, params));
            ready(Ok(WsfCapacityCrossingCommandResult {
                affected_rows: self.repair_count,
            }))
        }
    }

    /// Pin the nonunique first-row query and prohibit accidental upsert syntax.
    #[test]
    fn lookup_and_repair_sql_preserve_source_predicates() {
        assert!(WSF_CAPACITY_CROSSING_FIND_SQL.contains("LIMIT 1"));
        assert!(!WSF_CAPACITY_CROSSING_FIND_SQL.contains("ORDER BY"));
        assert!(!WSF_CAPACITY_CROSSING_FIND_SQL.contains("ON CONFLICT"));
        assert!(WSF_CAPACITY_CROSSING_REPAIR_SQL.contains("\"driveUpCapacity\" = 0"));
        assert!(WSF_CAPACITY_CROSSING_REPAIR_SQL.contains("\"reservableCapacity\" = 0"));
        assert!(!WSF_CAPACITY_CROSSING_REPAIR_SQL.contains("SELECT"));
        assert!(!WSF_CAPACITY_CROSSING_REPAIR_SQL.contains("\"id\" ="));
    }

    /// Reject provider numbers that PostgreSQL INTEGER cannot represent exactly.
    #[test]
    fn numeric_validation_never_truncates_or_saturates() {
        let route = WsfCapacityCrossingRouteKey::try_new(7, 3, 10).expect("route");
        let base = WsfCapacityCrossingModelInput {
            route,
            departure_delta: None,
            drive_up_capacity: Some(1.5),
            capacity_report_updated_at: 10,
            capacity_reporting_started_at: None,
            has_drive_up: true,
            has_reservations: false,
            is_cancelled: false,
            reservable_capacity: None,
            total_capacity: 10.0,
            vessel_id: None,
            vessel_name: None,
        };
        assert!(matches!(
            prepare_wsf_capacity_crossing_model(base),
            Err(WsfCapacityCrossingNumericError {
                field: WsfCapacityCrossingIntegerField::DriveUpCapacity,
                ..
            })
        ));
        assert!(WsfCapacityCrossingRouteKey::try_new(i64::from(i32::MAX) + 1, 3, 10).is_err());
        assert!(exact_number(WsfCapacityCrossingIntegerField::TotalCapacity, f64::NAN).is_err());
    }

    /// Omit absent capacity columns from create instead of binding database nulls.
    #[test]
    fn create_omits_absent_capacity_columns_and_uses_real_timestamps() {
        let model = model(None, Some(20.0));
        let statement = insert_statement(
            &model,
            WsfCapacityCrossingCreateTimestamps {
                created_at: timestamp(111),
                updated_at: timestamp(222),
            },
        );
        let columns = statement.sql.split(" VALUES").next().expect("columns");
        assert!(!columns.contains("\"driveUpCapacity\""));
        assert!(columns.contains("\"reservableCapacity\""));
        assert!(!statement.sql.contains("ON CONFLICT"));
        assert!(statement.sql.contains("\"createdAt\""));
        assert!(statement.sql.contains("\"updatedAt\""));
        assert_eq!(
            &statement.binds[statement.binds.len() - 2..],
            [
                WsfCapacityCrossingSqlBind::Timestamp(timestamp(111)),
                WsfCapacityCrossingSqlBind::Timestamp(timestamp(222)),
            ]
        );
    }

    /// Keep the nested savepoint before lookup and skip insert for a found row.
    #[test]
    fn find_or_create_returns_first_found_row_without_insert_or_retry() {
        let found = row(9);
        let mut transport = Transport {
            find_rows: vec![found.clone()],
            ..Transport::default()
        };
        let mut transaction = ();
        let outcome = run(find_or_create_wsf_capacity_crossing(
            &mut transport,
            &mut transaction,
            &model(Some(80.0), Some(20.0)),
            |transport| {
                transport.events.push(Event::Clock);
                WsfCapacityCrossingCreateTimestamps {
                    created_at: timestamp(111),
                    updated_at: timestamp(111),
                }
            },
        ))
        .expect("found");
        assert_eq!(outcome, WsfCapacityCrossingFindOrCreate::Found(found));
        assert_eq!(transport.events, [Event::Savepoint, Event::Find]);
    }

    /// Insert once after the savepoint lookup without route conflict behavior.
    #[test]
    fn find_or_create_inserts_plain_row_after_missing_lookup() {
        let created = row(11);
        let mut transport = Transport {
            insert_rows: vec![created.clone()],
            ..Transport::default()
        };
        let mut transaction = ();
        let outcome = run(find_or_create_wsf_capacity_crossing(
            &mut transport,
            &mut transaction,
            &model(None, None),
            |transport| {
                transport.events.push(Event::Clock);
                WsfCapacityCrossingCreateTimestamps {
                    created_at: timestamp(111),
                    updated_at: timestamp(111),
                }
            },
        ))
        .expect("created");
        assert_eq!(outcome, WsfCapacityCrossingFindOrCreate::Created(created));
        assert_eq!(
            transport.events,
            [Event::Savepoint, Event::Find, Event::Clock, Event::Insert]
        );
        let statement = transport.insert_statement.expect("insert statement");
        let columns = statement.sql.split(" VALUES").next().expect("columns");
        assert!(!columns.contains("driveUpCapacity"));
        assert!(!columns.contains("reservableCapacity"));
        assert!(!statement.sql.contains("ON CONFLICT"));
    }

    /// Skip SQL and updatedAt when every supplied field is unchanged.
    #[test]
    fn unchanged_model_performs_no_update() {
        let existing = row(15);
        let mut transport = Transport::default();
        let mut transaction = ();
        let result = run(update_existing_wsf_capacity_crossing(
            &mut transport,
            &mut transaction,
            &existing,
            &model(Some(80.0), Some(20.0)),
            |transport| {
                transport.events.push(Event::Clock);
                timestamp(999)
            },
        ))
        .expect("unchanged");
        assert_eq!(result, existing);
        assert!(transport.events.is_empty());
    }

    /// Update changed fields by primary id while absent counts remain untouched.
    #[test]
    fn changed_model_omits_absent_counts_and_updates_timestamp() {
        let existing = row(17);
        let mut desired = model(None, None);
        desired.has_drive_up = false;
        let mut returned = existing.clone();
        returned.has_drive_up = Some(false);
        returned.updated_at = timestamp(999);
        let mut transport = Transport {
            update_rows: vec![returned.clone()],
            ..Transport::default()
        };
        let mut transaction = ();
        let result = run(update_existing_wsf_capacity_crossing(
            &mut transport,
            &mut transaction,
            &existing,
            &desired,
            |transport| {
                transport.events.push(Event::Clock);
                timestamp(999)
            },
        ))
        .expect("updated");
        assert_eq!(result, returned);
        assert_eq!(transport.events, [Event::Clock, Event::Update]);
        let statement = transport.update_statement.expect("update statement");
        assert!(statement.sql.contains("\"hasDriveUp\" = $1"));
        assert!(statement.sql.contains("\"updatedAt\" = $2"));
        assert!(statement.sql.contains("WHERE \"id\" = $3"));
        let assignments = statement.sql.split(" WHERE").next().expect("assignments");
        assert!(!assignments.contains("driveUpCapacity"));
        assert!(!assignments.contains("reservableCapacity"));
        assert_eq!(
            statement.binds,
            [
                "Boolean(false)",
                "Timestamp(WsfCapacityCrossingTimestamp { unix_micros: 999 })",
                "Integer(17)"
            ]
        );
    }

    /// Repair the cached predecessor key directly and preserve its mass row count.
    #[test]
    fn predecessor_repair_never_queries_for_predecessor() {
        let mut transport = Transport {
            repair_count: 2,
            ..Transport::default()
        };
        let mut transaction = ();
        let route = WsfCapacityCrossingRouteKey::try_new(7, 3, 1_800_000_000).expect("route");
        let affected = run(mark_wsf_capacity_predecessors_full(
            &mut transport,
            &mut transaction,
            route,
            timestamp(999),
        ))
        .expect("repair");
        assert_eq!(affected, 2);
        assert_eq!(transport.events, [Event::Repair]);
        assert_eq!(
            transport.repair,
            Some((
                WSF_CAPACITY_CROSSING_REPAIR_SQL,
                WsfCapacityCrossingRepairParams {
                    arrival_id: 7,
                    departure_id: 3,
                    departure_time: 1_800_000_000,
                    updated_at: timestamp(999),
                },
            ))
        );
    }
}
