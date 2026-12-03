//! authenticated enrollment lifecycle route composition through committed source owners

use crate::contract::generated_seo::JsonValue;
use crate::{
    contract::generated_native_checkin_policy::AutomaticNativeEndpointUrlsV1,
    http::application_auth::AuthorizedUser,
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
        native_enrollment_admission::NativeEnrollmentPlatform,
        native_enrollment_create::{
            NativeEnrollmentCreateError, NativeEnrollmentCreateInput,
            NativeEnrollmentCreateNonceHash, NativeEnrollmentCreateReadiness,
            NativeEnrollmentCreateRejection,
        },
        native_enrollment_create_service::{
            NativeEnrollmentCreateServiceCallbackError, NativeEnrollmentCreateServiceDatabase,
            NativeEnrollmentCreateServiceError, NativeEnrollmentCreateServiceIssuer,
            create_managed_native_enrollment,
        },
        native_enrollment_health_ack::{
            NativeEnrollmentHealthAckRejection, NativeEnrollmentHealthInput,
            NativeInstallationNonceHash,
        },
        native_enrollment_health_ack_service::{
            CommittedNativeEnrollmentAcknowledgement, CommittedNativeEnrollmentHealth,
            NativeEnrollmentHealthAckServiceDatabase,
            acknowledge_managed_native_enrollment_rotation,
            update_managed_native_enrollment_health,
        },
        native_enrollment_revocation::NativeEnrollmentId,
        native_enrollment_rotate::{
            NativeEnrollmentRotationReadiness, NativeEnrollmentRotationRejection,
        },
        native_enrollment_rotate_service::{
            CommittedNativeEnrollmentRotation, NativeEnrollmentRotationCredentialIssuer,
            NativeEnrollmentRotationServiceDatabase, rotate_managed_native_enrollment_credential,
        },
        native_enrollment_token_timing::EnrollmentTokenPolicy,
        native_subject_policy_transaction::ManagedNativePolicyFailure,
    },
};

use super::{
    authenticated_enrollment_lifecycle_wire::{
        EnrollmentLifecycleBody, EnrollmentLifecycleFailure as Failure,
        EnrollmentLifecycleMethod as Method, EnrollmentLifecycleWireResponse,
        encode_enrollment_lifecycle_response,
    },
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeStatusPort,
    },
    native_enrollment_lifecycle_input::{
        AutomaticEnrollmentInstallationNonce, parse_automatic_enrollment_bootstrap_request,
        parse_automatic_enrollment_health_update, parse_automatic_enrollment_rotation_request,
    },
    public_schedule_json::ScheduleWireError,
};

/// nonce hashing is provided by the approved cryptographic runtime, never by route code
pub trait EnrollmentLifecycleNonceHasher {
    type Error;

    /// derive the canonical installation SHA-256 identity from validated input
    fn installation_nonce_hash(
        &mut self,
        nonce: AutomaticEnrollmentInstallationNonce<'_>,
    ) -> Result<String, Self::Error>;
}

/// one prevalidated issuance configuration provided by the existing trusted runtime owner
pub struct EnrollmentLifecycleIssueConfiguration {
    pub token_policy: EnrollmentTokenPolicy,
    pub urls: AutomaticNativeEndpointUrlsV1,
}

/// resolve trusted origin, credential configuration and duration policy before readiness
pub trait EnrollmentLifecycleIssueConfigurationPort {
    type Error;

    /// resolve only configured server origin, never a request-supplied destination
    fn resolve_validated_issue_configuration(
        &mut self,
    ) -> Result<EnrollmentLifecycleIssueConfiguration, Self::Error>;
}

/// common private lifecycle boundary retains feature admission and final status ownership
pub struct EnrollmentLifecycleCommonPorts<'a, A, H, S> {
    pub admission: &'a mut A,
    pub nonce_hasher: &'a mut H,
    pub status: &'a mut S,
}

/// creation route retains its exact existing readiness, transaction and credential owners
pub struct EnrollmentLifecycleCreatePorts<'a, A, H, S, C, R, D, I> {
    pub common: EnrollmentLifecycleCommonPorts<'a, A, H, S>,
    pub configuration: &'a mut C,
    pub readiness: &'a mut R,
    pub database: &'a mut D,
    pub issuer: &'a mut I,
}

