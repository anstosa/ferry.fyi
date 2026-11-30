//! emit validated native route reports through the buffered HTTP owner.

use std::io::Write as _;

use crate::ssr::snapshot_scalars::push_json_string;

use super::{
    body_policy::native_checkin_policy::{
        AUTOMATIC_CHECKIN_SCHEMA_VERSION, AutomaticCheckinOutcome,
    },
    buffered_response::{BufferedResponse, plan_buffered},
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderOperation as Operation,
        BufferedHeaderValue as Value, BufferedResponseHeaders, BufferedResponseSink,
        write_buffered_response,
    },
    cache::CachePolicy,
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
    native_access::{
        NativeAccessCode, NativeAccessRefusal,
        candidate::{NativeCandidateDispatch, NativeCandidateDispatchOutcome},
        config::NativeConfigDispatchReport,
        revoke::NativeRevokeDispatch,
        status::NativeStatusDispatchReport,
    },
    native_candidate_response::{NativeCandidateDisposition, ValidatedNativeCandidateResponse},
    native_configuration::{AutomaticNativeConfiguration, AutomaticTerminalRegion},
    native_policy_status::{
        NativePolicyStatusHttpBody, NativePolicyStatusHttpResponse, ValidatedNativePolicyStatus,
    },
    rate_limit::Draft8Headers,
};

const CONTENT_TYPE: &str = "application/json; charset=utf-8";
const ROBOTS: &str = "noindex, noarchive";
const MAX_SAFE_GENERATION: u64 = (1 << 53) - 1;

/// reject invalid numeric reports before installing any response metadata
#[derive(Debug, PartialEq, Eq)]
pub enum NativeReportOutputError<E> {
    InvalidReport,
    Sink(E),
}

/// project an exact JavaScript safe unsigned integer without silent coercion
fn checked_generation(value: f64) -> Option<u64> {
    // validate before converting the float to an integer
    if value.is_finite()
        && value.fract() == 0.0
        && value >= 0.0
        && value <= MAX_SAFE_GENERATION as f64
    {
        Some(value as u64)
    } else {
        None
    }
}

/// preserve null while rejecting an invalid supplied generation
fn checked_optional_generation(value: Option<f64>) -> Option<Option<u64>> {
    match value {
        Some(value) => checked_generation(value).map(Some),
        None => Some(None),
    }
}

/// project an exact positive uint32 retry hint
fn checked_retry(value: f64) -> Option<u32> {
    checked_generation(value)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value != 0)
}

