//! Prepared daily normal-vessel assignment persistence, preserving source write custody.

use std::{future::Future, sync::Arc};

use crate::jobs::wsf_normal_route_vessels::NormalRouteVesselAssignment;

/// Delete stale assignments only for the selected route.
pub const NORMAL_VESSEL_DELETE_ALL_SQL: &str =
    r#"DELETE FROM "NormalRouteVessels" WHERE "routeId" = $1"#;
/// The nonempty source NOT IN list becomes a typed, non-null text-array bind.
pub const NORMAL_VESSEL_DELETE_STALE_SQL: &str =
    r#"DELETE FROM "NormalRouteVessels" WHERE "routeId" = $1 AND "vesselId" <> ALL($2::text[])"#;
/// Read the actual model's complete projection and first matching unique pair.
pub const NORMAL_VESSEL_FIND_SQL: &str = r#"SELECT "id", "routeId", "vesselId", "vesselName", "isNormal", "sampleStartDate", "sampleEndDate", "sampleDays", "daysObserved", "sailingsObserved", "positions", "observedDates", "calculatedAt", "inferenceNotes", "createdAt", "updatedAt" FROM "NormalRouteVessels" AS "NormalRouteVessel" WHERE "NormalRouteVessel"."routeId" = $1 AND "NormalRouteVessel"."vesselId" = $2 LIMIT 1;"#;
/// Create a missing assignment using the installed model's generated primary key.
pub const NORMAL_VESSEL_CREATE_SQL: &str = r#"INSERT INTO "NormalRouteVessels" ("id","routeId","vesselId","vesselName","isNormal","sampleStartDate","sampleEndDate","sampleDays","daysObserved","sailingsObserved","positions","observedDates","calculatedAt","inferenceNotes","createdAt","updatedAt") VALUES (DEFAULT,$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) RETURNING "id","routeId","vesselId","vesselName","isNormal","sampleStartDate","sampleEndDate","sampleDays","daysObserved","sailingsObserved","positions","observedDates","calculatedAt","inferenceNotes","createdAt","updatedAt";"#;

/// Retain actual primary-key identity together with the source model values.
pub struct NormalRouteVesselSqlRow {
    pub id: i32,
    pub assignment: NormalRouteVesselAssignment,
}

/// Preserve the model's INTEGER, JSON (not JSONB), text and timestamp bind domains.
#[derive(Clone, Debug, PartialEq)]
pub enum NormalVesselBind {
    Integer(i32),
    Boolean(bool),
    Text(String),
    TextArray(Vec<String>),
    JsonPositions(Vec<f64>),
    JsonDates(Vec<String>),
    TimestampMillis(i64),
}

/// A complete fixed-field dirty statement shared by the two actual source writes.
#[derive(Debug, PartialEq)]
pub struct NormalVesselUpdate {
    pub sql: String,
    pub binds: Vec<NormalVesselBind>,
}

/// The source update promise is unawaited, but the subsequent explicit save is awaited.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NormalVesselWriteRole {
    DetachedUpdate,
    AwaitedSave,
}

/// Driver/runtime port for the existing source ordering, with owned in-flight writes.
pub trait NormalRouteVesselSqlTransport: Send {
    type Error: Send;
    type UpdateReceipt: Future<Output = Result<(), Self::Error>> + Send;

    /// Execute one scoped delete or create statement using only typed values.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [NormalVesselBind],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// Return the actual unique route/vessel row, or real absence.
    fn find<'a>(
        &'a mut self,
        sql: &'static str,
        route_id: &'a str,
        vessel_id: &'a str,
    ) -> impl Future<Output = Result<Option<NormalRouteVesselSqlRow>, Self::Error>> + Send + 'a;

    /// Sample the installed model save clock.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Start the source write before returning a receipt; dropping the receipt cannot cancel it.
    ///
    /// The runtime must retain the detached update through a definitive outcome or ambiguity
    /// classification, and report its rejection independently instead of silently discarding it.
    /// This port intentionally does not claim physical database/task custody until integrated.
    fn issue_update(
        &mut self,
        role: NormalVesselWriteRole,
        statement: Arc<NormalVesselUpdate>,
    ) -> Self::UpdateReceipt;
}

