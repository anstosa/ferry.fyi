//! owner-confirmed application-first force-sign-out response composition

use std::{convert::Infallible, future::Future};

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationAction, AdminConfirmationComparison, AdminTypedConfirmationBody,
            AdminTypedConfirmationDecision, AdminTypedConfirmationEffects,
            AdminTypedConfirmationErrorBody, require_admin_typed_confirmation,
        },
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        application_revocation::{
            RevocationIdentityEffects, RevocationWriteEffects, RevocationWriteScope, revoke_tokens,
            subject_authorization_lock_keys,
        },
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    ssr::snapshot_scalars::ecmascript_iso,
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// exact supported Auth0 management result capability
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminAuth0RevocationCapability {
    Complete,
    Unavailable,
}

impl AdminAuth0RevocationCapability {
    /// return the exact source response literal
    const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Unavailable => "unavailable",
        }
    }
}

/// typed best-effort Auth0 result that never claims SSO termination
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminAuth0RevocationResult {
    pub device_credentials: AdminAuth0RevocationCapability,
    pub sessions: AdminAuth0RevocationCapability,
}

impl AdminAuth0RevocationResult {
    /// derive the source complete or partial summary from both capabilities
    const fn status(self) -> &'static str {
        match (self.device_credentials, self.sessions) {
            (
                AdminAuth0RevocationCapability::Complete,
                AdminAuth0RevocationCapability::Complete,
            ) => "complete",
            _ => "partial",
        }
    }
}

/// typed inert Auth0 owner invoked only after application commit
pub trait AdminForceSignOutAuth0Effects {
    /// return the bounded capability result without exposing provider detail
    fn revoke_auth0_user_credentials<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = AdminAuth0RevocationResult> + Send + 'effect;
}

/// one held application revocation transaction
pub trait AdminForceSignOutTransaction: RevocationWriteEffects {
    /// acquire the shared subject authorization lock within this transaction
    fn acquire_subject_authorization_lock(
        &mut self,
        first_key: i32,
        second_key: i32,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// retire account notification bindings in the same watermark transaction
    fn detach_notification_installations(
        &mut self,
        subject: &str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// commit the application watermark before any Auth0 effect
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// roll back a pre-commit application failure
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// retire uncertain connection state after a failed commit
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// retire unusable connection state after a failed rollback
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// held database owner for one managed application revocation transaction
pub trait AdminForceSignOutDatabase {
    type Error: Send;
    type Transaction: AdminForceSignOutTransaction<Error = Self::Error>;

    /// begin one managed transaction without retrying ambiguous work
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
}

/// sample WSF state only after the complete admitted operation settles
pub trait AdminForceSignOutStatusPort {
    /// return the final ordinary API status object
    fn wsf_status(&mut self) -> WsfStatus;
}

/// fixed public owner confirmation and shared-handler failures
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminForceSignOutErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
}

impl AdminForceSignOutErrorBody {
    /// return the exact public error field
    const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
        }
    }
}

/// committed application result and subsequent bounded Auth0 result
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminForceSignOutComplete {
    pub application_expires_at: String,
    pub auth0: AdminAuth0RevocationResult,
}

/// route-owned target body clock and configured application lifetime
pub struct AdminForceSignOutRequest<'request> {
    pub subject: &'request str,
    pub body: AdminTypedConfirmationBody,
    pub now_ms: i64,
    pub configured_lifetime_seconds: Option<&'request str>,
}

/// exact success or fixed public error body
#[derive(Clone, Debug, Eq, PartialEq)]
enum AdminForceSignOutBody {
    Complete(AdminForceSignOutComplete),
    Error(AdminForceSignOutErrorBody),
}

/// exact private response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminForceSignOutResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one retained response representation and metadata
pub struct AdminForceSignOutWireResponse {
    metadata: AdminForceSignOutResponseMetadata,
    representation: Vec<u8>,
}

