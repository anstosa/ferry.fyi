//! Project the accepted serial demand-event writer onto typed PostgreSQL statements.

use std::borrow::Cow;

use demand_event_persist::{Action, Event, Field, Phase, Title};

/// Select the complete current model row used by the legacy `findOne` boundary.
pub const SELECT_DEMAND_EVENT_SQL: &str = concat!(
    "SELECT \"id\", \"eventType\", \"title\", \"location\", ",
    "\"startsAt\", \"endsAt\", \"pressure\", \"source\", ",
    "\"sourceId\", \"createdAt\", \"updatedAt\" FROM \"DemandEvents\" ",
    "WHERE \"source\" = $1 AND \"sourceId\" = $2 LIMIT 1"
);

/// Insert the legacy input order while leaving identity generation to PostgreSQL.
pub const INSERT_DEMAND_EVENT_SQL: &str = concat!(
    "INSERT INTO \"DemandEvents\" (\"id\", \"endsAt\", \"eventType\", ",
    "\"location\", \"pressure\", \"source\", \"sourceId\", \"startsAt\", ",
    "\"title\", \"createdAt\", \"updatedAt\") VALUES ",
    "(DEFAULT, $1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING ",
    "\"id\", \"endsAt\", \"eventType\", \"location\", \"pressure\", ",
    "\"source\", \"sourceId\", \"startsAt\", \"title\", \"createdAt\", ",
    "\"updatedAt\""
);

/// Name the PostgreSQL type expected at one prepared-statement position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventWritePostgresType {
    Integer,
    DoublePrecision,
    Text,
    TimestampWithTimeZone,
}

/// Distinguish the two JavaScript numbers targeting PostgreSQL INTEGER columns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventInputIntegerField {
    EndsAt,
    StartsAt,
}

/// Distinguish model text fields without allowing dynamic SQL identifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventTextField {
    EventType,
    Location,
    Source,
    SourceId,
    Title,
}

/// Preserve source values and semantic ownership in exact positional order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DemandEventWriteBind<'a> {
    /// Keep the JavaScript number intact for a later reviewed INTEGER encoder.
    InputInteger {
        field: DemandEventInputIntegerField,
        value: f64,
    },
    Text {
        field: DemandEventTextField,
        value: &'a str,
    },
    Pressure(f64),
    ModelCreatedAtMilliseconds(i64),
    ModelUpdatedAtMilliseconds(i64),
    RowId(i32),
}

impl DemandEventWriteBind<'_> {
    /// Return the physical PostgreSQL type without coercing the retained source value.
    pub const fn postgres_type(self) -> DemandEventWritePostgresType {
        // keep input INTEGER numbers separate from the pressure's double precision path
        match self {
            Self::InputInteger { .. } | Self::RowId(_) => DemandEventWritePostgresType::Integer,
            Self::Pressure(_) => DemandEventWritePostgresType::DoublePrecision,
            Self::Text { .. } => DemandEventWritePostgresType::Text,
            Self::ModelCreatedAtMilliseconds(_) | Self::ModelUpdatedAtMilliseconds(_) => {
                DemandEventWritePostgresType::TimestampWithTimeZone
            }
        }
    }
}

/// Preserve the distinct result contracts of find, create, and update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventWriteRows {
    SelectAtMostOne,
    InsertExactlyOne,
    UpdateAtMostOne,
}

impl DemandEventWriteRows {
    /// Validate only the cardinality guaranteed by the matching legacy operation.
    pub const fn accepts(self, actual: u64) -> bool {
        // updates accept an acknowledged zero-row write in the current writer
        match self {
            Self::SelectAtMostOne => actual <= 1,
            Self::InsertExactlyOne => actual == 1,
            Self::UpdateAtMostOne => actual <= 1,
        }
    }
}

/// Make the absence of a transaction or implicit retry part of the plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventWriteScope {
    IndependentSerialStatement,
}

/// Couple one SQL statement with ordered typed binds and its reply contract.
#[derive(Debug, PartialEq)]
pub struct DemandEventWriteSql<'a> {
    pub statement: Cow<'static, str>,
    pub binds: Vec<DemandEventWriteBind<'a>>,
    pub phase: Phase,
    pub rows: DemandEventWriteRows,
    pub scope: DemandEventWriteScope,
}

/// Reject plans that would hide a clock, title, action, or allocation mismatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventWritePlanError {
    ClockRequired,
    UnexpectedClock,
    InvalidTitle,
    EmptyUpdate,
    Allocation,
}

