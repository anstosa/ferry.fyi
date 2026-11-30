//! Decode held PostgreSQL text results for demand-event persistence.

use demand_event_persist::{Fields, Stored};

use super::demand_event_write_sql::DemandEventWriteRows;

const INT4_OID: u32 = 23;
const FLOAT8_OID: u32 = 701;
const VARCHAR_OID: u32 = 1_043;
const TIMESTAMPTZ_OID: u32 = 1_184;

/// Name the representation of one value in an executed PostgreSQL result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgResultFormat {
    Text,
    Binary,
}

impl DemandEventPgResultFormat {
    /// Return the PostgreSQL result format code represented by this value.
    pub const fn code(self) -> i16 {
        // keep the protocol code beside the representation used by the driver adapter
        match self {
            Self::Text => 0,
            Self::Binary => 1,
        }
    }
}

/// Carry the executed result metadata needed to validate one column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventPgResultColumn<'a> {
    pub name: &'a str,
    pub oid: u32,
    pub format: DemandEventPgResultFormat,
}

/// Borrow one already-separated PostgreSQL data row without decoding its values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventPgResultRow<'a> {
    pub values: &'a [Option<&'a [u8]>],
}

/// Name the command completed by the held result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgResultCommand {
    Select,
    Insert,
    Update,
    Delete,
    Other,
}

/// Borrow a complete driver result after PostgreSQL framing has been removed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventPgTextResult<'a> {
    pub command: DemandEventPgResultCommand,
    pub affected: u64,
    pub columns: &'a [DemandEventPgResultColumn<'a>],
    pub rows: &'a [DemandEventPgResultRow<'a>],
}

/// Preserve the distinct selected-row and acknowledged-write outcomes.
#[derive(Clone, Copy, Debug)]
pub enum DemandEventPgWriteReply<'a> {
    Selected { row: Option<Stored<'a>>, rows: u64 },
    Written { rows: u64 },
}

/// Report a local result-contract failure separately from a driver error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventPgResultError {
    UnexpectedCommand {
        expected: DemandEventPgResultCommand,
        actual: DemandEventPgResultCommand,
    },
    AffectedRowMismatch {
        affected: u64,
        received: u64,
    },
    Cardinality {
        expected: DemandEventWriteRows,
        actual: u64,
    },
    UnexpectedColumns {
        actual: usize,
    },
    UnexpectedRows {
        actual: usize,
    },
    ColumnCount {
        expected: usize,
        actual: usize,
    },
    ColumnName {
        index: usize,
    },
    ColumnType {
        index: usize,
        expected: u32,
        actual: u32,
    },
    ColumnFormat {
        index: usize,
        actual: DemandEventPgResultFormat,
    },
    RowWidth {
        expected: usize,
        actual: usize,
    },
    NullValue {
        index: usize,
    },
    InvalidUtf8 {
        index: usize,
    },
    InvalidText {
        index: usize,
    },
    InvalidInt4 {
        index: usize,
    },
    InvalidFloat8 {
        index: usize,
    },
}

#[derive(Clone, Copy)]
struct ExpectedColumn {
    name: &'static str,
    oid: u32,
}

const SELECT_COLUMNS: [ExpectedColumn; 11] = [
    ExpectedColumn {
        name: "id",
        oid: INT4_OID,
    },
    ExpectedColumn {
        name: "eventType",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "title",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "location",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "startsAt",
        oid: INT4_OID,
    },
    ExpectedColumn {
        name: "endsAt",
        oid: INT4_OID,
    },
    ExpectedColumn {
        name: "pressure",
        oid: FLOAT8_OID,
    },
    ExpectedColumn {
        name: "source",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "sourceId",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "createdAt",
        oid: TIMESTAMPTZ_OID,
    },
    ExpectedColumn {
        name: "updatedAt",
        oid: TIMESTAMPTZ_OID,
    },
];

const INSERT_COLUMNS: [ExpectedColumn; 11] = [
    ExpectedColumn {
        name: "id",
        oid: INT4_OID,
    },
    ExpectedColumn {
        name: "endsAt",
        oid: INT4_OID,
    },
    ExpectedColumn {
        name: "eventType",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "location",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "pressure",
        oid: FLOAT8_OID,
    },
    ExpectedColumn {
        name: "source",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "sourceId",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "startsAt",
        oid: INT4_OID,
    },
    ExpectedColumn {
        name: "title",
        oid: VARCHAR_OID,
    },
    ExpectedColumn {
        name: "createdAt",
        oid: TIMESTAMPTZ_OID,
    },
    ExpectedColumn {
        name: "updatedAt",
        oid: TIMESTAMPTZ_OID,
    },
];

