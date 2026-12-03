//! connect owner ad configuration handlers to exact GET, HEAD, and PUT bytes.

use crate::{
    contract::{WsfStatus, generated_ads::AdConfiguration},
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_ad_configuration_routes::{
        AdminAdConfigurationEffects, AdminAdConfigurationEnvelope, AdminAdConfigurationMetadata,
        AdminAdConfigurationResponse, AdminAdConfigurationResponseBody,
        handle_get_admin_ad_configuration, handle_put_admin_ad_global,
        handle_put_admin_ad_placement,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminAdConfigurationReadMethod {
    Get,
    Head,
}

impl AdminAdConfigurationReadMethod {
    /// return the exact shared-sender method token.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain owner metadata and one complete serialized representation.
pub struct AdminAdConfigurationWireResponse {
    pub metadata: AdminAdConfigurationMetadata,
    representation: Vec<u8>,
}

impl AdminAdConfigurationWireResponse {
    /// lend source bytes even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong validators, length, freshness, and implicit HEAD behavior.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: AdminAdConfigurationReadMethod,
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

/// execute the owner configuration read and finalize its response bytes.
pub async fn read_admin_ad_configuration_route<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
    encode_admin_ad_configuration_response(
        handle_get_admin_ad_configuration(authorizer, user, status, effects).await,
    )
}

/// execute the confirmed global replacement and finalize its response bytes.
pub async fn put_admin_ad_global_route<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
    encode_admin_ad_configuration_response(
        handle_put_admin_ad_global(authorizer, user, body, status, effects).await,
    )
}

/// execute the confirmed placement replacement and finalize its response bytes.
pub async fn put_admin_ad_placement_route<E: AdminAdConfigurationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    placement_key: &str,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
    encode_admin_ad_configuration_response(
        handle_put_admin_ad_placement(authorizer, user, placement_key, body, status, effects).await,
    )
}

/// serialize one selected route or shared-error outcome without repeating effects.
pub fn encode_admin_ad_configuration_response(
    response: AdminAdConfigurationResponse,
) -> Result<AdminAdConfigurationWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match response.envelope {
        AdminAdConfigurationEnvelope::Route { body, wsf_status } => {
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
                object.field("body", |writer| write_body(writer, &body))
            })?;
        }
        AdminAdConfigurationEnvelope::ErrorHandler { body, wsf_status } => {
            writer.object(|object| {
                object.field("body", |writer| write_body(writer, &body))?;
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
            })?;
        }
    }
    Ok(AdminAdConfigurationWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// write one canonical configuration or fixed public error.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminAdConfigurationResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminAdConfigurationResponseBody::Configuration(configuration) => {
            write_configuration(writer, configuration)
        }
        AdminAdConfigurationResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    }
}

/// preserve the configuration constructor and placement array order.
fn write_configuration(
    writer: &mut ScheduleJsonWriter,
    configuration: &AdConfiguration,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("adsEnabled", configuration.ads_enabled)?;
        object.field("placements", |writer| {
            writer.array(&configuration.placements, |writer, placement| {
                writer.object(|object| {
                    object.string("advertiserName", &placement.advertiser_name)?;
                    object.field("arrivalTerminalId", |writer| {
                        write_nullable_string(writer, placement.arrival_terminal_id.as_deref())
                    })?;
                    object.string("body", &placement.body)?;
                    object.field("departureTerminalId", |writer| {
                        write_nullable_string(writer, placement.departure_terminal_id.as_deref())
                    })?;
                    object.boolean("enabled", placement.enabled)?;
                    object.string("headline", &placement.headline)?;
                    object.string("key", &placement.key)?;
                    object.string("slot", placement.slot.as_str())?;
                    object.string("targetUrl", &placement.target_url)
                })
            })
        })
    })
}

/// write a present string or explicit null.
fn write_nullable_string(
    writer: &mut ScheduleJsonWriter,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => writer.string(value),
        None => writer.null(),
    }
}

#[cfg(test)]
#[path = "admin_ad_configuration_route_wire_tests.rs"]
mod tests;