/// Convert one writer-owned action into at most one independent prepared statement.
pub fn plan_demand_event_action<'a>(
    action: Action<'a>,
    model_clock_ms: Option<i64>,
) -> Result<Option<DemandEventWriteSql<'a>>, DemandEventWritePlanError> {
    // terminal states intentionally produce no database operation
    match action {
        Action::Select { source, source_id } => {
            reject_clock(model_clock_ms)?;
            Ok(Some(select_plan(source, source_id)?))
        }
        Action::Insert(event) => {
            let clock = require_clock(model_clock_ms)?;
            Ok(Some(insert_plan(event, clock)?))
        }
        Action::Update { id, changed, event } => {
            let clock = require_clock(model_clock_ms)?;
            Ok(Some(update_plan(id, changed, event, clock)?))
        }
        Action::Done | Action::Stopped => {
            reject_clock(model_clock_ms)?;
            Ok(None)
        }
    }
}

/// Reject an ambient clock at actions that never sample `Date` in the legacy writer.
fn reject_clock(model_clock_ms: Option<i64>) -> Result<(), DemandEventWritePlanError> {
    // an unused value would obscure the exact clock sampling boundary
    if model_clock_ms.is_some() {
        return Err(DemandEventWritePlanError::UnexpectedClock);
    }
    Ok(())
}

/// Require one explicit model clock for an insert or update.
fn require_clock(model_clock_ms: Option<i64>) -> Result<i64, DemandEventWritePlanError> {
    model_clock_ms.ok_or(DemandEventWritePlanError::ClockRequired)
}

/// Build the source/sourceId lookup used before every write decision.
fn select_plan<'a>(
    source: &'a str,
    source_id: &'a str,
) -> Result<DemandEventWriteSql<'a>, DemandEventWritePlanError> {
    let mut binds = Vec::new();
    binds
        .try_reserve_exact(2)
        .map_err(|_| DemandEventWritePlanError::Allocation)?;
    binds.push(text_bind(DemandEventTextField::Source, source));
    binds.push(text_bind(DemandEventTextField::SourceId, source_id));
    Ok(DemandEventWriteSql {
        statement: Cow::Borrowed(SELECT_DEMAND_EVENT_SQL),
        binds,
        phase: Phase::Select,
        rows: DemandEventWriteRows::SelectAtMostOne,
        scope: DemandEventWriteScope::IndependentSerialStatement,
    })
}

/// Build the fixed create field order and reuse one clock for both model timestamps.
fn insert_plan<'a>(
    event: &'a Event<'a>,
    model_clock_ms: i64,
) -> Result<DemandEventWriteSql<'a>, DemandEventWritePlanError> {
    let title = title_text(event.title)?;
    let mut binds = Vec::new();
    binds
        .try_reserve_exact(10)
        .map_err(|_| DemandEventWritePlanError::Allocation)?;
    binds.push(input_integer(
        DemandEventInputIntegerField::EndsAt,
        event.ends_at,
    ));
    binds.push(text_bind(
        DemandEventTextField::EventType,
        event.event_type.as_str(),
    ));
    binds.push(text_bind(DemandEventTextField::Location, event.location));
    binds.push(DemandEventWriteBind::Pressure(event.pressure));
    binds.push(text_bind(DemandEventTextField::Source, event.source));
    binds.push(text_bind(DemandEventTextField::SourceId, event.source_id));
    binds.push(input_integer(
        DemandEventInputIntegerField::StartsAt,
        event.starts_at,
    ));
    binds.push(text_bind(DemandEventTextField::Title, title));
    binds.push(DemandEventWriteBind::ModelCreatedAtMilliseconds(
        model_clock_ms,
    ));
    binds.push(DemandEventWriteBind::ModelUpdatedAtMilliseconds(
        model_clock_ms,
    ));
    Ok(DemandEventWriteSql {
        statement: Cow::Borrowed(INSERT_DEMAND_EVENT_SQL),
        binds,
        phase: Phase::Insert,
        rows: DemandEventWriteRows::InsertExactlyOne,
        scope: DemandEventWriteScope::IndependentSerialStatement,
    })
}

