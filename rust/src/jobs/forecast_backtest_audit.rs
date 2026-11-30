//! canonical backtest audit bytes and digest projection from actual prepared estimator inputs

use super::{
    forecast_backtest_history::BacktestCrossing,
    forecast_demand_shock_history::DemandShockRouteId,
    forecast_historical_sample_preparation::{
        ForecastHistoricalAuditId, ForecastHistoricalAuditIdRef, ForecastHistoricalAuditRef,
    },
    forecast_worker_input::ForecastWorkerRouteIdRef,
};
use crate::ssr::snapshot_scalars::push_json_string;

/// retain formatting and provider failures at the backtest audit boundary
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastBacktestDigestError<E> {
    Number(js_number_text::Error),
    MismatchedTarget,
    Digest(E),
}

/// append javascript string interpolation for a source numeric value
fn number_text(output: &mut Vec<u8>, value: f64) -> Result<(), js_number_text::Error> {
    output.extend_from_slice(js_number_text::number_to_string(value)?.as_str().as_bytes());
    Ok(())
}

/// append a source route identity as used by Array.join, rather than JSON.stringify
fn route_text(
    output: &mut Vec<u8>,
    value: &DemandShockRouteId,
) -> Result<(), js_number_text::Error> {
    match value {
        DemandShockRouteId::Text(value) => {
            output.extend_from_slice(value.as_bytes());
            Ok(())
        }
        DemandShockRouteId::Int4(value) => number_text(output, f64::from(*value)),
    }
}

/// fingerprint the exact selected typed row values and selected order
pub fn comparable_history_bytes<'a>(
    rows: impl IntoIterator<Item = &'a BacktestCrossing>,
) -> Result<Vec<u8>, js_number_text::Error> {
    let mut output = Vec::new();
    // preserve all row separators without allocating strings for each numeric field
    for (index, row) in rows.into_iter().enumerate() {
        // Array.join emits separators only between elements
        if index != 0 {
            output.push(b'|');
        }
        match &row.id {
            ForecastHistoricalAuditId::Null => {}
            ForecastHistoricalAuditId::Number(value) => number_text(&mut output, *value)?,
            ForecastHistoricalAuditId::Text(value) => output.extend_from_slice(value.as_bytes()),
        }
        let crossing = &row.demand_shock;
        output.push(b':');
        route_text(&mut output, &crossing.departure_id)?;
        output.push(b':');
        route_text(&mut output, &crossing.arrival_id)?;
        output.push(b':');
        number_text(&mut output, crossing.departure_time)?;
        output.push(b':');
        number_text(&mut output, crossing.total_capacity)?;
        output.push(b':');
        number_text(&mut output, crossing.drive_up_capacity)?;
        output.push(b':');
        // a null reservable capacity produces an empty joined field
        if let Some(value) = crossing.reservable_capacity {
            number_text(&mut output, value)?;
        }
    }
    Ok(output)
}

/// digest the exact comparable selection with the supplied approved sha256 owner
pub fn get_comparable_history_digest<'a, E>(
    rows: impl IntoIterator<Item = &'a BacktestCrossing>,
    sha256: impl FnOnce(&[u8]) -> Result<[u8; 32], E>,
) -> Result<String, ForecastBacktestDigestError<E>> {
    let bytes = comparable_history_bytes(rows).map_err(ForecastBacktestDigestError::Number)?;
    sha256(&bytes)
        .map(digest_hex)
        .map_err(ForecastBacktestDigestError::Digest)
}

/// write one javascript JSON scalar without allocating an intermediate string
fn number(output: &mut Vec<u8>, value: f64) -> Result<(), js_number_text::Error> {
    // JSON.stringify maps every nonfinite number to null
    if !value.is_finite() {
        output.extend_from_slice(b"null");
    } else {
        output.extend_from_slice(js_number_text::number_to_string(value)?.as_str().as_bytes());
    }
    Ok(())
}

/// preserve explicit nulls from the prepared database observation
fn nullable_number(output: &mut Vec<u8>, value: Option<f64>) -> Result<(), js_number_text::Error> {
    match value {
        Some(value) => number(output, value),
        None => {
            output.extend_from_slice(b"null");
            Ok(())
        }
    }
}

/// preserve the source route identity's original numeric or textual shape
fn route_id(
    output: &mut Vec<u8>,
    value: ForecastWorkerRouteIdRef<'_>,
) -> Result<(), js_number_text::Error> {
    match value {
        ForecastWorkerRouteIdRef::Int4(value) => number(output, f64::from(value)),
        ForecastWorkerRouteIdRef::Text(value) => {
            push_json_string(output, value);
            Ok(())
        }
    }
}

