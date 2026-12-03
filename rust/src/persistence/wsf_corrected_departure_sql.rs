//! Typed PostgreSQL update for one physical WSF Crossing correction.

use std::future::Future;

/// Match the installed Sequelize instance-update column and bind order exactly.
pub const WSF_CORRECTED_DEPARTURE_UPDATE_SQL: &str =
    r#"UPDATE "Crossings" SET "departureDelta"=$1,"updatedAt"=$2 WHERE "id" = $3"#;

/// Name every PostgreSQL `INTEGER` value accepted from retained source data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCorrectedDepartureIntegerField {
    CurrentDepartureDelta,
    DepartureDelta,
    PhysicalRowId,
}

/// Reject an integer that cannot represent the installed Crossing column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCorrectedDepartureIntegerError {
    pub field: WsfCorrectedDepartureIntegerField,
    pub value: i64,
}

/// Retain the exact positive auto-increment primary key of one physical row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCorrectedDepartureRowId(i32);

impl WsfCorrectedDepartureRowId {
    /// Validate a physical Crossing primary key without accepting route identity instead.
    pub fn try_new(value: i64) -> Result<Self, WsfCorrectedDepartureIntegerError> {
        // installed auto-increment Crossing IDs are positive PostgreSQL integers
        if !(1..=i64::from(i32::MAX)).contains(&value) {
            return Err(WsfCorrectedDepartureIntegerError {
                field: WsfCorrectedDepartureIntegerField::PhysicalRowId,
                value,
            });
        }
        Ok(Self(value as i32))
    }

    /// Expose the validated positional bind value without route-key substitution.
    pub const fn get(self) -> i32 {
        self.0
    }
}

/// Retain only physical identity and the nullable value read from the same row revision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCorrectedDepartureRow {
    pub id: WsfCorrectedDepartureRowId,
    pub departure_delta: Option<i32>,
}

impl WsfCorrectedDepartureRow {
    /// Validate raw database projection values before they enter correction ownership.
    pub fn try_new(
        id: i64,
        departure_delta: Option<i64>,
    ) -> Result<Self, WsfCorrectedDepartureIntegerError> {
        Ok(Self {
            id: WsfCorrectedDepartureRowId::try_new(id)?,
            departure_delta: departure_delta
                .map(|value| {
                    exact_integer(
                        WsfCorrectedDepartureIntegerField::CurrentDepartureDelta,
                        value,
                    )
                })
                .transpose()?,
        })
    }
}

/// Carry one Sequelize-managed timestamp without choosing a driver wire format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCorrectedDepartureTimestamp {
    pub unix_micros: i64,
}

/// Preserve each positional parameter without exposing a row-count contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCorrectedDepartureSqlBind {
    Integer(i32),
    Timestamp(WsfCorrectedDepartureTimestamp),
}

/// Own the exact statement handed to an already-started asynchronous update task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfCorrectedDepartureStatement {
    pub sql: &'static str,
    pub binds: [WsfCorrectedDepartureSqlBind; 3],
}

/// Preserve the source's no-op versus already-started update distinction.
#[must_use = "a started corrected-departure task must be retained or joined"]
pub enum WsfCorrectedDepartureSqlStart<T> {
    Unchanged,
    Started(T),
}

/// Preserve the original driver failure without assigning retry or cardinality meaning.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCorrectedDepartureSqlError<E> {
    Transport(E),
}

/// Start physical-row SQL and return an owned task whose operation survives handle transfer.
pub trait WsfCorrectedDepartureSqlTransport {
    type Error;
    /// Hold one already-started physical update until its driver result is observed.
    type UpdateTask: Future<Output = Result<(), WsfCorrectedDepartureSqlError<Self::Error>>>;

    /// Sample the Sequelize-managed `updatedAt` value only for a changed instance.
    fn timestamp_now(&mut self) -> WsfCorrectedDepartureTimestamp;

    /// Initiate one bound update and transfer its unsettled task to the correction owner.
    fn start_update(&mut self, statement: WsfCorrectedDepartureStatement) -> Self::UpdateTask;
}

/// Start the exact instance-update branch without retrying or inferring affected cardinality.
pub fn start_wsf_corrected_departure_sql<T>(
    transport: &mut T,
    row: WsfCorrectedDepartureRow,
    departure_delta_seconds: i64,
) -> Result<WsfCorrectedDepartureSqlStart<T::UpdateTask>, WsfCorrectedDepartureIntegerError>
where
    T: WsfCorrectedDepartureSqlTransport,
{
    let departure_delta = exact_integer(
        WsfCorrectedDepartureIntegerField::DepartureDelta,
        departure_delta_seconds,
    )?;
    // instance.update performs no query and samples no timestamp when the value is unchanged
    if row.departure_delta == Some(departure_delta) {
        return Ok(WsfCorrectedDepartureSqlStart::Unchanged);
    }
    let statement = WsfCorrectedDepartureStatement {
        sql: WSF_CORRECTED_DEPARTURE_UPDATE_SQL,
        binds: [
            WsfCorrectedDepartureSqlBind::Integer(departure_delta),
            WsfCorrectedDepartureSqlBind::Timestamp(transport.timestamp_now()),
            WsfCorrectedDepartureSqlBind::Integer(row.id.get()),
        ],
    };
    Ok(WsfCorrectedDepartureSqlStart::Started(
        transport.start_update(statement),
    ))
}

/// Validate one nullable or assigned PostgreSQL `INTEGER` without truncation.
fn exact_integer(
    field: WsfCorrectedDepartureIntegerField,
    value: i64,
) -> Result<i32, WsfCorrectedDepartureIntegerError> {
    i32::try_from(value).map_err(|_| WsfCorrectedDepartureIntegerError { field, value })
}

#[cfg(test)]
#[path = "wsf_corrected_departure_sql_tests.rs"]
mod tests;
