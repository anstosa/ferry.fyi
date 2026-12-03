//! Encode held demand-event SQL plans as PostgreSQL text-format parameters.

use std::fmt::{self, Write};

use super::demand_event_school_cleanup_sql::{
    DemandEventSchoolCleanupBind, DemandEventSchoolCleanupSql,
};
use super::demand_event_write_sql::{DemandEventWriteBind, DemandEventWriteSql};
use ospi_school_breaks::Date;

const DAY_MILLISECONDS: i64 = 86_400_000;
const HOUR_MILLISECONDS: i64 = 3_600_000;
const MINUTE_MILLISECONDS: i64 = 60_000;
const SECOND_MILLISECONDS: i64 = 1_000;
const INLINE_TEXT_CAPACITY: usize = 64;

/// Identify one PostgreSQL parameter type by its stable built-in OID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgParameterKind {
    Int4,
    Int8,
    Float8,
    Text,
    TimestampTz,
}

impl DemandEventPgParameterKind {
    /// Return the PostgreSQL built-in type OID supplied at Parse.
    pub const fn oid(self) -> u32 {
        // keep the protocol identity beside the semantic parameter kind
        match self {
            Self::Int4 => 23,
            Self::Int8 => 20,
            Self::Float8 => 701,
            Self::Text => 25,
            Self::TimestampTz => 1_184,
        }
    }
}

/// Name the PostgreSQL Bind representation without framing a wire message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgParameterFormat {
    Text,
}

impl DemandEventPgParameterFormat {
    /// Return PostgreSQL's protocol format code for this representation.
    pub const fn code(self) -> i16 {
        // text parameters use protocol format code zero
        match self {
            Self::Text => 0,
        }
    }
}

/// Report a parameter projection failure before any database operation exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgParamError {
    Number(js_number_text::Error),
    TimestampOutOfDateClip,
    TimestampDate(ospi_school_window::Error),
    Capacity,
    Allocation,
}

/// Carry one prepared parameter as its exact text representation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemandEventPgParameter<'a> {
    kind: DemandEventPgParameterKind,
    text: DemandEventPgText<'a>,
}

impl DemandEventPgParameter<'_> {
    /// Return the semantic PostgreSQL type selected for this value.
    pub const fn kind(&self) -> DemandEventPgParameterKind {
        self.kind
    }

    /// Return the PostgreSQL built-in type OID supplied at Parse.
    pub const fn oid(&self) -> u32 {
        self.kind.oid()
    }

    /// Return the text representation used at Bind.
    pub const fn format(&self) -> DemandEventPgParameterFormat {
        DemandEventPgParameterFormat::Text
    }

    /// Return PostgreSQL's text-format protocol code.
    pub const fn format_code(&self) -> i16 {
        self.format().code()
    }

    /// Borrow the complete UTF-8 parameter value without a trailing terminator.
    pub fn text(&self) -> &str {
        self.text.as_str()
    }

    /// Borrow the exact bytes corresponding to the text parameter value.
    pub fn bytes(&self) -> &[u8] {
        self.text().as_bytes()
    }
}

