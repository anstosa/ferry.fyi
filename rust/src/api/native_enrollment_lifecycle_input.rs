//! Strict authenticated automatic-enrollment lifecycle request parsing.

use crate::{
    contract::{
        generated_native_checkin_policy::{
            AUTOMATIC_CHECKIN_CAPABILITY_VERSION, AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            AutomaticEnrollmentDeviceV1Health, AutomaticEnrollmentPlatform,
        },
        generated_seo::{JsonObject, JsonValue},
    },
    persistence::{
        authenticated_enrollment_account::AuthenticatedEnrollmentHealth,
        native_enrollment_admission::NativeEnrollmentPlatform,
        native_enrollment_revocation::NativeEnrollmentId,
    },
};

const INSTALLATION_NONCE_LENGTH: usize = 43;

/// one canonical unpadded base64url-encoded 256-bit installation nonce
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct AutomaticEnrollmentInstallationNonce<'request>(&'request str);

impl core::fmt::Debug for AutomaticEnrollmentInstallationNonce<'_> {
    /// redact the installation identity from diagnostics
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("AutomaticEnrollmentInstallationNonce(<redacted>)")
    }
}

impl<'request> AutomaticEnrollmentInstallationNonce<'request> {
    /// parse the exact canonical representation accepted by the TypeScript owner
    pub fn parse(value: &'request str) -> Option<Self> {
        let bytes = value.as_bytes();
        // require 32-byte unpadded base64url length
        if bytes.len() != INSTALLATION_NONCE_LENGTH {
            return None;
        }
        // require the base64url alphabet
        if !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return None;
        }
        let last = base64url_value(bytes[INSTALLATION_NONCE_LENGTH - 1])?;
        // reject noncanonical unused trailing bits
        if last & 0b11 != 0 {
            return None;
        }
        Some(Self(value))
    }

    /// borrow the unchanged canonical nonce for hashing at the service boundary
    pub const fn as_str(self) -> &'request str {
        self.0
    }
}

/// validated bootstrap input with platform-specific fields already narrowed
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticEnrollmentBootstrapRequest<'request> {
    pub android_sdk_int: Option<u16>,
    pub capability_version: u32,
    pub installation_nonce: AutomaticEnrollmentInstallationNonce<'request>,
    pub platform: NativeEnrollmentPlatform,
    pub replaces_enrollment_id: Option<NativeEnrollmentId<'request>>,
    pub schema_version: u32,
}

/// validated detector health input
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticEnrollmentHealthUpdate<'request> {
    pub detector_enabled: bool,
    pub health: AuthenticatedEnrollmentHealth,
    pub installation_nonce: AutomaticEnrollmentInstallationNonce<'request>,
    pub schema_version: u32,
}

/// validated rotate or acknowledge input
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticEnrollmentRotationRequest<'request> {
    pub installation_nonce: AutomaticEnrollmentInstallationNonce<'request>,
    pub schema_version: u32,
}

/// parse one exact platform-bound bootstrap object
pub fn parse_automatic_enrollment_bootstrap_request(
    input: &JsonValue,
) -> Option<AutomaticEnrollmentBootstrapRequest<'_>> {
    let object = exact_object(
        input,
        &[
            "capabilityVersion",
            "installationNonce",
            "platform",
            "schemaVersion",
        ],
        &["androidSdkInt", "replacesEnrollmentId"],
    )?;
    let schema_version = exact_version(object, "schemaVersion", AUTOMATIC_CHECKIN_SCHEMA_VERSION)?;
    let capability_version = exact_version(
        object,
        "capabilityVersion",
        AUTOMATIC_CHECKIN_CAPABILITY_VERSION,
    )?;
    let installation_nonce =
        AutomaticEnrollmentInstallationNonce::parse(required_string(object, "installationNonce")?)?;
    // use the compiler-generated closed wire vocabulary before projecting persistence state
    let platform = match AutomaticEnrollmentPlatform::parse(required_string(object, "platform")?)? {
        AutomaticEnrollmentPlatform::Android => NativeEnrollmentPlatform::Android,
        AutomaticEnrollmentPlatform::Ios => NativeEnrollmentPlatform::Ios,
    };
    let android_sdk_int = match platform {
        NativeEnrollmentPlatform::Android => {
            Some(bounded_integer(object.get("androidSdkInt")?, 0.0, 10_000.0)? as u16)
        }
        NativeEnrollmentPlatform::Ios => {
            // prohibit android-only fields on ios
            if object.contains_key("androidSdkInt") {
                return None;
            }
            None
        }
    };
    let replaces_enrollment_id = match object.get("replacesEnrollmentId") {
        Some(JsonValue::String(value)) => Some(NativeEnrollmentId::parse(value)?),
        Some(_) => return None,
        None => None,
    };
    Some(AutomaticEnrollmentBootstrapRequest {
        android_sdk_int,
        capability_version,
        installation_nonce,
        platform,
        replaces_enrollment_id,
        schema_version,
    })
}