#[derive(Clone, Copy)]
struct RowLayout {
    id: usize,
    ends_at: usize,
    event_type: usize,
    location: usize,
    pressure: usize,
    source: usize,
    source_id: usize,
    starts_at: usize,
    title: usize,
    created_at: usize,
    updated_at: usize,
}

const SELECT_LAYOUT: RowLayout = RowLayout {
    id: 0,
    event_type: 1,
    title: 2,
    location: 3,
    starts_at: 4,
    ends_at: 5,
    pressure: 6,
    source: 7,
    source_id: 8,
    created_at: 9,
    updated_at: 10,
};

const INSERT_LAYOUT: RowLayout = RowLayout {
    id: 0,
    ends_at: 1,
    event_type: 2,
    location: 3,
    pressure: 4,
    source: 5,
    source_id: 6,
    starts_at: 7,
    title: 8,
    created_at: 9,
    updated_at: 10,
};

/// Decode one result under the cardinality and command selected by its SQL plan.
pub fn decode_write_result<'a>(
    expected: DemandEventWriteRows,
    result: DemandEventPgTextResult<'a>,
) -> Result<DemandEventPgWriteReply<'a>, DemandEventPgResultError> {
    // decode each operation against its own result shape and returned column order
    match expected {
        DemandEventWriteRows::SelectAtMostOne => decode_select(result),
        DemandEventWriteRows::InsertExactlyOne => decode_insert(result),
        DemandEventWriteRows::UpdateAtMostOne => decode_update(result),
    }
}

/// Decode the no-row result of one school cleanup DELETE.
pub fn decode_school_cleanup_result(
    result: DemandEventPgTextResult<'_>,
) -> Result<u64, DemandEventPgResultError> {
    require_command(DemandEventPgResultCommand::Delete, result.command)?;
    require_no_output(result.columns, result.rows)?;
    Ok(result.affected)
}

/// Validate and decode an optional SELECT row.
fn decode_select(
    result: DemandEventPgTextResult<'_>,
) -> Result<DemandEventPgWriteReply<'_>, DemandEventPgResultError> {
    require_command(DemandEventPgResultCommand::Select, result.command)?;
    validate_columns(result.columns, &SELECT_COLUMNS)?;
    let received = received_count(result.rows.len());
    require_returned_count(result.affected, received)?;
    require_cardinality(DemandEventWriteRows::SelectAtMostOne, result.affected)?;
    // at-most-one cardinality makes the first row the complete optional result
    let row = match result.rows.first() {
        Some(row) => Some(decode_stored(row, SELECT_LAYOUT)?),
        None => None,
    };
    Ok(DemandEventPgWriteReply::Selected {
        row,
        rows: result.affected,
    })
}

/// Validate and decode the single INSERT RETURNING row before acknowledging it.
fn decode_insert(
    result: DemandEventPgTextResult<'_>,
) -> Result<DemandEventPgWriteReply<'_>, DemandEventPgResultError> {
    require_command(DemandEventPgResultCommand::Insert, result.command)?;
    validate_columns(result.columns, &INSERT_COLUMNS)?;
    let received = received_count(result.rows.len());
    require_returned_count(result.affected, received)?;
    require_cardinality(DemandEventWriteRows::InsertExactlyOne, result.affected)?;
    // exact-one cardinality guarantees the returned row used for validation
    let row = result
        .rows
        .first()
        .expect("insert cardinality was validated before row access");
    let _stored = decode_stored(row, INSERT_LAYOUT)?;
    Ok(DemandEventPgWriteReply::Written {
        rows: result.affected,
    })
}

/// Validate an UPDATE command that intentionally has no RETURNING clause.
fn decode_update(
    result: DemandEventPgTextResult<'_>,
) -> Result<DemandEventPgWriteReply<'_>, DemandEventPgResultError> {
    require_command(DemandEventPgResultCommand::Update, result.command)?;
    require_no_output(result.columns, result.rows)?;
    require_cardinality(DemandEventWriteRows::UpdateAtMostOne, result.affected)?;
    Ok(DemandEventPgWriteReply::Written {
        rows: result.affected,
    })
}

