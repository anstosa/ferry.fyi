//! Project decoded WSF fare payloads without selecting transport or adapter policy.

use crate::contract::{FareLineItem, FareLineItemSelection, FareTotal, FareTotalType};
use js_json_text::{Json, Kind};
use js_number_text::number_to_string;
use std::collections::BTreeMap;

/// Preserve the exact source origin for WSF fare requests.
pub const WSF_FARES_URL: &str = "https://www.wsdot.wa.gov/ferries/api/fares/rest";

const INVALID_SELECTIONS: &str =
    "Fare selections require positive IDs and non-negative integer quantities.";
const INVALID_TOTAL_COUNT: &str = "WSDOT fare totals must contain exactly one total row.";
const MILLIS_PER_DAY: i64 = 86_400_000;
const TIME_CLIP_MILLIS: i64 = 8_640_000_000_000_000;

/// Carry the exact validation messages exposed by the TypeScript source helpers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFareSourceError {
    errors: Vec<String>,
}

impl WsfFareSourceError {
    /// Borrow the source-compatible validation messages in their original order.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }
}

/// Preserve the successful value or the source helper's validation messages.
pub type WsfFareSourceResult<T> = Result<T, WsfFareSourceError>;

/// Distinguish an empty quote request from malformed selection values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfFareTotalsUrlError {
    InvalidRequest,
    InvalidSelections(WsfFareSourceError),
}

/// Carry the normalized inclusive provider date range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfFareDateRange {
    pub end: String,
    pub start: String,
}

/// Build the exact cache-flush request URL.
pub fn fare_cache_flush_url() -> &'static str {
    concat!(
        "https://www.wsdot.wa.gov/ferries/api/fares/rest",
        "/cacheflushdate"
    )
}

/// Build the exact valid-date-range request URL.
pub fn fare_valid_date_range_url() -> &'static str {
    concat!(
        "https://www.wsdot.wa.gov/ferries/api/fares/rest",
        "/validdaterange"
    )
}

/// Build the exact terminal-directory request URL.
pub fn fare_terminals_url(trip_date: &str) -> String {
    format!("{WSF_FARES_URL}/terminals/{trip_date}")
}

/// Build the exact terminal-mates request URL.
pub fn fare_terminal_mates_url(trip_date: &str, departing_terminal_id: &str) -> String {
    format!("{WSF_FARES_URL}/terminalmates/{trip_date}/{departing_terminal_id}")
}

/// Build the exact verbose terminal-combinations request URL.
pub fn fare_terminal_combos_url(trip_date: &str) -> String {
    format!("{WSF_FARES_URL}/terminalcomboverbose/{trip_date}")
}

/// Build the exact fare-line-items request URL.
pub fn fare_line_items_url(
    trip_date: &str,
    departing_terminal_id: &str,
    arriving_terminal_id: &str,
    round_trip: bool,
) -> String {
    format!(
        "{WSF_FARES_URL}/farelineitems/{trip_date}/{departing_terminal_id}/{arriving_terminal_id}/{round_trip}"
    )
}

/// Build the exact fare-totals URL after source-compatible selection normalization.
pub fn fare_totals_url(
    trip_date: &str,
    departing_terminal_id: &str,
    arriving_terminal_id: &str,
    round_trip: bool,
    selections: &[FareLineItemSelection],
) -> Result<String, WsfFareTotalsUrlError> {
    let normalized =
        normalize_fare_selections(selections).map_err(WsfFareTotalsUrlError::InvalidSelections)?;
    // the source adapter rejects an empty normalized quote before requesting totals
    if normalized.is_empty() {
        return Err(WsfFareTotalsUrlError::InvalidRequest);
    }
    let ids = join_selection_numbers(&normalized, |selection| selection.fare_line_item_id);
    let quantities = join_selection_numbers(&normalized, |selection| selection.quantity);
    Ok(format!(
        "{WSF_FARES_URL}/faretotals/{trip_date}/{departing_terminal_id}/{arriving_terminal_id}/{round_trip}/{ids}/{quantities}"
    ))
}