/// rotation route retains its independent managed transaction and credential owners
pub struct EnrollmentLifecycleRotatePorts<'a, A, H, S, C, R, D, I> {
    pub common: EnrollmentLifecycleCommonPorts<'a, A, H, S>,
    pub configuration: &'a mut C,
    pub readiness: &'a mut R,
    pub database: &'a mut D,
    pub issuer: &'a mut I,
}

/// health and acknowledgement share the exact locked subject policy owner
pub struct EnrollmentLifecycleHealthAckPorts<'a, A, H, S, D> {
    pub common: EnrollmentLifecycleCommonPorts<'a, A, H, S>,
    pub database: &'a mut D,
}

/// retain the source middleware ordering before parsing or accessing service ports
async fn admit<A: AuthenticatedEnrollmentAdmission>(
    admission: &mut A,
    subject: &str,
) -> Result<(), Failure> {
    match admission.leaderboards_enabled(subject).await {
        Ok(true) => {}
        Ok(false) => return Err(Failure::ResourceNotFound),
        Err(_) => return Err(Failure::InternalError),
    }
    match admission.automatic_checkins_enabled(subject).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Failure::ResourceNotFound),
        Err(_) => Err(Failure::InternalError),
    }
}

/// serialize fixed failures with one final status sample
fn failed<S: AuthenticatedEnrollmentRevokeStatusPort>(
    status: &mut S,
    method: Method,
    failure: Failure,
) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError> {
    encode_enrollment_lifecycle_response(
        EnrollmentLifecycleBody::Error { method, failure },
        status.wsf_status(),
    )
}

/// create one subject-owned enrollment only through the committed managed service
pub async fn create_authenticated_enrollment_route<A, H, S, C, R, D, I>(
    user: &AuthorizedUser<'_>,
    body: &JsonValue,
    now: Time,
    ports: EnrollmentLifecycleCreatePorts<'_, A, H, S, C, R, D, I>,
) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentCreateReadiness,
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
{
    let common = ports.common;
    // finish source middleware before entering the route parser
    if let Err(failure) = admit(common.admission, user.subject()).await {
        return failed(common.status, Method::Post, failure);
    }
    let Some(parsed) = parse_automatic_enrollment_bootstrap_request(body) else {
        return failed(
            common.status,
            Method::Post,
            Failure::InvalidEnrollmentRequest,
        );
    };
    // the canonical unsupported-os error precedes runtime configuration and hashing
    if parsed.platform == NativeEnrollmentPlatform::Android
        && parsed.android_sdk_int.is_some_and(|sdk| sdk < 29)
    {
        return failed(common.status, Method::Post, Failure::UnsupportedOs);
    }
    let Ok(configuration) = ports.configuration.resolve_validated_issue_configuration() else {
        return failed(
            common.status,
            Method::Post,
            Failure::CredentialConfigurationUnavailable,
        );
    };
    let Some(hash) = common
        .nonce_hasher
        .installation_nonce_hash(parsed.installation_nonce)
        .ok()
        .and_then(NativeEnrollmentCreateNonceHash::parse)
    else {
        return failed(common.status, Method::Post, Failure::InternalError);
    };
    let Some(input) = NativeEnrollmentCreateInput::new(
        parsed.platform,
        parsed.android_sdk_int,
        hash,
        parsed
            .replaces_enrollment_id
            .map(|id| id.as_str().to_owned()),
        configuration.token_policy,
    ) else {
        return failed(
            common.status,
            Method::Post,
            Failure::InvalidEnrollmentRequest,
        );
    };
    match create_managed_native_enrollment(
        ports.readiness,
        ports.database,
        ports.issuer,
        user.subject(),
        input,
        now,
        configuration.urls,
    ) {
        Ok(result) => encode_enrollment_lifecycle_response(
            EnrollmentLifecycleBody::Created(&result),
            common.status.wsf_status(),
        ),
        Err(error) => failed(common.status, Method::Post, create_failure(error)),
    }
}

