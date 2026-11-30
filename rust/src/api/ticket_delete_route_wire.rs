//! Serialize the existing scoped ticket-delete response without inventing a body for 204.

use crate::http::{
    buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
    ticket_delete::{TicketDeleteApiEnvelope, TicketDeleteResponse, TicketDeleteResponseMetadata},
};

/// Preserve absent-body success and the private error metadata independently.
pub struct TicketDeleteWireResponse {
    pub metadata: TicketDeleteResponseMetadata,
    representation: Option<Vec<u8>>,
}

impl TicketDeleteWireResponse {
    /// Preserve the distinction between a missing body and a zero-length representation.
    pub fn representation(&self) -> Option<&[u8]> {
        self.representation.as_deref()
    }

    /// Apply the ordinary DELETE sender without GET freshness semantics.
    pub fn plan_delete<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "DELETE",
                status: self.metadata.status,
                body: self.representation(),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Write only the selected route/error envelope and never resample status.
pub fn encode_ticket_delete_response(
    response: &TicketDeleteResponse,
) -> Result<TicketDeleteWireResponse, ScheduleWireError> {
    let representation = match response.envelope {
        TicketDeleteApiEnvelope::NoBody => None,
        TicketDeleteApiEnvelope::Route { wsf_status, body } => {
            let mut writer = ScheduleJsonWriter::new();
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
                object.field("body", |writer| {
                    writer.object(|object| object.string("error", body.value()))
                })
            })?;
            Some(writer.finish())
        }
        TicketDeleteApiEnvelope::ErrorHandler { body, wsf_status } => {
            let mut writer = ScheduleJsonWriter::new();
            writer.object(|object| {
                object.field("body", |writer| {
                    writer.object(|object| object.string("error", body.value()))
                })?;
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
            })?;
            Some(writer.finish())
        }
    };
    Ok(TicketDeleteWireResponse {
        metadata: response.metadata.clone(),
        representation,
    })
}
