//! authenticated account-management composition for one enrollment revocation

use std::future::Future;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
        native_enrollment_revocation::{
            NativeEnrollmentRevocationDatabase, NativeEnrollmentRevocationError,
            revoke_native_enrollment,
        },
    },
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// source subject-feature admissions that run before account-management effects
pub trait AuthenticatedEnrollmentAdmission {
    type Error: Send;

    /// evaluate the parent subject-aware leaderboard feature
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;

    /// evaluate the parent-gated automatic subject feature
    fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;
}

/// sample WSF state only after an error-bearing route result settles
pub trait AuthenticatedEnrollmentRevokeStatusPort {
    /// return the final ordinary API status object
    fn wsf_status(&mut self) -> WsfStatus;
}

/// exact private response metadata for the DELETE route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentRevokeMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: Option<&'static str>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one retained optional representation and its response metadata
pub struct AuthenticatedEnrollmentRevokeResponse {
    metadata: AuthenticatedEnrollmentRevokeMetadata,
    representation: Option<Vec<u8>>,
}

impl AuthenticatedEnrollmentRevokeResponse {
    /// return the finalized private response metadata
    pub const fn metadata(&self) -> &AuthenticatedEnrollmentRevokeMetadata {
        &self.metadata
    }

    /// lend the retained representation when the source sent a body
    pub fn representation(&self) -> Option<&[u8]> {
        self.representation.as_deref()
    }

    /// apply the shared buffered DELETE sender policy
    pub fn plan<'body, 'request>(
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

/// revoke one authenticated subject-owned enrollment through the actual transaction owner
pub async fn revoke_authenticated_enrollment<A, D, S>(
    user: &AuthorizedUser<'_>,
    enrollment_id: &str,
    now: EnrollmentCleanupDateMilliseconds,
    admission: &mut A,
    database: &mut D,
    status: &mut S,
) -> Result<AuthenticatedEnrollmentRevokeResponse, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    D: NativeEnrollmentRevocationDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
{
    // preserve the parent middleware before the automatic child middleware
    match admission.leaderboards_enabled(user.subject()).await {
        Ok(true) => {}
        Ok(false) => return resource_not_found(status.wsf_status()),
        Err(_) => return internal_error(status.wsf_status()),
    }
    // preserve the source child gate before beginning the revocation transaction
    match admission.automatic_checkins_enabled(user.subject()).await {
        Ok(true) => {}
        Ok(false) => return resource_not_found(status.wsf_status()),
        Err(_) => return internal_error(status.wsf_status()),
    }
    match revoke_native_enrollment(database, user.subject(), enrollment_id, now) {
        // the controller deliberately discards the committed service result
        Ok(_) => Ok(empty_response()),
        Err(NativeEnrollmentRevocationError::Rejected(rejection)) => {
            route_error(rejection.status(), rejection.code(), status.wsf_status())
        }
        Err(
            NativeEnrollmentRevocationError::InvalidPolicyGeneration
            | NativeEnrollmentRevocationError::PolicyGenerationExhausted
            | NativeEnrollmentRevocationError::Driver { .. }
            | NativeEnrollmentRevocationError::Rollback { .. },
        ) => internal_error(status.wsf_status()),
    }
}

/// build the middleware's empty-404 normalized response
fn resource_not_found(
    status: WsfStatus,
) -> Result<AuthenticatedEnrollmentRevokeResponse, ScheduleWireError> {
    route_error(404, "resource_not_found", status)
}

/// build one fixed lifecycle failure in route insertion order
fn route_error(
    response_status: u16,
    error: &str,
    status: WsfStatus,
) -> Result<AuthenticatedEnrollmentRevokeResponse, ScheduleWireError> {
    encode_error(response_status, error, status, false)
}

/// build one shared handler failure in body-first insertion order
fn internal_error(
    status: WsfStatus,
) -> Result<AuthenticatedEnrollmentRevokeResponse, ScheduleWireError> {
    encode_error(500, "internal_error", status, true)
}

/// encode one error-bearing API envelope without intermediate JSON values
fn encode_error(
    response_status: u16,
    error: &str,
    status: WsfStatus,
    error_handler: bool,
) -> Result<AuthenticatedEnrollmentRevokeResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    // preserve the shared error handler's distinct body-first order
    if error_handler {
        writer.object(|object| {
            object.field("body", |writer| write_error_body(writer, error))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        })?;
    } else {
        writer.object(|object| {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", |writer| write_error_body(writer, error))
        })?;
    }
    Ok(AuthenticatedEnrollmentRevokeResponse {
        metadata: metadata(response_status, true),
        representation: Some(writer.finish()),
    })
}

/// encode the fixed public error shape
fn write_error_body(writer: &mut ScheduleJsonWriter, error: &str) -> Result<(), ScheduleWireError> {
    writer.object(|object| object.string("error", error))
}

/// build the source 204 without sampling or serializing WSF status
const fn empty_response() -> AuthenticatedEnrollmentRevokeResponse {
    AuthenticatedEnrollmentRevokeResponse {
        metadata: metadata(204, false),
        representation: None,
    }
}

/// preserve private no-store metadata on every outcome
const fn metadata(status: u16, has_body: bool) -> AuthenticatedEnrollmentRevokeMetadata {
    AuthenticatedEnrollmentRevokeMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: if has_body {
            Some("application/json; charset=utf-8")
        } else {
            None
        },
        status,
        surrogate_control: "no-store",
        x_robots_tag: if status >= 400 {
            Some("noindex, noarchive")
        } else {
            None
        },
    }
}

#[cfg(test)]
#[path = "authenticated_enrollment_revoke_route_tests.rs"]
mod tests;