/// Couple borrowed SQL with ordered parameters for a later prepared driver.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemandEventPgParams<'a> {
    pub statement: &'a str,
    pub parameters: Vec<DemandEventPgParameter<'a>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum DemandEventPgText<'a> {
    Borrowed(&'a str),
    JavaScriptNumber(js_number_text::AsciiNumber),
    Inline(InlineText),
}

impl DemandEventPgText<'_> {
    /// Borrow the complete stored value through its common text contract.
    fn as_str(&self) -> &str {
        // each variant owns or borrows checked UTF-8 text
        match self {
            Self::Borrowed(text) => text,
            Self::JavaScriptNumber(number) => number.as_str(),
            Self::Inline(text) => text.as_str(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct InlineText {
    bytes: [u8; INLINE_TEXT_CAPACITY],
    len: usize,
}

impl InlineText {
    /// Start one bounded stack-backed integer or timestamp value.
    const fn empty() -> Self {
        Self {
            bytes: [0; INLINE_TEXT_CAPACITY],
            len: 0,
        }
    }

    /// Borrow the checked ASCII prefix written into the carrier.
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len])
            .expect("inline PostgreSQL parameter stores only checked ascii")
    }
}

impl Write for InlineText {
    /// Append checked ASCII while preserving the fixed storage bound.
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // reject non-ascii or oversized formatter output without truncation
        if !text.is_ascii() || text.len() > self.bytes.len() - self.len {
            return Err(fmt::Error);
        }
        let next = self.len + text.len();
        self.bytes[self.len..next].copy_from_slice(text.as_bytes());
        self.len = next;
        Ok(())
    }
}

/// Encode one held SELECT, INSERT, or UPDATE plan without performing I/O.
pub fn encode_demand_event_write<'plan, 'value: 'plan>(
    plan: &'plan DemandEventWriteSql<'value>,
) -> Result<DemandEventPgParams<'plan>, DemandEventPgParamError> {
    let mut parameters = parameter_storage(plan.binds.len())?;
    // preserve the planner's exact positional bind order
    for bind in &plan.binds {
        parameters.push(encode_write_bind(*bind)?);
    }
    Ok(DemandEventPgParams {
        statement: plan.statement.as_ref(),
        parameters,
    })
}

/// Encode one held school cleanup plan without performing I/O.
pub fn encode_school_cleanup(
    plan: &DemandEventSchoolCleanupSql,
) -> Result<DemandEventPgParams<'_>, DemandEventPgParamError> {
    let mut parameters = parameter_storage(plan.binds.len())?;
    // preserve the cleanup planner's exact positional bind order
    for bind in plan.binds {
        parameters.push(encode_cleanup_bind(bind)?);
    }
    Ok(DemandEventPgParams {
        statement: plan.statement,
        parameters,
    })
}

/// Allocate only the ordered parameter pointer array retained by the carrier.
fn parameter_storage<'a>(
    capacity: usize,
) -> Result<Vec<DemandEventPgParameter<'a>>, DemandEventPgParamError> {
    let mut parameters = Vec::new();
    parameters
        .try_reserve_exact(capacity)
        .map_err(|_| DemandEventPgParamError::Allocation)?;
    Ok(parameters)
}

/// Preserve one shared writer bind under its accepted PostgreSQL type.
fn encode_write_bind(
    bind: DemandEventWriteBind<'_>,
) -> Result<DemandEventPgParameter<'_>, DemandEventPgParamError> {
    // preserve source numbers instead of locally coercing PostgreSQL INTEGER inputs
    match bind {
        DemandEventWriteBind::InputInteger { value, .. } => {
            javascript_number(DemandEventPgParameterKind::Int4, value)
        }
        DemandEventWriteBind::Text { value, .. } => Ok(borrowed_text(value)),
        DemandEventWriteBind::Pressure(value) => {
            javascript_number(DemandEventPgParameterKind::Float8, value)
        }
        DemandEventWriteBind::ModelCreatedAtMilliseconds(value)
        | DemandEventWriteBind::ModelUpdatedAtMilliseconds(value) => timestamp(value),
        DemandEventWriteBind::RowId(value) => integer(DemandEventPgParameterKind::Int4, value),
    }
}

/// Preserve one cleanup predicate under PostgreSQL's original literal width.
fn encode_cleanup_bind(
    bind: DemandEventSchoolCleanupBind,
) -> Result<DemandEventPgParameter<'static>, DemandEventPgParamError> {
    // use int4 when a bare integer literal fits and int8 for the remaining i64 range
    match bind {
        DemandEventSchoolCleanupBind::Text { value, .. } => Ok(borrowed_text(value)),
        DemandEventSchoolCleanupBind::InputInteger { value, .. } => {
            // mirror PostgreSQL's signed integer-literal classification
            let kind = if i32::try_from(value).is_ok() {
                DemandEventPgParameterKind::Int4
            } else {
                DemandEventPgParameterKind::Int8
            };
            integer(kind, value)
        }
    }
}