/// Accept only a present, nonempty decoded string as a cache generation.
pub fn project_fare_generation<J: Json>(json: &J, root: J::Node) -> Option<String> {
    match json.kind(root) {
        Kind::String(generation) if !generation.is_empty() => Some(generation.to_owned()),
        _ => None,
    }
}

/// Reproduce the fixed `YYYY-MM-DD` shape and JavaScript date acceptance used by the source.
pub fn is_fare_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
        && (1..=12).contains(&parse_two_digits(&bytes[5..7]))
        && (1..=31).contains(&parse_two_digits(&bytes[8..10]))
}

/// Convert one source ISO or .NET JSON date with JavaScript TimeClip semantics.
pub fn fare_to_iso_date(value: &str) -> Option<String> {
    // valid source ISO text is returned without calendar normalization
    if is_fare_date(value) {
        return Some(value.to_owned());
    }
    let milliseconds = parse_dotnet_date_millis(value)?;
    // JavaScript Date rejects values beyond the inclusive TimeClip range
    if milliseconds.unsigned_abs() > TIME_CLIP_MILLIS as u64 {
        return None;
    }
    Some(format_javascript_iso_slice(
        milliseconds.div_euclid(MILLIS_PER_DAY),
    ))
}

/// Project the source range while retaining JavaScript nullish fallback behavior.
pub fn project_fare_date_range<J: Json>(json: &J, root: J::Node) -> Option<WsfFareDateRange> {
    // only decoded objects can supply the source fields
    if json.kind(root) != Kind::Object {
        return None;
    }
    let start_node = nullish_field(json, root, "StartDate", "DateFrom")?;
    let end_node = nullish_field(json, root, "EndDate", "DateThru")?;
    let Kind::String(start) = json.kind(start_node) else {
        return None;
    };
    let Kind::String(end) = json.kind(end_node) else {
        return None;
    };
    Some(WsfFareDateRange {
        end: fare_to_iso_date(end)?,
        start: fare_to_iso_date(start)?,
    })
}

/// Test one trip date against the source-compatible inclusive range.
pub fn fare_date_is_in_range(trip_date: &str, range: &WsfFareDateRange) -> bool {
    let start = first_ten_bytes(&range.start);
    let end = first_ten_bytes(&range.end);
    match (start, end) {
        (Some(start), Some(end)) => {
            is_fare_date(trip_date)
                && is_fare_date(start)
                && is_fare_date(end)
                && trip_date >= start
                && trip_date <= end
        }
        _ => false,
    }
}

/// Require the terminal directory to contain both exact requested identifiers.
pub fn fare_terminals_include_pair<J: Json>(
    json: &J,
    root: J::Node,
    departing_terminal_id: &str,
    arriving_terminal_id: &str,
) -> bool {
    let Some(count) = json.array_len(root) else {
        return false;
    };
    let mut departing = false;
    let mut arriving = false;
    // source `some` checks ignore malformed rows and preserve exact ID matching
    for index in 0..count {
        let Some(row) = json.array_item(root, index) else {
            continue;
        };
        let Some(terminal_id) = json.field(row, "TerminalID") else {
            continue;
        };
        departing |= exact_terminal_id(json, terminal_id, departing_terminal_id);
        arriving |= exact_terminal_id(json, terminal_id, arriving_terminal_id);
    }
    departing && arriving
}

