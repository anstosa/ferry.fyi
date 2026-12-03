//! index leak-free backtest history with the reviewed Pacific transition authority

use std::{cmp::Ordering, collections::BTreeMap};

use super::{
    forecast_demand_shock_history::{DemandShockCrossing, DemandShockRouteId},
    forecast_historical_sample_preparation::ForecastHistoricalAuditId,
};
use crate::{
    http::js_safe_integer::trim_js,
    pacific_projection::{REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_at_utc},
};

pub const BACKTEST_TIME_ZONE: &str = "America/Los_Angeles";
pub const DEFAULT_BACKTEST_LEAD_MINUTES: f64 = 30.0;
const MILLIS_PER_MINUTE: f64 = 60_000.0;
const MILLIS_PER_HOUR: i64 = 3_600_000;
const MILLIS_PER_SECOND: i64 = 1_000;

/// preserve the canonical typed crossing beside its backtest-only fields
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestCrossing {
    pub demand_shock: DemandShockCrossing,
    pub has_reservations: bool,
    pub id: ForecastHistoricalAuditId,
}

/// hold unsupported time inputs instead of consulting host timezone state
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastBacktestHistoryError {
    InvalidAsOf,
    InvalidDepartureTime { row_index: Option<usize> },
    InvalidLeadMinutes,
    InvalidPacificOffset,
    OutsideReviewedPacificRange,
}

/// retain one Pacific-zoned cutoff at canonical millisecond precision
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BacktestAsOf {
    offset_seconds: i32,
    utc_millis: f64,
}

impl BacktestAsOf {
    /// return the exact instant as epoch seconds
    pub fn epoch_seconds(self) -> f64 {
        self.utc_millis / MILLIS_PER_SECOND as f64
    }

    /// return the pinned Pacific offset at the cutoff
    pub const fn offset_seconds(self) -> i32 {
        self.offset_seconds
    }

    /// return the pinned Pacific local hour at the cutoff
    pub fn local_hour(self) -> Result<u8, ForecastBacktestHistoryError> {
        local_hour(self.utc_millis.trunc() as i64, self.offset_seconds)
    }
}

/// bind one borrowed row to its already projected Pacific hour
#[derive(Clone, Copy, Debug)]
struct IndexedBacktestRow<'a> {
    local_hour: u8,
    row: &'a BacktestCrossing,
}

/// keep one stable direction history and hour handles into that history
#[derive(Debug)]
struct BacktestDirectionHistory<'a> {
    hour_handles: [Vec<usize>; 24],
    rows: Vec<IndexedBacktestRow<'a>>,
}

/// own one combined comparable and untruncated shock-history index
#[derive(Debug)]
pub struct BacktestHistoryIndex<'a> {
    directions: BTreeMap<String, BacktestDirectionHistory<'a>>,
}

/// parse one canonical JavaScript Number lead and reject invalid values
pub fn parse_backtest_lead_minutes(
    value: Option<&str>,
) -> Result<f64, ForecastBacktestHistoryError> {
    // convert a present CLI string through canonical Number semantics
    let lead_minutes = value.map_or(DEFAULT_BACKTEST_LEAD_MINUTES, javascript_string_number);
    // reject the same nonfinite and negative values as the source
    if !lead_minutes.is_finite() || lead_minutes < 0.0 {
        return Err(ForecastBacktestHistoryError::InvalidLeadMinutes);
    }
    Ok(lead_minutes)
}

/// subtract one absolute lead duration from a reviewed Pacific instant
pub fn get_backtest_as_of(
    target_departure_time: f64,
    lead_minutes: f64,
) -> Result<BacktestAsOf, ForecastBacktestHistoryError> {
    // reject the same invalid leads before touching the target instant
    if !lead_minutes.is_finite() || lead_minutes < 0.0 {
        return Err(ForecastBacktestHistoryError::InvalidLeadMinutes);
    }
    let target_millis = checked_departure_millis(target_departure_time, None)?;
    let as_of_millis = target_millis as f64 - lead_minutes * MILLIS_PER_MINUTE;
    let utc_millis = checked_reviewed_fractional_millis(as_of_millis)?;
    let offset_seconds = checked_pacific_offset(utc_millis.trunc() as i64)?;
    Ok(BacktestAsOf {
        offset_seconds,
        utc_millis,
    })
}

/// identify one direction with JavaScript string-interpolation spelling
pub fn get_backtest_pair_key(crossing: &BacktestCrossing) -> String {
    let mut key = String::new();
    append_route_id(&mut key, &crossing.demand_shock.departure_id);
    key.push('-');
    append_route_id(&mut key, &crossing.demand_shock.arrival_id);
    key
}