/// Require the command identity held by the matching SQL plan.
fn require_command(
    expected: DemandEventPgResultCommand,
    actual: DemandEventPgResultCommand,
) -> Result<(), DemandEventPgResultError> {
    // reject a valid result shape from the wrong database operation
    if actual != expected {
        return Err(DemandEventPgResultError::UnexpectedCommand { expected, actual });
    }
    Ok(())
}

/// Require a statement without returned metadata or data rows.
fn require_no_output(
    columns: &[DemandEventPgResultColumn<'_>],
    rows: &[DemandEventPgResultRow<'_>],
) -> Result<(), DemandEventPgResultError> {
    // update and delete statements in this boundary have no returning clause
    if !columns.is_empty() {
        return Err(DemandEventPgResultError::UnexpectedColumns {
            actual: columns.len(),
        });
    }
    // affected rows belong to the command status rather than a data-row payload
    if !rows.is_empty() {
        return Err(DemandEventPgResultError::UnexpectedRows { actual: rows.len() });
    }
    Ok(())
}

/// Validate exact executed-result metadata before reading any row payload.
fn validate_columns(
    actual: &[DemandEventPgResultColumn<'_>],
    expected: &[ExpectedColumn],
) -> Result<(), DemandEventPgResultError> {
    // column count fixes every positional read performed by the row decoder
    if actual.len() != expected.len() {
        return Err(DemandEventPgResultError::ColumnCount {
            expected: expected.len(),
            actual: actual.len(),
        });
    }
    // validate name, catalog type and actual portal format at every position
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        // names protect the two distinct select and insert return orders
        if actual.name != expected.name {
            return Err(DemandEventPgResultError::ColumnName { index });
        }
        // stable built-in oids protect each model field's physical type
        if actual.oid != expected.oid {
            return Err(DemandEventPgResultError::ColumnType {
                index,
                expected: expected.oid,
                actual: actual.oid,
            });
        }
        // this decoder accepts only actual text-format result values
        if actual.format != DemandEventPgResultFormat::Text {
            return Err(DemandEventPgResultError::ColumnFormat {
                index,
                actual: actual.format,
            });
        }
    }
    Ok(())
}

/// Convert the bounded row count into the command-count representation.
fn received_count(count: usize) -> u64 {
    u64::try_from(count).expect("a PostgreSQL result cannot exceed u64 rows")
}

/// Require a row-returning command count to equal its data-row payload.
fn require_returned_count(affected: u64, received: u64) -> Result<(), DemandEventPgResultError> {
    // select and insert report exactly the number of rows carried in this result
    if affected != received {
        return Err(DemandEventPgResultError::AffectedRowMismatch { affected, received });
    }
    Ok(())
}

/// Require the operation-specific legacy result cardinality.
fn require_cardinality(
    expected: DemandEventWriteRows,
    actual: u64,
) -> Result<(), DemandEventPgResultError> {
    // keep find, create and update cardinalities distinct
    if !expected.accepts(actual) {
        return Err(DemandEventPgResultError::Cardinality { expected, actual });
    }
    Ok(())
}

/// Decode one complete non-null model row without retaining its timestamps.
fn decode_stored<'a>(
    row: &DemandEventPgResultRow<'a>,
    layout: RowLayout,
) -> Result<Stored<'a>, DemandEventPgResultError> {
    // the metadata width also fixes the exact data-row width
    if row.values.len() != SELECT_COLUMNS.len() {
        return Err(DemandEventPgResultError::RowWidth {
            expected: SELECT_COLUMNS.len(),
            actual: row.values.len(),
        });
    }
    let stored = Stored {
        id: int4(row, layout.id)?,
        fields: Fields {
            ends_at: int4(row, layout.ends_at)?,
            event_type: text(row, layout.event_type)?,
            location: text(row, layout.location)?,
            pressure: float8(row, layout.pressure)?,
            source: text(row, layout.source)?,
            source_id: text(row, layout.source_id)?,
            starts_at: int4(row, layout.starts_at)?,
            title: text(row, layout.title)?,
        },
    };
    let _created_at = text(row, layout.created_at)?;
    let _updated_at = text(row, layout.updated_at)?;
    Ok(stored)
}

/// Borrow one required field's raw bytes.
fn required_bytes<'a>(
    row: &DemandEventPgResultRow<'a>,
    index: usize,
) -> Result<&'a [u8], DemandEventPgResultError> {
    row.values[index].ok_or(DemandEventPgResultError::NullValue { index })
}

