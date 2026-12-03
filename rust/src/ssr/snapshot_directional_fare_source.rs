//! Project one already-held directional fare outcome into public SSR source bytes.

use crate::contract::{
    FareCatalog, FareDefaultRate, FareDefaultRateComparison, FareDefaultRates, FareFreshness,
    FareLineItem, FareNoFare, FareTripRequest,
};

use super::{
    query_policy::is_valid_iso_date,
    snapshot_scalars::{ecmascript_iso, js_number_text, push_json_string},
    snapshot_schedule_projection::NullableNumber,
    snapshot_today_document::{TodayDocumentError, schedule_source_update},
};

/// Distinguish reviewed policy absence from every retryable operational outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectionalFareUnavailableReason {
    GenerationRace,
    InvalidRequest,
    InvalidSource,
    Policy,
    UpstreamUnavailable,
}

/// Hold one complete public service outcome after the fare read has settled.
#[derive(Clone, Copy, Debug)]
pub enum HeldDirectionalFare<'a> {
    Catalog {
        catalog: &'a FareCatalog,
        default_rates: Option<&'a FareDefaultRates>,
    },
    NoFare {
        default_rates: Option<&'a FareDefaultRates>,
        no_fare: &'a FareNoFare,
    },
    Unavailable(DirectionalFareUnavailableReason),
}

/// Retain only complete validated source bytes for later document assembly.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedDirectionalFareSource {
    json: Vec<u8>,
}

impl ProjectedDirectionalFareSource {
    /// Borrow the complete fare source envelope.
    pub fn json(&self) -> &[u8] {
        &self.json
    }

    /// Transfer the validated source bytes to a higher document producer.
    pub fn into_json(self) -> Vec<u8> {
        self.json
    }
}

/// Reject malformed held values and retryable service failures without publishing absence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectionalFareSourceError {
    InvalidDate,
    InvalidDefaultRate,
    InvalidNumber,
    InvalidObservedAt,
    NumberFormatting,
    OperationalUnavailable,
    SourceTimestamp(TodayDocumentError),
}