/// Build an allowlisted changed-field update followed by clock and primary key.
fn update_plan<'a>(
    id: i32,
    changed: demand_event_persist::Changed,
    event: &'a Event<'a>,
    model_clock_ms: i64,
) -> Result<DemandEventWriteSql<'a>, DemandEventWritePlanError> {
    let title = title_text(event.title)?;
    let changed_count = Field::ALL
        .iter()
        .filter(|field| changed.contains(**field))
        .count();
    // Writer never emits an empty update and the planner keeps that invariant explicit
    if changed_count == 0 {
        return Err(DemandEventWritePlanError::EmptyUpdate);
    }
    let bind_count = changed_count
        .checked_add(2)
        .ok_or(DemandEventWritePlanError::Allocation)?;
    let mut binds = Vec::new();
    binds
        .try_reserve_exact(bind_count)
        .map_err(|_| DemandEventWritePlanError::Allocation)?;
    let mut statement = String::new();
    statement
        .try_reserve_exact(256)
        .map_err(|_| DemandEventWritePlanError::Allocation)?;
    statement.push_str("UPDATE \"DemandEvents\" SET ");
    let mut first = true;
    // static field order matches the source event object and Sequelize update order
    for field in Field::ALL {
        // leave unchanged fields out of both SQL and bind vectors
        if !changed.contains(field) {
            continue;
        }
        // separate each allowlisted assignment after the first
        if !first {
            statement.push_str(", ");
        }
        first = false;
        statement.push('"');
        statement.push_str(field_name(field));
        statement.push_str("\" = $");
        append_position(&mut statement, binds.len() + 1);
        binds.push(field_bind(field, event, title));
    }
    statement.push_str(", \"updatedAt\" = $");
    append_position(&mut statement, binds.len() + 1);
    binds.push(DemandEventWriteBind::ModelUpdatedAtMilliseconds(
        model_clock_ms,
    ));
    statement.push_str(" WHERE \"id\" = $");
    append_position(&mut statement, binds.len() + 1);
    binds.push(DemandEventWriteBind::RowId(id));
    Ok(DemandEventWriteSql {
        statement: Cow::Owned(statement),
        binds,
        phase: Phase::Update,
        rows: DemandEventWriteRows::UpdateAtMostOne,
        scope: DemandEventWriteScope::IndependentSerialStatement,
    })
}

/// Render one fixed-range positional index without accepting dynamic SQL text.
fn append_position(output: &mut String, value: usize) {
    // eight fields plus clock and id bound every possible positional index
    match value {
        1..=9 => output.push(char::from(b'0' + value as u8)),
        10 => output.push_str("10"),
        _ => unreachable!("demand-event model has at most ten write binds"),
    }
}

/// Name only the eight allowlisted current model fields.
const fn field_name(field: Field) -> &'static str {
    // never derive an identifier from provider or database text
    match field {
        Field::EndsAt => "endsAt",
        Field::EventType => "eventType",
        Field::Location => "location",
        Field::Pressure => "pressure",
        Field::Source => "source",
        Field::SourceId => "sourceId",
        Field::StartsAt => "startsAt",
        Field::Title => "title",
    }
}

/// Preserve one changed field as its exact semantic bind.
fn field_bind<'a>(field: Field, event: &'a Event<'a>, title: &'a str) -> DemandEventWriteBind<'a> {
    // bind every allowlisted model field selected by the accepted Writer
    match field {
        Field::EndsAt => input_integer(DemandEventInputIntegerField::EndsAt, event.ends_at),
        Field::EventType => text_bind(DemandEventTextField::EventType, event.event_type.as_str()),
        Field::Location => text_bind(DemandEventTextField::Location, event.location),
        Field::Pressure => DemandEventWriteBind::Pressure(event.pressure),
        Field::Source => text_bind(DemandEventTextField::Source, event.source),
        Field::SourceId => text_bind(DemandEventTextField::SourceId, event.source_id),
        Field::StartsAt => input_integer(DemandEventInputIntegerField::StartsAt, event.starts_at),
        Field::Title => text_bind(DemandEventTextField::Title, title),
    }
}

/// Retain one JavaScript number aimed at an INTEGER column without rounding it.
const fn input_integer(
    field: DemandEventInputIntegerField,
    value: f64,
) -> DemandEventWriteBind<'static> {
    DemandEventWriteBind::InputInteger { field, value }
}

/// Retain one text value beside its fixed model field.
const fn text_bind(field: DemandEventTextField, value: &str) -> DemandEventWriteBind<'_> {
    DemandEventWriteBind::Text { field, value }
}

/// Project only scalar titles accepted by the existing Writer validation gate.
fn title_text(title: Title<'_>) -> Result<&str, DemandEventWritePlanError> {
    title
        .postgres_text()
        .ok_or(DemandEventWritePlanError::InvalidTitle)
}
