//! normalize one decoded Washington holiday response without owning transport

use std::collections::BTreeSet;

use super::{
    forecast_historical_candidates::ForecastLocalDate, forecast_holiday_years::ForecastHolidayYear,
};

const PUBLIC_TYPE: &str = "Public";
const WASHINGTON_SUBDIVISION: &str = "US-WA";

/// retain only JSON shapes observed after the caller's bounded decoder
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastHolidayJsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
}

/// identify the source field whose JavaScript operation could not run
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHolidayProviderField {
    Entry,
    Types,
    Counties,
    Name,
    Year,
}

/// preserve the exact deterministic JavaScript catch message category
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHolidayProviderFault {
    NullEntry,
    TypesMissing,
    TypesNull,
    TypesNotIncludes,
    CountiesNotIncludes,
    NameNotIncludes,
    InvalidFixedHolidayYear,
}

/// preserve one all-year source catch cause without retaining provider data
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHolidayProviderResponseError {
    InvalidHolidayList,
    InvalidHolidayEntry {
        index: usize,
        field: ForecastHolidayProviderField,
        fault: ForecastHolidayProviderFault,
    },
}

impl ForecastHolidayProviderResponseError {
    /// return the exact source warning label
    pub const fn warning_message(self) -> &'static str {
        "Unable to fetch Washington holidays"
    }

    /// return the exact deterministic source catch message
    pub const fn source_message(self) -> &'static str {
        match self {
            Self::InvalidHolidayList => "Holiday API returned invalid holiday list",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::NullEntry,
                ..
            } => "Cannot read properties of null (reading 'types')",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::TypesMissing,
                ..
            } => "Cannot read properties of undefined (reading 'includes')",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::TypesNull,
                ..
            } => "Cannot read properties of null (reading 'includes')",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::TypesNotIncludes,
                ..
            } => "holiday.types.includes is not a function",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::CountiesNotIncludes,
                ..
            } => "holiday.counties?.includes is not a function",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::NameNotIncludes,
                ..
            } => "holidayName.includes is not a function",
            Self::InvalidHolidayEntry {
                fault: ForecastHolidayProviderFault::InvalidFixedHolidayYear,
                ..
            } => "Invalid unit value NaN",
        }
    }
}

/// project the source set into dates reachable through its original year key
pub fn normalize_forecast_holiday_provider_response(
    year: ForecastHolidayYear,
    payload: ForecastHolidayJsonValue,
) -> Result<BTreeSet<ForecastLocalDate>, ForecastHolidayProviderResponseError> {
    let ForecastHolidayJsonValue::Array(entries) = payload else {
        return Err(ForecastHolidayProviderResponseError::InvalidHolidayList);
    };
    let mut retained = Vec::new();
    // source filter completes before flat-map expansion
    for (index, entry) in entries.iter().enumerate() {
        let fields = match entry {
            ForecastHolidayJsonValue::Object(fields) => fields,
            ForecastHolidayJsonValue::Null => {
                return Err(invalid_entry(
                    index,
                    ForecastHolidayProviderField::Entry,
                    ForecastHolidayProviderFault::NullEntry,
                ));
            }
            // property access boxes other JSON primitives before missing types fails
            _ => {
                return Err(invalid_entry(
                    index,
                    ForecastHolidayProviderField::Types,
                    ForecastHolidayProviderFault::TypesMissing,
                ));
            }
        };
        let types = object_field(fields, "types").ok_or_else(|| {
            invalid_entry(
                index,
                ForecastHolidayProviderField::Types,
                ForecastHolidayProviderFault::TypesMissing,
            )
        })?;
        let public = includes_types(types)
            .map_err(|fault| invalid_entry(index, ForecastHolidayProviderField::Types, fault))?;
        // non-public entries never evaluate jurisdiction fields
        if !public {
            continue;
        }
        let global = object_field(fields, "global").is_some_and(js_truthy);
        let washington = if global {
            true
        } else {
            match object_field(fields, "counties") {
                // optional chaining makes absent and null counties false
                None | Some(ForecastHolidayJsonValue::Null) => false,
                Some(counties) => {
                    includes_string(counties, WASHINGTON_SUBDIVISION).ok_or_else(|| {
                        invalid_entry(
                            index,
                            ForecastHolidayProviderField::Counties,
                            ForecastHolidayProviderFault::CountiesNotIncludes,
                        )
                    })?
                }
            }
        };
        // retain source order for flat-map evaluation
        if washington {
            retained.push((index, fields));
        }
    }
    let mut dates = BTreeSet::new();
    // source flat-map evaluates aliases only after filtering
    for (index, fields) in retained {
        let fixed = fixed_holiday(year, object_field(fields, "name"), index)?;
        let date = object_field(fields, "date");
        // only source-year canonical strings can match downstream lookups
        if let (
            ForecastHolidayYear::Calendar(expected_year),
            Some(ForecastHolidayJsonValue::String(value)),
        ) = (year, date)
            && let Some(parsed) = parse_canonical_date(value)
            && parsed.year() == expected_year
        {
            dates.insert(parsed);
        }
        // fixed aliases use the requested year instead of the response date
        if let (ForecastHolidayYear::Calendar(year), Some((month, day))) = (year, fixed)
            && let Some(date) = ForecastLocalDate::new(year, month, day)
        {
            dates.insert(date);
        }
    }
    Ok(dates)
}

