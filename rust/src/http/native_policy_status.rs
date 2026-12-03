//! Validate and project the authenticated native policy-status response.

use std::borrow::Cow;

use super::body_policy::native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION;
pub use super::body_policy::native_checkin_policy::{
    AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS as NATIVE_CREDENTIAL_EXPIRY_BUCKETS,
    AutomaticCheckinCredentialExpiryBucket as NativeCredentialExpiryBucket,
};

const JAVASCRIPT_MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Preserve ordinary Rust text or raw JavaScript UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativePolicyStatusString<'a> {
    Utf8(&'a str),
    Utf16(&'a [u16]),
}

impl<'a> NativePolicyStatusString<'a> {
    /// Decode scalar strings while retaining borrowed UTF-8 input.
    fn decode(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Utf8(value) => Some(Cow::Borrowed(value)),
            Self::Utf16(value) => String::from_utf16(value).ok().map(Cow::Owned),
        }
    }
}

/// Represent the borrowed value categories required by status validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativePolicyStatusValue<'a> {
    Null,
    Boolean(bool),
    Number(f64),
    String(NativePolicyStatusString<'a>),
    Array,
    Object(&'a [NativePolicyStatusField<'a>]),
}

/// Carry one own enumerable status field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativePolicyStatusField<'a> {
    pub key: &'a str,
    pub value: NativePolicyStatusValue<'a>,
}

/// Carry one fully validated detail-free status body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValidatedNativePolicyStatus {
    pub automatic_enabled: bool,
    pub credential_expiry_bucket: NativeCredentialExpiryBucket,
    pub rotate_recommended: bool,
    pub schema_version: u32,
    pub server_policy_generation: f64,
}

/// Carry the sole sanitized status-handler failure body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativePolicyStatusFailure {
    pub error: NativePolicyStatusError,
    pub schema_version: u32,
    pub server_policy_generation: Option<f64>,
}

impl NativePolicyStatusFailure {
    /// Return the selected fixed public failure literal.
    pub const fn error(self) -> &'static str {
        self.error.as_str()
    }
}

/// Preserve only the three status-handler failure literals selected by source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativePolicyStatusError {
    InternalError,
    MalformedPayload,
    PayloadTooLarge,
}

impl NativePolicyStatusError {
    /// Return the exact public native error literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::MalformedPayload => "malformed_payload",
            Self::PayloadTooLarge => "payload_too_large",
        }
    }
}

/// Preserve the controller's distinguished application failure classes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativePolicyStatusHandlerFailure {
    Unavailable,
    MalformedPayload,
    PayloadTooLarge,
}

/// Separate successful status output from the fixed internal-error body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativePolicyStatusHttpBody {
    Status(ValidatedNativePolicyStatus),
    Failure(NativePolicyStatusFailure),
}

/// Carry the current status handler's selected status and body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativePolicyStatusHttpResponse {
    pub status: u16,
    pub body: NativePolicyStatusHttpBody,
}

/// Collect every admitted status field exactly once.
#[derive(Default)]
struct StatusFields<'a> {
    automatic_enabled: Option<&'a NativePolicyStatusValue<'a>>,
    credential_expiry_bucket: Option<&'a NativePolicyStatusValue<'a>>,
    rotate_recommended: Option<&'a NativePolicyStatusValue<'a>>,
    schema_version: Option<&'a NativePolicyStatusValue<'a>>,
    server_policy_generation: Option<&'a NativePolicyStatusValue<'a>>,
}

/// Set one field slot and reject duplicate decoded keys.
fn set_once<'a>(
    slot: &mut Option<&'a NativePolicyStatusValue<'a>>,
    value: &'a NativePolicyStatusValue<'a>,
) -> bool {
    // duplicate own fields are not a valid decoded-object view
    if slot.is_some() {
        return false;
    }
    *slot = Some(value);
    true
}

