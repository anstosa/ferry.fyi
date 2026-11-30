use std::collections::BTreeMap;

use super::*;

const SERVICE_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
const NONCE: &str = "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM";
const ENROLLMENT_ID: &str = "00000000-0000-4000-8000-000000000001";

/// construct one JSON object
fn object(fields: impl IntoIterator<Item = (&'static str, JsonValue)>) -> JsonValue {
    JsonValue::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// construct one canonical android bootstrap
fn android_bootstrap() -> JsonValue {
    object([
        ("androidSdkInt", JsonValue::Number(29.0)),
        ("capabilityVersion", JsonValue::Number(1.0)),
        ("installationNonce", JsonValue::String(NONCE.into())),
        ("platform", JsonValue::String("android".into())),
        ("schemaVersion", JsonValue::Number(1.0)),
    ])
}

/// pin source-owned strictness predicates
#[test]
fn pins_canonical_parser_contracts() {
    // require every source-owned constraint
    for token in [
        "BASE64URL_32_BYTE_PATTERN",
        "Buffer.from(value, \"base64url\").length === TOKEN_BYTE_LENGTH",
        "Buffer.from(value, \"base64url\").toString(\"base64url\") === value",
        "platform === \"android\"",
        "(androidSdkInt as number) > 10_000",
        "platform === \"ios\" && androidSdkInt !== undefined",
        "[\"degraded\", \"disabled\", \"healthy\", \"pending\"]",
    ] {
        assert!(
            SERVICE_SOURCE.contains(token),
            "missing source token: {token}"
        );
    }
}

/// admit exact android and ios bootstrap shapes
#[test]
fn parses_platform_bound_bootstraps() {
    let android = android_bootstrap();
    let parsed = parse_automatic_enrollment_bootstrap_request(&android).unwrap();
    assert_eq!(parsed.android_sdk_int, Some(29));
    assert_eq!(parsed.platform, NativeEnrollmentPlatform::Android);
    assert_eq!(parsed.installation_nonce.as_str(), NONCE);
    assert_eq!(parsed.schema_version, 1);

    let ios = object([
        ("capabilityVersion", JsonValue::Number(1.0)),
        ("installationNonce", JsonValue::String(NONCE.into())),
        ("platform", JsonValue::String("ios".into())),
        (
            "replacesEnrollmentId",
            JsonValue::String(ENROLLMENT_ID.into()),
        ),
        ("schemaVersion", JsonValue::Number(1.0)),
    ]);
    let parsed = parse_automatic_enrollment_bootstrap_request(&ios).unwrap();
    assert_eq!(parsed.android_sdk_int, None);
    assert_eq!(parsed.platform, NativeEnrollmentPlatform::Ios);
    assert_eq!(
        parsed.replaces_enrollment_id.unwrap().as_str(),
        ENROLLMENT_ID
    );
}

/// reject every platform or exact-key violation
#[test]
fn rejects_bootstrap_shape_and_platform_drift() {
    let mut cases = vec![JsonValue::Null, object([])];
    // vary each typed bootstrap field independently
    for (field, value) in [
        ("androidSdkInt", JsonValue::Number(-1.0)),
        ("androidSdkInt", JsonValue::Number(10_001.0)),
        ("androidSdkInt", JsonValue::Number(29.5)),
        ("androidSdkInt", JsonValue::String("29".into())),
        ("capabilityVersion", JsonValue::Number(2.0)),
        ("installationNonce", JsonValue::String("short".into())),
        ("platform", JsonValue::String("web".into())),
        ("schemaVersion", JsonValue::Number(2.0)),
    ] {
        let JsonValue::Object(mut fields) = android_bootstrap() else {
            unreachable!()
        };
        fields.insert(field.into(), value);
        cases.push(JsonValue::Object(fields));
    }
    let JsonValue::Object(mut unknown) = android_bootstrap() else {
        unreachable!()
    };
    unknown.insert("deviceModel".into(), JsonValue::String("forbidden".into()));
    cases.push(JsonValue::Object(unknown));
    let JsonValue::Object(mut missing) = android_bootstrap() else {
        unreachable!()
    };
    missing.remove("installationNonce");
    cases.push(JsonValue::Object(missing));
    let JsonValue::Object(mut ios_field) = android_bootstrap() else {
        unreachable!()
    };
    ios_field.insert("platform".into(), JsonValue::String("ios".into()));
    cases.push(JsonValue::Object(ios_field));
    let JsonValue::Object(mut invalid_replacement) = android_bootstrap() else {
        unreachable!()
    };
    invalid_replacement.insert(
        "replacesEnrollmentId".into(),
        JsonValue::String("not-a-uuid".into()),
    );
    cases.push(JsonValue::Object(invalid_replacement));
    // reject every malformed candidate
    for candidate in cases {
        assert!(parse_automatic_enrollment_bootstrap_request(&candidate).is_none());
    }
}

/// match canonical base64url round-trip behavior
#[test]
fn validates_canonical_installation_nonce() {
    let parsed = AutomaticEnrollmentInstallationNonce::parse(NONCE).unwrap();
    assert!(!format!("{parsed:?}").contains(NONCE));
    assert_eq!(
        AutomaticEnrollmentInstallationNonce::parse(NONCE)
            .unwrap()
            .as_str(),
        NONCE
    );
    let mut noncanonical = NONCE.as_bytes().to_vec();
    noncanonical[42] = b'N';
    let noncanonical = String::from_utf8(noncanonical).unwrap();
    // reject length alphabet padding and trailing-bit drift
    for invalid in [
        "short",
        "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAw=",
        "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAw/",
        noncanonical.as_str(),
    ] {
        assert!(AutomaticEnrollmentInstallationNonce::parse(invalid).is_none());
    }
}

/// parse only the four exact health values
#[test]
fn parses_strict_health_updates() {
    // admit each canonical health literal
    for (literal, expected) in [
        ("degraded", AuthenticatedEnrollmentHealth::Degraded),
        ("disabled", AuthenticatedEnrollmentHealth::Disabled),
        ("healthy", AuthenticatedEnrollmentHealth::Healthy),
        ("pending", AuthenticatedEnrollmentHealth::Pending),
    ] {
        let input = object([
            ("detectorEnabled", JsonValue::Boolean(true)),
            ("health", JsonValue::String(literal.into())),
            ("installationNonce", JsonValue::String(NONCE.into())),
            ("schemaVersion", JsonValue::Number(1.0)),
        ]);
        let parsed = parse_automatic_enrollment_health_update(&input).unwrap();
        assert!(parsed.detector_enabled);
        assert_eq!(parsed.health, expected);
        assert_eq!(parsed.installation_nonce.as_str(), NONCE);
    }
    // reject wrong field types and unknown health
    for invalid in [
        object([
            ("detectorEnabled", JsonValue::String("true".into())),
            ("health", JsonValue::String("healthy".into())),
            ("installationNonce", JsonValue::String(NONCE.into())),
            ("schemaVersion", JsonValue::Number(1.0)),
        ]),
        object([
            ("detectorEnabled", JsonValue::Boolean(true)),
            ("health", JsonValue::String("unknown".into())),
            ("installationNonce", JsonValue::String(NONCE.into())),
            ("schemaVersion", JsonValue::Number(1.0)),
        ]),
    ] {
        assert!(parse_automatic_enrollment_health_update(&invalid).is_none());
    }
}

/// share one exact parser between rotation and acknowledgement routes
#[test]
fn parses_strict_rotation_and_acknowledgement_input() {
    let valid = object([
        ("installationNonce", JsonValue::String(NONCE.into())),
        ("schemaVersion", JsonValue::Number(1.0)),
    ]);
    let parsed = parse_automatic_enrollment_rotation_request(&valid).unwrap();
    assert_eq!(parsed.installation_nonce.as_str(), NONCE);
    let invalid = object([
        ("installationNonce", JsonValue::String(NONCE.into())),
        ("rawCandidate", JsonValue::Boolean(true)),
        ("schemaVersion", JsonValue::Number(1.0)),
    ]);
    assert!(parse_automatic_enrollment_rotation_request(&invalid).is_none());
}
