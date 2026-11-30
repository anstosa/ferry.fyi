//! Validate service output before projecting the native candidate HTTP response.

use std::borrow::Cow;

#[cfg(test)]
use super::body_policy::native_checkin_policy::AUTOMATIC_CHECKIN_OUTCOMES;
use super::body_policy::native_checkin_policy::{
    AUTOMATIC_CHECKIN_SCHEMA_VERSION, AutomaticCheckinOutcome,
};

const JAVASCRIPT_MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const UINT32_MAX: f64 = 4_294_967_295.0;

/// Preserve either ordinary Rust text or raw JavaScript UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeResponseString<'a> {
    Utf8(&'a str),
    Utf16(&'a [u16]),
}

impl<'a> NativeResponseString<'a> {
    /// Decode only Unicode scalar strings while preserving borrowed UTF-8.
    fn decode(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Utf8(value) => Some(Cow::Borrowed(value)),
            Self::Utf16(value) => String::from_utf16(value).ok().map(Cow::Owned),
        }
    }
}

/// Represent the borrowed decoded value categories required by response validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeResponseValue<'a> {
    Null,
    Boolean(bool),
    Number(f64),
    String(NativeResponseString<'a>),
    Array,
    Object(&'a [NativeResponseField<'a>]),
}

/// Carry one own enumerable decoded response field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeResponseField<'a> {
    pub key: &'a str,
    pub value: NativeResponseValue<'a>,
}

/// Preserve the two exact response dispositions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateDisposition {
    Final,
    Retryable,
}

impl NativeCandidateDisposition {
    /// Return the exact canonical response literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Final => "final",
            Self::Retryable => "retryable",
        }
    }
}

/// Carry one fully validated service response without service or store ownership.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValidatedNativeCandidateResponse {
    pub credited: bool,
    pub disposition: NativeCandidateDisposition,
    pub outcome: AutomaticCheckinOutcome,
    pub retry_after_seconds: Option<f64>,
    pub schema_version: u32,
    pub server_policy_generation: Option<f64>,
}

/// Carry the status and sanitized body selected by the current native handler.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeCandidateHttpResponse {
    pub status: u16,
    pub body: ValidatedNativeCandidateResponse,
}

/// Collect every admitted response field exactly once.
#[derive(Default)]
struct ResponseFields<'a> {
    credited: Option<&'a NativeResponseValue<'a>>,
    disposition: Option<&'a NativeResponseValue<'a>>,
    outcome: Option<&'a NativeResponseValue<'a>>,
    retry_after_seconds: Option<&'a NativeResponseValue<'a>>,
    schema_version: Option<&'a NativeResponseValue<'a>>,
    server_policy_generation: Option<&'a NativeResponseValue<'a>>,
}

/// Set one field slot and reject duplicate decoded keys.
fn set_once<'a>(
    slot: &mut Option<&'a NativeResponseValue<'a>>,
    value: &'a NativeResponseValue<'a>,
) -> bool {
    // duplicate own keys are not a valid decoded-object view
    if slot.is_some() {
        return false;
    }
    *slot = Some(value);
    true
}