/// build stable direction rows once before constructing hour-handle buckets
pub fn build_backtest_history_index(
    crossings: &[BacktestCrossing],
) -> Result<BacktestHistoryIndex<'_>, ForecastBacktestHistoryError> {
    let mut staged = BTreeMap::<String, Vec<IndexedBacktestRow<'_>>>::new();
    // append each source row once without repeated array reconstruction
    for (row_index, row) in crossings.iter().enumerate() {
        let utc_millis =
            checked_departure_millis(row.demand_shock.departure_time, Some(row_index))?;
        let offset_seconds = checked_pacific_offset(utc_millis)?;
        staged
            .entry(get_backtest_pair_key(row))
            .or_default()
            .push(IndexedBacktestRow {
                local_hour: local_hour(utc_millis, offset_seconds)?,
                row,
            });
    }
    let mut directions = BTreeMap::new();
    // stabilize each whole direction before deriving its hour subsequences
    for (pair, mut rows) in staged {
        // retain source order whenever two timestamps compare equal
        rows.sort_by(|left, right| {
            left.row
                .demand_shock
                .departure_time
                .partial_cmp(&right.row.demand_shock.departure_time)
                .unwrap_or(Ordering::Equal)
        });
        // allocate each fixed local-hour bucket once
        let mut hour_handles: [Vec<usize>; 24] = std::array::from_fn(|_| Vec::new());
        // retain indexes into the one borrowed stable row vector
        for (handle, row) in rows.iter().enumerate() {
            hour_handles[usize::from(row.local_hour)].push(handle);
        }
        directions.insert(pair, BacktestDirectionHistory { hour_handles, rows });
    }
    Ok(BacktestHistoryIndex { directions })
}

/// locate the first borrowed row at or after one strict cutoff
pub fn get_backtest_prior_index(
    crossings: &[&BacktestCrossing],
    as_of: f64,
) -> Result<usize, ForecastBacktestHistoryError> {
    // hold nonnumeric cutoffs rather than inventing a comparison policy
    if !as_of.is_finite() {
        return Err(ForecastBacktestHistoryError::InvalidAsOf);
    }
    let mut low = 0;
    let mut high = crossings.len();
    // find the strict lower bound without scanning completed history
    while low < high {
        let middle = low + (high - low) / 2;
        // equal timestamps stay excluded from prior history
        if crossings[middle].demand_shock.departure_time < as_of {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(low)
}

/// select max-limited candidates in the canonical five-hour bucket order
pub fn get_backtest_comparable_candidates<'a>(
    target: &BacktestCrossing,
    history_index: &BacktestHistoryIndex<'a>,
    max_candidates: f64,
    as_of: f64,
) -> Result<Vec<&'a BacktestCrossing>, ForecastBacktestHistoryError> {
    // hold nonnumeric cutoffs rather than silently changing binary-search results
    if !as_of.is_finite() {
        return Err(ForecastBacktestHistoryError::InvalidAsOf);
    }
    let target_millis = checked_departure_millis(target.demand_shock.departure_time, None)?;
    let target_offset = checked_pacific_offset(target_millis)?;
    let target_hour = local_hour(target_millis, target_offset)?;
    let pair = get_backtest_pair_key(target);
    let Some(direction) = history_index.directions.get(&pair) else {
        return Ok(Vec::new());
    };
    let mut candidates = Vec::new();
    // preserve the source bucket order from minus two through plus two hours
    for hour_offset in -2_i16..=2 {
        let hour = (i16::from(target_hour) + hour_offset + 24).rem_euclid(24) as usize;
        let handles = &direction.hour_handles[hour];
        let prior_index = prior_handle_index(direction, handles, as_of);
        let start = canonical_slice_start(handles.len(), prior_index, max_candidates);
        // append only the canonical slice when its converted start precedes the cutoff
        if start < prior_index {
            candidates.extend(
                handles[start..prior_index]
                    .iter()
                    .map(|handle| direction.rows[*handle].row),
            );
        }
    }
    Ok(candidates)
}

/// return every stable row for one indexed direction without applying an as-of cutoff
pub fn get_backtest_full_direction_rows<'a>(
    pair: &str,
    history_index: &BacktestHistoryIndex<'a>,
) -> Option<Vec<&'a BacktestCrossing>> {
    history_index
        .directions
        .get(pair)
        .map(|direction| direction.rows.iter().map(|indexed| indexed.row).collect())
}

/// return every stable same-direction row strictly before the cutoff
pub fn get_shock_history_before_as_of<'a>(
    target: &BacktestCrossing,
    history_index: &BacktestHistoryIndex<'a>,
    as_of: f64,
) -> Result<Vec<&'a BacktestCrossing>, ForecastBacktestHistoryError> {
    // hold nonnumeric cutoffs rather than silently changing binary-search results
    if !as_of.is_finite() {
        return Err(ForecastBacktestHistoryError::InvalidAsOf);
    }
    let pair = get_backtest_pair_key(target);
    let Some(direction) = history_index.directions.get(&pair) else {
        return Ok(Vec::new());
    };
    let prior_index = prior_row_index(&direction.rows, as_of);
    // project borrowed handles without cloning typed crossings
    Ok(direction.rows[..prior_index]
        .iter()
        .map(|indexed| indexed.row)
        .collect())
}

