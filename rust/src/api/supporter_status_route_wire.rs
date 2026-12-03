//! Encode authenticated supporter status decisions through the ordinary API sender.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
    supporter_status_route::{
        SupporterReconcileResult, SupporterSource, SupporterStatus, SupporterStatusApiEnvelope,
        SupporterStatusEffects, SupporterStatusResponse, SupporterStatusResponseBody,
        SupporterStatusResponseMetadata, handle_get_supporter_with_status,
        handle_post_supporter_reconcile_with_status,
    },
};

#[path = "supporter_status_route_wire_generated.rs"]
mod generated;

pub use generated::SUPPORTER_STATUS_WIRE_SOURCE_SHA256;

use generated::{
    CHECKOUT_AVAILABILITY_FIELDS, ERROR_ENVELOPE_FIELDS, NORMAL_ENVELOPE_FIELDS, RECONCILE_FIELDS,
    SOURCE_FIELDS, STATUS_FIELDS,
};

/// Distinguish transmitted GET bytes from Express-compatible implicit HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterStatusReadMethod {
    Get,
    Head,
}

impl SupporterStatusReadMethod {
    /// Return the method token used by the shared buffered sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// Sample mutable WSF status only after all authenticated supporter effects settle.
pub trait SupporterStatusRouteStatusPort {
    /// Return the final ordinary API status object for this response.
    fn wsf_status(&mut self) -> WsfStatus;
}

/// Keep exact private metadata and one complete serialized representation together.
pub struct SupporterStatusWireResponse {
    pub metadata: SupporterStatusResponseMetadata,
    representation: Vec<u8>,
}

impl SupporterStatusWireResponse {
    /// Lend the complete representation even when HEAD later suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply GET or implicit HEAD validators without changing representation metadata.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: SupporterStatusReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// Apply the same buffered sender to the POST reconcile response.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// Finalize one prepared representation through the shared strong-ETag policy.
    fn plan<'body, 'request>(
        &'body self,
        method: &'static str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity {
                    etag: None,
                    last_modified_ms: None,
                },
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Run one authenticated status read and sample WSF status at the final send boundary.
pub async fn get_supporter_status_wire<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<SupporterStatusWireResponse, ScheduleWireError>
where
    E: SupporterStatusEffects,
    S: SupporterStatusRouteStatusPort,
{
    let response = handle_get_supporter_with_status(user, effects, || status.wsf_status()).await;
    encode_supporter_status_response(&response)
}

/// Run one authenticated reconciliation and sample status after any fallback read settles.
pub async fn reconcile_supporter_status_wire<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<SupporterStatusWireResponse, ScheduleWireError>
where
    E: SupporterStatusEffects,
    S: SupporterStatusRouteStatusPort,
{
    let response =
        handle_post_supporter_reconcile_with_status(user, effects, || status.wsf_status()).await;
    encode_supporter_status_response(&response)
}

/// Serialize one existing route or common-error decision without re-running effects.
pub fn encode_supporter_status_response(
    response: &SupporterStatusResponse,
) -> Result<SupporterStatusWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        SupporterStatusApiEnvelope::Route { wsf_status, body } => {
            write_route_envelope(&mut writer, *wsf_status, body)?;
        }
        SupporterStatusApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, body)?;
        }
    }
    Ok(SupporterStatusWireResponse {
        metadata: response.metadata.clone(),
        representation: writer.finish(),
    })
}

/// Preserve the ordinary wrapper's WSF-status-first insertion order.
fn write_route_envelope(
    writer: &mut ScheduleJsonWriter,
    wsf_status: WsfStatus,
    body: &SupporterStatusResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(NORMAL_ENVELOPE_FIELDS[0], |writer| {
            write_wsf_status(writer, wsf_status)
        })?;
        object.field(NORMAL_ENVELOPE_FIELDS[1], |writer| {
            write_response_body(writer, body)
        })
    })
}