/// Collect known response fields and reject every unknown or duplicate key.
fn collect_fields<'a>(fields: &'a [NativeResponseField<'a>]) -> Option<ResponseFields<'a>> {
    let mut collected = ResponseFields::default();
    // inspect every own field exactly once
    for field in fields {
        let accepted = match field.key {
            "credited" => set_once(&mut collected.credited, &field.value),
            "disposition" => set_once(&mut collected.disposition, &field.value),
            "outcome" => set_once(&mut collected.outcome, &field.value),
            "retryAfterSeconds" => set_once(&mut collected.retry_after_seconds, &field.value),
            "schemaVersion" => set_once(&mut collected.schema_version, &field.value),
            "serverPolicyGeneration" => {
                set_once(&mut collected.server_policy_generation, &field.value)
            }
            _ => false,
        };
        // any unknown or duplicate field invalidates the complete object
        if !accepted {
            return None;
        }
    }
    Some(collected)
}

/// Read one binary64 number without coercion.
fn number(value: Option<&NativeResponseValue<'_>>) -> Option<f64> {
    match value? {
        NativeResponseValue::Number(number) => Some(*number),
        _ => None,
    }
}

/// Read one boolean without coercion.
fn boolean(value: Option<&NativeResponseValue<'_>>) -> Option<bool> {
    match value? {
        NativeResponseValue::Boolean(boolean) => Some(*boolean),
        _ => None,
    }
}

/// Decode one response string without coercion.
fn string<'a>(value: Option<&'a NativeResponseValue<'a>>) -> Option<Cow<'a, str>> {
    match value? {
        NativeResponseValue::String(value) => value.decode(),
        _ => None,
    }
}

/// Match JavaScript `Number.isSafeInteger(value) && value >= 0`.
fn is_safe_unsigned_integer(value: f64) -> bool {
    value.is_finite()
        && value.fract() == 0.0
        && (0.0..=JAVASCRIPT_MAX_SAFE_INTEGER).contains(&value)
}

/// Match the source's positive unsigned 32-bit retry predicate.
fn is_positive_uint32(value: f64) -> bool {
    is_safe_unsigned_integer(value) && value > 0.0 && value <= UINT32_MAX
}

/// Identify the three outcomes whose disposition must be retryable.
const fn is_retryable(outcome: AutomaticCheckinOutcome) -> bool {
    matches!(
        outcome,
        AutomaticCheckinOutcome::HistoryWarming
            | AutomaticCheckinOutcome::RateLimited
            | AutomaticCheckinOutcome::TemporarilyUnavailable
    )
}

/// Identify outcomes allowed to redact the server policy generation.
const fn is_pre_auth(outcome: AutomaticCheckinOutcome) -> bool {
    matches!(
        outcome,
        AutomaticCheckinOutcome::AuthenticationFailed
            | AutomaticCheckinOutcome::InvalidCandidate
            | AutomaticCheckinOutcome::MalformedPayload
            | AutomaticCheckinOutcome::PayloadTooLarge
            | AutomaticCheckinOutcome::RateLimited
            | AutomaticCheckinOutcome::TemporarilyUnavailable
            | AutomaticCheckinOutcome::UnsupportedEncoding
            | AutomaticCheckinOutcome::UnsupportedMediaType
    )
}

/// Parse one exact response disposition.
fn disposition(value: Option<&NativeResponseValue<'_>>) -> Option<NativeCandidateDisposition> {
    let decoded = string(value)?;
    match decoded.as_ref() {
        "final" => Some(NativeCandidateDisposition::Final),
        "retryable" => Some(NativeCandidateDisposition::Retryable),
        _ => None,
    }
}

/// Parse one outcome only through the generated canonical outcome set.
fn outcome(value: Option<&NativeResponseValue<'_>>) -> Option<AutomaticCheckinOutcome> {
    AutomaticCheckinOutcome::parse(string(value)?.as_ref())
}

/// Parse one nullable safe server policy generation.
fn server_policy_generation(value: Option<&NativeResponseValue<'_>>) -> Option<Option<f64>> {
    match value? {
        NativeResponseValue::Null => Some(None),
        NativeResponseValue::Number(value) if is_safe_unsigned_integer(*value) => {
            Some(Some(*value))
        }
        _ => None,
    }
}

/// Validate exact service response keys, literals, and cross-field invariants.
pub fn parse_automatic_checkin_response_v1(
    value: &NativeResponseValue<'_>,
) -> Option<ValidatedNativeCandidateResponse> {
    // only a decoded object can carry the fixed response envelope
    let NativeResponseValue::Object(entries) = value else {
        return None;
    };
    let fields = collect_fields(entries)?;
    let credited = boolean(fields.credited)?;
    let disposition = disposition(fields.disposition)?;
    let outcome = outcome(fields.outcome)?;
    let schema_version = number(fields.schema_version)?;
    let server_policy_generation = server_policy_generation(fields.server_policy_generation)?;
    // require every fixed field and the generated schema version
    if schema_version != f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION) {
        return None;
    }
    let retryable = is_retryable(outcome);
    // bind disposition exactly to the retryable outcome set
    if (disposition == NativeCandidateDisposition::Retryable) != retryable {
        return None;
    }
    // credited is true for the sole credited outcome and no other
    if (outcome == AutomaticCheckinOutcome::Credited) != credited {
        return None;
    }
    // credited responses must remain final
    if credited && disposition != NativeCandidateDisposition::Final {
        return None;
    }
    // only the reviewed pre-auth outcomes may redact policy generation
    if server_policy_generation.is_none() && !is_pre_auth(outcome) {
        return None;
    }
    let retry_after_seconds = match fields.retry_after_seconds {
        None => None,
        Some(value) => {
            let seconds = number(Some(value))?;
            // retry hints are positive uint32 values on retryable outcomes only
            if !retryable || !is_positive_uint32(seconds) {
                return None;
            }
            Some(seconds)
        }
    };
    Some(ValidatedNativeCandidateResponse {
        credited,
        disposition,
        outcome,
        retry_after_seconds,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        server_policy_generation,
    })
}

