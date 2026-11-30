//! Project the accepted OSPI school cleanup and events onto demand-event persistence.

use demand_event_persist::{Event as DemandEvent, EventType, Title};
use ospi_school_breaks::Source;
use ospi_school_job::{Cleanup, Event as SchoolEvent};

const SCHOOL_BREAK_EVENT_TYPE: &str = "school-break";
const MAX_EXACT_F64_INTEGER: i64 = 9_007_199_254_740_991;

/// Delete only the stale school-break rows selected by the legacy destroy call.
pub const DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL: &str = concat!(
    "DELETE FROM \"DemandEvents\" WHERE \"eventType\" = $1 ",
    "AND \"source\" IN ($2, $3) AND \"startsAt\" >= $4 ",
    "AND \"startsAt\" < $5"
);

/// Name the PostgreSQL type expected at one prepared-statement position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupPostgresType {
    Text,
    Integer,
}

/// Distinguish the two fixed text predicates without allowing dynamic identifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupTextField {
    EventType,
    Source,
}

/// Distinguish the inclusive and exclusive bounds on the `startsAt` column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupIntegerBoundary {
    StartsAtInclusive,
    EndsBeforeExclusive,
}

/// Preserve every input losslessly until a reviewed PostgreSQL driver accepts it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupBind {
    Text {
        field: DemandEventSchoolCleanupTextField,
        value: &'static str,
    },
    InputInteger {
        boundary: DemandEventSchoolCleanupIntegerBoundary,
        value: i64,
    },
}

impl DemandEventSchoolCleanupBind {
    /// Return the intended physical type without narrowing an input integer.
    pub const fn postgres_type(self) -> DemandEventSchoolCleanupPostgresType {
        // keep source integers separate from any unreviewed driver conversion
        match self {
            Self::Text { .. } => DemandEventSchoolCleanupPostgresType::Text,
            Self::InputInteger { .. } => DemandEventSchoolCleanupPostgresType::Integer,
        }
    }
}

/// Preserve the unbounded affected-row contract of `DemandEvent.destroy`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupRows {
    DeleteAny,
}

/// Make the absence of a transaction or implicit retry part of the plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupScope {
    IndependentSerialStatement,
}

/// Couple the exact cleanup statement with its ordered typed inputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventSchoolCleanupSql {
    pub statement: &'static str,
    pub binds: [DemandEventSchoolCleanupBind; 5],
    pub rows: DemandEventSchoolCleanupRows,
    pub scope: DemandEventSchoolCleanupScope,
    pub year: i32,
}

/// Reject cleanup values outside the exact accepted school-year delete scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolCleanupPlanError {
    UnexpectedEventType,
    UnexpectedSources,
    EmptyOrReversedRange,
}

/// Project one held school-year cleanup into one independent DELETE statement.
pub fn plan_school_break_cleanup(
    cleanup: Cleanup,
) -> Result<DemandEventSchoolCleanupSql, DemandEventSchoolCleanupPlanError> {
    // accept only the legacy school-break discriminator
    if cleanup.event_type != SCHOOL_BREAK_EVENT_TYPE {
        return Err(DemandEventSchoolCleanupPlanError::UnexpectedEventType);
    }
    let sources = [Source::Generated.as_str(), Source::Ospi.as_str()];
    // accept only the legacy source allowlist in its stable bind order
    if cleanup.sources != sources {
        return Err(DemandEventSchoolCleanupPlanError::UnexpectedSources);
    }
    // reject a range that cannot represent one held august-to-august window
    if cleanup.starts_at >= cleanup.ends_before {
        return Err(DemandEventSchoolCleanupPlanError::EmptyOrReversedRange);
    }
    Ok(DemandEventSchoolCleanupSql {
        statement: DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL,
        binds: [
            DemandEventSchoolCleanupBind::Text {
                field: DemandEventSchoolCleanupTextField::EventType,
                value: cleanup.event_type,
            },
            DemandEventSchoolCleanupBind::Text {
                field: DemandEventSchoolCleanupTextField::Source,
                value: cleanup.sources[0],
            },
            DemandEventSchoolCleanupBind::Text {
                field: DemandEventSchoolCleanupTextField::Source,
                value: cleanup.sources[1],
            },
            DemandEventSchoolCleanupBind::InputInteger {
                boundary: DemandEventSchoolCleanupIntegerBoundary::StartsAtInclusive,
                value: cleanup.starts_at,
            },
            DemandEventSchoolCleanupBind::InputInteger {
                boundary: DemandEventSchoolCleanupIntegerBoundary::EndsBeforeExclusive,
                value: cleanup.ends_before,
            },
        ],
        rows: DemandEventSchoolCleanupRows::DeleteAny,
        scope: DemandEventSchoolCleanupScope::IndependentSerialStatement,
        year: cleanup.year,
    })
}

/// Name the school-event seconds field that could not be represented exactly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolEventIntegerField {
    StartsAt,
    EndsAt,
}

/// Reject a school event that cannot preserve the shared writer's input semantics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSchoolEventError {
    UnexpectedEventType,
    IntegerNotExactlyRepresentable(DemandEventSchoolEventIntegerField),
}

/// Convert accepted integer seconds into the shared JavaScript-number model exactly.
fn exact_seconds(
    value: i64,
    field: DemandEventSchoolEventIntegerField,
) -> Result<f64, DemandEventSchoolEventError> {
    // f64 represents every integer within JavaScript's safe-integer interval
    if !(-MAX_EXACT_F64_INTEGER..=MAX_EXACT_F64_INTEGER).contains(&value) {
        return Err(DemandEventSchoolEventError::IntegerNotExactlyRepresentable(
            field,
        ));
    }
    Ok(value as f64)
}

/// Borrow one accepted OSPI event as the canonical shared writer input.
pub fn school_break_demand_event(
    event: &SchoolEvent,
) -> Result<DemandEvent<'_>, DemandEventSchoolEventError> {
    // reject an event that would change the accepted model discriminator
    if event.event_type != SCHOOL_BREAK_EVENT_TYPE {
        return Err(DemandEventSchoolEventError::UnexpectedEventType);
    }
    Ok(DemandEvent {
        ends_at: exact_seconds(event.ends_at, DemandEventSchoolEventIntegerField::EndsAt)?,
        event_type: EventType::SchoolBreak,
        location: event.location,
        pressure: event.pressure,
        source: event.source.as_str(),
        source_id: event.source_id.as_str(),
        starts_at: exact_seconds(
            event.starts_at,
            DemandEventSchoolEventIntegerField::StartsAt,
        )?,
        title: Title::Text(event.title.as_str()),
    })
}