/// write one complete selected config report.
pub fn write_native_config_read<S: BufferedResponseSink>(
    report: NativeConfigDispatchReport,
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<(), NativeReportOutputError<S::Error>> {
    let (result, rate_headers) = report.into_parts();
    match result {
        Ok(success) => {
            let body = encode_config(&success.config);
            write_native_response(
                ("GET", success.status()),
                &body,
                &rate_headers,
                freshness,
                strict_transport_security,
                false,
                sink,
            )
        }
        Err(refusal) => write_native_refusal(
            "GET",
            refusal,
            &rate_headers,
            freshness,
            strict_transport_security,
            sink,
        ),
    }
}

/// write one complete selected status report.
pub fn write_native_status_read<S: BufferedResponseSink>(
    report: NativeStatusDispatchReport,
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<(), NativeReportOutputError<S::Error>> {
    let (result, rate_headers) = report.into_parts();
    match result {
        Ok(NativePolicyStatusHttpResponse {
            status,
            body: NativePolicyStatusHttpBody::Status(body),
        }) => {
            let body = encode_status(body).ok_or(NativeReportOutputError::InvalidReport)?;
            write_native_response(
                ("GET", status),
                &body,
                &rate_headers,
                freshness,
                strict_transport_security,
                false,
                sink,
            )
        }
        Ok(NativePolicyStatusHttpResponse {
            status,
            body: NativePolicyStatusHttpBody::Failure(failure),
        }) => {
            // refuse malformed numeric metadata before reaching the output sink
            if failure.schema_version != AUTOMATIC_CHECKIN_SCHEMA_VERSION {
                return Err(NativeReportOutputError::InvalidReport);
            }
            let generation = checked_optional_generation(failure.server_policy_generation)
                .ok_or(NativeReportOutputError::InvalidReport)?;
            write_native_response(
                ("GET", status),
                &encode_native_error(failure.error(), failure.schema_version, generation),
                &rate_headers,
                freshness,
                strict_transport_security,
                false,
                sink,
            )
        }
        Err(refusal) => write_native_refusal(
            "GET",
            refusal,
            &rate_headers,
            freshness,
            strict_transport_security,
            sink,
        ),
    }
}

/// write a selected revoke report without retrying its committed effect.
pub fn write_native_revoke<S: BufferedResponseSink>(
    report: NativeRevokeDispatch,
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<(), NativeReportOutputError<S::Error>> {
    let (result, rate_headers) = report.into_parts();
    match result {
        Ok(success) => {
            // a report must retain the validated generation and canonical schema
            if success.server_policy_generation > MAX_SAFE_GENERATION
                || success.schema_version != AUTOMATIC_CHECKIN_SCHEMA_VERSION
            {
                return Err(NativeReportOutputError::InvalidReport);
            }
            let mut body = Vec::with_capacity(96);
            body.extend_from_slice(b"{\"revoked\":true,\"schemaVersion\":");
            push_number(&mut body, success.schema_version);
            body.extend_from_slice(b",\"serverPolicyGeneration\":");
            push_number(&mut body, success.server_policy_generation);
            body.push(b'}');
            write_native_response(
                ("DELETE", success.status()),
                &body,
                &rate_headers,
                freshness,
                strict_transport_security,
                false,
                sink,
            )
        }
        Err(refusal) => write_native_refusal(
            "DELETE",
            refusal,
            &rate_headers,
            freshness,
            strict_transport_security,
            sink,
        ),
    }
}

/// write selected candidate output and return an unowned dispatch without emitting.
pub fn write_native_candidate<S: BufferedResponseSink>(
    report: NativeCandidateDispatch,
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<Option<NativeCandidateDispatch>, NativeReportOutputError<S::Error>> {
    // only canonical selected reports can be consumed by the HTTP sender
    match report.into_outcome() {
        NativeCandidateDispatchOutcome::UnownedBody(body) => {
            return Ok(Some(NativeCandidateDispatch::unowned(body)));
        }
        NativeCandidateDispatchOutcome::InvalidBody(refusal) => {
            write_native_refusal(
                "POST",
                refusal,
                &[None, None, None, None],
                freshness,
                strict_transport_security,
                sink,
            )?;
        }
        NativeCandidateDispatchOutcome::AccessDenied {
            refusal,
            rate_headers,
        } => {
            write_native_refusal(
                "POST",
                refusal,
                &rate_headers,
                freshness,
                strict_transport_security,
                sink,
            )?;
        }
        NativeCandidateDispatchOutcome::Handled {
            response,
            rate_headers,
        } => {
            write_native_response(
                ("POST", response.status),
                &encode_candidate(response.body).ok_or(NativeReportOutputError::InvalidReport)?,
                &rate_headers,
                freshness,
                strict_transport_security,
                false,
                sink,
            )?;
        }
    }
    Ok(None)
}

/// append the nullable generation without a floating point or string representation.
fn push_generation(body: &mut Vec<u8>, generation: Option<u64>) {
    match generation {
        Some(value) => push_number(body, value),
        None => body.extend_from_slice(b"null"),
    }
}

/// serialize the detail-free native error envelope.
fn encode_native_error(error: &str, schema: u32, generation: Option<u64>) -> Vec<u8> {
    let mut body = Vec::with_capacity(112);
    body.extend_from_slice(b"{\"error\":");
    push_json_string(&mut body, error);
    body.extend_from_slice(b",\"schemaVersion\":");
    push_number(&mut body, schema);
    body.extend_from_slice(b",\"serverPolicyGeneration\":");
    push_generation(&mut body, generation);
    body.push(b'}');
    body
}

/// serialize the validated receipt envelope in the service's field order.
fn encode_candidate(candidate: ValidatedNativeCandidateResponse) -> Option<Vec<u8>> {
    let generation = checked_optional_generation(candidate.server_policy_generation)?;
    // each emitted response must retain the canonical schema
    if candidate.schema_version != AUTOMATIC_CHECKIN_SCHEMA_VERSION {
        return None;
    }
    let mut body = Vec::with_capacity(176);
    body.extend_from_slice(b"{\"credited\":");
    push_boolean(&mut body, candidate.credited);
    body.extend_from_slice(b",\"disposition\":");
    push_json_string(&mut body, candidate.disposition.as_str());
    body.extend_from_slice(b",\"outcome\":");
    push_json_string(&mut body, candidate.outcome.as_str());
    // the validated retry hint is an optional positive integer
    if let Some(seconds) = candidate.retry_after_seconds {
        body.extend_from_slice(b",\"retryAfterSeconds\":");
        push_number(&mut body, checked_retry(seconds)?);
    }
    body.extend_from_slice(b",\"schemaVersion\":");
    push_number(&mut body, candidate.schema_version);
    body.extend_from_slice(b",\"serverPolicyGeneration\":");
    push_generation(&mut body, generation);
    body.push(b'}');
    Some(body)
}

/// retain the selected denial envelope and only its reached limiter headers.
fn write_native_refusal<S: BufferedResponseSink>(
    method: &str,
    refusal: NativeAccessRefusal,
    rates: &[Option<Draft8Headers>; 4],
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<(), NativeReportOutputError<S::Error>> {
    let generation = refusal.server_policy_generation;
    // reject a report that cannot represent the source's safe public generation
    if generation.is_some_and(|value| value > MAX_SAFE_GENERATION) {
        return Err(NativeReportOutputError::InvalidReport);
    }
    let body = match refusal.code {
        NativeAccessCode::Candidate(outcome) => {
            let disposition = if matches!(
                outcome,
                AutomaticCheckinOutcome::HistoryWarming
                    | AutomaticCheckinOutcome::RateLimited
                    | AutomaticCheckinOutcome::TemporarilyUnavailable
            ) {
                NativeCandidateDisposition::Retryable
            } else {
                NativeCandidateDisposition::Final
            };
            encode_candidate(ValidatedNativeCandidateResponse {
                credited: false,
                disposition,
                outcome,
                retry_after_seconds: None,
                schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
                server_policy_generation: generation.map(|value| value as f64),
            })
            .ok_or(NativeReportOutputError::InvalidReport)?
        }
        NativeAccessCode::NativeOutcome(outcome) => encode_native_error(
            outcome.as_str(),
            AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            generation,
        ),
        NativeAccessCode::NativeInternalError => encode_native_error(
            "internal_error",
            AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            generation,
        ),
    };
    write_native_response(
        (method, refusal.status),
        &body,
        rates,
        freshness,
        strict_transport_security,
        refusal.bearer_challenge,
        sink,
    )
}

/// serialize the shared native config property order.
fn encode_config(config: &AutomaticNativeConfiguration<'_>) -> Vec<u8> {
    let mut body =
        Vec::with_capacity(512_usize.saturating_add(config.regions.len().saturating_mul(160)));
    body.extend_from_slice(b"{\"configGeneration\":");
    push_number(&mut body, config.config_generation);
    body.extend_from_slice(b",\"contentHash\":");
    push_json_string(&mut body, &config.content_hash);
    body.extend_from_slice(b",\"detectors\":{\"terminalEnabled\":");
    push_boolean(&mut body, config.detectors.terminal_enabled);
    body.extend_from_slice(b",\"vesselEnabled\":");
    push_boolean(&mut body, config.detectors.vessel_enabled);
    body.extend_from_slice(b"},\"generatedAtMs\":");
    push_number(&mut body, config.generated_at_ms);
    body.extend_from_slice(b",\"parameters\":{\"candidateRetentionMs\":");
    push_number(&mut body, config.parameters.candidate_retention_ms);
    body.extend_from_slice(b",\"fleetContextMaxAgeMs\":");
    push_number(&mut body, config.parameters.fleet_context_max_age_ms);
    body.extend_from_slice(b",\"futureToleranceMs\":");
    push_number(&mut body, config.parameters.future_tolerance_ms);
    body.extend_from_slice(b",\"maxLocationAccuracyMillimeters\":");
    push_number(
        &mut body,
        config.parameters.max_location_accuracy_millimeters,
    );
    body.extend_from_slice(b",\"maxPendingCandidates\":");
    push_number(&mut body, config.parameters.max_pending_candidates);
    body.extend_from_slice(b"},\"regions\":[");
    // retain the already-validated terminal ordering without an intermediate value tree
    for (index, region) in config.regions.iter().enumerate() {
        // later regions require exactly one array separator
        if index != 0 {
            body.push(b',');
        }
        push_region(&mut body, region);
    }
    body.extend_from_slice(b"],\"schemaVersion\":");
    push_number(&mut body, config.schema_version);
    body.extend_from_slice(b",\"serverPolicyGeneration\":");
    push_number(&mut body, config.server_policy_generation);
    body.extend_from_slice(b",\"serverTimeMs\":");
    push_number(&mut body, config.server_time_ms);
    body.extend_from_slice(b",\"urls\":{\"candidates\":");
    push_json_string(&mut body, &config.urls.candidates);
    body.extend_from_slice(b",\"config\":");
    push_json_string(&mut body, &config.urls.config);
    body.extend_from_slice(b",\"enrollment\":");
    push_json_string(&mut body, &config.urls.enrollment);
    body.extend_from_slice(b",\"status\":");
    push_json_string(&mut body, &config.urls.status);
    body.extend_from_slice(b"}}");
    body
}

/// serialize one validated region in shared contract order.
fn push_region(body: &mut Vec<u8>, region: &AutomaticTerminalRegion<'_>) {
    body.extend_from_slice(b"{\"configGeneration\":");
    push_number(body, region.config_generation);
    body.extend_from_slice(b",\"latitudeE7\":");
    push_number(body, region.latitude_e7);
    body.extend_from_slice(b",\"longitudeE7\":");
    push_number(body, region.longitude_e7);
    body.extend_from_slice(b",\"radiusMillimeters\":");
    push_number(body, region.radius_millimeters);
    body.extend_from_slice(b",\"terminalId\":");
    push_json_string(body, &region.terminal_id);
    body.push(b'}');
}

/// serialize the shared native status property order.
fn encode_status(status: ValidatedNativePolicyStatus) -> Option<Vec<u8>> {
    let generation = checked_generation(status.server_policy_generation)?;
    // status output must retain the canonical schema
    if status.schema_version != AUTOMATIC_CHECKIN_SCHEMA_VERSION {
        return None;
    }
    let mut body = Vec::with_capacity(192);
    body.extend_from_slice(b"{\"automaticEnabled\":");
    push_boolean(&mut body, status.automatic_enabled);
    body.extend_from_slice(b",\"credentialExpiryBucket\":");
    push_json_string(&mut body, status.credential_expiry_bucket.as_str());
    body.extend_from_slice(b",\"rotateRecommended\":");
    push_boolean(&mut body, status.rotate_recommended);
    body.extend_from_slice(b",\"schemaVersion\":");
    push_number(&mut body, status.schema_version);
    body.extend_from_slice(b",\"serverPolicyGeneration\":");
    push_number(&mut body, generation);
    body.push(b'}');
    Some(body)
}

/// append one integer without a temporary string.
fn push_number(body: &mut Vec<u8>, value: impl std::fmt::Display) {
    write!(body, "{value}").expect("writing an integer to Vec cannot fail");
}

/// append one json boolean without allocation.
fn push_boolean(body: &mut Vec<u8>, value: bool) {
    body.extend_from_slice(if value { b"true" } else { b"false" });
}

/// project one ordered rate-limit append.
fn rate_limit_operation(rate: Option<&Draft8Headers>) -> Option<Operation<'_>> {
    rate.map(|rate| Operation::Append(Name::RateLimit, Value::Text(&rate.rate_limit)))
}

/// project one ordered rate-limit policy append.
fn rate_policy_operation(rate: Option<&Draft8Headers>) -> Option<Operation<'_>> {
    rate.map(|rate| Operation::Append(Name::RateLimitPolicy, Value::Text(&rate.policy)))
}

/// project only a reached blocking delay.
fn retry_operation(rate: Option<&Draft8Headers>) -> Option<Operation<'_>> {
    rate.and_then(|rate| {
        rate.retry_after
            .map(|seconds| Operation::Set(Name::RetryAfter, Value::Seconds(seconds)))
    })
}

/// apply native metadata and the buffered entity plan once.
fn write_native_response<S: BufferedResponseSink>(
    (method, status): (&str, u16),
    body: &[u8],
    rate_headers: &[Option<Draft8Headers>; 4],
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    bearer_challenge: bool,
    sink: &mut S,
) -> Result<(), NativeReportOutputError<S::Error>> {
    let rates = rate_headers.each_ref().map(Option::as_ref);
    let additional = [
        rate_limit_operation(rates[0]),
        rate_policy_operation(rates[0]),
        retry_operation(rates[0]),
        rate_limit_operation(rates[1]),
        rate_policy_operation(rates[1]),
        retry_operation(rates[1]),
        rate_limit_operation(rates[2]),
        rate_policy_operation(rates[2]),
        retry_operation(rates[2]),
        rate_limit_operation(rates[3]),
        rate_policy_operation(rates[3]),
        retry_operation(rates[3]),
    ];
    let plan = plan_buffered(
        BufferedResponse {
            method,
            status,
            body: Some(body),
            entity: ResponseEntity::default(),
            freshness,
            transfer_encoding_present: false,
            generate_strong_etag: true,
        },
        legacy_entity_tag_digest,
    );
    write_buffered_response(
        sink,
        BufferedResponseHeaders {
            cache: CachePolicy::Live.headers(),
            allow_origin: None,
            strict_transport_security,
            vary_append: &[],
            rate: &[],
            nested_rate: &[],
            retry_after: None,
            www_authenticate: bearer_challenge.then_some("Bearer"),
            robots: Some(ROBOTS),
            content_disposition: None,
            content_type: Some(CONTENT_TYPE),
            x_content_type_options: None,
            additional: &additional,
        },
        plan,
    )
    .map_err(NativeReportOutputError::Sink)
}

#[cfg(test)]
#[path = "native_read_response_output_tests.rs"]
mod tests;
