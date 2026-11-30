//! exact ticket read bytes through the ordinary buffered sender

use crate::{
    contract::{WsfStatus, generated_tickets::Ticket},
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
    tickets::{
        TicketApiEnvelope, TicketLookupUnavailableBody, TicketResponse, TicketResponseBody,
        TicketResponseMetadata,
    },
};

/// distinguish GET transmission from implicit Express HEAD suppression
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TicketReadMethod {
    Get,
    Head,
}

impl TicketReadMethod {
    /// return the method token consumed by the shared sender
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain exact metadata and one serialized sensitive response
pub struct TicketReadWireResponse {
    metadata: TicketResponseMetadata,
    representation: Vec<u8>,
}

impl TicketReadWireResponse {
    /// return the existing ticket response metadata
    pub const fn metadata(&self) -> &TicketResponseMetadata {
        &self.metadata
    }

    /// lend bytes retained for GET and HEAD metadata
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong ETag conditional read content length and HEAD policy once
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: TicketReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.token(),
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

/// encode one controller decision with its exact wrapper order
pub(super) fn encode_ticket_response(
    response: &TicketResponse,
) -> Result<TicketReadWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        TicketApiEnvelope::Route { wsf_status, body } => {
            write_route_envelope(&mut writer, *wsf_status, body)?;
        }
        TicketApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, body)?;
        }
    }
    Ok(TicketReadWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// preserve ordinary wrapper status-first insertion order
fn write_route_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    body: &TicketResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
        object.field("body", |writer| write_ticket_body(writer, body))
    })
}

/// preserve shared error-handler body-first insertion order
fn write_error_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    body: &TicketResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("body", |writer| write_ticket_body(writer, body))?;
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))
    })
}

/// encode the selected ticket body without untyped reparsing
fn write_ticket_body(
    writer: &mut ScheduleJsonWriter,
    body: &TicketResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        TicketResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
        TicketResponseBody::Ticket(ticket) => write_ticket(writer, ticket),
        TicketResponseBody::Unavailable(unavailable) => write_unavailable(writer, unavailable),
    }
}

/// preserve provider ticket keys before route-owned source freshness
fn write_ticket(writer: &mut ScheduleJsonWriter, ticket: &Ticket) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("description", &ticket.description)?;
        // undefined expiration is omitted from JSON.stringify output
        if let Some(expiration_date) = ticket.expiration_date {
            object.number("expirationDate", expiration_date)?;
        }
        object.string("id", &ticket.id)?;
        object.string("name", &ticket.name)?;
        object.string("plu", &ticket.plu)?;
        object.string("price", &ticket.price)?;
        object.string("status", &ticket.status)?;
        object.number("usesRemaining", ticket.uses_remaining)?;
        write_optional_nullable_number(object, "sourceUpdatedAt", ticket.source_updated_at)
    })
}

/// preserve safe upstream error order and omit undefined status
fn write_unavailable(
    writer: &mut ScheduleJsonWriter,
    unavailable: &TicketLookupUnavailableBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("error", unavailable.error)?;
        object.string("message", &unavailable.message)?;
        // undefined error status is absent rather than null
        if let Some(status) = unavailable.status {
            object.number("status", status)?;
        }
        Ok(())
    })
}

/// distinguish omitted undefined explicit null and numeric fields
fn write_optional_nullable_number(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<Option<f64>>,
) -> Result<(), ScheduleWireError> {
    match value {
        None => Ok(()),
        Some(None) => object.null(key),
        Some(Some(value)) => object.number(key, value),
    }
}

#[cfg(test)]
#[path = "ticket_read_route_wire_tests.rs"]
mod tests;
