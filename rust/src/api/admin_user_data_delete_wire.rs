//! Connect the existing owner-confirmed data-only deletion to its ordinary response sender.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminTypedConfirmationBody},
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentityEffects},
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_user_data_delete::{
        AdminUserDataDeleteApiEnvelope, AdminUserDataDeleteEffects, AdminUserDataDeleteResponse,
        AdminUserDataDeleteResponseBody, AdminUserDataDeleteResponseMetadata,
        handle_delete_admin_user_data_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Own the exact source representation and private metadata, never a deletion capability.
pub struct AdminUserDataDeleteWireResponse {
    pub metadata: AdminUserDataDeleteResponseMetadata,
    representation: Vec<u8>,
}

impl AdminUserDataDeleteWireResponse {
    /// Lend completed bytes to the ordinary HTTP sender.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Finalize the DELETE response without conditional-read semantics.
    pub fn plan_delete<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "DELETE",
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

/// Delegate only to the existing trusted-target and retained data-only application boundary.
pub async fn delete_admin_user_data_wire<C, D>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    subject: &str,
    body: AdminTypedConfirmationBody,
    status: impl FnOnce() -> WsfStatus,
    confirmation_effects: &C,
    deletion_effects: &D,
) -> Result<AdminUserDataDeleteWireResponse, ScheduleWireError>
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
{
    let response = handle_delete_admin_user_data_with_status(
        authorizer,
        user,
        subject,
        body,
        status,
        confirmation_effects,
        deletion_effects,
    )
    .await;
    encode_admin_user_data_delete_response(&response)
}

/// Serialize the exact source data-only result or its already-selected public error.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: AdminUserDataDeleteResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| match body {
        AdminUserDataDeleteResponseBody::Complete(complete) => {
            object.string("auth0Identity", complete.auth0_identity())?;
            object.string("status", complete.status())
        }
        AdminUserDataDeleteResponseBody::Error(error) => object.string("error", error.value()),
    })
}

/// Preserve the ordinary and common-error envelope ordering without rerunning effects.
pub fn encode_admin_user_data_delete_response(
    response: &AdminUserDataDeleteResponse,
) -> Result<AdminUserDataDeleteWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match response.envelope {
        AdminUserDataDeleteApiEnvelope::Route { wsf_status, body } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
            object.field("body", |writer| write_body(writer, body))
        }
        AdminUserDataDeleteApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_body(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
        }
    })?;
    Ok(AdminUserDataDeleteWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}
