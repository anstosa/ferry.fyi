//! authenticated iOS account-migration orchestration with inert Auth0 ports

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;

// all route responses use the shared generated migration contract
use crate::contract::generated_ios_migration as generated;

pub use generated::{
    AUTH0_DATABASE_CONNECTION, AUTH0_GOOGLE_CONNECTION, IOS_MIGRATION_SCHEMA_SHA256,
    IOS_MIGRATION_SOURCE_SHA256, IosMigrationLinkRequest, IosMigrationLinkResponse,
    IosMigrationLinkResponseStatus, IosMigrationState, IosMigrationStatus,
    IosMigrationVerificationEmailResponse, IosMigrationVerificationEmailResponseStatus, TsNumber,
};

const AUTH0_DATABASE_PROVIDER: &str = "auth0";

/// one Auth0 provider identity from the bounded Management API projection
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IosMigrationProviderIdentity {
    pub connection: String,
    pub provider: String,
    pub user_id: String,
}

/// bounded Auth0 profile used for account-migration decisions
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IosMigrationProfile {
    pub email: Option<String>,
    pub email_verified: bool,
    pub identities: Vec<IosMigrationProviderIdentity>,
    pub subject: String,
}

/// bounded `/userinfo` identity proven by the secondary access token
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IosMigrationTokenProfile {
    pub email: Option<String>,
    pub email_verified: bool,
    pub subject: String,
}

/// exact post-verification email provider outcomes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IosMigrationVerificationOutcome {
    AlreadyVerified,
    Sent,
    UserNotFound,
}

/// exact JSON projection consumed by the link validator
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IosMigrationLinkInput<'request> {
    Object {
        secondary_access_token: Option<&'request str>,
        has_other_keys: bool,
    },
    Other,
}

/// Auth0 effects plus an explicit JavaScript-compatible email-normalization boundary
pub trait IosMigrationEffects {
    type Error: Send;

    /// reproduce `trim().toLocaleLowerCase("en-US")`, returning `None` for an empty result
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String>;

    /// read the bounded Management API profile for one exact subject
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect;

    /// resolve one opaque secondary token through the Auth0 `/userinfo` boundary
    fn token_profile<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect;

    /// send verification only after the primary Google identity checks pass
    fn send_verification<'effect>(
        &'effect self,
        connection: &'static str,
        email: &'effect str,
        provider: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect;

    /// link the verified secondary identity to the exact primary subject
    fn link_identity<'effect>(
        &'effect self,
        primary_subject: &'effect str,
        secondary: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect;
}

/// fixed migration-controller error fields
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IosMigrationErrorBody {
    DatabaseIdentityRequired,
    EmailVerificationRequired,
    GoogleIdentityRequired,
    IdentityMismatch,
    InternalError,
    InvalidRequest,
}

impl IosMigrationErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::DatabaseIdentityRequired => "database_identity_required",
            Self::EmailVerificationRequired => "email_verification_required",
            Self::GoogleIdentityRequired => "google_identity_required",
            Self::IdentityMismatch => "identity_mismatch",
            Self::InternalError => "internal_error",
            Self::InvalidRequest => "invalid_request",
        }
    }
}

/// one canonical controller response body
#[derive(Clone, Debug, PartialEq)]
pub enum IosMigrationResponseBody {
    Error(IosMigrationErrorBody),
    Link(IosMigrationLinkResponse),
    Status(IosMigrationStatus),
    VerificationEmail(IosMigrationVerificationEmailResponse),
}

