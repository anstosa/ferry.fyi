//! connect owner terminal-location handlers to exact ordinary API response bytes.

use crate::{
    contract::{AdminTerminalLocation, TerminalPoint, WsfStatus},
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
    admin_terminal_locations::{
        AdminTerminalLocationEffects, AdminTerminalLocationsApiEnvelope,
        AdminTerminalLocationsHttpResponse, AdminTerminalLocationsResponseBody,
        AdminTerminalLocationsResponseMetadata, handle_get_admin_terminal_locations_with_status,
        handle_put_admin_terminal_locations_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminTerminalLocationsReadMethod {
    Get,
    Head,
}

impl AdminTerminalLocationsReadMethod {
    /// return the exact shared-sender method token.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain private metadata and one complete serialized representation.
pub struct AdminTerminalLocationsWireResponse {
    pub metadata: AdminTerminalLocationsResponseMetadata,
    representation: Vec<u8>,
}

impl AdminTerminalLocationsWireResponse {
    /// lend the source response bytes even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong validators, length, freshness, and implicit HEAD behavior.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: AdminTerminalLocationsReadMethod,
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

/// execute the owner-authorized terminal list and finalize its response bytes.
pub async fn read_admin_terminal_locations_route<E: AdminTerminalLocationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminTerminalLocationsWireResponse, ScheduleWireError> {
    encode_admin_terminal_locations_response(
        handle_get_admin_terminal_locations_with_status(authorizer, user, status, effects).await,
    )
}

/// execute one confirmed point replacement and finalize its response bytes.
pub async fn put_admin_terminal_locations_route<E: AdminTerminalLocationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    terminal_id: &str,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminTerminalLocationsWireResponse, ScheduleWireError> {
    encode_admin_terminal_locations_response(
        handle_put_admin_terminal_locations_with_status(
            authorizer,
            user,
            terminal_id,
            body,
            status,
            effects,
        )
        .await,
    )
}

/// serialize one selected route response without repeating service effects.
pub fn encode_admin_terminal_locations_response(
    response: AdminTerminalLocationsHttpResponse,
) -> Result<AdminTerminalLocationsWireResponse, ScheduleWireError> {
    let AdminTerminalLocationsApiEnvelope::Route { body, wsf_status } = response.envelope;
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        object.field("body", |writer| write_body(writer, &body))
    })?;
    Ok(AdminTerminalLocationsWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// write one list, saved terminal record, or bounded public error.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminTerminalLocationsResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminTerminalLocationsResponseBody::List(locations) => writer.object(|object| {
            object.field("terminals", |writer| {
                writer.array(&locations.terminals, write_location)
            })
        }),
        AdminTerminalLocationsResponseBody::Saved(location) => write_location(writer, location),
        AdminTerminalLocationsResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    }
}

/// preserve the canonical admin terminal constructor order and explicit nulls.
fn write_location(
    writer: &mut ScheduleJsonWriter,
    location: &AdminTerminalLocation,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("terminalId", &location.terminal_id)?;
        object.string("name", &location.name)?;
        object.string("abbreviation", &location.abbreviation)?;
        object.field("defaultDock", |writer| {
            write_nullable_point(writer, location.default_dock.as_ref())
        })?;
        object.field("booth", |writer| {
            write_nullable_point(writer, location.booth.as_ref())
        })?;
        object.field("dock", |writer| {
            write_nullable_point(writer, location.dock.as_ref())
        })?;
        object.field("updatedAt", |writer| match &location.updated_at {
            Some(updated_at) => writer.string(updated_at),
            None => writer.null(),
        })
    })
}

/// write one exact point object or an explicit null.
fn write_nullable_point(
    writer: &mut ScheduleJsonWriter,
    point: Option<&TerminalPoint>,
) -> Result<(), ScheduleWireError> {
    match point {
        Some(point) => writer.object(|object| {
            object.number("latitude", point.latitude)?;
            object.number("longitude", point.longitude)
        }),
        None => writer.null(),
    }
}

#[cfg(test)]
#[path = "admin_terminal_locations_route_wire_tests.rs"]
mod tests;
