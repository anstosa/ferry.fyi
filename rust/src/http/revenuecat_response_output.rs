//! Deliver already-selected RevenueCat webhook responses to the held HTTP output adapter.

use super::{
    buffered_response::{BufferedResponse, plan_buffered},
    buffered_response_writer::{
        BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
    },
    cache::CacheHeaders,
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
    ingress_webhook_handoff::{IngressWebhookFailure, IngressWebhookRefusal},
    rate_limit::Draft8Headers,
    revenuecat_route_bridge::RevenueCatWebhookAcknowledgement,
};

const CONTENT_TYPE: &str = "application/json; charset=utf-8";
const ACKNOWLEDGED_NEW: &[u8] = br#"{"duplicate":false,"received":true}"#;
const ACKNOWLEDGED_DUPLICATE: &[u8] = br#"{"duplicate":true,"received":true}"#;

/// outer response fields already selected before the raw webhook route.
#[derive(Clone, Copy)]
pub struct RevenueCatResponseHeaders<'headers> {
    pub cache: CacheHeaders,
    pub strict_transport_security: Option<&'headers str>,
    pub rate: Option<&'headers Draft8Headers>,
}

/// retain an ordinary parser refusal when this raw route has no response metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevenueCatRefusalOutput {
    Written,
    Pending(IngressWebhookRefusal),
}

/// An unreceived result is not a successful controller acknowledgement.
#[derive(Debug, Eq, PartialEq)]
pub enum RevenueCatAcknowledgementOutputError<E> {
    NotReceived,
    Sink(E),
}

/// write one already-selected successful acknowledgement.
pub fn write_revenuecat_acknowledgement<S: BufferedResponseSink>(
    acknowledgement: RevenueCatWebhookAcknowledgement,
    headers: RevenueCatResponseHeaders<'_>,
    sink: &mut S,
) -> Result<(), RevenueCatAcknowledgementOutputError<S::Error>> {
    // the existing controller emits only successful received acknowledgements
    if !acknowledgement.received {
        return Err(RevenueCatAcknowledgementOutputError::NotReceived);
    }
    let body = if acknowledgement.duplicate {
        ACKNOWLEDGED_DUPLICATE
    } else {
        ACKNOWLEDGED_NEW
    };
    write_json_response(200, body, headers, sink)
        .map_err(RevenueCatAcknowledgementOutputError::Sink)
}

/// serialize a raw refusal only for the held webhook owner
pub(super) fn write_revenuecat_refusal<S: BufferedResponseSink>(
    refusal: IngressWebhookRefusal,
    headers: RevenueCatResponseHeaders<'_>,
    sink: &mut S,
) -> Result<RevenueCatRefusalOutput, S::Error> {
    let IngressWebhookFailure::Route(rejection) = refusal.failure else {
        return Ok(RevenueCatRefusalOutput::Pending(refusal));
    };
    let Some((status, error)) = rejection.raw_response() else {
        return Ok(RevenueCatRefusalOutput::Pending(refusal));
    };
    let body = rejection_body(error);
    write_json_response(status, &body, headers, sink)?;
    Ok(RevenueCatRefusalOutput::Written)
}

/// render the fixed route error in the controller's one-field object shape.
fn rejection_body(error: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(error.len() + br#"{"error":""}"#.len());
    body.extend_from_slice(br#"{"error":""#);
    body.extend_from_slice(error.as_bytes());
    body.extend_from_slice(br#""}"#);
    body
}

/// apply the existing strong-etag and buffered response owners once.
fn write_json_response<S: BufferedResponseSink>(
    status: u16,
    body: &[u8],
    headers: RevenueCatResponseHeaders<'_>,
    sink: &mut S,
) -> Result<(), S::Error> {
    let plan = plan_buffered(
        BufferedResponse {
            method: "POST",
            status,
            body: Some(body),
            entity: ResponseEntity::default(),
            freshness: Freshness::default(),
            transfer_encoding_present: false,
            generate_strong_etag: true,
        },
        legacy_entity_tag_digest,
    );
    write_buffered_response(
        sink,
        BufferedResponseHeaders {
            cache: headers.cache,
            allow_origin: None,
            strict_transport_security: headers.strict_transport_security,
            vary_append: &[],
            rate: headers.rate.as_slice(),
            nested_rate: &[],
            retry_after: None,
            www_authenticate: None,
            robots: None,
            content_disposition: None,
            content_type: Some(CONTENT_TYPE),
            x_content_type_options: None,
            additional: &[],
        },
        plan,
    )
}

#[cfg(test)]
#[path = "revenuecat_response_output_tests.rs"]
mod tests;