/// Sanitize one authentication generation like the current controller helper.
fn safe_policy_generation(value: f64) -> Option<f64> {
    is_safe_unsigned_integer(value).then_some(value)
}

/// Select the current candidate handler's 200/201 success or fixed sanitized 503.
pub fn project_native_candidate_response(
    parsed: Option<ValidatedNativeCandidateResponse>,
    authentication_server_policy_generation: f64,
) -> NativeCandidateHttpResponse {
    // only a validated response with an authenticated generation crosses unchanged
    if let Some(body) = parsed.filter(|body| body.server_policy_generation.is_some()) {
        return NativeCandidateHttpResponse {
            status: if body.credited { 201 } else { 200 },
            body,
        };
    }
    NativeCandidateHttpResponse {
        status: 503,
        body: ValidatedNativeCandidateResponse {
            credited: false,
            disposition: NativeCandidateDisposition::Retryable,
            outcome: AutomaticCheckinOutcome::TemporarilyUnavailable,
            retry_after_seconds: None,
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            server_policy_generation: safe_policy_generation(
                authentication_server_policy_generation,
            ),
        },
    }
}

/// Fixed distinctions recognized by the native router's error middleware.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateHandlerFailure {
    Unavailable,
    MalformedPayload,
    PayloadTooLarge,
}