/// append one route ID with canonical template-literal conversion
fn append_route_id(output: &mut String, route_id: &DemandShockRouteId) {
    // preserve the original textual or int4 route shape
    match route_id {
        DemandShockRouteId::Text(value) => output.push_str(value),
        DemandShockRouteId::Int4(value) => output.push_str(&value.to_string()),
    }
}

/// locate the first direction row at or after the strict cutoff
fn prior_row_index(rows: &[IndexedBacktestRow<'_>], as_of: f64) -> usize {
    let mut low = 0;
    let mut high = rows.len();
    // search the stable direction vector by original source seconds
    while low < high {
        let middle = low + (high - low) / 2;
        // strict less-than keeps an equal cutoff out of history
        if rows[middle].row.demand_shock.departure_time < as_of {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// locate the first hour handle at or after the strict cutoff
fn prior_handle_index(
    direction: &BacktestDirectionHistory<'_>,
    handles: &[usize],
    as_of: f64,
) -> usize {
    let mut low = 0;
    let mut high = handles.len();
    // search the chronological handle subsequence without copying rows
    while low < high {
        let middle = low + (high - low) / 2;
        let departure_time = direction.rows[handles[middle]]
            .row
            .demand_shock
            .departure_time;
        // strict less-than keeps an equal cutoff out of history
        if departure_time < as_of {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// reproduce Math.max and Array.slice start conversion for every numeric maximum
fn canonical_slice_start(bucket_len: usize, prior_index: usize, max_candidates: f64) -> usize {
    let difference = prior_index as f64 - max_candidates;
    // Math.max returns NaN when either operand is NaN
    if difference.is_nan() {
        return 0;
    }
    let start = difference.max(0.0);
    // positive infinity clamps to the array length
    if start == f64::INFINITY {
        return bucket_len;
    }
    let truncated = start.trunc();
    // slice clamps positive indexes to the array length
    if truncated >= bucket_len as f64 {
        bucket_len
    } else {
        truncated as usize
    }
}

/// validate one source departure time and project it to reviewed milliseconds
fn checked_departure_millis(
    epoch_seconds: f64,
    row_index: Option<usize>,
) -> Result<i64, ForecastBacktestHistoryError> {
    // DateTime rejects nonfinite timestamps before any Pacific projection
    if !epoch_seconds.is_finite() {
        return Err(ForecastBacktestHistoryError::InvalidDepartureTime { row_index });
    }
    checked_reviewed_millis(epoch_seconds * MILLIS_PER_SECOND as f64)
}

/// admit one finite TimeClip-style millisecond value inside the reviewed range
fn checked_reviewed_millis(value: f64) -> Result<i64, ForecastBacktestHistoryError> {
    // hold arithmetic overflow and other invalid DateTime inputs
    if !value.is_finite() {
        return Err(ForecastBacktestHistoryError::InvalidDepartureTime { row_index: None });
    }
    let utc_millis = value.trunc();
    // reject timestamps not covered by the pinned transition authority
    if utc_millis < REVIEWED_START_MILLIS as f64 || utc_millis >= REVIEWED_END_MILLIS as f64 {
        return Err(ForecastBacktestHistoryError::OutsideReviewedPacificRange);
    }
    Ok(utc_millis as i64)
}

/// admit one fractional Luxon millisecond cutoff inside the reviewed range
fn checked_reviewed_fractional_millis(value: f64) -> Result<f64, ForecastBacktestHistoryError> {
    // hold duration overflow and other invalid DateTime results
    if !value.is_finite() {
        return Err(ForecastBacktestHistoryError::InvalidDepartureTime { row_index: None });
    }
    // require the exact cutoff rather than its projection millisecond to be reviewed
    if value < REVIEWED_START_MILLIS as f64 || value >= REVIEWED_END_MILLIS as f64 {
        return Err(ForecastBacktestHistoryError::OutsideReviewedPacificRange);
    }
    Ok(value)
}

/// obtain one reviewed offset without accepting impossible offset evidence
fn checked_pacific_offset(utc_millis: i64) -> Result<i32, ForecastBacktestHistoryError> {
    let offset = offset_at_utc(utc_millis.div_euclid(MILLIS_PER_SECOND));
    // reject any corrupt offset that cannot name a local civil day
    if !(-86_400..=86_400).contains(&offset) {
        return Err(ForecastBacktestHistoryError::InvalidPacificOffset);
    }
    Ok(offset)
}

/// derive one local clock hour from a reviewed instant and offset
fn local_hour(utc_millis: i64, offset_seconds: i32) -> Result<u8, ForecastBacktestHistoryError> {
    let offset_millis = i64::from(offset_seconds)
        .checked_mul(MILLIS_PER_SECOND)
        .ok_or(ForecastBacktestHistoryError::InvalidPacificOffset)?;
    let local_millis = utc_millis
        .checked_add(offset_millis)
        .ok_or(ForecastBacktestHistoryError::InvalidPacificOffset)?;
    u8::try_from(local_millis.div_euclid(MILLIS_PER_HOUR).rem_euclid(24))
        .map_err(|_| ForecastBacktestHistoryError::InvalidPacificOffset)
}

/// parse the JSON-reachable JavaScript Number string grammar
fn javascript_string_number(value: &str) -> f64 {
    let value = trim_js(value);
    // empty text converts to positive zero
    if value.is_empty() {
        return 0.0;
    }
    // preserve the three exact infinity spellings before finite validation
    match value {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // parse unsigned radix literals through binary64 rounding
    if let Some((radix, digits)) = prefixed_digits(value) {
        return radix_number(radix, digits);
    }
    // reject text outside the signed decimal and exponent grammar
    if !decimal_number_syntax(value) {
        return f64::NAN;
    }
    value.parse().unwrap_or(f64::NAN)
}

/// select one unsigned nondecimal Number prefix
fn prefixed_digits(value: &str) -> Option<(u8, &str)> {
    // recognize only canonical unsigned prefix spellings
    match value.as_bytes().get(..2) {
        Some(b"0x" | b"0X") => Some((16, &value[2..])),
        Some(b"0o" | b"0O") => Some((8, &value[2..])),
        Some(b"0b" | b"0B") => Some((2, &value[2..])),
        _ => None,
    }
}

/// decode one ASCII radix digit without separators
fn ascii_digit(byte: u8) -> Option<u8> {
    // map only Number-supported ASCII digits
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// convert one power-of-two literal with binary64 ties-to-even rounding
fn radix_number(radix: u8, digits: &str) -> f64 {
    // bind each supported radix to its digit bit width
    let width = match radix {
        2 => 1,
        8 => 3,
        16 => 4,
        _ => unreachable!("only JavaScript power-of-two prefixes are selected"),
    };
    // a prefix requires at least one digit
    if digits.is_empty() {
        return f64::NAN;
    }
    let mut bits = Vec::with_capacity(digits.len().saturating_mul(width));
    let mut significant = false;
    // retain each bit from the first one through the literal tail
    for byte in digits.bytes() {
        let Some(digit) = ascii_digit(byte) else {
            return f64::NAN;
        };
        // reject digits outside the selected radix
        if digit >= radix {
            return f64::NAN;
        }
        // expand each digit at its fixed binary width
        for shift in (0..width).rev() {
            let bit = digit & (1 << shift) != 0;
            // elide only leading zero bits
            if significant || bit {
                bits.push(bit);
                significant = true;
            }
        }
    }
    // a zero literal converts to positive zero
    if bits.is_empty() {
        return 0.0;
    }
    // retain the first binary64 significand width
    let mut significand = bits
        .iter()
        .take(53)
        .fold(0_u64, |value, bit| (value << 1) | u64::from(*bit));
    let mut exponent = bits.len() - 1;
    // wider values require ties-to-even rounding at the binary64 boundary
    if bits.len() > 53 {
        let round = bits[53];
        // detect any discarded bit below the rounding bit
        let sticky = bits[54..].iter().any(|bit| *bit);
        // increment only above half or at an odd tie
        if round && (sticky || significand & 1 != 0) {
            significand += 1;
            // renormalize a rounded carry into the exponent
            if significand == 1_u64 << 53 {
                significand >>= 1;
                exponent += 1;
            }
        }
    }
    // preserve Number overflow for the caller's finite-value rejection
    if exponent > 1023 {
        return f64::INFINITY;
    }
    (significand as f64) * 2.0_f64.powi(exponent.saturating_sub(52) as i32)
}

/// validate JavaScript's signed decimal and exponent grammar
fn decimal_number_syntax(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let integer_start = index;
    // consume optional integer digits
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    let integer_digits = index - integer_start;
    let mut fraction_digits = 0;
    // consume an optional fraction
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let fraction_start = index;
        // consume optional fraction digits
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        fraction_digits = index - fraction_start;
    }
    // require a digit on either side of the optional point
    if integer_digits + fraction_digits == 0 {
        return false;
    }
    // consume an optional signed exponent
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        // consume an optional exponent sign
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent_start = index;
        // consume required exponent digits
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        // reject a bare exponent marker or sign
        if index == exponent_start {
            return false;
        }
    }
    index == bytes.len()
}

#[cfg(test)]
#[path = "forecast_backtest_history_tests.rs"]
mod tests;