impl AdminForceSignOutWireResponse {
    /// return the finalized owner-route metadata
    pub const fn metadata(&self) -> &AdminForceSignOutResponseMetadata {
        &self.metadata
    }

    /// lend the retained response representation
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply the shared buffered sender without conditional POST freshness
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "POST",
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

/// confirm the target commit application revocation then observe bounded Auth0 results
pub async fn force_sign_out_admin_user<C, D, A, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    request: AdminForceSignOutRequest<'_>,
    confirmation_effects: &C,
    database: &mut D,
    auth0: &mut A,
    status: &mut S,
) -> Result<AdminForceSignOutWireResponse, ScheduleWireError>
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminForceSignOutDatabase,
    A: AdminForceSignOutAuth0Effects,
    S: AdminForceSignOutStatusPort,
{
    let trusted_target = format!("user:{}", request.subject);
    let effects = RouteConfirmationEffects {
        effects: confirmation_effects,
        trusted_target: &trusted_target,
    };
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::ForceSignOut,
        request.body,
        &effects,
    )
    .await
    {
        AdminTypedConfirmationDecision::Continue(verified) => verified,
        AdminTypedConfirmationDecision::Respond(error) => {
            return confirmation_error_response(error.status, error.body, status.wsf_status());
        }
    };
    // fail closed if trusted confirmation metadata crosses route scope
    if verified.confirmation.action() != AdminConfirmationAction::ForceSignOut
        || verified.confirmation.target() != trusted_target
    {
        return internal_error(status.wsf_status());
    }
    let Some(application_expires_at) = commit_application_revocation(
        database,
        request.subject,
        request.now_ms,
        request.configured_lifetime_seconds,
    )
    .await
    else {
        return internal_error(status.wsf_status());
    };
    // external best-effort work is unreachable until the application commit succeeds
    let auth0 = auth0.revoke_auth0_user_credentials(request.subject).await;
    success_response(
        AdminForceSignOutComplete {
            application_expires_at,
            auth0,
        },
        status.wsf_status(),
    )
}

/// commit one application watermark within the held transaction boundary
async fn commit_application_revocation<D: AdminForceSignOutDatabase>(
    database: &mut D,
    subject: &str,
    now_ms: i64,
    configured_lifetime_seconds: Option<&str>,
) -> Option<String> {
    let mut transaction = database.begin().await.ok()?;
    let digest = match transaction.subject_digest(subject) {
        Ok(Some(digest)) => digest,
        Ok(None) | Err(_) => {
            rollback(&mut transaction).await;
            return None;
        }
    };
    let (first_key, second_key) = subject_authorization_lock_keys(&digest);
    // serialize authorization mutations before writing the watermark
    if transaction
        .acquire_subject_authorization_lock(first_key, second_key)
        .await
        .is_err()
    {
        rollback(&mut transaction).await;
        return None;
    }
    let watermark = match revoke_tokens(
        &mut transaction,
        subject,
        now_ms,
        configured_lifetime_seconds,
        RevocationWriteScope::CallerTransaction,
    )
    .await
    {
        Ok(watermark) => watermark,
        Err(_) => {
            rollback(&mut transaction).await;
            return None;
        }
    };
    let Some(expires_at) = ecmascript_iso(watermark.expires_at_ms) else {
        rollback(&mut transaction).await;
        return None;
    };
    // keep the application watermark and device detachment atomic
    if transaction.detach_notification_installations(subject).await.is_err() {
        rollback(&mut transaction).await;
        return None;
    }
    // never call Auth0 after an ambiguous application commit
    if transaction.commit().await.is_err() {
        let _ = transaction.discard_failed_commit().await;
        return None;
    }
    Some(expires_at)
}

/// retire one failed pre-commit transaction without widening the public error
async fn rollback<T: AdminForceSignOutTransaction>(transaction: &mut T) {
    // retire unusable connection state after a failed rollback
    if transaction.rollback().await.is_err() {
        let _ = transaction.discard_failed_rollback().await;
    }
}