/// parse one exact detector health object
pub fn parse_automatic_enrollment_health_update(
    input: &JsonValue,
) -> Option<AutomaticEnrollmentHealthUpdate<'_>> {
    let object = exact_object(
        input,
        &[
            "detectorEnabled",
            "health",
            "installationNonce",
            "schemaVersion",
        ],
        &[],
    )?;
    let schema_version = exact_version(object, "schemaVersion", AUTOMATIC_CHECKIN_SCHEMA_VERSION)?;
    let JsonValue::Boolean(detector_enabled) = object.get("detectorEnabled")? else {
        return None;
    };
    // use the generated shared health vocabulary before entering the validated domain
    let health = match AutomaticEnrollmentDeviceV1Health::parse(required_string(object, "health")?)?
    {
        AutomaticEnrollmentDeviceV1Health::Degraded => AuthenticatedEnrollmentHealth::Degraded,
        AutomaticEnrollmentDeviceV1Health::Disabled => AuthenticatedEnrollmentHealth::Disabled,
        AutomaticEnrollmentDeviceV1Health::Healthy => AuthenticatedEnrollmentHealth::Healthy,
        AutomaticEnrollmentDeviceV1Health::Pending => AuthenticatedEnrollmentHealth::Pending,
    };
    let installation_nonce =
        AutomaticEnrollmentInstallationNonce::parse(required_string(object, "installationNonce")?)?;
    Some(AutomaticEnrollmentHealthUpdate {
        detector_enabled: *detector_enabled,
        health,
        installation_nonce,
        schema_version,
    })
}

/// parse the shared exact rotate and acknowledge object
pub fn parse_automatic_enrollment_rotation_request(
    input: &JsonValue,
) -> Option<AutomaticEnrollmentRotationRequest<'_>> {
    let object = exact_object(input, &["installationNonce", "schemaVersion"], &[])?;
    let schema_version = exact_version(object, "schemaVersion", AUTOMATIC_CHECKIN_SCHEMA_VERSION)?;
    let installation_nonce =
        AutomaticEnrollmentInstallationNonce::parse(required_string(object, "installationNonce")?)?;
    Some(AutomaticEnrollmentRotationRequest {
        installation_nonce,
        schema_version,
    })
}

/// retain one exact object key set
fn exact_object<'request>(
    input: &'request JsonValue,
    required: &[&str],
    optional: &[&str],
) -> Option<&'request JsonObject> {
    let JsonValue::Object(object) = input else {
        return None;
    };
    // reject missing required keys
    if required.iter().any(|key| !object.contains_key(*key)) {
        return None;
    }
    // reject unknown keys
    if object
        .keys()
        .any(|key| !required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
    {
        return None;
    }
    Some(object)
}

/// require one named string
fn required_string<'request>(object: &'request JsonObject, name: &str) -> Option<&'request str> {
    match object.get(name)? {
        JsonValue::String(value) => Some(value),
        _ => None,
    }
}

/// require one exact fixed numeric version
fn exact_version(object: &JsonObject, name: &str, expected: u32) -> Option<u32> {
    match object.get(name)? {
        JsonValue::Number(value) if *value == f64::from(expected) => Some(expected),
        _ => None,
    }
}

/// require one finite integer inside an inclusive range
fn bounded_integer(input: &JsonValue, minimum: f64, maximum: f64) -> Option<f64> {
    match input {
        JsonValue::Number(value)
            if value.is_finite()
                && value.fract() == 0.0
                && *value >= minimum
                && *value <= maximum =>
        {
            Some(*value)
        }
        _ => None,
    }
}

/// map one validated base64url byte to its six-bit value
fn base64url_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
#[path = "native_enrollment_lifecycle_input_tests.rs"]
mod tests;