/// Borrow one required UTF-8 text field without copying it.
fn text<'a>(
    row: &DemandEventPgResultRow<'a>,
    index: usize,
) -> Result<&'a str, DemandEventPgResultError> {
    checked_text(required_bytes(row, index)?, index)
}

/// Validate one already-bounded text payload as PostgreSQL character data.
fn checked_text(bytes: &[u8], index: usize) -> Result<&str, DemandEventPgResultError> {
    let value =
        std::str::from_utf8(bytes).map_err(|_| DemandEventPgResultError::InvalidUtf8 { index })?;
    // postgresql character values cannot contain the zero byte
    if value.as_bytes().contains(&0) {
        return Err(DemandEventPgResultError::InvalidText { index });
    }
    Ok(value)
}

/// Parse one signed PostgreSQL int4 text result without numeric coercion.
fn int4(row: &DemandEventPgResultRow<'_>, index: usize) -> Result<i32, DemandEventPgResultError> {
    let bytes = required_bytes(row, index)?;
    // signed int4 output needs at most ten digits and one sign byte
    if bytes.len() > 11 {
        return Err(DemandEventPgResultError::InvalidInt4 { index });
    }
    let value = checked_text(bytes, index)?;
    value
        .parse::<i32>()
        .map_err(|_| DemandEventPgResultError::InvalidInt4 { index })
}

/// Parse one exact PostgreSQL float8 text spelling.
fn float8(row: &DemandEventPgResultRow<'_>, index: usize) -> Result<f64, DemandEventPgResultError> {
    let bytes = required_bytes(row, index)?;
    // bound inspection before utf-8 validation to match float8out's fixed buffer
    if bytes.len() > 31 {
        return Err(DemandEventPgResultError::InvalidFloat8 { index });
    }
    let value = checked_text(bytes, index)?;
    // postgresql emits these three non-finite spellings verbatim
    match value {
        "NaN" => return Ok(f64::NAN),
        "Infinity" => return Ok(f64::INFINITY),
        "-Infinity" => return Ok(f64::NEG_INFINITY),
        _ => {}
    }
    // finite output must use a complete decimal or exponent spelling
    if !is_finite_float_text(value) {
        return Err(DemandEventPgResultError::InvalidFloat8 { index });
    }
    let parsed = value
        .parse::<f64>()
        .map_err(|_| DemandEventPgResultError::InvalidFloat8 { index })?;
    // finite text cannot silently overflow into an infinity
    if !parsed.is_finite() {
        return Err(DemandEventPgResultError::InvalidFloat8 { index });
    }
    // a nonzero float8 output cannot decode as zero through exponent underflow
    if parsed == 0.0 && has_nonzero_significand(value) {
        return Err(DemandEventPgResultError::InvalidFloat8 { index });
    }
    Ok(parsed)
}

/// Recognize a bounded ASCII decimal accepted from PostgreSQL float output.
fn is_finite_float_text(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    // float8 output fits beside its terminating zero in postgresql's 32-byte buffer
    if bytes.is_empty() || bytes.len() > 31 {
        return false;
    }
    // postgresql prefixes negative finite values with one minus sign
    if bytes[index] == b'-' {
        index += 1;
    }
    // require at least one integer digit before any decimal point
    if index == bytes.len() || !bytes[index].is_ascii_digit() {
        return false;
    }
    let integer_start = index;
    // consume the complete integer part
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    // executed float output does not add redundant integer leading zeros
    if index - integer_start > 1 && bytes[integer_start] == b'0' {
        return false;
    }
    // consume a decimal point only when at least one fractional digit follows
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        let fraction_start = index;
        // consume every fractional digit before a possible exponent
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        // reject a trailing decimal point without a fractional digit
        if index == fraction_start {
            return false;
        }
    }
    // consume postgresql's lower-case scientific exponent when present
    if index < bytes.len() && bytes[index] == b'e' {
        index += 1;
        // accept the optional exponent sign emitted for either direction
        if index < bytes.len() && matches!(bytes[index], b'+' | b'-') {
            index += 1;
        }
        let exponent_start = index;
        // consume every exponent digit
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        // reject an exponent without digits
        if index == exponent_start {
            return false;
        }
    }
    index == bytes.len()
}

/// Detect a nonzero significand without mistaking exponent digits for its value.
fn has_nonzero_significand(value: &str) -> bool {
    let significand = value.split_once('e').map_or(value, |(digits, _)| digits);
    significand.bytes().any(|byte| matches!(byte, b'1'..=b'9'))
}