/// Require a terminal mate row to name the exact requested arrival terminal.
pub fn fare_mates_include_arrival<J: Json>(
    json: &J,
    root: J::Node,
    arriving_terminal_id: &str,
) -> bool {
    let Some(count) = json.array_len(root) else {
        return false;
    };
    // source `some` accepts either documented mate identifier field
    for index in 0..count {
        let Some(row) = json.array_item(root, index) else {
            continue;
        };
        let terminal_matches = json
            .field(row, "TerminalID")
            .is_some_and(|value| exact_terminal_id(json, value, arriving_terminal_id));
        let arrival_matches = json
            .field(row, "ArrivingTerminalID")
            .is_some_and(|value| exact_terminal_id(json, value, arriving_terminal_id));
        // the first matching row completes the source `some` operation
        if terminal_matches || arrival_matches {
            return true;
        }
    }
    false
}

/// Require one verbose combination to contain both exact requested identifiers.
pub fn fare_combos_include_pair<J: Json>(
    json: &J,
    root: J::Node,
    departing_terminal_id: &str,
    arriving_terminal_id: &str,
) -> bool {
    let Some(count) = json.array_len(root) else {
        return false;
    };
    // source `some` ignores rows missing either documented combination field
    for index in 0..count {
        let Some(row) = json.array_item(root, index) else {
            continue;
        };
        let departing = json
            .field(row, "DepartingTerminalID")
            .is_some_and(|value| exact_terminal_id(json, value, departing_terminal_id));
        let arriving = json
            .field(row, "ArrivingTerminalID")
            .is_some_and(|value| exact_terminal_id(json, value, arriving_terminal_id));
        // both identifiers must occur in the same provider row
        if departing && arriving {
            return true;
        }
    }
    false
}

/// Combine duplicate selections, omit zeros and sort by numeric line-item ID.
pub fn normalize_fare_selections(
    selections: &[FareLineItemSelection],
) -> WsfFareSourceResult<Vec<FareLineItemSelection>> {
    let mut quantities = BTreeMap::new();
    // validate every source selection before returning a normalized result
    for selection in selections {
        // JavaScript `Number.isInteger` excludes nonfinite and fractional numbers
        if !is_integer(selection.fare_line_item_id)
            || selection.fare_line_item_id <= 0.0
            || !is_integer(selection.quantity)
            || selection.quantity < 0.0
        {
            return Err(source_error(INVALID_SELECTIONS));
        }
        // zero quantities are valid but omitted from the provider URL
        if selection.quantity > 0.0 {
            *quantities
                .entry(selection.fare_line_item_id.to_bits())
                .or_insert(0.0) += selection.quantity;
        }
    }
    Ok(quantities
        .into_iter()
        .map(|(id, quantity)| FareLineItemSelection {
            fare_line_item_id: f64::from_bits(id),
            quantity,
        })
        .collect())
}

/// Validate and map documented WSF fare-line-item rows.
pub fn project_fare_line_items<J: Json>(
    json: &J,
    root: J::Node,
) -> WsfFareSourceResult<Vec<FareLineItem>> {
    let Some(count) = json.array_len(root) else {
        return Err(source_error("Expected an array of WSDOT fare line items."));
    };
    let mut output = Vec::with_capacity(count);
    // report the first malformed provider row at its original source index
    for index in 0..count {
        let item = json
            .array_item(root, index)
            .and_then(|row| project_fare_line_item(json, row));
        let Some(item) = item else {
            return Err(source_error(&format!(
                "Fare line item at index {index} does not match WSDOT's documented shape."
            )));
        };
        output.push(item);
    }
    Ok(output)
}

/// Validate and map documented WSF fare-total rows.
pub fn project_fare_totals<J: Json>(
    json: &J,
    root: J::Node,
) -> WsfFareSourceResult<Vec<FareTotal>> {
    let Some(count) = json.array_len(root) else {
        return Err(source_error("Expected an array of WSDOT fare totals."));
    };
    let mut output = Vec::with_capacity(count);
    let mut total_count = 0;
    // report the first malformed provider row at its original source index
    for index in 0..count {
        let total = json
            .array_item(root, index)
            .and_then(|row| project_fare_total(json, row));
        let Some(total) = total else {
            return Err(source_error(&format!(
                "Fare total at index {index} does not match WSDOT's documented shape."
            )));
        };
        // count the canonical total rows after all source-shape checks succeed
        if total.r#type == FareTotalType::Total {
            total_count += 1;
        }
        output.push(total);
    }
    // the quote contract requires exactly one final total row
    if total_count != 1 {
        return Err(source_error(INVALID_TOTAL_COUNT));
    }
    Ok(output)
}

