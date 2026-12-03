//! exact private enrollment lifecycle response projection from generated shared contracts

use crate::{
    contract::{
        WsfStatus,
        generated_native_checkin_policy::{
            AutomaticCheckinCapabilityVersion, AutomaticCheckinSchemaVersion,
            AutomaticEnrollmentCredentialV1, AutomaticEnrollmentDeviceV1,
            AutomaticEnrollmentHealthResultV1, AutomaticNativePolicyStatusV1, NullableValue,
        },
    },
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    authenticated_enrollment_account_route::AuthenticatedEnrollmentAccountMetadata,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// exact fixed enrollment errors from the canonical service
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnrollmentLifecycleFailure {
    AutomaticPolicyDisabled,
    CredentialConfigurationUnavailable,
    EnrollmentExpired,
    EnrollmentNotFound,
    EnrollmentRevoked,
    InstallationMismatch,
    InvalidEnrollmentRequest,
    RotationInProgress,
    RotationNotDue,
    RotationNotPending,
    UnsupportedOs,
    ResourceNotFound,
    InternalError,
}

impl EnrollmentLifecycleFailure {
    /// retain only fixed response status and error literals
    pub const fn response(self) -> (u16, &'static str) {
        match self {
            Self::AutomaticPolicyDisabled => (403, "automatic_policy_disabled"),
            Self::CredentialConfigurationUnavailable => {
                (503, "credential_configuration_unavailable")
            }
            Self::EnrollmentExpired => (410, "enrollment_expired"),
            Self::EnrollmentNotFound => (404, "enrollment_not_found"),
            Self::EnrollmentRevoked => (410, "enrollment_revoked"),
            Self::InstallationMismatch => (409, "installation_mismatch"),
            Self::InvalidEnrollmentRequest => (400, "invalid_enrollment_request"),
            Self::RotationInProgress => (409, "rotation_in_progress"),
            Self::RotationNotDue => (409, "rotation_not_due"),
            Self::RotationNotPending => (409, "rotation_not_pending"),
            Self::UnsupportedOs => (422, "unsupported_os"),
            Self::ResourceNotFound => (404, "resource_not_found"),
            Self::InternalError => (500, "internal_error"),
        }
    }
}

/// committed route result projected only after its owning service settles
pub enum EnrollmentLifecycleBody<'a> {
    Created(&'a AutomaticEnrollmentCredentialV1),
    HealthUpdated(&'a AutomaticEnrollmentHealthResultV1),
    Rotated(&'a AutomaticEnrollmentCredentialV1),
    Acknowledged(&'a AutomaticNativePolicyStatusV1),
    Error {
        method: EnrollmentLifecycleMethod,
        failure: EnrollmentLifecycleFailure,
    },
}

/// finalized private body and metadata without a diagnostic representation of credentials
pub struct EnrollmentLifecycleWireResponse {
    metadata: AuthenticatedEnrollmentAccountMetadata,
    representation: Vec<u8>,
    method: &'static str,
}

impl EnrollmentLifecycleWireResponse {
    /// borrow exact private metadata
    pub const fn metadata(&self) -> &AuthenticatedEnrollmentAccountMetadata {
        &self.metadata
    }

    /// lend serialized body to the owning private response sink
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply the common buffered writer with the original lifecycle method
    pub fn plan<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: self.method,
                status: self.metadata.status,
                body: Some(self.representation()),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// exact lifecycle route method for error output and successful projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnrollmentLifecycleMethod {
    Post,
    Put,
}

/// encode a committed generated-contract response with the existing private policy
pub fn encode_enrollment_lifecycle_response(
    body: EnrollmentLifecycleBody<'_>,
    status: WsfStatus,
) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError> {
    let (response_status, method) = match body {
        EnrollmentLifecycleBody::Created(_) => (201, EnrollmentLifecycleMethod::Post),
        EnrollmentLifecycleBody::HealthUpdated(_) => (200, EnrollmentLifecycleMethod::Put),
        EnrollmentLifecycleBody::Rotated(_) | EnrollmentLifecycleBody::Acknowledged(_) => {
            (200, EnrollmentLifecycleMethod::Post)
        }
        EnrollmentLifecycleBody::Error { method, failure } => (failure.response().0, method),
    };
    let error_handler = matches!(
        body,
        EnrollmentLifecycleBody::Error {
            failure: EnrollmentLifecycleFailure::InternalError,
            ..
        }
    );
    let mut writer = ScheduleJsonWriter::new();
    // preserve the shared error handler's distinct insertion order
    if error_handler {
        writer.object(|object| {
            object.field("body", |writer| write_body(writer, &body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        })?;
    } else {
        writer.object(|object| {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", |writer| write_body(writer, &body))
        })?;
    }
    Ok(EnrollmentLifecycleWireResponse {
        metadata: AuthenticatedEnrollmentAccountMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            surrogate_control: "no-store",
            status: response_status,
            content_type: "application/json; charset=utf-8",
            // shared API error policy applies to fixed failures
            x_robots_tag: if response_status >= 400 {
                Some("noindex, noarchive")
            } else {
                None
            },
        },
        representation: writer.finish(),
        method: match method {
            EnrollmentLifecycleMethod::Post => "POST",
            EnrollmentLifecycleMethod::Put => "PUT",
        },
    })
}

/// serialize each exact source object in the service's insertion order
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &EnrollmentLifecycleBody<'_>,
) -> Result<(), ScheduleWireError> {
    match body {
        EnrollmentLifecycleBody::Created(value) | EnrollmentLifecycleBody::Rotated(value) => writer
            .object(|object| {
                object.string("bearerToken", &value.bearer_token)?;
                object.string("enrollmentId", &value.enrollment_id)?;
                object.number("expiresAtMs", value.expires_at_ms)?;
                object.number("rotateAfterMs", value.rotate_after_ms)?;
                object.number(
                    "schemaVersion",
                    f64::from(AutomaticCheckinSchemaVersion::VALUE),
                )?;
                object.field("scopes", |writer| {
                    writer.array(&value.scopes, |writer, scope| writer.string(scope.as_str()))
                })?;
                object.number("serverPolicyGeneration", value.server_policy_generation)?;
                object.field("urls", |writer| {
                    writer.object(|urls| {
                        urls.string("candidates", &value.urls.candidates)?;
                        urls.string("config", &value.urls.config)?;
                        urls.string("enrollment", &value.urls.enrollment)?;
                        urls.string("status", &value.urls.status)
                    })
                })
            }),
        EnrollmentLifecycleBody::HealthUpdated(value) => writer.object(|object| {
            object.field("enrollment", |writer| {
                write_device(writer, &value.enrollment)
            })?;
            object.number(
                "schemaVersion",
                f64::from(AutomaticCheckinSchemaVersion::VALUE),
            )?;
            object.number("serverPolicyGeneration", value.server_policy_generation)
        }),
        EnrollmentLifecycleBody::Acknowledged(value) => writer.object(|object| {
            object.boolean("automaticEnabled", value.automatic_enabled)?;
            object.string(
                "credentialExpiryBucket",
                value.credential_expiry_bucket.as_str(),
            )?;
            object.boolean("rotateRecommended", value.rotate_recommended)?;
            object.number(
                "schemaVersion",
                f64::from(AutomaticCheckinSchemaVersion::VALUE),
            )?;
            object.number("serverPolicyGeneration", value.server_policy_generation)
        }),
        EnrollmentLifecycleBody::Error { failure, .. } => {
            writer.object(|object| object.string("error", failure.response().1))
        }
    }
}

/// serialize the generated privacy-minimal device shape in source order
fn write_device(
    writer: &mut ScheduleJsonWriter,
    value: &AutomaticEnrollmentDeviceV1,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("active", value.active)?;
        object.number(
            "capabilityVersion",
            f64::from(AutomaticCheckinCapabilityVersion::VALUE),
        )?;
        object.boolean("detectorEnabled", value.detector_enabled)?;
        object.string("enrollmentId", &value.enrollment_id)?;
        object.number("expiresAtMs", value.expires_at_ms)?;
        object.string("health", value.health.as_str())?;
        object.string("platform", value.platform.as_str())?;
        match value.revoked_at_ms {
            NullableValue::Null => object.null("revokedAtMs"),
            NullableValue::Value(date) => object.number("revokedAtMs", date),
        }
    })
}

#[cfg(test)]
#[path = "authenticated_enrollment_lifecycle_wire_tests.rs"]
mod tests;