/// Preserve the first awaited failing phase, not a fabricated successful assignment.
#[derive(Debug, PartialEq)]
pub enum NormalVesselSqlError<E> {
    Delete(E),
    Find(E),
    Save(E),
    Create(E),
    InvalidInteger,
    IncoherentRow,
}

/// The database schema uses four PostgreSQL INTEGER fields.
struct AssignmentIntegers {
    calculated_at: i32,
    sample_days: i32,
    days_observed: i32,
    sailings_observed: i32,
}

impl AssignmentIntegers {
    /// Validate all candidate scalar INTEGER binds without narrowing silently.
    fn from_assignment(assignment: &NormalRouteVesselAssignment) -> Option<Self> {
        Some(Self {
            calculated_at: i32::try_from(assignment.calculated_at).ok()?,
            sample_days: i32::try_from(assignment.sample_days).ok()?,
            days_observed: i32::try_from(assignment.days_observed).ok()?,
            sailings_observed: i32::try_from(assignment.sailings_observed).ok()?,
        })
    }
}

/// Compute only dirty source fields in the source assignment object's insertion order.
fn dirty_fields(
    previous: &NormalRouteVesselAssignment,
    next: &NormalRouteVesselAssignment,
    integers: &AssignmentIntegers,
) -> Vec<(&'static str, NormalVesselBind)> {
    let mut fields = Vec::new();
    // preserve Sequelize's source changed-field insertion order
    macro_rules! changed {
        ($field:ident, $sql:literal, $bind:expr) => {
            if previous.$field != next.$field {
                fields.push(($sql, $bind));
            }
        };
    }
    changed!(
        calculated_at,
        "calculatedAt",
        NormalVesselBind::Integer(integers.calculated_at)
    );
    changed!(
        days_observed,
        "daysObserved",
        NormalVesselBind::Integer(integers.days_observed)
    );
    changed!(
        inference_notes,
        "inferenceNotes",
        NormalVesselBind::Text(next.inference_notes.clone())
    );
    changed!(
        is_normal,
        "isNormal",
        NormalVesselBind::Boolean(next.is_normal)
    );
    changed!(
        observed_dates,
        "observedDates",
        NormalVesselBind::JsonDates(next.observed_dates.clone())
    );
    changed!(
        positions,
        "positions",
        NormalVesselBind::JsonPositions(next.positions.clone())
    );
    changed!(
        route_id,
        "routeId",
        NormalVesselBind::Text(next.route_id.clone())
    );
    changed!(
        sailings_observed,
        "sailingsObserved",
        NormalVesselBind::Integer(integers.sailings_observed)
    );
    changed!(
        sample_days,
        "sampleDays",
        NormalVesselBind::Integer(integers.sample_days)
    );
    changed!(
        sample_end_date,
        "sampleEndDate",
        NormalVesselBind::Text(next.sample_end_date.clone())
    );
    changed!(
        sample_start_date,
        "sampleStartDate",
        NormalVesselBind::Text(next.sample_start_date.clone())
    );
    changed!(
        vessel_id,
        "vesselId",
        NormalVesselBind::Text(next.vessel_id.clone())
    );
    changed!(
        vessel_name,
        "vesselName",
        NormalVesselBind::Text(next.vessel_name.clone())
    );
    fields
}