/// preserve route errors separately from shared-handler failures
#[derive(Clone, Debug, PartialEq)]
pub enum IosMigrationApiEnvelope {
    Route {
        body: IosMigrationResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: IosMigrationResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private response metadata established before every migration handler
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IosMigrationResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral migration response
#[derive(Clone, Debug, PartialEq)]
pub struct IosMigrationResponse {
    pub envelope: IosMigrationApiEnvelope,
    pub metadata: IosMigrationResponseMetadata,
}

/// distinguish expected identity refusals from private provider failures
enum SecondaryIdentityFailure {
    Expected(IosMigrationErrorBody),
    Provider,
}

/// report status only after the required-auth boundary has produced a verified user
pub async fn handle_get_ios_migration_status<E: IosMigrationEffects>(
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> IosMigrationResponse {
    handle_get_ios_migration_status_with_status(user, || wsf_status, effects).await
}

/// sample mutable WSF status only after the final status response is ready
/// report status only after the required-auth boundary has produced a verified user
pub async fn handle_get_ios_migration_status_with_status<E: IosMigrationEffects>(
    user: &AuthorizedUser<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> IosMigrationResponse {
    let profile = match effects.profile(user.subject()).await {
        Ok(profile) if profile.subject == user.subject() => profile,
        Ok(_) | Err(_) => return failure_response(status()),
    };
    let migration = migration_status(&profile, effects);
    success_response(IosMigrationResponseBody::Status(migration), status())
}

/// send a verification email after the exact Google-primary admission checks
pub async fn handle_post_ios_migration_verification<E: IosMigrationEffects>(
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> IosMigrationResponse {
    handle_post_ios_migration_verification_with_status(user, || wsf_status, effects).await
}

/// sample mutable WSF status only after verification effects settle
/// send a verification email after the exact Google-primary admission checks
pub async fn handle_post_ios_migration_verification_with_status<E: IosMigrationEffects>(
    user: &AuthorizedUser<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> IosMigrationResponse {
    let profile = match effects.profile(user.subject()).await {
        Ok(profile) if profile.subject == user.subject() => profile,
        Ok(_) | Err(_) => return failure_response(status()),
    };
    let email = effects.normalize_email_en_us(profile.email.as_deref());
    // require the verified primary Google identity before invoking email effects
    if !is_verified_google_profile(&profile, email.is_some()) {
        return route_error_response(409, IosMigrationErrorBody::GoogleIdentityRequired, status());
    }
    let outcome = match effects
        .send_verification(
            AUTH0_DATABASE_CONNECTION,
            email.as_deref().expect("email checked above"),
            AUTH0_DATABASE_PROVIDER,
        )
        .await
    {
        Ok(outcome) => outcome,
        Err(_) => return failure_response(status()),
    };
    let verification_status = match outcome {
        IosMigrationVerificationOutcome::AlreadyVerified => {
            IosMigrationVerificationEmailResponseStatus::AlreadyVerified
        }
        IosMigrationVerificationOutcome::Sent => IosMigrationVerificationEmailResponseStatus::Sent,
        IosMigrationVerificationOutcome::UserNotFound => {
            return route_error_response(
                409,
                IosMigrationErrorBody::DatabaseIdentityRequired,
                status(),
            );
        }
    };
    success_response(
        IosMigrationResponseBody::VerificationEmail(IosMigrationVerificationEmailResponse {
            status: verification_status,
        }),
        status(),
    )
}

/// validate, authenticate, compare, and link one secondary database identity
pub async fn handle_post_ios_migration_link<E: IosMigrationEffects>(
    user: &AuthorizedUser<'_>,
    input: IosMigrationLinkInput<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> IosMigrationResponse {
    handle_post_ios_migration_link_with_status(user, input, || wsf_status, effects).await
}

/// sample mutable WSF status only after every link effect settles
/// validate, authenticate, compare, and link one secondary database identity
pub async fn handle_post_ios_migration_link_with_status<E: IosMigrationEffects>(
    user: &AuthorizedUser<'_>,
    input: IosMigrationLinkInput<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> IosMigrationResponse {
    let Some(access_token) = valid_secondary_token(input) else {
        return route_error_response(400, IosMigrationErrorBody::InvalidRequest, status());
    };
    let primary = match effects.profile(user.subject()).await {
        Ok(profile) if profile.subject == user.subject() => profile,
        Ok(_) | Err(_) => return failure_response(status()),
    };
    if !is_verified_google_profile(
        &primary,
        effects
            .normalize_email_en_us(primary.email.as_deref())
            .is_some(),
    ) {
        return route_error_response(409, IosMigrationErrorBody::GoogleIdentityRequired, status());
    }
    if find_database_identity(&primary).is_some() {
        return success_response(
            IosMigrationResponseBody::Link(IosMigrationLinkResponse {
                status: IosMigrationLinkResponseStatus::AlreadyLinked,
            }),
            status(),
        );
    }
    let secondary = match verify_secondary_identity(access_token, &primary, effects).await {
        Ok(identity) => identity,
        Err(SecondaryIdentityFailure::Expected(error)) => {
            return route_error_response(409, error, status());
        }
        Err(SecondaryIdentityFailure::Provider) => return failure_response(status()),
    };
    let link_status = match effects.link_identity(user.subject(), &secondary).await {
        Ok(status) => status,
        Err(_) => return failure_response(status()),
    };
    success_response(
        IosMigrationResponseBody::Link(IosMigrationLinkResponse {
            status: link_status,
        }),
        status(),
    )
}

/// preserve the request validator's exact key and UTF-16 length bounds
fn valid_secondary_token(input: IosMigrationLinkInput<'_>) -> Option<&str> {
    let IosMigrationLinkInput::Object {
        secondary_access_token: Some(token),
        has_other_keys: false,
    } = input
    else {
        return None;
    };
    let code_units = token.encode_utf16().count();
    (code_units > 0 && code_units <= 16_384).then_some(token)
}

/// verify the token subject and the canonical database profile before linking
async fn verify_secondary_identity<E: IosMigrationEffects>(
    access_token: &str,
    primary: &IosMigrationProfile,
    effects: &E,
) -> Result<IosMigrationProviderIdentity, SecondaryIdentityFailure> {
    let token = effects
        .token_profile(access_token)
        .await
        .map_err(|_| SecondaryIdentityFailure::Provider)?;
    // require a database-provider token subject
    if !token.subject.starts_with("auth0|") {
        return Err(SecondaryIdentityFailure::Expected(
            IosMigrationErrorBody::DatabaseIdentityRequired,
        ));
    }
    // require verification before the Management API lookup
    if !token.email_verified {
        return Err(SecondaryIdentityFailure::Expected(
            IosMigrationErrorBody::EmailVerificationRequired,
        ));
    }
    let secondary = effects
        .profile(&token.subject)
        .await
        .map_err(|_| SecondaryIdentityFailure::Provider)?;
    let Some(identity) = find_database_identity(&secondary).cloned() else {
        return Err(SecondaryIdentityFailure::Expected(
            IosMigrationErrorBody::IdentityMismatch,
        ));
    };
    let primary_email = effects.normalize_email_en_us(primary.email.as_deref());
    let token_email = effects.normalize_email_en_us(token.email.as_deref());
    let secondary_email = effects.normalize_email_en_us(secondary.email.as_deref());
    // enforce the Management API helper's subject proof inside the replaceable port
    if secondary.subject != token.subject
        || !subject_matches_identity(
            AUTH0_DATABASE_PROVIDER,
            &identity.user_id,
            &secondary.subject,
        )
        || !secondary.email_verified
        || primary_email.is_none()
        || token_email != primary_email
        || secondary_email != primary_email
    {
        return Err(SecondaryIdentityFailure::Expected(
            IosMigrationErrorBody::IdentityMismatch,
        ));
    }
    Ok(identity)
}

/// project the status from the verified Google profile and existing database identity
fn migration_status<E: IosMigrationEffects>(
    profile: &IosMigrationProfile,
    effects: &E,
) -> IosMigrationStatus {
    let email = effects.normalize_email_en_us(profile.email.as_deref());
    // unsupported profiles cannot expose even a normalized email
    if !is_verified_google_profile(profile, email.is_some()) {
        return IosMigrationStatus::Unsupported;
    }
    let email = email.expect("email checked above");
    // an existing database identity completes migration
    if find_database_identity(profile).is_some() {
        IosMigrationStatus::Complete { email }
    } else {
        IosMigrationStatus::Eligible { email }
    }
}

/// require Google to be the verified primary provider
fn is_verified_google_profile(profile: &IosMigrationProfile, has_normalized_email: bool) -> bool {
    profile.subject.starts_with("google-oauth2|")
        && profile.email_verified
        && has_normalized_email
        && has_primary_identity(profile, AUTH0_GOOGLE_CONNECTION)
}

/// find the exact configured database identity
fn find_database_identity(profile: &IosMigrationProfile) -> Option<&IosMigrationProviderIdentity> {
    profile.identities.iter().find(|identity| {
        identity.provider == AUTH0_DATABASE_PROVIDER
            && identity.connection == AUTH0_DATABASE_CONNECTION
    })
}

/// require the provider identity to reconstruct the profile subject
fn has_primary_identity(profile: &IosMigrationProfile, provider: &str) -> bool {
    profile.identities.iter().any(|identity| {
        identity.provider == provider
            && subject_matches_identity(provider, &identity.user_id, &profile.subject)
    })
}

/// compare provider and user id without allocating or parsing either opaque component
fn subject_matches_identity(provider: &str, user_id: &str, subject: &str) -> bool {
    subject
        .strip_prefix(provider)
        .and_then(|suffix| suffix.strip_prefix('|'))
        == Some(user_id)
}

/// build a successful private route response
fn success_response(body: IosMigrationResponseBody, wsf_status: WsfStatus) -> IosMigrationResponse {
    IosMigrationResponse {
        envelope: IosMigrationApiEnvelope::Route { body, wsf_status },
        metadata: metadata(200, None),
    }
}

/// build an expected route rejection
fn route_error_response(
    status: u16,
    error: IosMigrationErrorBody,
    wsf_status: WsfStatus,
) -> IosMigrationResponse {
    IosMigrationResponse {
        envelope: IosMigrationApiEnvelope::Route {
            body: IosMigrationResponseBody::Error(error),
            wsf_status,
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide provider failures behind the shared API error handler
fn failure_response(wsf_status: WsfStatus) -> IosMigrationResponse {
    IosMigrationResponse {
        envelope: IosMigrationApiEnvelope::ErrorHandler {
            body: IosMigrationResponseBody::Error(IosMigrationErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// preserve the router-wide no-store header on every outcome
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> IosMigrationResponseMetadata {
    IosMigrationResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
