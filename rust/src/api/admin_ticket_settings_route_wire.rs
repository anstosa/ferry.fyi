//! connect owner ticket-settings handlers to exact ordinary API response bytes.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_ticket_settings::{
        AdminTicketLookupSettings, AdminTicketSettingsApiEnvelope, AdminTicketSettingsEffects,
        AdminTicketSettingsResponse, AdminTicketSettingsResponseBody,
        AdminTicketSettingsResponseMetadata, handle_get_admin_ticket_settings_with_status,
        handle_put_admin_ticket_settings_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};
use crate::http::admin_typed_confirmation::AdminTypedConfirmationBody;

/// distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminTicketSettingsReadMethod {
    Get,
    Head,
}

impl AdminTicketSettingsReadMethod {
    /// return the exact shared-sender method token.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain private metadata and one complete serialized representation.
pub struct AdminTicketSettingsWireResponse {
    pub metadata: AdminTicketSettingsResponseMetadata,
    representation: Vec<u8>,
}

impl AdminTicketSettingsWireResponse {
    /// lend the source response bytes even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong validators, length, freshness, and implicit HEAD behavior.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: AdminTicketSettingsReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// apply the same buffered sender without conditional-read semantics for PUT.
    pub fn plan_put<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("PUT", freshness)
    }

    /// finalize one already-buffered representation.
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
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// execute the owner-authorized settings read and finalize its response bytes.
pub async fn read_admin_ticket_settings_route<E: AdminTicketSettingsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminTicketSettingsWireResponse, ScheduleWireError> {
    encode_admin_ticket_settings_response(
        handle_get_admin_ticket_settings_with_status(authorizer, user, status, effects).await,
    )
}

/// execute one confirmed settings replacement and finalize its response bytes.
pub async fn put_admin_ticket_settings_route<E: AdminTicketSettingsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminTicketSettingsWireResponse, ScheduleWireError> {
    encode_admin_ticket_settings_response(
        handle_put_admin_ticket_settings_with_status(authorizer, user, body, status, effects).await,
    )
}

/// serialize one selected route or shared-error response without repeating effects.
pub fn encode_admin_ticket_settings_response(
    response: AdminTicketSettingsResponse,
) -> Result<AdminTicketSettingsWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match response.envelope {
        AdminTicketSettingsApiEnvelope::Route { body, wsf_status } => {
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
                object.field("body", |writer| write_body(writer, &body))
            })?;
        }
        AdminTicketSettingsApiEnvelope::ErrorHandler { body, wsf_status } => {
            writer.object(|object| {
                object.field("body", |writer| write_body(writer, &body))?;
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
            })?;
        }
    }
    Ok(AdminTicketSettingsWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// write one canonical settings projection or fixed public error.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminTicketSettingsResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminTicketSettingsResponseBody::Settings(settings) => write_settings(writer, settings),
        AdminTicketSettingsResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    }
}

/// preserve the ticket-settings constructor and registry order.
fn write_settings(
    writer: &mut ScheduleJsonWriter,
    settings: &AdminTicketLookupSettings,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("cacheTtlSeconds", settings.cache_ttl_seconds)?;
        object.string(
            "selectedUserAgentProfile",
            settings.selected_user_agent_profile.as_str(),
        )?;
        object.field("userAgentProfiles", |writer| {
            writer.array(settings.user_agent_profiles(), |writer, profile| {
                writer.object(|object| {
                    object.string("id", profile.id.as_str())?;
                    object.string("label", &profile.label)?;
                    object.string("userAgent", &profile.user_agent)
                })
            })
        })
    })
}

#[cfg(test)]
#[path = "admin_ticket_settings_route_wire_tests.rs"]
mod tests;