/// Join normalized source numbers with exact ECMAScript `String` spelling.
fn join_selection_numbers(
    selections: &[FareLineItemSelection],
    field: impl Fn(&FareLineItemSelection) -> f64,
) -> String {
    let mut output = String::new();
    // retain the normalized selection order and one comma between each value
    for (index, selection) in selections.iter().enumerate() {
        // every value is formatted by the reviewed total binary64 formatter
        if index > 0 {
            output.push(',');
        }
        let number = number_to_string(field(selection))
            .expect("the ECMAScript formatter covers every binary64 value");
        output.push_str(number.as_str());
    }
    output
}

/// Read one primary field with the exact JavaScript nullish fallback rule.
fn nullish_field<J: Json>(
    json: &J,
    object: J::Node,
    primary: &str,
    fallback: &str,
) -> Option<J::Node> {
    match json.field(object, primary) {
        Some(value) if json.kind(value) != Kind::Null => Some(value),
        _ => json.field(object, fallback),
    }
}

/// Parse two already-validated ASCII decimal digits.
fn parse_two_digits(bytes: &[u8]) -> u8 {
    (bytes[0] - b'0') * 10 + bytes[1] - b'0'
}

/// Parse the exact .NET JSON date wrapper accepted by the TypeScript source.
fn parse_dotnet_date_millis(value: &str) -> Option<i64> {
    let inner = value.strip_prefix("/Date(")?.strip_suffix(")/")?;
    let millis_end = inner
        .char_indices()
        .skip(1)
        .find_map(|(index, character)| matches!(character, '+' | '-').then_some(index))
        .unwrap_or(inner.len());
    let (milliseconds, offset) = inner.split_at(millis_end);
    // the optional offset suffix is four digits and is ignored by JavaScript Date
    if !offset.is_empty()
        && !(offset.len() == 5
            && matches!(offset.as_bytes()[0], b'+' | b'-')
            && offset.as_bytes()[1..].iter().all(u8::is_ascii_digit))
    {
        return None;
    }
    // the millisecond component permits one leading minus and decimal digits only
    if milliseconds.is_empty()
        || milliseconds == "-"
        || !milliseconds
            .strip_prefix('-')
            .unwrap_or(milliseconds)
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    milliseconds.parse().ok()
}

/// Format the first ten ASCII bytes of JavaScript `toISOString()` output.
fn format_javascript_iso_slice(epoch_day: i64) -> String {
    let (year, month, day) = civil_from_days(epoch_day);
    let mut value = match year {
        0..=9_999 => format!("{year:04}-{month:02}-{day:02}"),
        _ => format!(
            "{}{year:06}-{month:02}-{day:02}",
            if year.is_negative() { '-' } else { '+' },
            year = year.unsigned_abs()
        ),
    };
    value.truncate(10);
    value
}

/// Convert Unix epoch days to the proleptic Gregorian civil date used by JavaScript.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    // map the March-based month index back into the civil calendar
    let month = month_prime
        + match month_prime < 10 {
            true => 3,
            false => -9,
        };
    year += i64::from(month <= 2);
    (year, month, day)
}

/// Borrow the first ten bytes only when they end on a UTF-8 boundary.
fn first_ten_bytes(value: &str) -> Option<&str> {
    value.get(..10)
}

/// Match JavaScript `Number.isInteger` for already-decoded binary64 values.
fn is_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0
}

