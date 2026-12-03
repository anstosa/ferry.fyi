use super::*;
use crate::contract::generated_native_checkin_policy::{
    AUTOMATIC_CHECKIN_NATIVE_SCOPES, AutomaticCheckinCredentialExpiryBucket,
    AutomaticEnrollmentDeviceV1Health, AutomaticEnrollmentPlatform, AutomaticNativeEndpointUrlsV1,
};

const WSF_STATUS: WsfStatus = WsfStatus {
    offline: false,
    core_ready: Some(true),
    warming: Some(false),
};

/// construct a synthetic credential result to verify source property order
fn credential() -> AutomaticEnrollmentCredentialV1 {
    AutomaticEnrollmentCredentialV1 {
        bearer_token: "inert-fixture-not-a-credential".into(),
        enrollment_id: "fixture-enrollment".into(),
        expires_at_ms: 2000.0,
        rotate_after_ms: 1000.0,
        schema_version: AutomaticCheckinSchemaVersion,
        scopes: AUTOMATIC_CHECKIN_NATIVE_SCOPES.to_vec(),
        server_policy_generation: 8.0,
        urls: AutomaticNativeEndpointUrlsV1 {
            candidates: "https://example.invalid/candidates".into(),
            config: "https://example.invalid/config".into(),
            enrollment: "https://example.invalid/enrollment".into(),
            status: "https://example.invalid/status".into(),
        },
    }
}

/// preserve identical credential representation and distinct create/rotate status
#[test]
fn projects_create_and_rotate_wire_contracts() {
    let credential = credential();
    let created = encode_enrollment_lifecycle_response(
        EnrollmentLifecycleBody::Created(&credential),
        WSF_STATUS,
    )
    .unwrap();
    let rotated = encode_enrollment_lifecycle_response(
        EnrollmentLifecycleBody::Rotated(&credential),
        WSF_STATUS,
    )
    .unwrap();
    assert_eq!(created.metadata().status, 201);
    assert_eq!(rotated.metadata().status, 200);
    assert_eq!(created.metadata().cache_control, "no-store");
    assert_eq!(created.metadata().cdn_cache_control, "no-store");
    assert_eq!(created.metadata().surrogate_control, "no-store");
    assert_eq!(created.metadata().x_robots_tag, None);
    assert_eq!(created.representation(), rotated.representation());
    assert_eq!(created.plan(Freshness::default()).status, 201);
    assert_eq!(created.representation(), br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"bearerToken":"inert-fixture-not-a-credential","enrollmentId":"fixture-enrollment","expiresAtMs":2000,"rotateAfterMs":1000,"schemaVersion":1,"scopes":["automatic-checkins:config:read","automatic-checkins:status:read","automatic-checkins:candidates:write","automatic-checkins:enrollment:revoke"],"serverPolicyGeneration":8,"urls":{"candidates":"https://example.invalid/candidates","config":"https://example.invalid/config","enrollment":"https://example.invalid/enrollment","status":"https://example.invalid/status"}}}"#);
}

/// preserve explicit revoked null and exact device projection
#[test]
fn projects_health_wire_contract() {
    let result = AutomaticEnrollmentHealthResultV1 {
        enrollment: AutomaticEnrollmentDeviceV1 {
            active: true,
            capability_version: AutomaticCheckinCapabilityVersion,
            detector_enabled: true,
            enrollment_id: "fixture-enrollment".into(),
            expires_at_ms: 2000.0,
            health: AutomaticEnrollmentDeviceV1Health::Healthy,
            platform: AutomaticEnrollmentPlatform::Android,
            revoked_at_ms: NullableValue::Null,
        },
        schema_version: AutomaticCheckinSchemaVersion,
        server_policy_generation: 9.0,
    };
    let response = encode_enrollment_lifecycle_response(
        EnrollmentLifecycleBody::HealthUpdated(&result),
        WSF_STATUS,
    )
    .unwrap();
    assert_eq!(response.plan(Freshness::default()).status, 200);
    assert_eq!(response.representation(), br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"enrollment":{"active":true,"capabilityVersion":1,"detectorEnabled":true,"enrollmentId":"fixture-enrollment","expiresAtMs":2000,"health":"healthy","platform":"android","revokedAtMs":null},"schemaVersion":1,"serverPolicyGeneration":9}}"#);
}

/// acknowledge with only the source's fixed privacy-minimal status fields
#[test]
fn projects_acknowledgement_wire_contract() {
    let status = AutomaticNativePolicyStatusV1 {
        automatic_enabled: true,
        credential_expiry_bucket: AutomaticCheckinCredentialExpiryBucket::SevenDaysOrMore,
        rotate_recommended: false,
        schema_version: AutomaticCheckinSchemaVersion,
        server_policy_generation: 9.0,
    };
    let response = encode_enrollment_lifecycle_response(
        EnrollmentLifecycleBody::Acknowledged(&status),
        WSF_STATUS,
    )
    .unwrap();
    assert_eq!(response.representation(), br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"automaticEnabled":true,"credentialExpiryBucket":"seven_days_or_more","rotateRecommended":false,"schemaVersion":1,"serverPolicyGeneration":9}}"#);
}

/// preserve every canonical public code without carrying internal details
#[test]
fn projects_fixed_errors_and_shared_error_order() {
    use EnrollmentLifecycleFailure::*;
    // test every fixed route failure and the shared handler separately
    for (failure, expected_status, code) in [
        (AutomaticPolicyDisabled, 403, "automatic_policy_disabled"),
        (
            CredentialConfigurationUnavailable,
            503,
            "credential_configuration_unavailable",
        ),
        (EnrollmentExpired, 410, "enrollment_expired"),
        (EnrollmentNotFound, 404, "enrollment_not_found"),
        (EnrollmentRevoked, 410, "enrollment_revoked"),
        (InstallationMismatch, 409, "installation_mismatch"),
        (InvalidEnrollmentRequest, 400, "invalid_enrollment_request"),
        (RotationInProgress, 409, "rotation_in_progress"),
        (RotationNotDue, 409, "rotation_not_due"),
        (RotationNotPending, 409, "rotation_not_pending"),
        (UnsupportedOs, 422, "unsupported_os"),
        (ResourceNotFound, 404, "resource_not_found"),
        (InternalError, 500, "internal_error"),
    ] {
        let response = encode_enrollment_lifecycle_response(
            EnrollmentLifecycleBody::Error {
                method: EnrollmentLifecycleMethod::Put,
                failure,
            },
            WSF_STATUS,
        )
        .unwrap();
        assert_eq!(response.metadata().status, expected_status);
        assert_eq!(response.metadata().x_robots_tag, Some("noindex, noarchive"));
        assert_eq!(response.metadata().cache_control, "no-store");
        // retain the distinct shared-handler order for unexpected errors
        let expected = if failure == InternalError {
            format!(
                "{{\"body\":{{\"error\":\"{code}\"}},\"wsfStatus\":{{\"coreReady\":true,\"offline\":false,\"warming\":false}}}}"
            )
        } else {
            format!(
                "{{\"wsfStatus\":{{\"coreReady\":true,\"offline\":false,\"warming\":false}},\"body\":{{\"error\":\"{code}\"}}}}"
            )
        };
        assert_eq!(response.representation(), expected.as_bytes());
    }
}