/// construct one content-free malformed-entry error
const fn invalid_entry(
    index: usize,
    field: ForecastHolidayProviderField,
    fault: ForecastHolidayProviderFault,
) -> ForecastHolidayProviderResponseError {
    ForecastHolidayProviderResponseError::InvalidHolidayEntry {
        index,
        field,
        fault,
    }
}

/// use the last duplicate key like JSON parsing into a JavaScript object
fn object_field<'a>(
    fields: &'a [(String, ForecastHolidayJsonValue)],
    key: &str,
) -> Option<&'a ForecastHolidayJsonValue> {
    fields
        .iter()
        .rev()
        .find_map(|(name, value)| (name == key).then_some(value))
}

/// distinguish null from non-callable types includes targets
fn includes_types(value: &ForecastHolidayJsonValue) -> Result<bool, ForecastHolidayProviderFault> {
    match value {
        ForecastHolidayJsonValue::Null => Err(ForecastHolidayProviderFault::TypesNull),
        ForecastHolidayJsonValue::String(value) => Ok(value.contains(PUBLIC_TYPE)),
        ForecastHolidayJsonValue::Array(values) => Ok(array_includes_string(values, PUBLIC_TYPE)),
        // other JSON values do not expose includes
        _ => Err(ForecastHolidayProviderFault::TypesNotIncludes),
    }
}

/// reproduce String or Array includes for a fixed ASCII needle
fn includes_string(value: &ForecastHolidayJsonValue, needle: &str) -> Option<bool> {
    match value {
        ForecastHolidayJsonValue::String(value) => Some(value.contains(needle)),
        ForecastHolidayJsonValue::Array(values) => Some(array_includes_string(values, needle)),
        // other JSON values do not expose includes
        _ => None,
    }
}

/// reproduce Array includes for one string needle
fn array_includes_string(values: &[ForecastHolidayJsonValue], needle: &str) -> bool {
    values
        .iter()
        .any(|value| matches!(value, ForecastHolidayJsonValue::String(value) if value == needle))
}

/// reproduce JavaScript truthiness for decoded JSON values
fn js_truthy(value: &ForecastHolidayJsonValue) -> bool {
    match value {
        ForecastHolidayJsonValue::Null | ForecastHolidayJsonValue::Bool(false) => false,
        ForecastHolidayJsonValue::Number(value) => *value != 0.0 && !value.is_nan(),
        ForecastHolidayJsonValue::String(value) => !value.is_empty(),
        // arrays and objects are truthy even when empty
        ForecastHolidayJsonValue::Bool(true)
        | ForecastHolidayJsonValue::Array(_)
        | ForecastHolidayJsonValue::Object(_) => true,
    }
}

/// return the first fixed alias in source object-entry order
fn fixed_holiday(
    year: ForecastHolidayYear,
    name: Option<&ForecastHolidayJsonValue>,
    index: usize,
) -> Result<Option<(u8, u8)>, ForecastHolidayProviderResponseError> {
    let Some(name) = name.filter(|value| js_truthy(value)) else {
        return Ok(None);
    };
    let aliases = [
        ("Christmas", (12, 25)),
        ("Independence Day", (7, 4)),
        ("Juneteenth", (6, 19)),
        ("New Year's Day", (1, 1)),
        ("Veterans Day", (11, 11)),
    ];
    // source stops after the first matching fixed alias
    for (alias, date) in aliases {
        let matched = includes_string(name, alias).ok_or_else(|| {
            invalid_entry(
                index,
                ForecastHolidayProviderField::Name,
                ForecastHolidayProviderFault::NameNotIncludes,
            )
        })?;
        // invalid Luxon years fail only after a fixed alias matches
        if matched {
            if year == ForecastHolidayYear::Invalid {
                return Err(invalid_entry(
                    index,
                    ForecastHolidayProviderField::Year,
                    ForecastHolidayProviderFault::InvalidFixedHolidayYear,
                ));
            }
            return Ok(Some(date));
        }
    }
    Ok(None)
}

/// parse only strings that can equal a source DateTime ISO date
fn parse_canonical_date(value: &str) -> Option<ForecastLocalDate> {
    let (year_text, month_text, day_text) = match value.as_bytes() {
        // ordinary years use exactly four digits
        bytes
            if bytes.len() == 10 && bytes.get(4) == Some(&b'-') && bytes.get(7) == Some(&b'-') =>
        {
            (value.get(..4)?, value.get(5..7)?, value.get(8..10)?)
        }
        // expanded years use a sign and exactly six digits
        bytes
            if bytes.len() == 13
                && matches!(bytes.first(), Some(b'+') | Some(b'-'))
                && bytes.get(7) == Some(&b'-')
                && bytes.get(10) == Some(&b'-') =>
        {
            (value.get(..7)?, value.get(8..10)?, value.get(11..13)?)
        }
        _ => return None,
    };
    let sign = usize::from(year_text.starts_with(['+', '-']));
    // every component must use source ISO decimal digits
    if !year_text
        .bytes()
        .skip(sign)
        .all(|byte| byte.is_ascii_digit())
        || !month_text.bytes().all(|byte| byte.is_ascii_digit())
        || !day_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let year = year_text.parse::<i32>().ok()?;
    let month = month_text.parse::<u8>().ok()?;
    let day = day_text.parse::<u8>().ok()?;
    // signed years must be outside the ordinary representation
    if (year_text.starts_with('+') && year < 10_000) || (year_text.starts_with('-') && year >= 0) {
        return None;
    }
    ForecastLocalDate::new(year, month, day)
}

#[cfg(test)]
#[path = "forecast_holiday_provider_response_tests.rs"]
mod tests;