/// preserve an audited sample or target identifier without coercing numeric strings
fn identity(
    output: &mut Vec<u8>,
    value: ForecastHistoricalAuditIdRef<'_>,
) -> Result<(), js_number_text::Error> {
    match value {
        ForecastHistoricalAuditIdRef::Null => {
            output.extend_from_slice(b"null");
            Ok(())
        }
        ForecastHistoricalAuditIdRef::Number(value) => number(output, value),
        ForecastHistoricalAuditIdRef::Text(value) => {
            push_json_string(output, value);
            Ok(())
        }
    }
}

/// one projection of the already paired sample fields with no owned string or array
struct AuditSample<'a> {
    arrival_id: ForecastWorkerRouteIdRef<'a>,
    departure_id: ForecastWorkerRouteIdRef<'a>,
    departure_time: f64,
    drive_up_capacity: Option<f64>,
    id: ForecastHistoricalAuditIdRef<'a>,
    normalized_drive_up_capacity: f64,
    normalized_reservable_capacity: f64,
    reservable_capacity: Option<f64>,
    total_capacity: Option<f64>,
    weight: f64,
}

/// write the actual estimator sample in canonical TypeScript insertion order
fn sample_bytes(
    output: &mut Vec<u8>,
    sample: AuditSample<'_>,
) -> Result<(), js_number_text::Error> {
    output.extend_from_slice(b"{\"arrivalId\":");
    route_id(output, sample.arrival_id)?;
    output.extend_from_slice(b",\"departureId\":");
    route_id(output, sample.departure_id)?;
    output.extend_from_slice(b",\"departureTime\":");
    number(output, sample.departure_time)?;
    output.extend_from_slice(b",\"driveUpCapacity\":");
    nullable_number(output, sample.drive_up_capacity)?;
    output.extend_from_slice(b",\"id\":");
    identity(output, sample.id)?;
    output.extend_from_slice(b",\"normalizedDriveUpCapacity\":");
    number(output, sample.normalized_drive_up_capacity)?;
    output.extend_from_slice(b",\"normalizedReservableCapacity\":");
    number(output, sample.normalized_reservable_capacity)?;
    output.extend_from_slice(b",\"reservableCapacity\":");
    nullable_number(output, sample.reservable_capacity)?;
    output.extend_from_slice(b",\"totalCapacity\":");
    nullable_number(output, sample.total_capacity)?;
    output.extend_from_slice(b",\"weight\":");
    number(output, sample.weight)?;
    output.push(b'}');
    Ok(())
}

/// borrow the source audit header while streaming exact samples
struct AuditHeader<'a> {
    arrival_id: ForecastWorkerRouteIdRef<'a>,
    as_of: f64,
    departure_id: ForecastWorkerRouteIdRef<'a>,
    target_capacity: f64,
    target_departure_time: f64,
    source_target_departure_time: f64,
    target_id: ForecastHistoricalAuditIdRef<'a>,
}

/// serialize the audit callback and appended target identity in one output vector
fn audit_bytes<'a>(
    header: AuditHeader<'a>,
    samples: impl Iterator<Item = AuditSample<'a>>,
) -> Result<Vec<u8>, js_number_text::Error> {
    let mut output = Vec::new();
    output.extend_from_slice(b"{\"arrivalId\":");
    route_id(&mut output, header.arrival_id)?;
    output.extend_from_slice(b",\"asOf\":");
    number(&mut output, header.as_of)?;
    output.extend_from_slice(b",\"departureId\":");
    route_id(&mut output, header.departure_id)?;
    output.extend_from_slice(b",\"samples\":[");
    // preserve every prepared occurrence and its order without copying sample data
    for (index, sample) in samples.enumerate() {
        // insert separators only between actual samples
        if index != 0 {
            output.push(b',');
        }
        sample_bytes(&mut output, sample)?;
    }
    output.extend_from_slice(b"],\"targetCapacity\":");
    number(&mut output, header.target_capacity)?;
    output.extend_from_slice(b",\"targetDepartureTime\":");
    number(&mut output, header.target_departure_time)?;
    output.extend_from_slice(b",\"targetId\":");
    // the backtest script uses the exact pair and departure time for a nullish target id
    if matches!(header.target_id, ForecastHistoricalAuditIdRef::Null) {
        let time = js_number_text::number_to_string(header.source_target_departure_time)?;
        let fallback = format!(
            "{}-{}-{}",
            route_label(header.departure_id),
            route_label(header.arrival_id),
            time.as_str()
        );
        push_json_string(&mut output, &fallback);
    } else {
        identity(&mut output, header.target_id)?;
    }
    output.push(b'}');
    Ok(output)
}