/// update one detector health record with exact bound identity and commit semantics
pub async fn update_authenticated_enrollment_health_route<A, H, S, D>(
    user: &AuthorizedUser<'_>,
    enrollment_id: &str,
    body: &JsonValue,
    now: Time,
    ports: EnrollmentLifecycleHealthAckPorts<'_, A, H, S, D>,
) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
{
    let common = ports.common;
    // reject feature denial before parsing or hashing
    if let Err(failure) = admit(common.admission, user.subject()).await {
        return failed(common.status, Method::Put, failure);
    }
    let (Some(parsed), Some(id)) = (
        parse_automatic_enrollment_health_update(body),
        NativeEnrollmentId::parse(enrollment_id),
    ) else {
        return failed(
            common.status,
            Method::Put,
            Failure::InvalidEnrollmentRequest,
        );
    };
    let Ok(hash) = common
        .nonce_hasher
        .installation_nonce_hash(parsed.installation_nonce)
    else {
        return failed(common.status, Method::Put, Failure::InternalError);
    };
    let Some(hash) = NativeInstallationNonceHash::parse(&hash) else {
        return failed(common.status, Method::Put, Failure::InternalError);
    };
    let input = NativeEnrollmentHealthInput {
        detector_enabled: parsed.detector_enabled,
        health: parsed.health,
        installation_nonce_hash: hash,
    };
    match update_managed_native_enrollment_health(ports.database, user.subject(), id, input, now) {
        Ok(CommittedNativeEnrollmentHealth::Updated(result)) => {
            encode_enrollment_lifecycle_response(
                EnrollmentLifecycleBody::HealthUpdated(&result),
                common.status.wsf_status(),
            )
        }
        Ok(CommittedNativeEnrollmentHealth::Rejected(rejection)) => {
            failed(common.status, Method::Put, health_ack_failure(rejection))
        }
        Err(_) => failed(common.status, Method::Put, Failure::InternalError),
    }
}

/// rotate one bound credential only through the committed managed service
pub async fn rotate_authenticated_enrollment_route<A, H, S, C, R, D, I>(
    user: &AuthorizedUser<'_>,
    enrollment_id: &str,
    body: &JsonValue,
    now: Time,
    ports: EnrollmentLifecycleRotatePorts<'_, A, H, S, C, R, D, I>,
) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentRotationReadiness,
    D: NativeEnrollmentRotationServiceDatabase,
    I: NativeEnrollmentRotationCredentialIssuer,
{
    let common = ports.common;
    // preserve parent and automatic middleware before all service effects
    if let Err(failure) = admit(common.admission, user.subject()).await {
        return failed(common.status, Method::Post, failure);
    }
    let (Some(parsed), Some(id)) = (
        parse_automatic_enrollment_rotation_request(body),
        NativeEnrollmentId::parse(enrollment_id),
    ) else {
        return failed(
            common.status,
            Method::Post,
            Failure::InvalidEnrollmentRequest,
        );
    };
    let Ok(configuration) = ports.configuration.resolve_validated_issue_configuration() else {
        return failed(
            common.status,
            Method::Post,
            Failure::CredentialConfigurationUnavailable,
        );
    };
    let Ok(hash) = common
        .nonce_hasher
        .installation_nonce_hash(parsed.installation_nonce)
    else {
        return failed(common.status, Method::Post, Failure::InternalError);
    };
    let Some(hash) = NativeInstallationNonceHash::parse(&hash) else {
        return failed(common.status, Method::Post, Failure::InternalError);
    };
    match rotate_managed_native_enrollment_credential(
        ports.database,
        ports.readiness,
        ports.issuer,
        user.subject(),
        id,
        hash,
        now,
        configuration.token_policy,
        configuration.urls,
    ) {
        Ok(CommittedNativeEnrollmentRotation::Rotated(result)) => {
            encode_enrollment_lifecycle_response(
                EnrollmentLifecycleBody::Rotated(&result),
                common.status.wsf_status(),
            )
        }
        Ok(CommittedNativeEnrollmentRotation::Rejected(rejection)) => {
            failed(common.status, Method::Post, rotation_failure(rejection))
        }
        Err(_) => failed(common.status, Method::Post, Failure::InternalError),
    }
}

