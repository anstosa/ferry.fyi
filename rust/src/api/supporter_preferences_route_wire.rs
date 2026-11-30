//! Connect a decoded preference update to the existing subject-scoped status service.

use js_json_text::{Json, Kind};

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
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
    supporter_preferences::{
        SupporterPreferenceField, SupporterPreferencesApiEnvelope, SupporterPreferencesEffects,
        SupporterPreferencesInput, SupporterPreferencesResponse, SupporterPreferencesResponseBody,
        SupporterPreferencesResponseMetadata, handle_put_supporter_preferences_with_status,
    },
    supporter_status_route_wire::write_supporter_status,
};

/// Keep the exact private route metadata and complete JSON representation together.
pub struct SupporterPreferencesWireResponse {
    pub metadata: SupporterPreferencesResponseMetadata,
    representation: Vec<u8>,
}

impl SupporterPreferencesWireResponse {
    /// Lend the exact response representation to the transport.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply the shared buffered PUT sender and strong ETag policy.
    pub fn plan_put<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "PUT",
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Project only the source boolean field from the already-decoded JSON representation.
pub async fn update_supporter_preferences_wire<E: SupporterPreferencesEffects, J: Json>(
    user: &AuthorizedUser<'_>,
    json: &J,
    root: Option<J::Node>,
    status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> Result<SupporterPreferencesWireResponse, ScheduleWireError> {
    let ads_enabled = root
        .filter(|node| matches!(json.kind(*node), Kind::Object))
        .and_then(|node| json.field(node, "adsEnabled"))
        .map_or(SupporterPreferenceField::Missing, |node| {
            match json.kind(node) {
                Kind::Bool(value) => SupporterPreferenceField::Boolean(value),
                _ => SupporterPreferenceField::Other,
            }
        });
    let response = handle_put_supporter_preferences_with_status(
        user,
        SupporterPreferencesInput { ads_enabled },
        status,
        effects,
    )
    .await;
    encode_supporter_preferences_response(&response)
}

/// Use the same status writer as GET and reconcile rather than duplicating the contract.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &SupporterPreferencesResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        SupporterPreferencesResponseBody::Status(status) => write_supporter_status(writer, status),
        SupporterPreferencesResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    }
}

/// Preserve the ordinary controller or shared-error envelope order.
pub fn encode_supporter_preferences_response(
    response: &SupporterPreferencesResponse,
) -> Result<SupporterPreferencesWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match &response.envelope {
        SupporterPreferencesApiEnvelope::Route { wsf_status, body } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
            object.field("body", |writer| write_body(writer, body))
        }
        SupporterPreferencesApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_body(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
        }
    })?;
    Ok(SupporterPreferencesWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}