/// borrow text or render an int4 identity as the source's pair interpolation
fn route_label(route: ForecastWorkerRouteIdRef<'_>) -> std::borrow::Cow<'_, str> {
    match route {
        ForecastWorkerRouteIdRef::Int4(value) => std::borrow::Cow::Owned(value.to_string()),
        ForecastWorkerRouteIdRef::Text(value) => std::borrow::Cow::Borrowed(value),
    }
}

/// retain the exact target model identity shape rather than coercing DB int4 fields
fn target_route_id(value: &DemandShockRouteId) -> ForecastWorkerRouteIdRef<'_> {
    match value {
        DemandShockRouteId::Int4(value) => ForecastWorkerRouteIdRef::Int4(*value),
        DemandShockRouteId::Text(value) => ForecastWorkerRouteIdRef::Text(value),
    }
}

/// borrow the target row's original optional id representation
fn target_audit_id(value: &ForecastHistoricalAuditId) -> ForecastHistoricalAuditIdRef<'_> {
    match value {
        ForecastHistoricalAuditId::Null => ForecastHistoricalAuditIdRef::Null,
        ForecastHistoricalAuditId::Number(value) => ForecastHistoricalAuditIdRef::Number(*value),
        ForecastHistoricalAuditId::Text(value) => ForecastHistoricalAuditIdRef::Text(value),
    }
}

/// encode the exact actual estimator input captured by the existing preparation owner
pub fn backtest_estimator_input_bytes<'a>(
    audit: &'a ForecastHistoricalAuditRef<'a>,
    target: &'a BacktestCrossing,
) -> Result<Vec<u8>, ForecastBacktestDigestError<core::convert::Infallible>> {
    let arrival_id = target_route_id(&target.demand_shock.arrival_id);
    let departure_id = target_route_id(&target.demand_shock.departure_id);
    // refuse a target whose route identity or audited capacity does not bind to this invocation
    if route_label(arrival_id) != audit.arrival_id()
        || route_label(departure_id) != audit.departure_id()
        || target.demand_shock.total_capacity.to_bits() != audit.target_capacity().to_bits()
        || (target.demand_shock.departure_time * 1000.0).to_bits()
            != (audit.target_departure_time() * 1000.0).to_bits()
    {
        return Err(ForecastBacktestDigestError::MismatchedTarget);
    }
    let header = AuditHeader {
        arrival_id,
        as_of: audit.as_of(),
        departure_id,
        target_capacity: audit.target_capacity(),
        target_departure_time: audit.target_departure_time(),
        source_target_departure_time: target.demand_shock.departure_time,
        target_id: target_audit_id(&target.id),
    };
    audit_bytes(
        header,
        audit.samples().map(|sample| AuditSample {
            arrival_id: sample.arrival_id(),
            departure_id: sample.departure_id(),
            departure_time: sample.departure_time(),
            drive_up_capacity: sample.drive_up_capacity(),
            id: sample.id(),
            normalized_drive_up_capacity: sample.normalized_drive_up_capacity(),
            normalized_reservable_capacity: sample.normalized_reservable_capacity(),
            reservable_capacity: sample.reservable_capacity(),
            total_capacity: sample.total_capacity(),
            weight: sample.weight(),
        }),
    )
    .map_err(ForecastBacktestDigestError::Number)
}

/// emit the canonical lowercase hex representation of the provider's SHA-256 output
pub(super) fn digest_hex(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    // emit each byte in network order with exactly two lowercase hexadecimal digits
    for byte in digest {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 15)]));
    }
    output
}

/// invoke only the supplied approved SHA-256 owner on the actual canonical bytes
pub fn get_backtest_estimator_input_digest<'a, E>(
    audit: &'a ForecastHistoricalAuditRef<'a>,
    target: &'a BacktestCrossing,
    sha256: impl FnOnce(&[u8]) -> Result<[u8; 32], E>,
) -> Result<String, ForecastBacktestDigestError<E>> {
    let bytes = backtest_estimator_input_bytes(audit, target).map_err(|error| match error {
        ForecastBacktestDigestError::Number(error) => ForecastBacktestDigestError::Number(error),
        ForecastBacktestDigestError::MismatchedTarget => {
            ForecastBacktestDigestError::MismatchedTarget
        }
        ForecastBacktestDigestError::Digest(never) => match never {},
    })?;
    sha256(&bytes)
        .map(digest_hex)
        .map_err(ForecastBacktestDigestError::Digest)
}

#[cfg(test)]
#[path = "forecast_backtest_audit_tests.rs"]
mod tests;
