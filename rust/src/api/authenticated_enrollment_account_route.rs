//! authenticated list and account-wide disable automatic enrollment routes

use crate::{
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    persistence::{
        authenticated_enrollment_account::{
            AuthenticatedEnrollmentAccountDatabase, AuthenticatedEnrollmentDevice,
            AuthenticatedEnrollmentDevices, AuthenticatedEnrollmentDisableResult,
            disable_authenticated_enrollments, list_authenticated_enrollments,
        },
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    },
};

use super::{
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeStatusPort,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// exact sender methods used by these account-management routes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedEnrollmentAccountMethod {
    Get,
    Head,
    Post,
}

impl AuthenticatedEnrollmentAccountMethod {
    /// return the method token consumed by the shared sender
    const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
        }
    }
}

/// parsed view of the exact transient disable binding object
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentDisableBody<'request> {
    pub field_count: usize,
    pub expected_subject: Option<&'request str>,
}

/// exact private response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentAccountMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one retained representation and its response metadata
pub struct AuthenticatedEnrollmentAccountResponse {
    metadata: AuthenticatedEnrollmentAccountMetadata,
    representation: Vec<u8>,
}

impl AuthenticatedEnrollmentAccountResponse {
    /// return the finalized private response metadata
    pub const fn metadata(&self) -> &AuthenticatedEnrollmentAccountMetadata {
        &self.metadata
    }

    /// return the retained GET or POST representation
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply shared content-length ETag and implicit HEAD policy
    pub fn plan<'body, 'request>(
        &'body self,
        method: AuthenticatedEnrollmentAccountMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.as_str(),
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

/// route body variants with source-order provenance
enum AuthenticatedEnrollmentAccountBody {
    Devices(AuthenticatedEnrollmentDevices),
    Disable(AuthenticatedEnrollmentDisableResult),
    Error(&'static str),
}

/// list privacy-minimal subject-owned enrollment rows
pub async fn list_authenticated_enrollment_route<A, D, S>(
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    admission: &mut A,
    database: &mut D,
    status: &mut S,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
{
    // preserve the parent middleware before the parent-gated automatic middleware
    match admission.leaderboards_enabled(user.subject()).await {
        Ok(true) => {}
        Ok(false) => return resource_not_found(status.wsf_status()),
        Err(_) => return internal_error(status.wsf_status()),
    }
    // stop before the held SQL owner when automatic rollout rejects the subject
    match admission.automatic_checkins_enabled(user.subject()).await {
        Ok(true) => {}
        Ok(false) => return resource_not_found(status.wsf_status()),
        Err(_) => return internal_error(status.wsf_status()),
    }
    match list_authenticated_enrollments(database, user.subject(), now) {
        Ok(devices) => route_response(
            200,
            AuthenticatedEnrollmentAccountBody::Devices(devices),
            status.wsf_status(),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// disable every subject enrollment outside rollout feature admission
pub fn disable_authenticated_enrollment_route<D, S>(
    user: &AuthorizedUser<'_>,
    body: AuthenticatedEnrollmentDisableBody<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    database: &mut D,
    status: &mut S,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError>
where
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
{
    let Some(expected_subject) = body.expected_subject else {
        return route_error(400, "invalid_cleanup_request", status.wsf_status());
    };
    // require the one exact nonempty bounded property before any transaction effect
    if body.field_count != 1
        || expected_subject.is_empty()
        || expected_subject.encode_utf16().take(513).count() > 512
    {
        return route_error(400, "invalid_cleanup_request", status.wsf_status());
    }
    // reject stale authenticated subject replacement before mutating either identity
    if expected_subject != user.subject() {
        return route_error(
            409,
            "automatic_cleanup_subject_changed",
            status.wsf_status(),
        );
    }
    match disable_authenticated_enrollments(database, expected_subject, now) {
        Ok(result) => route_response(
            200,
            AuthenticatedEnrollmentAccountBody::Disable(result),
            status.wsf_status(),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// build the middleware's empty-404 normalized response
fn resource_not_found(
    status: crate::contract::WsfStatus,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError> {
    route_error(404, "resource_not_found", status)
}

/// build one fixed route failure in status-first insertion order
fn route_error(
    response_status: u16,
    error: &'static str,
    status: crate::contract::WsfStatus,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError> {
    encode_response(
        response_status,
        AuthenticatedEnrollmentAccountBody::Error(error),
        status,
        false,
    )
}

/// build one shared handler failure in body-first insertion order
fn internal_error(
    status: crate::contract::WsfStatus,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError> {
    encode_response(
        500,
        AuthenticatedEnrollmentAccountBody::Error("internal_error"),
        status,
        true,
    )
}

/// build one ordinary successful route response
fn route_response(
    response_status: u16,
    body: AuthenticatedEnrollmentAccountBody,
    status: crate::contract::WsfStatus,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError> {
    encode_response(response_status, body, status, false)
}

/// encode one exact API envelope without intermediate JSON values
fn encode_response(
    response_status: u16,
    body: AuthenticatedEnrollmentAccountBody,
    status: crate::contract::WsfStatus,
    error_handler: bool,
) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    // preserve the shared handler's distinct body-first insertion order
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
    Ok(AuthenticatedEnrollmentAccountResponse {
        metadata: metadata(response_status),
        representation: writer.finish(),
    })
}

/// encode one route body in source property order
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AuthenticatedEnrollmentAccountBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AuthenticatedEnrollmentAccountBody::Devices(devices) => writer.object(|object| {
            object.field("enrollments", |writer| {
                writer.array(&devices.enrollments, write_device)
            })?;
            object.number("schemaVersion", f64::from(devices.schema_version))?;
            object.number(
                "serverPolicyGeneration",
                devices.server_policy_generation as f64,
            )
        }),
        AuthenticatedEnrollmentAccountBody::Disable(result) => writer.object(|object| {
            object.boolean("disabled", result.disabled)?;
            object.number("schemaVersion", f64::from(result.schema_version))?;
            object.number(
                "serverPolicyGeneration",
                result.server_policy_generation as f64,
            )
        }),
        AuthenticatedEnrollmentAccountBody::Error(error) => {
            writer.object(|object| object.string("error", error))
        }
    }
}

/// encode one privacy-minimal device row in serializer insertion order
fn write_device(
    writer: &mut ScheduleJsonWriter,
    device: &AuthenticatedEnrollmentDevice,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("active", device.active)?;
        object.number("capabilityVersion", f64::from(device.capability_version))?;
        object.boolean("detectorEnabled", device.detector_enabled)?;
        object.string("enrollmentId", &device.enrollment_id)?;
        object.number("expiresAtMs", device.expires_at_ms as f64)?;
        object.string("health", device.health.as_str())?;
        object.string("platform", device.platform.as_str())?;
        match device.revoked_at_ms {
            Some(revoked_at_ms) => object.number("revokedAtMs", revoked_at_ms as f64),
            None => object.null("revokedAtMs"),
        }
    })
}

/// preserve private no-store metadata on every outcome
const fn metadata(status: u16) -> AuthenticatedEnrollmentAccountMetadata {
    AuthenticatedEnrollmentAccountMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        // shared API policy marks every error response nonindexable
        x_robots_tag: if status >= 400 {
            Some("noindex, noarchive")
        } else {
            None
        },
    }
}

#[cfg(test)]
#[path = "authenticated_enrollment_account_route_tests.rs"]
mod tests;