/// Collect known status fields and reject every unknown or duplicate key.
fn collect_fields<'a>(fields: &'a [NativePolicyStatusField<'a>]) -> Option<StatusFields<'a>> {
    let mut collected = StatusFields::default();
    // inspect each own field exactly once
    for field in fields {
        let accepted = match field.key {
            "automaticEnabled" => set_once(&mut collected.automatic_enabled, &field.value),
            "credentialExpiryBucket" => {
                set_once(&mut collected.credential_expiry_bucket, &field.value)
            }
            "rotateRecommended" => set_once(&mut collected.rotate_recommended, &field.value),
            "schemaVersion" => set_once(&mut collected.schema_version, &field.value),
            "serverPolicyGeneration" => {
                set_once(&mut collected.server_policy_generation, &field.value)
            }
            _ => false,
        };
        // unknown and duplicate fields invalidate the complete object
        if !accepted {
            return None;
        }
    }
    Some(collected)
}

/// Read one boolean without coercion.
fn boolean(value: Option<&NativePolicyStatusValue<'_>>) -> Option<bool> {
    match value? {
        NativePolicyStatusValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

/// Read one binary64 number without coercion.
fn number(value: Option<&NativePolicyStatusValue<'_>>) -> Option<f64> {
    match value? {
        NativePolicyStatusValue::Number(value) => Some(*value),
        _ => None,
    }
}

/// Decode one string without coercion.
fn string<'a>(value: Option<&'a NativePolicyStatusValue<'a>>) -> Option<Cow<'a, str>> {
    match value? {
        NativePolicyStatusValue::String(value) => value.decode(),
        _ => None,
    }
}

/// Match JavaScript `Number.isSafeInteger(value) && value >= 0`.
fn is_safe_unsigned_integer(value: f64) -> bool {
    value.is_finite()
        && value.fract() == 0.0
        && (0.0..=JAVASCRIPT_MAX_SAFE_INTEGER).contains(&value)
}

/// Validate exact status keys, scalar types and credential-expiry literals.
pub fn parse_automatic_native_policy_status_v1(
    value: &NativePolicyStatusValue<'_>,
) -> Option<ValidatedNativePolicyStatus> {
    // only a decoded object can carry the fixed status envelope
    let NativePolicyStatusValue::Object(entries) = value else {
        return None;
    };
    let fields = collect_fields(entries)?;
    let schema_version = number(fields.schema_version)?;
    let server_policy_generation = number(fields.server_policy_generation)?;
    // require the generated schema and exact safe unsigned generation predicate
    if schema_version != f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION)
        || !is_safe_unsigned_integer(server_policy_generation)
    {
        return None;
    }
    Some(ValidatedNativePolicyStatus {
        automatic_enabled: boolean(fields.automatic_enabled)?,
        credential_expiry_bucket: NativeCredentialExpiryBucket::parse(
            string(fields.credential_expiry_bucket)?.as_ref(),
        )?,
        rotate_recommended: boolean(fields.rotate_recommended)?,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        server_policy_generation,
    })
}

/// Sanitize one authentication generation like the current controller helper.
fn safe_policy_generation(value: f64) -> Option<f64> {
    is_safe_unsigned_integer(value).then_some(value)
}

/// Select the current status handler's 200 success or sanitized 503 rejection.
pub fn project_native_policy_status_response(
    parsed: Option<ValidatedNativePolicyStatus>,
    authentication_server_policy_generation: f64,
) -> NativePolicyStatusHttpResponse {
    // validated service output crosses the handler unchanged
    if let Some(status) = parsed {
        return NativePolicyStatusHttpResponse {
            status: 200,
            body: NativePolicyStatusHttpBody::Status(status),
        };
    }
    NativePolicyStatusHttpResponse {
        status: 503,
        body: NativePolicyStatusHttpBody::Failure(NativePolicyStatusFailure {
            error: NativePolicyStatusError::InternalError,
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            server_policy_generation: safe_policy_generation(
                authentication_server_policy_generation,
            ),
        }),
    }
}

/// Project typed handler faults through the current native error boundary.
pub fn project_native_policy_status_handler_failure(
    failure: NativePolicyStatusHandlerFailure,
    authentication_server_policy_generation: f64,
) -> NativePolicyStatusHttpResponse {
    let (status, error, server_policy_generation) = match failure {
        NativePolicyStatusHandlerFailure::Unavailable => (
            500,
            NativePolicyStatusError::InternalError,
            safe_policy_generation(authentication_server_policy_generation),
        ),
        NativePolicyStatusHandlerFailure::MalformedPayload => {
            (400, NativePolicyStatusError::MalformedPayload, None)
        }
        NativePolicyStatusHandlerFailure::PayloadTooLarge => {
            (413, NativePolicyStatusError::PayloadTooLarge, None)
        }
    };
    NativePolicyStatusHttpResponse {
        status,
        body: NativePolicyStatusHttpBody::Failure(NativePolicyStatusFailure {
            error,
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            server_policy_generation,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT_SOURCE: &str =
        include_str!("../../../shared/lib/leaderboardAutomaticContracts.ts");
    const CONTROLLER_SOURCE: &str =
        include_str!("../../../server/controllers/api/leaderboardAutomaticNative.ts");
    const GENERATED_POLICY: &str = include_str!("../contract/generated_native_checkin_policy.rs");
    const NODE_ORACLE: &str = include_str!("native_policy_status_oracle.cjs");
    const ORACLE_BEGIN: &str = "native policy status oracle begin";
    const ORACLE_END: &str = "native policy status oracle end";
    const EXPIRED_UTF16: &[u16] = &[101, 120, 112, 105, 114, 101, 100];

    /// Construct one borrowed UTF-8 value.
    const fn text(value: &'static str) -> NativePolicyStatusValue<'static> {
        NativePolicyStatusValue::String(NativePolicyStatusString::Utf8(value))
    }

    /// Construct one numeric value.
    const fn numeric(value: f64) -> NativePolicyStatusValue<'static> {
        NativePolicyStatusValue::Number(value)
    }

    /// Construct one named status field.
    const fn field(
        key: &'static str,
        value: NativePolicyStatusValue<'static>,
    ) -> NativePolicyStatusField<'static> {
        NativePolicyStatusField { key, value }
    }

    /// Build one semantically valid status fixture.
    fn status_fields(
        bucket: NativeCredentialExpiryBucket,
    ) -> Vec<NativePolicyStatusField<'static>> {
        vec![
            field("automaticEnabled", NativePolicyStatusValue::Boolean(true)),
            field("credentialExpiryBucket", text(bucket.as_str())),
            field("rotateRecommended", NativePolicyStatusValue::Boolean(false)),
            field("schemaVersion", numeric(1.0)),
            field("serverPolicyGeneration", numeric(11.0)),
        ]
    }

    /// Replace one existing fixture field.
    fn replace(
        fields: &mut [NativePolicyStatusField<'static>],
        key: &'static str,
        value: NativePolicyStatusValue<'static>,
    ) {
        let target = fields
            .iter_mut()
            .find(|field| field.key == key)
            .expect("fixture field remains present");
        target.value = value;
    }

    /// Encode an optional binary64 value while preserving signed zero.
    fn optional_number_token(value: Option<f64>) -> String {
        match value {
            None => "n".to_owned(),
            Some(value) if value.is_nan() => "nan".to_owned(),
            Some(value) => format!("x{:016x}", value.to_bits()),
        }
    }

    /// Encode one parsed status with stable field order.
    fn status_token(value: Option<ValidatedNativePolicyStatus>) -> String {
        let Some(value) = value else {
            return "invalid".to_owned();
        };
        format!(
            "automatic={};bucket={};rotate={};schema={};generation={}",
            u8::from(value.automatic_enabled),
            value.credential_expiry_bucket.as_str(),
            u8::from(value.rotate_recommended),
            value.schema_version,
            optional_number_token(Some(value.server_policy_generation)),
        )
    }

    /// Encode one projected status HTTP response.
    fn http_token(value: NativePolicyStatusHttpResponse) -> String {
        match value.body {
            NativePolicyStatusHttpBody::Status(status) => {
                format!("status={};{}", value.status, status_token(Some(status)))
            }
            NativePolicyStatusHttpBody::Failure(failure) => format!(
                "status={};error={};schema={};generation={}",
                value.status,
                failure.error(),
                failure.schema_version,
                optional_number_token(failure.server_policy_generation),
            ),
        }
    }

    /// Parse and project one fixture into two checker observations.
    fn case_lines(
        name: &str,
        fields: Option<&[NativePolicyStatusField<'static>]>,
        non_object: Option<NativePolicyStatusValue<'static>>,
        authentication_generation: f64,
    ) -> [String; 2] {
        let non_object_value;
        let object_value;
        let value = if let Some(fields) = fields {
            object_value = NativePolicyStatusValue::Object(fields);
            &object_value
        } else {
            non_object_value = non_object.expect("nonobject fixture remains present");
            &non_object_value
        };
        let parsed = parse_automatic_native_policy_status_v1(value);
        [
            format!("parse/{name}={}", status_token(parsed)),
            format!(
                "route/{name}={}",
                http_token(project_native_policy_status_response(
                    parsed,
                    authentication_generation,
                ))
            ),
        ]
    }

    /// Append both observations for one object fixture.
    fn push_object(
        lines: &mut Vec<String>,
        name: &str,
        fields: &[NativePolicyStatusField<'static>],
        authentication_generation: f64,
    ) {
        lines.extend(case_lines(
            name,
            Some(fields),
            None,
            authentication_generation,
        ));
    }

    /// Build the closed exact-source differential corpus.
    fn oracle_vector_lines() -> Vec<String> {
        let mut lines = Vec::new();
        // exercise every credential-expiry literal in canonical order
        for bucket in NATIVE_CREDENTIAL_EXPIRY_BUCKETS {
            let fields = status_fields(bucket);
            push_object(&mut lines, bucket.as_str(), &fields, 7.0);
        }
        let mut booleans = status_fields(NativeCredentialExpiryBucket::Expired);
        replace(
            &mut booleans,
            "automaticEnabled",
            NativePolicyStatusValue::Boolean(false),
        );
        replace(
            &mut booleans,
            "rotateRecommended",
            NativePolicyStatusValue::Boolean(true),
        );
        push_object(&mut lines, "boolean-combination", &booleans, 7.0);
        let mut negative_zero = status_fields(NativeCredentialExpiryBucket::Expired);
        replace(&mut negative_zero, "serverPolicyGeneration", numeric(-0.0));
        push_object(&mut lines, "generation-negative-zero", &negative_zero, 7.0);
        let mut maximum = status_fields(NativeCredentialExpiryBucket::Expired);
        replace(
            &mut maximum,
            "serverPolicyGeneration",
            numeric(JAVASCRIPT_MAX_SAFE_INTEGER),
        );
        push_object(&mut lines, "generation-max-safe", &maximum, 7.0);
        let mut utf16 = status_fields(NativeCredentialExpiryBucket::Expired);
        replace(
            &mut utf16,
            "credentialExpiryBucket",
            NativePolicyStatusValue::String(NativePolicyStatusString::Utf16(EXPIRED_UTF16)),
        );
        push_object(&mut lines, "utf16-bucket", &utf16, 7.0);
        lines.extend(case_lines(
            "null",
            None,
            Some(NativePolicyStatusValue::Null),
            7.0,
        ));
        lines.extend(case_lines(
            "array",
            None,
            Some(NativePolicyStatusValue::Array),
            7.0,
        ));
        let invalid_mutations = [
            ("schema", "schemaVersion", numeric(2.0)),
            ("automatic-type", "automaticEnabled", text("true")),
            ("rotate-type", "rotateRecommended", text("false")),
            ("bucket", "credentialExpiryBucket", text("unknown")),
            (
                "generation-negative",
                "serverPolicyGeneration",
                numeric(-1.0),
            ),
            (
                "generation-fraction",
                "serverPolicyGeneration",
                numeric(1.5),
            ),
            (
                "generation-unsafe",
                "serverPolicyGeneration",
                numeric(9_007_199_254_740_992.0),
            ),
            (
                "generation-nan",
                "serverPolicyGeneration",
                numeric(f64::NAN),
            ),
            (
                "generation-infinity",
                "serverPolicyGeneration",
                numeric(f64::INFINITY),
            ),
        ];
        // apply every fixed-field mutation to the canonical status object
        for (name, key, value) in invalid_mutations {
            let mut fields = status_fields(NativeCredentialExpiryBucket::Expired);
            replace(&mut fields, key, value);
            push_object(&mut lines, name, &fields, 7.0);
        }
        let mut missing = status_fields(NativeCredentialExpiryBucket::Expired);
        missing.retain(|field| field.key != "credentialExpiryBucket");
        push_object(&mut lines, "missing", &missing, 7.0);
        let mut extra = status_fields(NativeCredentialExpiryBucket::Expired);
        extra.push(field("extra", NativePolicyStatusValue::Null));
        push_object(&mut lines, "extra", &extra, 7.0);
        let mut invalid = status_fields(NativeCredentialExpiryBucket::Expired);
        replace(&mut invalid, "schemaVersion", numeric(2.0));
        push_object(&mut lines, "invalid-auth-nan", &invalid, f64::NAN);
        push_object(&mut lines, "invalid-auth-negative-zero", &invalid, -0.0);
        // project each exact native error-handler branch
        for (name, failure) in [
            (
                "effect-unavailable",
                NativePolicyStatusHandlerFailure::Unavailable,
            ),
            (
                "effect-malformed",
                NativePolicyStatusHandlerFailure::MalformedPayload,
            ),
            (
                "effect-too-large",
                NativePolicyStatusHandlerFailure::PayloadTooLarge,
            ),
        ] {
            lines.push(format!(
                "route/{name}={}",
                http_token(project_native_policy_status_handler_failure(failure, 7.0))
            ));
        }
        lines
    }

    /// Bind the projection to the current generated and TypeScript authorities.
    #[test]
    fn source_contract_preserves_status_boundaries() {
        assert!(CONTRACT_SOURCE.contains("parseAutomaticNativePolicyStatusV1 = ("));
        assert!(CONTRACT_SOURCE.contains("AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS.includes("));
        assert!(CONTRACT_SOURCE.contains("!isSafeUnsignedInteger(value.serverPolicyGeneration)"));
        assert!(
            CONTROLLER_SOURCE.contains("const parsed = parseAutomaticNativePolicyStatusV1(body)")
        );
        assert!(CONTROLLER_SOURCE.contains("response.status(200).json(parsed)"));
        assert!(CONTROLLER_SOURCE.contains("authentication.serverPolicyGeneration"));
        assert!(GENERATED_POLICY.contains("pub const AUTOMATIC_CHECKIN_SCHEMA_VERSION: u32 = 1;"));
        assert!(NODE_ORACLE.contains("statusHandlerBody"));
    }

    /// Preserve every current credential-expiry bucket and safe generation edge.
    #[test]
    fn parser_accepts_exact_status_literals_and_binary64_edges() {
        for bucket in NATIVE_CREDENTIAL_EXPIRY_BUCKETS {
            let fields = status_fields(bucket);
            let value = NativePolicyStatusValue::Object(&fields);
            let parsed = parse_automatic_native_policy_status_v1(&value)
                .expect("canonical bucket remains valid");
            assert_eq!(parsed.credential_expiry_bucket, bucket);
        }
        let mut negative_zero = status_fields(NativeCredentialExpiryBucket::Expired);
        replace(&mut negative_zero, "serverPolicyGeneration", numeric(-0.0));
        let value = NativePolicyStatusValue::Object(&negative_zero);
        assert_eq!(
            parse_automatic_native_policy_status_v1(&value)
                .expect("negative zero matches JavaScript safe integer semantics")
                .server_policy_generation
                .to_bits(),
            (-0.0_f64).to_bits(),
        );
    }

    /// Use only the authenticated generation after rejecting unsafe service output.
    #[test]
    fn rejected_status_uses_sanitized_authentication_generation() {
        let projected = project_native_policy_status_response(None, 7.0);
        assert_eq!(projected.status, 503);
        let NativePolicyStatusHttpBody::Failure(failure) = projected.body else {
            panic!("failure body expected");
        };
        assert_eq!(failure.error(), "internal_error");
        assert_eq!(failure.server_policy_generation, Some(7.0));
        let invalid_auth = project_native_policy_status_response(None, f64::NAN);
        let NativePolicyStatusHttpBody::Failure(failure) = invalid_auth.body else {
            panic!("failure body expected");
        };
        assert_eq!(failure.server_policy_generation, None);
    }

    /// Preserve the native error handler's 500/400/413 application taxonomy.
    #[test]
    fn typed_handler_failures_keep_status_and_generation_policy() {
        // verify every source-recognized handler failure class
        for (failure, status, error, generation) in [
            (
                NativePolicyStatusHandlerFailure::Unavailable,
                500,
                "internal_error",
                Some(7.0),
            ),
            (
                NativePolicyStatusHandlerFailure::MalformedPayload,
                400,
                "malformed_payload",
                None,
            ),
            (
                NativePolicyStatusHandlerFailure::PayloadTooLarge,
                413,
                "payload_too_large",
                None,
            ),
        ] {
            let projected = project_native_policy_status_handler_failure(failure, 7.0);
            assert_eq!(projected.status, status);
            let NativePolicyStatusHttpBody::Failure(body) = projected.body else {
                panic!("failure body expected");
            };
            assert_eq!(body.error(), error);
            assert_eq!(body.server_policy_generation, generation);
        }
    }

    /// Emit deterministic fixtures only for the closed differential checker.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 51);
        // ordinary unit runs validate fixtures without producing protocol output
        if std::env::var_os("NATIVE_POLICY_STATUS_EMIT_ORACLE").is_none() {
            return;
        }
        println!("\n{ORACLE_BEGIN}");
        // emit every exact cross-language observation
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