/// Compare one decoded provider ID through exact JavaScript `String` semantics.
fn exact_terminal_id<J: Json>(json: &J, node: J::Node, expected: &str) -> bool {
    match json.kind(node) {
        Kind::String(value) => value == expected,
        Kind::Number(value) => {
            number_to_string(value).is_ok_and(|value| value.as_str() == expected)
        }
        _ => false,
    }
}

/// Project one provider fare line item after exact field-shape validation.
fn project_fare_line_item<J: Json>(json: &J, row: J::Node) -> Option<FareLineItem> {
    // primitive and null rows cannot satisfy the documented object shape
    if json.kind(row) != Kind::Object {
        return None;
    }
    Some(FareLineItem {
        amount: nonnegative_number_field(json, row, "Amount")?,
        category: nonblank_string_field(json, row, "Category")?.to_owned(),
        direction_independent: bool_field(json, row, "DirectionIndependent")?,
        id: positive_integer_field(json, row, "FareLineItemID")?,
        label: nonblank_string_field(json, row, "FareLineItem")?.to_owned(),
    })
}

/// Project one provider fare total after exact field-shape validation.
fn project_fare_total<J: Json>(json: &J, row: J::Node) -> Option<FareTotal> {
    // primitive and null rows cannot satisfy the documented object shape
    if json.kind(row) != Kind::Object {
        return None;
    }
    Some(FareTotal {
        amount: nonnegative_number_field(json, row, "Amount")?,
        brief_description: nonblank_string_field(json, row, "BriefDescription")?.to_owned(),
        description: nonblank_string_field(json, row, "Description")?.to_owned(),
        r#type: total_type_field(json, row, "TotalType")?,
    })
}

/// Read one finite nonnegative source number.
fn nonnegative_number_field<J: Json>(json: &J, row: J::Node, name: &str) -> Option<f64> {
    match json.kind(json.field(row, name)?) {
        Kind::Number(value) if value.is_finite() && value >= 0.0 => Some(value),
        _ => None,
    }
}

/// Read one positive integer source number.
fn positive_integer_field<J: Json>(json: &J, row: J::Node, name: &str) -> Option<f64> {
    match json.kind(json.field(row, name)?) {
        Kind::Number(value) if is_integer(value) && value > 0.0 => Some(value),
        _ => None,
    }
}

/// Read one exact source boolean.
fn bool_field<J: Json>(json: &J, row: J::Node, name: &str) -> Option<bool> {
    match json.kind(json.field(row, name)?) {
        Kind::Bool(value) => Some(value),
        _ => None,
    }
}

/// Read one source string containing a non-ECMAScript-whitespace scalar.
fn nonblank_string_field<'a, J: Json>(json: &'a J, row: J::Node, name: &str) -> Option<&'a str> {
    match json.kind(json.field(row, name)?) {
        Kind::String(value) if value.chars().any(|value| !is_ecmascript_whitespace(value)) => {
            Some(value)
        }
        _ => None,
    }
}

/// Match the whitespace and line terminators removed by ECMAScript `trim`.
fn is_ecmascript_whitespace(value: char) -> bool {
    matches!(
        value,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// Decode one documented numeric or string total type.
fn total_type_field<J: Json>(json: &J, row: J::Node, name: &str) -> Option<FareTotalType> {
    match json.kind(json.field(row, name)?) {
        Kind::Number(1.0) | Kind::String("Depart") => Some(FareTotalType::Depart),
        Kind::Number(2.0) | Kind::String("Return") => Some(FareTotalType::Return),
        Kind::Number(3.0) | Kind::String("Either") => Some(FareTotalType::Either),
        Kind::Number(4.0) | Kind::String("Total") => Some(FareTotalType::Total),
        _ => None,
    }
}

/// Construct one validation failure without adding adapter policy.
fn source_error(message: &str) -> WsfFareSourceError {
    WsfFareSourceError {
        errors: vec![message.to_owned()],
    }
}

#[cfg(test)]
#[path = "wsf_fare_source_tests.rs"]
mod tests;