/// Normalize only the source's three handler-failure classes before serialization.
pub fn project_native_candidate_handler_failure(
    failure: NativeCandidateHandlerFailure,
    authentication_generation: f64,
) -> NativeCandidateHttpResponse {
    let (status, outcome) = match failure {
        NativeCandidateHandlerFailure::Unavailable => {
            return project_native_candidate_response(None, authentication_generation);
        }
        NativeCandidateHandlerFailure::MalformedPayload => {
            (400, AutomaticCheckinOutcome::MalformedPayload)
        }
        NativeCandidateHandlerFailure::PayloadTooLarge => {
            (413, AutomaticCheckinOutcome::PayloadTooLarge)
        }
    };
    // the parser-status override always removes generation even after authentication
    NativeCandidateHttpResponse {
        status,
        body: ValidatedNativeCandidateResponse {
            credited: false,
            disposition: NativeCandidateDisposition::Final,
            outcome,
            retry_after_seconds: None,
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            server_policy_generation: None,
        },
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
    const NODE_ORACLE: &str = include_str!("native_candidate_response_oracle.cjs");
    const ORACLE_BEGIN: &str = "native candidate response oracle begin";
    const ORACLE_END: &str = "native candidate response oracle end";

    /// Construct one UTF-8 string value.
    const fn text(value: &'static str) -> NativeResponseValue<'static> {
        NativeResponseValue::String(NativeResponseString::Utf8(value))
    }

    /// Construct one numeric value.
    const fn numeric(value: f64) -> NativeResponseValue<'static> {
        NativeResponseValue::Number(value)
    }

    /// Construct one named response field.
    const fn field(
        key: &'static str,
        value: NativeResponseValue<'static>,
    ) -> NativeResponseField<'static> {
        NativeResponseField { key, value }
    }

    /// Identify the canonical credited bit for one outcome fixture.
    const fn credited(outcome: AutomaticCheckinOutcome) -> bool {
        matches!(outcome, AutomaticCheckinOutcome::Credited)
    }

    /// Construct one semantically aligned response field vector.
    fn response_fields(outcome: AutomaticCheckinOutcome) -> Vec<NativeResponseField<'static>> {
        vec![
            field("credited", NativeResponseValue::Boolean(credited(outcome))),
            field(
                "disposition",
                text(if is_retryable(outcome) {
                    "retryable"
                } else {
                    "final"
                }),
            ),
            field("outcome", text(outcome.as_str())),
            field("schemaVersion", numeric(1.0)),
            field("serverPolicyGeneration", numeric(11.0)),
        ]
    }

    /// Replace one existing fixture field.
    fn replace(
        fields: &mut [NativeResponseField<'static>],
        key: &'static str,
        value: NativeResponseValue<'static>,
    ) {
        let target = fields
            .iter_mut()
            .find(|field| field.key == key)
            .expect("fixture key remains present");
        target.value = value;
    }

    /// Encode one optional binary64 value while retaining signed zero.
    fn optional_number_token(value: Option<f64>) -> String {
        match value {
            None => "n".to_owned(),
            Some(value) if value.is_nan() => "nan".to_owned(),
            Some(value) => format!("x{:016x}", value.to_bits()),
        }
    }

    /// Encode one validated response with stable field order.
    fn response_token(value: Option<ValidatedNativeCandidateResponse>) -> String {
        let Some(value) = value else {
            return "invalid".to_owned();
        };
        format!(
            "credited={};disposition={};outcome={};retry={};schema={};generation={}",
            u8::from(value.credited),
            value.disposition.as_str(),
            value.outcome.as_str(),
            optional_number_token(value.retry_after_seconds),
            value.schema_version,
            optional_number_token(value.server_policy_generation),
        )
    }

    /// Encode one HTTP response projection.
    fn http_token(value: NativeCandidateHttpResponse) -> String {
        format!(
            "status={};{}",
            value.status,
            response_token(Some(value.body))
        )
    }

    /// Parse and project one fixture into the two independently checked lines.
    fn case_lines(
        name: &str,
        fields: Option<&[NativeResponseField<'static>]>,
        non_object: Option<NativeResponseValue<'static>>,
        authentication_generation: f64,
    ) -> [String; 2] {
        let non_object_value;
        let object_value;
        let value = if let Some(fields) = fields {
            object_value = NativeResponseValue::Object(fields);
            &object_value
        } else {
            non_object_value = non_object.expect("nonobject fixture remains present");
            &non_object_value
        };
        let parsed = parse_automatic_checkin_response_v1(value);
        [
            format!("parse/{name}={}", response_token(parsed)),
            format!(
                "route/{name}={}",
                http_token(project_native_candidate_response(
                    parsed,
                    authentication_generation,
                ))
            ),
        ]
    }

    /// Append both protocol lines for one object fixture.
    fn push_object(
        lines: &mut Vec<String>,
        name: &str,
        fields: &[NativeResponseField<'static>],
        authentication_generation: f64,
    ) {
        lines.extend(case_lines(
            name,
            Some(fields),
            None,
            authentication_generation,
        ));
    }

    /// Produce exact-source validation and route projection fixtures.
    fn oracle_vector_lines() -> Vec<String> {
        let mut lines = Vec::new();
        // exercise every outcome admitted by the generated canonical set
        for outcome in AUTOMATIC_CHECKIN_OUTCOMES {
            let fields = response_fields(outcome);
            push_object(&mut lines, outcome.as_str(), &fields, 11.0);
        }
        let mut pre_auth_null = response_fields(AutomaticCheckinOutcome::AuthenticationFailed);
        replace(
            &mut pre_auth_null,
            "serverPolicyGeneration",
            NativeResponseValue::Null,
        );
        push_object(&mut lines, "pre-auth-null", &pre_auth_null, 11.0);
        let mut retry_hint = response_fields(AutomaticCheckinOutcome::RateLimited);
        retry_hint.push(field("retryAfterSeconds", numeric(1.0)));
        push_object(&mut lines, "retry-hint", &retry_hint, 11.0);
        let mut retry_hint_max = response_fields(AutomaticCheckinOutcome::TemporarilyUnavailable);
        retry_hint_max.push(field("retryAfterSeconds", numeric(UINT32_MAX)));
        push_object(&mut lines, "retry-hint-max", &retry_hint_max, 11.0);
        let mut negative_zero_generation =
            response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        replace(
            &mut negative_zero_generation,
            "serverPolicyGeneration",
            numeric(-0.0),
        );
        push_object(
            &mut lines,
            "negative-zero-generation",
            &negative_zero_generation,
            11.0,
        );
        let outcome_utf16 = [
            b'o' as u16,
            b'u' as u16,
            b't' as u16,
            b's' as u16,
            b'i' as u16,
            b'd' as u16,
            b'e' as u16,
            b'_' as u16,
            b't' as u16,
            b'e' as u16,
            b'r' as u16,
            b'm' as u16,
            b'i' as u16,
            b'n' as u16,
            b'a' as u16,
            b'l' as u16,
        ];
        let outcome_utf16 = Box::leak(Box::new(outcome_utf16));
        let mut utf16_outcome = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        replace(
            &mut utf16_outcome,
            "outcome",
            NativeResponseValue::String(NativeResponseString::Utf16(outcome_utf16)),
        );
        push_object(&mut lines, "utf16-outcome", &utf16_outcome, 11.0);

        lines.extend(case_lines(
            "null",
            None,
            Some(NativeResponseValue::Null),
            11.0,
        ));
        lines.extend(case_lines(
            "array",
            None,
            Some(NativeResponseValue::Array),
            11.0,
        ));
        let invalid_mutations = [
            ("schema", "schemaVersion", numeric(2.0)),
            ("credited-type", "credited", text("false")),
            ("disposition", "disposition", text("other")),
            ("outcome", "outcome", text("unknown")),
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
        ];
        // apply every independent fixed-field mutation to a final response
        for (name, key, value) in invalid_mutations {
            let mut fields = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
            replace(&mut fields, key, value);
            push_object(&mut lines, name, &fields, 11.0);
        }
        let mut retryable_as_final = response_fields(AutomaticCheckinOutcome::RateLimited);
        replace(&mut retryable_as_final, "disposition", text("final"));
        push_object(&mut lines, "retryable-as-final", &retryable_as_final, 11.0);
        let mut final_as_retryable = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        replace(&mut final_as_retryable, "disposition", text("retryable"));
        push_object(&mut lines, "final-as-retryable", &final_as_retryable, 11.0);
        let mut false_credited = response_fields(AutomaticCheckinOutcome::Credited);
        replace(
            &mut false_credited,
            "credited",
            NativeResponseValue::Boolean(false),
        );
        push_object(&mut lines, "credited-false", &false_credited, 11.0);
        let mut true_noncredited = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        replace(
            &mut true_noncredited,
            "credited",
            NativeResponseValue::Boolean(true),
        );
        push_object(&mut lines, "noncredited-true", &true_noncredited, 11.0);
        let mut protected_null = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        replace(
            &mut protected_null,
            "serverPolicyGeneration",
            NativeResponseValue::Null,
        );
        push_object(&mut lines, "protected-null", &protected_null, 11.0);
        let hint_mutations = [
            (
                "hint-nonretryable",
                AutomaticCheckinOutcome::OutsideTerminal,
                numeric(1.0),
            ),
            (
                "hint-zero",
                AutomaticCheckinOutcome::RateLimited,
                numeric(0.0),
            ),
            (
                "hint-negative-zero",
                AutomaticCheckinOutcome::RateLimited,
                numeric(-0.0),
            ),
            (
                "hint-fraction",
                AutomaticCheckinOutcome::RateLimited,
                numeric(1.5),
            ),
            (
                "hint-above-u32",
                AutomaticCheckinOutcome::RateLimited,
                numeric(UINT32_MAX + 1.0),
            ),
            (
                "hint-null",
                AutomaticCheckinOutcome::RateLimited,
                NativeResponseValue::Null,
            ),
        ];
        // add every invalid retry-hint shape as an own optional field
        for (name, outcome, value) in hint_mutations {
            let mut fields = response_fields(outcome);
            fields.push(field("retryAfterSeconds", value));
            push_object(&mut lines, name, &fields, 11.0);
        }
        let mut missing = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        missing.retain(|field| field.key != "outcome");
        push_object(&mut lines, "missing", &missing, 11.0);
        let mut extra = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        extra.push(field("extra", NativeResponseValue::Null));
        push_object(&mut lines, "extra", &extra, 11.0);
        let mut invalid_auth = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        replace(&mut invalid_auth, "schemaVersion", numeric(2.0));
        push_object(
            &mut lines,
            "invalid-auth-generation",
            &invalid_auth,
            f64::NAN,
        );
        // include every classified native error-handler outcome after authorization
        for (name, failure) in [
            (
                "effect-unavailable",
                NativeCandidateHandlerFailure::Unavailable,
            ),
            (
                "effect-malformed",
                NativeCandidateHandlerFailure::MalformedPayload,
            ),
            (
                "effect-too-large",
                NativeCandidateHandlerFailure::PayloadTooLarge,
            ),
        ] {
            lines.push(format!(
                "route/{name}={}",
                http_token(project_native_candidate_handler_failure(failure, 11.0))
            ));
        }
        lines
    }

    /// Bind validation and projection to current shared and controller sources.
    #[test]
    fn source_contract_preserves_response_boundaries() {
        assert!(CONTRACT_SOURCE.contains("export const parseAutomaticCheckinResponseV1 = ("));
        assert!(CONTRACT_SOURCE.contains("AUTOMATIC_CHECKIN_OUTCOMES.includes("));
        assert!(CONTRACT_SOURCE.contains("(value.disposition === \"retryable\") !== retryable"));
        assert!(CONTRACT_SOURCE.contains("(outcome === \"credited\") !== value.credited"));
        assert!(CONTRACT_SOURCE.contains("!PRE_AUTH_OUTCOMES.has(outcome)"));
        assert!(CONTRACT_SOURCE.contains("!isPositiveUint32(value.retryAfterSeconds)"));
        assert!(CONTROLLER_SOURCE.contains("const parsed = parseAutomaticCheckinResponseV1(body)"));
        assert!(
            CONTROLLER_SOURCE.contains("if (!parsed || parsed.serverPolicyGeneration === null)")
        );
        assert!(
            CONTROLLER_SOURCE.contains("response.status(parsed.credited ? 201 : 200).json(parsed)")
        );
        assert!(GENERATED_POLICY.contains("pub enum AutomaticCheckinOutcome"));
        assert!(NODE_ORACLE.contains("handlerBody"));
        assert!(NODE_ORACLE.contains("nativeErrorHandler"));
    }

    /// Preserve every generated outcome with its exact credited and disposition binding.
    #[test]
    fn generated_outcome_set_drives_validation() {
        for outcome in AUTOMATIC_CHECKIN_OUTCOMES {
            let fields = response_fields(outcome);
            let value = NativeResponseValue::Object(&fields);
            let parsed = parse_automatic_checkin_response_v1(&value)
                .expect("aligned generated outcome remains valid");
            assert_eq!(parsed.outcome, outcome);
            assert_eq!(parsed.credited, credited(outcome));
            assert_eq!(
                parsed.disposition == NativeCandidateDisposition::Retryable,
                is_retryable(outcome)
            );
        }
    }

    /// Keep response validation separate from route-level generation requirements.
    #[test]
    fn null_pre_auth_generation_validates_but_projects_to_sanitized_503() {
        let mut fields = response_fields(AutomaticCheckinOutcome::AuthenticationFailed);
        replace(
            &mut fields,
            "serverPolicyGeneration",
            NativeResponseValue::Null,
        );
        let value = NativeResponseValue::Object(&fields);
        let parsed = parse_automatic_checkin_response_v1(&value)
            .expect("pre-auth null generation is contract-valid");
        assert_eq!(parsed.server_policy_generation, None);
        let projected = project_native_candidate_response(Some(parsed), 11.0);
        assert_eq!(projected.status, 503);
        assert_eq!(
            projected.body.outcome,
            AutomaticCheckinOutcome::TemporarilyUnavailable
        );
        assert_eq!(projected.body.server_policy_generation, Some(11.0));
    }

    /// Preserve credited 201 and ordinary 200 handler status selection.
    #[test]
    fn valid_authenticated_results_select_201_or_200() {
        let credited_fields = response_fields(AutomaticCheckinOutcome::Credited);
        let credited_value = NativeResponseValue::Object(&credited_fields);
        let credited = project_native_candidate_response(
            parse_automatic_checkin_response_v1(&credited_value),
            11.0,
        );
        assert_eq!(credited.status, 201);
        let rejected_fields = response_fields(AutomaticCheckinOutcome::OutsideTerminal);
        let rejected_value = NativeResponseValue::Object(&rejected_fields);
        let rejected = project_native_candidate_response(
            parse_automatic_checkin_response_v1(&rejected_value),
            11.0,
        );
        assert_eq!(rejected.status, 200);
    }

    /// Emit deterministic fixtures only when the closed checker explicitly requests them.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 111);
        // normal unit runs prove fixture construction without adding captured output
        if std::env::var_os("NATIVE_CANDIDATE_RESPONSE_EMIT_ORACLE").is_none() {
            return;
        }
        println!("\n{ORACLE_BEGIN}");
        // print every stable cross-language vector for the checker
        for line in lines {
            println!("{line}");
        }
        println!("{ORACLE_END}");
    }
}