/// Preserve the shared error handler's body-first insertion order.
fn write_error_envelope(
    writer: &mut ScheduleJsonWriter,
    wsf_status: WsfStatus,
    body: &SupporterStatusResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(ERROR_ENVELOPE_FIELDS[0], |writer| {
            write_response_body(writer, body)
        })?;
        object.field(ERROR_ENVELOPE_FIELDS[1], |writer| {
            write_wsf_status(writer, wsf_status)
        })
    })
}

/// Write the exact status, reconciliation, or fixed public error union.
fn write_response_body(
    writer: &mut ScheduleJsonWriter,
    body: &SupporterStatusResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        SupporterStatusResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
        SupporterStatusResponseBody::Reconcile(result) => write_reconcile_result(writer, result),
        SupporterStatusResponseBody::Status(status) => write_supporter_status(writer, status),
    }
}

/// Preserve the controller's status-before-verification reconciliation object.
fn write_reconcile_result(
    writer: &mut ScheduleJsonWriter,
    result: &SupporterReconcileResult,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(RECONCILE_FIELDS[0], |writer| {
            write_supporter_status(writer, &result.status)
        })?;
        object.string(RECONCILE_FIELDS[1], result.verification.as_str())
    })
}

/// Preserve the full status constructor order instead of the Rust struct declaration order.
pub(super) fn write_supporter_status(
    writer: &mut ScheduleJsonWriter,
    status: &SupporterStatus,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean(STATUS_FIELDS[0], status.active)?;
        nullable_string(object, STATUS_FIELDS[1], status.active_until.as_deref())?;
        object.boolean(STATUS_FIELDS[2], status.ads_enabled)?;
        object.string(STATUS_FIELDS[3], &status.app_user_id)?;
        object.field(STATUS_FIELDS[4], |writer| {
            writer.object(|checkout| {
                checkout.boolean(
                    CHECKOUT_AVAILABILITY_FIELDS[0],
                    status.checkout_availability.android,
                )?;
                checkout.boolean(
                    CHECKOUT_AVAILABILITY_FIELDS[1],
                    status.checkout_availability.ios,
                )?;
                checkout.boolean(
                    CHECKOUT_AVAILABILITY_FIELDS[2],
                    status.checkout_availability.web,
                )
            })
        })?;
        nullable_string(object, STATUS_FIELDS[5], status.degraded_code.as_deref())?;
        nullable_string(
            object,
            STATUS_FIELDS[6],
            status.last_reconciled_at.as_deref(),
        )?;
        nullable_string(object, STATUS_FIELDS[7], status.last_verified_at.as_deref())?;
        object.string(STATUS_FIELDS[8], status.lifecycle_state.as_str())?;
        object.boolean(STATUS_FIELDS[9], status.resolved)?;
        object.string(STATUS_FIELDS[10], &status.revision)?;
        object.field(STATUS_FIELDS[11], |writer| {
            writer.array(&status.sources, write_supporter_source)
        })?;
        object.boolean(STATUS_FIELDS[12], status.supporter_badge_visible)
    })
}

/// Preserve one runtime-projection source constructor including its required null.
fn write_supporter_source(
    writer: &mut ScheduleJsonWriter,
    source: &SupporterSource,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        nullable_string(object, SOURCE_FIELDS[0], source.active_until.as_deref())?;
        object.string(SOURCE_FIELDS[1], source.lifecycle_state.as_str())?;
        object.string(SOURCE_FIELDS[2], source.plan_interval.as_str())?;
        object.string(SOURCE_FIELDS[3], &source.product_identifier)?;
        object.string(SOURCE_FIELDS[4], source.store.as_str())?;
        object.boolean(SOURCE_FIELDS[5], source.will_renew)
    })
}

/// Write one required-null string without conflating absence and empty text.
fn nullable_string(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.string(key, value),
        None => object.null(key),
    }
}

#[cfg(test)]
#[path = "supporter_status_route_wire_tests.rs"]
mod tests;