/// acknowledge one bound enrollment rotation through the committed managed service
pub async fn acknowledge_authenticated_enrollment_rotation_route<A, H, S, D>(
    user: &AuthorizedUser<'_>,
    enrollment_id: &str,
    body: &JsonValue,
    now: Time,
    ports: EnrollmentLifecycleHealthAckPorts<'_, A, H, S, D>,
) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
{
    let common = ports.common;
    // retain the same middleware ordering as the three other lifecycle routes
    if let Err(failure) = admit(common.admission, user.subject()).await {
        return failed(common.status, Method::Post, failure);
    }
    let (Some(parsed), Some(id)) = (
        parse_automatic_enrollment_rotation_request(body),
        NativeEnrollmentId::parse(enrollment_id),
    ) else {
        return failed(
            common.status,
            Method::Post,
            Failure::InvalidEnrollmentRequest,
        );
    };
    let Ok(hash) = common
        .nonce_hasher
        .installation_nonce_hash(parsed.installation_nonce)
    else {
        return failed(common.status, Method::Post, Failure::InternalError);
    };
    let Some(hash) = NativeInstallationNonceHash::parse(&hash) else {
        return failed(common.status, Method::Post, Failure::InternalError);
    };
    match acknowledge_managed_native_enrollment_rotation(
        ports.database,
        user.subject(),
        id,
        hash,
        now,
    ) {
        Ok(CommittedNativeEnrollmentAcknowledgement::Acknowledged(result)) => {
            encode_enrollment_lifecycle_response(
                EnrollmentLifecycleBody::Acknowledged(&result),
                common.status.wsf_status(),
            )
        }
        Ok(CommittedNativeEnrollmentAcknowledgement::Rejected(rejection)) => {
            failed(common.status, Method::Post, health_ack_failure(rejection))
        }
        Err(_) => failed(common.status, Method::Post, Failure::InternalError),
    }
}

/// map only fixed create rejections whose transaction cleanup succeeded
fn create_failure<D, I>(error: NativeEnrollmentCreateServiceError<D, I>) -> Failure {
    let rejection = match error {
        NativeEnrollmentCreateServiceError::Preparation(rejection) => rejection,
        NativeEnrollmentCreateServiceError::Managed(error) if error.cleanup_failure.is_none() => {
            match error.failure {
                ManagedNativePolicyFailure::Callback(
                    NativeEnrollmentCreateServiceCallbackError::Transition(
                        NativeEnrollmentCreateError::Rejected(rejection),
                    ),
                ) => rejection,
                _ => return Failure::InternalError,
            }
        }
        NativeEnrollmentCreateServiceError::Managed(_) => return Failure::InternalError,
    };
    match rejection {
        NativeEnrollmentCreateRejection::AutomaticPolicyDisabled => {
            Failure::AutomaticPolicyDisabled
        }
        NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable => {
            Failure::CredentialConfigurationUnavailable
        }
        NativeEnrollmentCreateRejection::EnrollmentNotFound => Failure::EnrollmentNotFound,
        NativeEnrollmentCreateRejection::InvalidEnrollmentRequest => {
            Failure::InvalidEnrollmentRequest
        }
        NativeEnrollmentCreateRejection::UnsupportedOs => Failure::UnsupportedOs,
    }
}

/// map fixed committed health and acknowledgement rejections
fn health_ack_failure(rejection: NativeEnrollmentHealthAckRejection) -> Failure {
    match rejection {
        NativeEnrollmentHealthAckRejection::EnrollmentExpired => Failure::EnrollmentExpired,
        NativeEnrollmentHealthAckRejection::EnrollmentNotFound => Failure::EnrollmentNotFound,
        NativeEnrollmentHealthAckRejection::EnrollmentRevoked => Failure::EnrollmentRevoked,
        NativeEnrollmentHealthAckRejection::InstallationMismatch => Failure::InstallationMismatch,
        NativeEnrollmentHealthAckRejection::RotationNotPending => Failure::RotationNotPending,
    }
}

/// map fixed committed rotation rejections
fn rotation_failure(rejection: NativeEnrollmentRotationRejection) -> Failure {
    match rejection {
        NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable => {
            Failure::CredentialConfigurationUnavailable
        }
        NativeEnrollmentRotationRejection::EnrollmentExpired => Failure::EnrollmentExpired,
        NativeEnrollmentRotationRejection::EnrollmentNotFound => Failure::EnrollmentNotFound,
        NativeEnrollmentRotationRejection::EnrollmentRevoked => Failure::EnrollmentRevoked,
        NativeEnrollmentRotationRejection::InstallationMismatch => Failure::InstallationMismatch,
        NativeEnrollmentRotationRejection::RotationInProgress => Failure::RotationInProgress,
        NativeEnrollmentRotationRejection::RotationNotDue => Failure::RotationNotDue,
    }
}

#[cfg(test)]
#[path = "authenticated_enrollment_lifecycle_route_tests.rs"]
mod tests;
