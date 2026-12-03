//! owner operation route composition and exact ordinary API bytes

use crate::{
    contract::WsfStatus,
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
    admin_operations_route::{
        AdminOperationRunResult, AdminOperationState, AdminOperationsApiEnvelope,
        AdminOperationsEffects, AdminOperationsResponse, AdminOperationsResponseBody,
        AdminOperationsResponseMetadata, handle_get_admin_operations,
        handle_post_admin_operation_run,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET transmission from implicit Express HEAD suppression
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationsReadMethod {
    Get,
    Head,
}

impl AdminOperationsReadMethod {
    /// return the method token consumed by the shared sender
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// sample WSF state only after owner and operation effects settle
pub trait AdminOperationsRouteStatusPort {
    /// return the final ordinary API status object
    fn wsf_status(&mut self) -> WsfStatus;
}

/// retain exact operation metadata and one buffered representation
pub struct AdminOperationsWireResponse {
    metadata: AdminOperationsResponseMetadata,
    representation: Vec<u8>,
}

impl AdminOperationsWireResponse {
    /// return the existing owner-route metadata
    pub const fn metadata(&self) -> &AdminOperationsResponseMetadata {
        &self.metadata
    }

    /// lend bytes retained for GET HEAD and POST metadata
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong ETag conditional read content length and HEAD policy
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: AdminOperationsReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// apply the same buffered sender without POST conditional-read semantics
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// finalize one prepared representation through the shared sender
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

/// authorize read and encode the current inert registry projection
pub async fn read_admin_operations_wire<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<AdminOperationsWireResponse, ScheduleWireError>
where
    E: AdminOperationsEffects,
    S: AdminOperationsRouteStatusPort,
{
    let response =
        handle_get_admin_operations(authorizer, user, || status.wsf_status(), effects).await;
    encode_admin_operations_response(&response)
}

/// authorize confirm request and encode one existing operation run result
pub async fn run_admin_operation_wire<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    operation: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: &mut S,
) -> Result<AdminOperationsWireResponse, ScheduleWireError>
where
    E: AdminOperationsEffects,
    S: AdminOperationsRouteStatusPort,
{
    let response = handle_post_admin_operation_run(
        authorizer,
        user,
        operation,
        body,
        || status.wsf_status(),
        effects,
    )
    .await;
    encode_admin_operations_response(&response)
}

/// encode one existing route decision with its exact wrapper order
fn encode_admin_operations_response(
    response: &AdminOperationsResponse,
) -> Result<AdminOperationsWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        AdminOperationsApiEnvelope::Route { body, wsf_status } => {
            write_route_envelope(&mut writer, *wsf_status, body)?;
        }
        AdminOperationsApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, body)?;
        }
    }
    Ok(AdminOperationsWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// preserve ordinary wrapper status-first insertion order
fn write_route_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    body: &AdminOperationsResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
        object.field("body", |writer| write_response_body(writer, body))
    })
}

/// preserve shared error-handler body-first insertion order
fn write_error_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    body: &AdminOperationsResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("body", |writer| write_response_body(writer, body))?;
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))
    })
}

/// encode the selected list run or public error body
fn write_response_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminOperationsResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminOperationsResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
        AdminOperationsResponseBody::List(list) => writer.object(|object| {
            object.field("operations", |writer| {
                writer.array(&list.operations, write_operation_state)
            })
        }),
        AdminOperationsResponseBody::Run(result) => write_run_result(writer, result),
    }
}

/// preserve operation then started order for both run-result variants
fn write_run_result(
    writer: &mut ScheduleJsonWriter,
    result: &AdminOperationRunResult,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("operation", |writer| {
            write_operation_state(writer, &result.operation)
        })?;
        object.boolean("started", result.started)
    })
}

/// preserve the source toState property order and explicit nulls
fn write_operation_state(
    writer: &mut ScheduleJsonWriter,
    state: &AdminOperationState,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("canRun", state.can_run)?;
        object.string("description", &state.description)?;
        nullable_string(object, "endedAt", state.ended_at.as_deref())?;
        nullable_string(object, "error", state.error.as_deref())?;
        nullable_string(object, "leaseExpiresAt", state.lease_expires_at.as_deref())?;
        nullable_string(object, "lastRunAt", state.last_run_at.as_deref())?;
        object.string("operation", state.operation.as_str())?;
        nullable_string(object, "result", state.result.as_deref())?;
        nullable_string(object, "startedAt", state.started_at.as_deref())?;
        object.string("status", state.status.as_str())?;
        object.string("trigger", &state.trigger)
    })
}

/// encode one explicit nullable string field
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
#[path = "admin_operations_route_wire_tests.rs"]
mod tests;
