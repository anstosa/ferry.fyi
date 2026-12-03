//! Emit guarded native refusals without entering authentication or route effects.

use std::io::Write as _;

use crate::ssr::snapshot_scalars::push_json_string;

use super::{
    body_policy::{
        NativeWireFailure,
        native_checkin_policy::{AUTOMATIC_CHECKIN_SCHEMA_VERSION, AutomaticCheckinOutcome},
    },
    buffered_response::{BufferedResponse, plan_buffered},
    buffered_response_writer::{
        BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
    },
    cache::CachePolicy,
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
    ingress_body_error::EarlyBodyError,
    native_ingress_gate::{NativeGateCode, NativeGateRefusal},
};

const CONTENT_TYPE: &str = "application/json; charset=utf-8";
const ROBOTS: &str = "noindex, noarchive";

/// Preserve a body error owned by another response boundary without touching the sink.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEarlyBodyResponseOutput {
    Written,
    Handoff(EarlyBodyError),
}

/// Keep a physical output failure separate from the already selected native refusal.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeGateResponseOutputError<E> {
    Sink(E),
}

/// Write one router guard refusal with its already selected endpoint envelope.
pub(super) fn write_native_gate_refusal<S: BufferedResponseSink>(
    method: &str,
    refusal: NativeGateRefusal,
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<(), NativeGateResponseOutputError<S::Error>> {
    // retain the candidate or body-free envelope chosen before authentication
    let body = match refusal.code {
        NativeGateCode::CandidateOutcome(outcome) => encode_candidate(outcome),
        NativeGateCode::NativeError(error) => encode_native_error(error),
    };
    write_native_refusal(
        method,
        refusal.status,
        &body,
        freshness,
        strict_transport_security,
        sink,
    )
}

/// Write only a native parser refusal and return every other early owner unchanged.
pub(super) fn write_native_early_body_refusal<S: BufferedResponseSink>(
    method: &str,
    error: EarlyBodyError,
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<NativeEarlyBodyResponseOutput, NativeGateResponseOutputError<S::Error>> {
    // no ordinary or outer failure can acquire the isolated native sender
    let failure = match error {
        EarlyBodyError::Native(failure) => failure,
        other => return Ok(NativeEarlyBodyResponseOutput::Handoff(other)),
    };
    // preserve the parser's existing status and endpoint-specific envelope
    let (status, body) = match failure {
        NativeWireFailure::Candidate { status, outcome } => (status, encode_candidate(outcome)),
        NativeWireFailure::Native { status, error } => (status, encode_native_error(error)),
    };
    write_native_refusal(
        method,
        status,
        &body,
        freshness,
        strict_transport_security,
        sink,
    )?;
    Ok(NativeEarlyBodyResponseOutput::Written)
}

/// Serialize one detail-free body-free native error in source field order.
fn encode_native_error(error: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(112);
    body.extend_from_slice(b"{\"error\":");
    push_json_string(&mut body, error);
    body.extend_from_slice(b",\"schemaVersion\":");
    push_number(&mut body, AUTOMATIC_CHECKIN_SCHEMA_VERSION);
    body.extend_from_slice(b",\"serverPolicyGeneration\":null}");
    body
}

/// Serialize one pre-authentication candidate refusal in source field order.
fn encode_candidate(outcome: AutomaticCheckinOutcome) -> Vec<u8> {
    let mut body = Vec::with_capacity(176);
    body.extend_from_slice(b"{\"credited\":false,\"disposition\":");
    push_json_string(&mut body, candidate_disposition(outcome));
    body.extend_from_slice(b",\"outcome\":");
    push_json_string(&mut body, outcome.as_str());
    body.extend_from_slice(b",\"schemaVersion\":");
    push_number(&mut body, AUTOMATIC_CHECKIN_SCHEMA_VERSION);
    body.extend_from_slice(b",\"serverPolicyGeneration\":null}");
    body
}

/// Select the existing retryable candidate outcomes without inspecting request data.
const fn candidate_disposition(outcome: AutomaticCheckinOutcome) -> &'static str {
    // only the three source outcomes permit a retry disposition
    if matches!(
        outcome,
        AutomaticCheckinOutcome::HistoryWarming
            | AutomaticCheckinOutcome::RateLimited
            | AutomaticCheckinOutcome::TemporarilyUnavailable
    ) {
        "retryable"
    } else {
        "final"
    }
}

/// Append one canonical integer without a temporary string.
fn push_number(body: &mut Vec<u8>, value: impl std::fmt::Display) {
    write!(body, "{value}").expect("writing an integer to Vec cannot fail");
}

/// Apply the isolated native metadata and buffered entity plan exactly once.
fn write_native_refusal<S: BufferedResponseSink>(
    method: &str,
    status: u16,
    body: &[u8],
    freshness: Freshness<'_>,
    strict_transport_security: Option<&str>,
    sink: &mut S,
) -> Result<(), NativeGateResponseOutputError<S::Error>> {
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
            www_authenticate: None,
            robots: Some(ROBOTS),
            content_disposition: None,
            content_type: Some(CONTENT_TYPE),
            x_content_type_options: None,
            additional: &[],
        },
        plan,
    )
    .map_err(NativeGateResponseOutputError::Sink)
}

#[cfg(test)]
#[path = "native_gate_response_output_tests.rs"]
mod tests;