/// Produce one exact public fare source without performing service or provider I/O.
pub fn project_directional_fare_source(
    held: HeldDirectionalFare<'_>,
    observed_at_millis: i64,
    mut source_offset_minutes: impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<ProjectedDirectionalFareSource, DirectionalFareSourceError> {
    let observed_at =
        ecmascript_iso(observed_at_millis).ok_or(DirectionalFareSourceError::InvalidObservedAt)?;
    let mut output = Vec::new();
    // reviewed policy absence is the only stable unavailable fare publication
    if matches!(
        held,
        HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy)
    ) {
        output.extend_from_slice(br#"{"outcome":"authoritatively-unavailable","observedAt":"#);
        push_json_string(&mut output, &observed_at);
        output.extend_from_slice(br#","reason":"not-published","sourceUpdatedAt":null}"#);
        return Ok(ProjectedDirectionalFareSource { json: output });
    }
    // operational failures must fail the fill so a later attempt can retry
    if matches!(held, HeldDirectionalFare::Unavailable(_)) {
        return Err(DirectionalFareSourceError::OperationalUnavailable);
    }
    let freshness = match held {
        HeldDirectionalFare::Catalog { catalog, .. } => &catalog.freshness,
        HeldDirectionalFare::NoFare { no_fare, .. } => &no_fare.freshness,
        HeldDirectionalFare::Unavailable(_) => unreachable!("unavailable outcomes return above"),
    };
    validate_held_fare(held)?;
    let source_updated_at = schedule_source_update(
        Some(NullableNumber::Number(freshness.fetched_at)),
        &mut source_offset_minutes,
    )
    .map_err(DirectionalFareSourceError::SourceTimestamp)?;
    output.extend_from_slice(br#"{"outcome":"value","observedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":"#);
    push_nullable_string(&mut output, source_updated_at.as_deref());
    output.extend_from_slice(br#","value":{"#);
    match held {
        HeldDirectionalFare::Catalog {
            catalog,
            default_rates,
        } => {
            output.extend_from_slice(br#""catalog":"#);
            push_catalog(&mut output, catalog)?;
            // optional enrichment is absent rather than serialized as null
            if let Some(default_rates) = default_rates {
                output.extend_from_slice(br#","defaultRates":"#);
                push_default_rates(&mut output, default_rates)?;
            }
            output.extend_from_slice(br#","state":"current"}"#);
        }
        HeldDirectionalFare::NoFare {
            default_rates,
            no_fare,
        } => {
            // the TypeScript spread inserts optional rates before the no-fare record
            if let Some(default_rates) = default_rates {
                output.extend_from_slice(br#""defaultRates":"#);
                push_default_rates(&mut output, default_rates)?;
                output.push(b',');
            }
            output.extend_from_slice(br#""noFare":"#);
            push_no_fare(&mut output, no_fare)?;
            output.extend_from_slice(br#","state":"no-fare"}"#);
        }
        HeldDirectionalFare::Unavailable(_) => unreachable!("unavailable outcomes return above"),
    }
    output.push(b'}');
    Ok(ProjectedDirectionalFareSource { json: output })
}

/// Validate every real and date that the public snapshot validator requires.
fn validate_held_fare(held: HeldDirectionalFare<'_>) -> Result<(), DirectionalFareSourceError> {
    match held {
        HeldDirectionalFare::Catalog {
            catalog,
            default_rates,
        } => {
            validate_freshness(&catalog.freshness)?;
            validate_request(&catalog.request)?;
            // every catalog row must remain a finite public number
            for fare in &catalog.fares {
                validate_line_item(fare)?;
            }
            // validate enrichment only when the property exists
            if let Some(default_rates) = default_rates {
                validate_default_rates(default_rates)?;
            }
        }
        HeldDirectionalFare::NoFare {
            default_rates,
            no_fare,
        } => {
            validate_freshness(&no_fare.freshness)?;
            validate_request(&no_fare.request)?;
            // validate enrichment only when the property exists
            if let Some(default_rates) = default_rates {
                validate_default_rates(default_rates)?;
            }
        }
        HeldDirectionalFare::Unavailable(_) => {}
    }
    Ok(())
}

/// Validate one public line item without inventing provider policy constraints.
fn validate_line_item(fare: &FareLineItem) -> Result<(), DirectionalFareSourceError> {
    // the public schema permits negative and fractional finite provider values
    if !fare.amount.is_finite() || !fare.id.is_finite() {
        return Err(DirectionalFareSourceError::InvalidNumber);
    }
    Ok(())
}

/// Validate one freshness record exactly as the public snapshot boundary does.
fn validate_freshness(value: &FareFreshness) -> Result<(), DirectionalFareSourceError> {
    // fetchedAt remains numeric even when it cannot become a JavaScript Date
    if !value.fetched_at.is_finite() {
        return Err(DirectionalFareSourceError::InvalidNumber);
    }
    if !is_valid_iso_date(&value.valid_from) || !is_valid_iso_date(&value.valid_through) {
        return Err(DirectionalFareSourceError::InvalidDate);
    }
    Ok(())
}

/// Validate one fare request while retaining empty IDs and either round-trip flag.
fn validate_request(value: &FareTripRequest) -> Result<(), DirectionalFareSourceError> {
    // only the date has a narrower public schema than its generated string type
    if !is_valid_iso_date(&value.trip_date) {
        return Err(DirectionalFareSourceError::InvalidDate);
    }
    Ok(())
}

/// Validate both fixed categories and all present directional rates.
fn validate_default_rates(value: &FareDefaultRates) -> Result<(), DirectionalFareSourceError> {
    validate_default_comparison(&value.passenger)?;
    validate_default_comparison(&value.standard_vehicle)
}

/// Validate nullable directions without converting absence into zero.
fn validate_default_comparison(
    value: &FareDefaultRateComparison,
) -> Result<(), DirectionalFareSourceError> {
    // each direction is independently nullable
    if let Some(rate) = value.one_way.as_ref() {
        validate_default_rate(rate)?;
    }
    if let Some(rate) = value.round_trip.as_ref() {
        validate_default_rate(rate)?;
    }
    Ok(())
}

/// Enforce the existing nonnegative and exact no-fare zero invariants.
fn validate_default_rate(value: &FareDefaultRate) -> Result<(), DirectionalFareSourceError> {
    validate_freshness(&value.freshness)?;
    // no-fare rates are exactly zero while other states remain nonnegative
    if !value.amount.is_finite()
        || value.amount < 0.0
        || value.state.as_str() == "no-fare" && value.amount != 0.0
    {
        return Err(DirectionalFareSourceError::InvalidDefaultRate);
    }
    Ok(())
}

/// Append one complete catalog in the producer's stable property order.
fn push_catalog(
    output: &mut Vec<u8>,
    catalog: &FareCatalog,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"collectionDescription":"#);
    push_nullable_string(output, catalog.collection_description.as_deref());
    output.extend_from_slice(br#","fares":["#);
    // retain provider row order through the public catalog
    for (index, fare) in catalog.fares.iter().enumerate() {
        // delimit only subsequent catalog entries
        if index != 0 {
            output.push(b',');
        }
        push_line_item(output, fare)?;
    }
    output.extend_from_slice(br#"],"freshness":"#);
    push_freshness(output, &catalog.freshness)?;
    output.extend_from_slice(br#","kind":"#);
    push_json_string(output, catalog.kind.as_str());
    output.extend_from_slice(br#","request":"#);
    push_request(output, &catalog.request);
    output.push(b'}');
    Ok(())
}

/// Append one catalog line item without changing numeric sign or fraction.
fn push_line_item(
    output: &mut Vec<u8>,
    fare: &FareLineItem,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"amount":"#);
    push_number(output, fare.amount)?;
    output.extend_from_slice(br#","category":"#);
    push_json_string(output, &fare.category);
    output.extend_from_slice(br#","directionIndependent":"#);
    push_bool(output, fare.direction_independent);
    output.extend_from_slice(br#","id":"#);
    push_number(output, fare.id)?;
    output.extend_from_slice(br#","label":"#);
    push_json_string(output, &fare.label);
    output.push(b'}');
    Ok(())
}

/// Append one source freshness record in the actual producer order.
fn push_freshness(
    output: &mut Vec<u8>,
    value: &FareFreshness,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"fetchedAt":"#);
    push_number(output, value.fetched_at)?;
    output.extend_from_slice(br#","policyVersion":"#);
    push_json_string(output, &value.policy_version);
    output.extend_from_slice(br#","sourceCacheFlushDate":"#);
    push_nullable_string(output, value.source_cache_flush_date.as_deref());
    output.extend_from_slice(br#","validFrom":"#);
    push_json_string(output, &value.valid_from);
    output.extend_from_slice(br#","validThrough":"#);
    push_json_string(output, &value.valid_through);
    output.push(b'}');
    Ok(())
}

/// Append one exact route/date request in loader construction order.
fn push_request(output: &mut Vec<u8>, value: &FareTripRequest) {
    output.extend_from_slice(br#"{"arrivingTerminalId":"#);
    push_json_string(output, &value.arriving_terminal_id);
    output.extend_from_slice(br#","departingTerminalId":"#);
    push_json_string(output, &value.departing_terminal_id);
    output.extend_from_slice(br#","roundTrip":"#);
    push_bool(output, value.round_trip);
    output.extend_from_slice(br#","tripDate":"#);
    push_json_string(output, &value.trip_date);
    output.push(b'}');
}

/// Append both fixed default-rate categories.
fn push_default_rates(
    output: &mut Vec<u8>,
    value: &FareDefaultRates,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"passenger":"#);
    push_default_comparison(output, &value.passenger)?;
    output.extend_from_slice(br#","standardVehicle":"#);
    push_default_comparison(output, &value.standard_vehicle)?;
    output.push(b'}');
    Ok(())
}

/// Append nullable one-way and round-trip values without collapsing directions.
fn push_default_comparison(
    output: &mut Vec<u8>,
    value: &FareDefaultRateComparison,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"oneWay":"#);
    push_nullable_default_rate(output, value.one_way.as_ref())?;
    output.extend_from_slice(br#","roundTrip":"#);
    push_nullable_default_rate(output, value.round_trip.as_ref())?;
    output.push(b'}');
    Ok(())
}

/// Append one nullable default rate.
fn push_nullable_default_rate(
    output: &mut Vec<u8>,
    value: Option<&FareDefaultRate>,
) -> Result<(), DirectionalFareSourceError> {
    match value {
        Some(value) => push_default_rate(output, value),
        None => {
            output.extend_from_slice(b"null");
            Ok(())
        }
    }
}

/// Append one valid public default rate.
fn push_default_rate(
    output: &mut Vec<u8>,
    value: &FareDefaultRate,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"amount":"#);
    push_number(output, value.amount)?;
    output.extend_from_slice(br#","freshness":"#);
    push_freshness(output, &value.freshness)?;
    output.extend_from_slice(br#","state":"#);
    push_json_string(output, value.state.as_str());
    output.push(b'}');
    Ok(())
}

/// Append one authoritative no-fare result.
fn push_no_fare(
    output: &mut Vec<u8>,
    value: &FareNoFare,
) -> Result<(), DirectionalFareSourceError> {
    output.extend_from_slice(br#"{"freshness":"#);
    push_freshness(output, &value.freshness)?;
    output.extend_from_slice(br#","kind":"#);
    push_json_string(output, value.kind.as_str());
    output.extend_from_slice(br#","message":"#);
    push_nullable_string(output, value.message.as_deref());
    output.extend_from_slice(br#","request":"#);
    push_request(output, &value.request);
    output.extend_from_slice(br#","sourceUrl":"#);
    push_nullable_string(output, value.source_url.as_deref());
    output.push(b'}');
    Ok(())
}

/// Append one finite ECMAScript number.
fn push_number(output: &mut Vec<u8>, value: f64) -> Result<(), DirectionalFareSourceError> {
    // validation rejects nonfinite values before serialization
    if !value.is_finite() {
        return Err(DirectionalFareSourceError::InvalidNumber);
    }
    let value = js_number_text::number_to_string(value)
        .map_err(|_| DirectionalFareSourceError::NumberFormatting)?;
    output.extend_from_slice(value.as_str().as_bytes());
    Ok(())
}

/// Append one nullable string value.
fn push_nullable_string(output: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(value) => push_json_string(output, value),
        None => output.extend_from_slice(b"null"),
    }
}

/// Append one JSON boolean.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    output.extend_from_slice(if value { b"true" } else { b"false" });
}