/// delegate owner identity and comparison while fixing the trusted target
struct RouteConfirmationEffects<'effects, C> {
    effects: &'effects C,
    trusted_target: &'effects str,
}

impl<C: OwnerIdentityEffects> OwnerIdentityEffects for RouteConfirmationEffects<'_, C> {
    type Error = C::Error;

    /// delegate the owner-cache clock unchanged
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// delegate token-bound owner identity lookup unchanged
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(access_token)
    }

    /// delegate the owner compatibility lookup unchanged
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<C: AdminConfirmationComparison> AdminConfirmationComparison
    for RouteConfirmationEffects<'_, C>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<C: OwnerIdentityEffects + AdminConfirmationComparison> AdminTypedConfirmationEffects
    for RouteConfirmationEffects<'_, C>
{
    type TargetError = Infallible;

    /// return only the route-derived target
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some(self.trusted_target.to_owned()))
    }
}

/// translate the accepted confirmation middleware failures
fn confirmation_error_response(
    response_status: u16,
    body: AdminTypedConfirmationErrorBody,
    status: WsfStatus,
) -> Result<AdminForceSignOutWireResponse, ScheduleWireError> {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminForceSignOutErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminForceSignOutErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminForceSignOutErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return internal_error(status),
    };
    route_error_response(response_status, body, status)
}

/// build the exact successful source response
fn success_response(
    complete: AdminForceSignOutComplete,
    status: WsfStatus,
) -> Result<AdminForceSignOutWireResponse, ScheduleWireError> {
    encode_response(
        200,
        AdminForceSignOutBody::Complete(complete),
        status,
        false,
    )
}

/// build one expected status-first route rejection
fn route_error_response(
    response_status: u16,
    body: AdminForceSignOutErrorBody,
    status: WsfStatus,
) -> Result<AdminForceSignOutWireResponse, ScheduleWireError> {
    encode_response(
        response_status,
        AdminForceSignOutBody::Error(body),
        status,
        false,
    )
}

/// hide application failures behind the shared body-first API error handler
fn internal_error(status: WsfStatus) -> Result<AdminForceSignOutWireResponse, ScheduleWireError> {
    encode_response(
        500,
        AdminForceSignOutBody::Error(AdminForceSignOutErrorBody::InternalError),
        status,
        true,
    )
}

/// encode one exact ordinary or shared-handler response
fn encode_response(
    response_status: u16,
    body: AdminForceSignOutBody,
    status: WsfStatus,
    error_handler: bool,
) -> Result<AdminForceSignOutWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    // preserve the shared error handler's body-first insertion order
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
    Ok(AdminForceSignOutWireResponse {
        metadata: metadata(response_status),
        representation: writer.finish(),
    })
}

/// encode one success or fixed error body
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminForceSignOutBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminForceSignOutBody::Complete(complete) => writer.object(|object| {
            object.field("applicationTokens", |writer| {
                writer.object(|object| {
                    object.string("expiresAt", &complete.application_expires_at)?;
                    object.string("status", "complete")
                })
            })?;
            object.field("auth0", |writer| {
                writer.object(|object| {
                    object.string(
                        "deviceCredentials",
                        complete.auth0.device_credentials.as_str(),
                    )?;
                    object.string("sessions", complete.auth0.sessions.as_str())?;
                    object.string("status", complete.auth0.status())
                })
            })?;
            object.string("status", complete.auth0.status())
        }),
        AdminForceSignOutBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    }
}

/// preserve private no-store metadata and shared error indexing policy
const fn metadata(status: u16) -> AdminForceSignOutResponseMetadata {
    AdminForceSignOutResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        // every non-success response is nonindexable
        x_robots_tag: if status >= 400 {
            Some("noindex, noarchive")
        } else {
            None
        },
    }
}

#[cfg(test)]
#[path = "admin_force_sign_out_route_tests.rs"]
mod tests;