/// Generate a prepared statement only from fixed model field identifiers.
fn update_statement(
    mut fields: Vec<(&'static str, NormalVesselBind)>,
    timestamp: i64,
    id: i32,
) -> NormalVesselUpdate {
    fields.push(("updatedAt", NormalVesselBind::TimestampMillis(timestamp)));
    let mut sql = String::from(r#"UPDATE "NormalRouteVessels" SET "#);
    let mut binds = Vec::with_capacity(fields.len() + 1);
    // encode trusted field names and consecutive positional bind slots only
    for (index, (name, bind)) in fields.into_iter().enumerate() {
        if index != 0 {
            sql.push(',');
        }
        use std::fmt::Write;
        write!(sql, "\"{name}\"=${}", index + 1).expect("string write");
        binds.push(bind);
    }
    use std::fmt::Write;
    write!(sql, " WHERE \"id\" = ${}", binds.len() + 1).expect("string write");
    binds.push(NormalVesselBind::Integer(id));
    NormalVesselUpdate { sql, binds }
}

/// Bind full create values in the installed model order with one shared timestamp.
fn create_binds(
    assignment: &NormalRouteVesselAssignment,
    integers: &AssignmentIntegers,
    timestamp: i64,
) -> Vec<NormalVesselBind> {
    vec![
        NormalVesselBind::Text(assignment.route_id.clone()),
        NormalVesselBind::Text(assignment.vessel_id.clone()),
        NormalVesselBind::Text(assignment.vessel_name.clone()),
        NormalVesselBind::Boolean(assignment.is_normal),
        NormalVesselBind::Text(assignment.sample_start_date.clone()),
        NormalVesselBind::Text(assignment.sample_end_date.clone()),
        NormalVesselBind::Integer(integers.sample_days),
        NormalVesselBind::Integer(integers.days_observed),
        NormalVesselBind::Integer(integers.sailings_observed),
        NormalVesselBind::JsonPositions(assignment.positions.clone()),
        NormalVesselBind::JsonDates(assignment.observed_dates.clone()),
        NormalVesselBind::Integer(integers.calculated_at),
        NormalVesselBind::Text(assignment.inference_notes.clone()),
        NormalVesselBind::TimestampMillis(timestamp),
        NormalVesselBind::TimestampMillis(timestamp),
    ]
}

/// Persist one route in the actual source's delete-then-serial-find/write order.
pub async fn persist_normal_route_assignments<T: NormalRouteVesselSqlTransport>(
    transport: &mut T,
    route_id: &str,
    assignments: &[NormalRouteVesselAssignment],
) -> Result<(), NormalVesselSqlError<T::Error>> {
    let mut delete_binds = vec![NormalVesselBind::Text(route_id.to_owned())];
    // source compatibility: an empty assignment list removes all rows for this route
    let delete_sql = if assignments.is_empty() {
        NORMAL_VESSEL_DELETE_ALL_SQL
    } else {
        delete_binds.push(NormalVesselBind::TextArray(
            assignments
                .iter()
                .map(|assignment| assignment.vessel_id.clone())
                .collect(),
        ));
        NORMAL_VESSEL_DELETE_STALE_SQL
    };
    transport
        .execute(delete_sql, &delete_binds)
        .await
        .map_err(NormalVesselSqlError::Delete)?;
    // each awaited save or create precedes the next assignment's primary-key lookup
    for assignment in assignments {
        let existing = transport
            .find(
                NORMAL_VESSEL_FIND_SQL,
                &assignment.route_id,
                &assignment.vessel_id,
            )
            .await
            .map_err(NormalVesselSqlError::Find)?;
        let integers = AssignmentIntegers::from_assignment(assignment)
            .ok_or(NormalVesselSqlError::InvalidInteger)?;
        if let Some(existing) = existing {
            // real scoped rows cannot return a foreign primary-key identity
            if existing.assignment.route_id != assignment.route_id
                || existing.assignment.vessel_id != assignment.vessel_id
            {
                return Err(NormalVesselSqlError::IncoherentRow);
            }
            let fields = dirty_fields(&existing.assignment, assignment, &integers);
            // Sequelize update(assignment) enters save before the explicit save call.
            // Both calls sample their clock, and the second mutates updatedAt before either
            // serializes values. The installed unawaited-update oracle proves both SQL
            // writes have the second timestamp and the first can outlive the second.
            let _first_clock = transport.model_timestamp_millis();
            let effective_clock = transport.model_timestamp_millis();
            // both source saves skip SQL on an unchanged instance
            if fields.is_empty() {
                continue;
            }
            let statement = Arc::new(update_statement(fields, effective_clock, existing.id));
            drop(transport.issue_update(
                NormalVesselWriteRole::DetachedUpdate,
                Arc::clone(&statement),
            ));
            transport
                .issue_update(NormalVesselWriteRole::AwaitedSave, statement)
                .await
                .map_err(NormalVesselSqlError::Save)?;
        } else {
            let timestamp = transport.model_timestamp_millis();
            transport
                .execute(
                    NORMAL_VESSEL_CREATE_SQL,
                    &create_binds(assignment, &integers, timestamp),
                )
                .await
                .map_err(NormalVesselSqlError::Create)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "normal_route_vessel_sql_tests.rs"]
mod tests;