/// Borrow model text without changing its UTF-8 contents.
const fn borrowed_text(value: &str) -> DemandEventPgParameter<'_> {
    DemandEventPgParameter {
        kind: DemandEventPgParameterKind::Text,
        text: DemandEventPgText::Borrowed(value),
    }
}

/// Encode one retained JavaScript number with the pinned ECMAScript spelling.
fn javascript_number(
    kind: DemandEventPgParameterKind,
    value: f64,
) -> Result<DemandEventPgParameter<'static>, DemandEventPgParamError> {
    let number =
        js_number_text::number_to_string(value).map_err(DemandEventPgParamError::Number)?;
    Ok(DemandEventPgParameter {
        kind,
        text: DemandEventPgText::JavaScriptNumber(number),
    })
}

/// Encode one exact signed integer without a cast or allocation.
fn integer(
    kind: DemandEventPgParameterKind,
    value: impl fmt::Display,
) -> Result<DemandEventPgParameter<'static>, DemandEventPgParamError> {
    let mut text = InlineText::empty();
    write!(text, "{value}").map_err(|_| DemandEventPgParamError::Capacity)?;
    Ok(DemandEventPgParameter {
        kind,
        text: DemandEventPgText::Inline(text),
    })
}

/// Encode a JavaScript Date millisecond value in Sequelize's UTC SQL spelling.
fn timestamp(
    milliseconds: i64,
) -> Result<DemandEventPgParameter<'static>, DemandEventPgParamError> {
    // reject values outside JavaScript Date's inclusive TimeClip envelope
    if milliseconds.unsigned_abs() > ospi_school_window::DATE_CLIP_MS {
        return Err(DemandEventPgParamError::TimestampOutOfDateClip);
    }
    let epoch = Date {
        year: 1970,
        month: 1,
        day: 1,
    }
    .civil_ordinal()
    .ok_or(DemandEventPgParamError::TimestampDate(
        ospi_school_window::Error::DateLimit,
    ))?;
    let days = milliseconds.div_euclid(DAY_MILLISECONDS);
    let ordinal = epoch
        .checked_add(days)
        .ok_or(DemandEventPgParamError::TimestampDate(
            ospi_school_window::Error::DateLimit,
        ))?;
    let date = ospi_school_window::date_from_ordinal(ordinal)
        .map_err(DemandEventPgParamError::TimestampDate)?;
    let mut within_day = milliseconds.rem_euclid(DAY_MILLISECONDS);
    let hour = within_day / HOUR_MILLISECONDS;
    within_day %= HOUR_MILLISECONDS;
    let minute = within_day / MINUTE_MILLISECONDS;
    within_day %= MINUTE_MILLISECONDS;
    let second = within_day / SECOND_MILLISECONDS;
    let millisecond = within_day % SECOND_MILLISECONDS;
    let mut text = InlineText::empty();
    // moment emits the sign separately and pads the magnitude to at least four digits
    if date.year < 0 {
        write!(text, "-{:04}", date.year.unsigned_abs())
            .map_err(|_| DemandEventPgParamError::Capacity)?;
    } else {
        write!(text, "{:04}", date.year).map_err(|_| DemandEventPgParamError::Capacity)?;
    }
    write!(
        text,
        "-{:02}-{:02} {hour:02}:{minute:02}:{second:02}.{millisecond:03} +00:00",
        date.month, date.day
    )
    .map_err(|_| DemandEventPgParamError::Capacity)?;
    Ok(DemandEventPgParameter {
        kind: DemandEventPgParameterKind::TimestampTz,
        text: DemandEventPgText::Inline(text),
    })
}
