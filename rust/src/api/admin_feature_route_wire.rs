//! Serialize the existing owner feature-policy handlers through the ordinary buffered sender.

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
    admin_feature_policy::{
        AdminFeaturePolicyApiEnvelope, AdminFeaturePolicyEffects, AdminFeaturePolicyResponse,
        AdminFeaturePolicyResponseBody, AdminFeaturePolicyResponseMetadata,
        handle_get_admin_feature_with_status, handle_put_admin_feature_kill_switch_with_status,
        handle_put_admin_feature_with_status,
    },
    public_features::FeatureFlagName,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Retain the original private route metadata and exact serialized API representation.
pub struct AdminFeatureWireResponse {
    pub metadata: AdminFeaturePolicyResponseMetadata,
    representation: Vec<u8>,
}

impl AdminFeatureWireResponse {
    /// Retain one exact ordinary feature response prepared by another source route.
    pub(super) fn from_parts(
        metadata: AdminFeaturePolicyResponseMetadata,
        representation: Vec<u8>,
    ) -> Self {
        Self {
            metadata,
            representation,
        }
    }
    /// The complete representation is retained for both ordinary GET and implicit HEAD.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Finalize the selected route method with the shared strong-ETag and body policy.
    pub fn plan<'body, 'request>(
        &'body self,
        method: &'request str,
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

/// Execute an ordinary owner read through the already-authorized route boundary.
pub async fn read_admin_feature_route<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
    encode_admin_feature_response(
        handle_get_admin_feature_with_status(authorizer, user, feature, status, effects).await,
    )
}

/// Update only through the existing owner-authorized settings handler.
pub async fn update_admin_feature_route<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
    encode_admin_feature_response(
        handle_put_admin_feature_with_status(authorizer, user, feature, body, status, effects)
            .await,
    )
}

/// Preserve the existing typed-confirmation boundary for the separate kill-switch route.
pub async fn update_admin_feature_kill_switch_route<E: AdminFeaturePolicyEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
    encode_admin_feature_response(
        handle_put_admin_feature_kill_switch_with_status(
            authorizer, user, feature, body, status, effects,
        )
        .await,
    )
}

/// Write only the returned source state or canonical error.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminFeaturePolicyResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| match body {
        AdminFeaturePolicyResponseBody::Error(error) => object.string("error", error.value()),
        AdminFeaturePolicyResponseBody::State(state) => {
            object.boolean("enabled", state.enabled)?;
            object.boolean("killSwitch", state.kill_switch)?;
            object.string("name", state.name.as_str())?;
            object.field("subjects", |writer| {
                writer.array(&state.subjects, |writer, subject| writer.string(subject))
            })
        }
    })
}

/// Preserve source response constructor order rather than the enum declaration order.
pub fn encode_admin_feature_response(
    response: AdminFeaturePolicyResponse,
) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match response.envelope {
        AdminFeaturePolicyApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
            object.field("body", |writer| write_body(writer, &body))
        }
        AdminFeaturePolicyApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_body(writer, &body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
        }
    })?;
    Ok(AdminFeatureWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

#[cfg(test)]
#[path = "admin_feature_route_wire_tests.rs"]
mod tests;
