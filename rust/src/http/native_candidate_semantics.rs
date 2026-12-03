//! Strict semantic projection for an already-decoded native check-in candidate.

use std::borrow::Cow;

use super::body_policy::native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION;

const JAVASCRIPT_MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const MAX_IDENTIFIER_BYTES: usize = 128;
const UINT32_MAX: f64 = 4_294_967_295.0;

/// Preserve either ordinary Rust text or raw JavaScript UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeCandidateString<'a> {
    Utf8(&'a str),
    Utf16(&'a [u16]),
}

impl<'a> NativeCandidateString<'a> {
    /// Decode only Unicode scalar strings while preserving borrowed UTF-8.
    fn decode(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Utf8(value) => Some(Cow::Borrowed(value)),
            Self::Utf16(value) => String::from_utf16(value).ok().map(Cow::Owned),
        }
    }
}

/// Represent only the decoded value categories required by semantic validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeCandidateValue<'a> {
    Null,
    Boolean(bool),
    Number(f64),
    String(NativeCandidateString<'a>),
    Array,
    Object(&'a [NativeCandidateField<'a>]),
}

/// Carry one own enumerable decoded-object field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeCandidateField<'a> {
    pub key: &'a str,
    pub value: NativeCandidateValue<'a>,
}

/// Carry the common validated fields without effects or persistence ownership.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeCandidateBase<'a> {
    pub accuracy_millimeters: f64,
    pub candidate_id: Cow<'a, str>,
    pub captured_at_ms: f64,
    pub latitude_e7: f64,
    pub longitude_e7: f64,
    pub schema_version: u32,
}

/// Preserve the exact terminal/vessel candidate union after semantic validation.
#[derive(Clone, Debug, PartialEq)]
pub enum NativeCheckinCandidate<'a> {
    Terminal {
        base: NativeCandidateBase<'a>,
        config_generation: f64,
        terminal_id: Cow<'a, str>,
    },
    Vessel {
        base: NativeCandidateBase<'a>,
        sailing_id: Cow<'a, str>,
        vessel_id: Cow<'a, str>,
    },
}

/// Collect every admitted field exactly once before variant validation.
#[derive(Default)]
struct CandidateFields<'a> {
    accuracy_millimeters: Option<&'a NativeCandidateValue<'a>>,
    candidate_id: Option<&'a NativeCandidateValue<'a>>,
    captured_at_ms: Option<&'a NativeCandidateValue<'a>>,
    config_generation: Option<&'a NativeCandidateValue<'a>>,
    kind: Option<&'a NativeCandidateValue<'a>>,
    latitude_e7: Option<&'a NativeCandidateValue<'a>>,
    longitude_e7: Option<&'a NativeCandidateValue<'a>>,
    sailing_id: Option<&'a NativeCandidateValue<'a>>,
    schema_version: Option<&'a NativeCandidateValue<'a>>,
    terminal_id: Option<&'a NativeCandidateValue<'a>>,
    vessel_id: Option<&'a NativeCandidateValue<'a>>,
}

/// Set one field slot and reject duplicate decoded keys.
fn set_once<'a>(
    slot: &mut Option<&'a NativeCandidateValue<'a>>,
    value: &'a NativeCandidateValue<'a>,
) -> bool {
    // duplicate own keys are not a valid decoded-object view
    if slot.is_some() {
        return false;
    }
    *slot = Some(value);
    true
}

/// Collect known fields and reject every unknown or duplicate key.
fn collect_fields<'a>(fields: &'a [NativeCandidateField<'a>]) -> Option<CandidateFields<'a>> {
    let mut collected = CandidateFields::default();
    // inspect every own field exactly once
    for field in fields {
        let accepted = match field.key {
            "accuracyMillimeters" => set_once(&mut collected.accuracy_millimeters, &field.value),
            "candidateId" => set_once(&mut collected.candidate_id, &field.value),
            "capturedAtMs" => set_once(&mut collected.captured_at_ms, &field.value),
            "configGeneration" => set_once(&mut collected.config_generation, &field.value),
            "kind" => set_once(&mut collected.kind, &field.value),
            "latitudeE7" => set_once(&mut collected.latitude_e7, &field.value),
            "longitudeE7" => set_once(&mut collected.longitude_e7, &field.value),
            "sailingId" => set_once(&mut collected.sailing_id, &field.value),
            "schemaVersion" => set_once(&mut collected.schema_version, &field.value),
            "terminalId" => set_once(&mut collected.terminal_id, &field.value),
            "vesselId" => set_once(&mut collected.vessel_id, &field.value),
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
fn number(value: Option<&NativeCandidateValue<'_>>) -> Option<f64> {
    match value? {
        NativeCandidateValue::Number(number) => Some(*number),
        _ => None,
    }
}

/// Read and decode one string without coercion.
fn string<'a>(value: Option<&'a NativeCandidateValue<'a>>) -> Option<Cow<'a, str>> {
    match value? {
        NativeCandidateValue::String(value) => value.decode(),
        _ => None,
    }
}

/// Match one exact ASCII discriminator.
fn string_equals(value: Option<&NativeCandidateValue<'_>>, expected: &str) -> bool {
    match value {
        Some(NativeCandidateValue::String(NativeCandidateString::Utf8(value))) => {
            *value == expected
        }
        Some(NativeCandidateValue::String(NativeCandidateString::Utf16(value))) => value
            .iter()
            .copied()
            .eq(expected.as_bytes().iter().copied().map(u16::from)),
        _ => false,
    }
}

/// Match JavaScript `Number.isSafeInteger(value) && value >= 0`.
fn is_safe_unsigned_integer(value: f64) -> bool {
    value.is_finite()
        && value.fract() == 0.0
        && (0.0..=JAVASCRIPT_MAX_SAFE_INTEGER).contains(&value)
}

/// Match the source's unsigned 32-bit numeric predicate.
fn is_uint32(value: f64) -> bool {
    is_safe_unsigned_integer(value) && value <= UINT32_MAX
}

/// Match JavaScript integer semantics inside one inclusive range.
fn is_integer_in_range(value: f64, minimum: f64, maximum: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && (minimum..=maximum).contains(&value)
}

/// Decode one nonempty control-free identifier within its UTF-8 byte limit.
fn identifier<'a>(value: Option<&'a NativeCandidateValue<'a>>) -> Option<Cow<'a, str>> {
    let decoded = string(value)?;
    // reject empty, ASCII-control-bearing, or oversized scalar strings
    if decoded.is_empty()
        || decoded
            .chars()
            .any(|character| character <= '\u{1f}' || character == '\u{7f}')
        || decoded.len() > MAX_IDENTIFIER_BYTES
    {
        return None;
    }
    Some(decoded)
}

/// Decode the exact 22-character ASCII candidate identifier pattern.
fn candidate_id<'a>(value: Option<&'a NativeCandidateValue<'a>>) -> Option<Cow<'a, str>> {
    let decoded = string(value)?;
    let bytes = decoded.as_bytes();
    // require twenty-one base64url characters plus the reviewed final suffix
    if bytes.len() != 22
        || !bytes[..21]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        || !matches!(bytes[21], b'A' | b'Q' | b'g' | b'w')
    {
        return None;
    }
    Some(decoded)
}

/// Parse the shared candidate base without selecting a terminal or vessel shape.
fn candidate_base<'a>(fields: &CandidateFields<'a>) -> Option<NativeCandidateBase<'a>> {
    let schema_version = number(fields.schema_version)?;
    let captured_at_ms = number(fields.captured_at_ms)?;
    let latitude_e7 = number(fields.latitude_e7)?;
    let longitude_e7 = number(fields.longitude_e7)?;
    let accuracy_millimeters = number(fields.accuracy_millimeters)?;
    // require the generated schema and every exact numeric source predicate
    if schema_version != f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION)
        || !is_safe_unsigned_integer(captured_at_ms)
        || !is_integer_in_range(latitude_e7, -900_000_000.0, 900_000_000.0)
        || !is_integer_in_range(longitude_e7, -1_800_000_000.0, 1_800_000_000.0)
        || !is_uint32(accuracy_millimeters)
    {
        return None;
    }
    Some(NativeCandidateBase {
        accuracy_millimeters,
        candidate_id: candidate_id(fields.candidate_id)?,
        captured_at_ms,
        latitude_e7,
        longitude_e7,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    })
}

/// Project the exact candidate union from an injected decoded-object value view.
pub fn parse_automatic_checkin_candidate_v1<'a>(
    value: &'a NativeCandidateValue<'a>,
) -> Option<NativeCheckinCandidate<'a>> {
    // only a decoded object can carry a candidate discriminator
    let NativeCandidateValue::Object(entries) = value else {
        return None;
    };
    let fields = collect_fields(entries)?;
    let base = candidate_base(&fields)?;
    // terminal candidates require only their two variant-specific fields
    if string_equals(fields.kind, "terminal") {
        if fields.sailing_id.is_some() || fields.vessel_id.is_some() {
            return None;
        }
        let config_generation = number(fields.config_generation)?;
        // terminal configuration generations are positive safe integers
        if !is_safe_unsigned_integer(config_generation) || config_generation == 0.0 {
            return None;
        }
        return Some(NativeCheckinCandidate::Terminal {
            base,
            config_generation,
            terminal_id: identifier(fields.terminal_id)?,
        });
    }
    // vessel candidates require only their two variant-specific fields
    if string_equals(fields.kind, "vessel") {
        if fields.config_generation.is_some() || fields.terminal_id.is_some() {
            return None;
        }
        return Some(NativeCheckinCandidate::Vessel {
            base,
            sailing_id: identifier(fields.sailing_id)?,
            vessel_id: identifier(fields.vessel_id)?,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT_SOURCE: &str =
        include_str!("../../../shared/lib/leaderboardAutomaticContracts.ts");
    const GENERATED_POLICY: &str = include_str!("../contract/generated_native_checkin_policy.rs");
    const NODE_ORACLE: &str = include_str!("native_candidate_semantics_oracle.cjs");
    const ORACLE_BEGIN: &str = "native candidate semantics oracle begin";
    const ORACLE_END: &str = "native candidate semantics oracle end";
    const CANDIDATE_ID: &str = "abcdefghijklmnopqrstuA";
    const LONE_HIGH: &[u16] = &[0xd800];
    const LONE_LOW: &[u16] = &[0xdc00];
    const ROCKET: &[u16] = &[0xd83d, 0xde80];

    /// Construct one UTF-8 string value.
    const fn text(value: &'static str) -> NativeCandidateValue<'static> {
        NativeCandidateValue::String(NativeCandidateString::Utf8(value))
    }

    /// Construct one raw UTF-16 string value.
    const fn utf16(value: &'static [u16]) -> NativeCandidateValue<'static> {
        NativeCandidateValue::String(NativeCandidateString::Utf16(value))
    }

    /// Construct one numeric value.
    const fn numeric(value: f64) -> NativeCandidateValue<'static> {
        NativeCandidateValue::Number(value)
    }

    /// Construct one named field.
    const fn field(
        key: &'static str,
        value: NativeCandidateValue<'static>,
    ) -> NativeCandidateField<'static> {
        NativeCandidateField { key, value }
    }

    /// Construct the canonical terminal field vector.
    fn terminal_fields() -> Vec<NativeCandidateField<'static>> {
        vec![
            field("accuracyMillimeters", numeric(25.0)),
            field("candidateId", text(CANDIDATE_ID)),
            field("capturedAtMs", numeric(1_700_000_000_000.0)),
            field("kind", text("terminal")),
            field("latitudeE7", numeric(473_000_000.0)),
            field("longitudeE7", numeric(-1_223_000_000.0)),
            field("schemaVersion", numeric(1.0)),
            field("configGeneration", numeric(7.0)),
            field("terminalId", text("terminal-1")),
        ]
    }

    /// Construct the canonical vessel field vector.
    fn vessel_fields() -> Vec<NativeCandidateField<'static>> {
        vec![
            field("accuracyMillimeters", numeric(25.0)),
            field("candidateId", text(CANDIDATE_ID)),
            field("capturedAtMs", numeric(1_700_000_000_000.0)),
            field("kind", text("vessel")),
            field("latitudeE7", numeric(473_000_000.0)),
            field("longitudeE7", numeric(-1_223_000_000.0)),
            field("schemaVersion", numeric(1.0)),
            field("sailingId", text("sailing-1")),
            field("vesselId", text("vessel-1")),
        ]
    }

    /// Replace one existing fixture field.
    fn replace(
        fields: &mut [NativeCandidateField<'static>],
        key: &'static str,
        value: NativeCandidateValue<'static>,
    ) {
        let target = fields
            .iter_mut()
            .find(|field| field.key == key)
            .expect("fixture key remains present");
        target.value = value;
    }

    /// Encode one binary64 value while retaining signed zero.
    fn number_token(value: f64) -> String {
        if value.is_nan() {
            return "nan".to_owned();
        }
        format!("x{:016x}", value.to_bits())
    }

    /// Encode UTF-8 bytes without locale or display behavior.
    fn text_token(value: &str) -> String {
        let mut encoded = String::with_capacity(value.len() * 2);
        // append each byte as exactly two lowercase hexadecimal digits
        for byte in value.as_bytes() {
            use std::fmt::Write;
            write!(&mut encoded, "{byte:02x}").expect("string writes cannot fail");
        }
        encoded
    }

    /// Encode one typed candidate with stable field order.
    fn candidate_token(value: Option<NativeCheckinCandidate<'_>>) -> String {
        match value {
            None => "invalid".to_owned(),
            Some(NativeCheckinCandidate::Terminal {
                base,
                config_generation,
                terminal_id,
            }) => format!(
                "terminal;candidate={};captured={};latitude={};longitude={};accuracy={};config={};terminal={};schema={}",
                text_token(&base.candidate_id),
                number_token(base.captured_at_ms),
                number_token(base.latitude_e7),
                number_token(base.longitude_e7),
                number_token(base.accuracy_millimeters),
                number_token(config_generation),
                text_token(&terminal_id),
                base.schema_version,
            ),
            Some(NativeCheckinCandidate::Vessel {
                base,
                sailing_id,
                vessel_id,
            }) => format!(
                "vessel;candidate={};captured={};latitude={};longitude={};accuracy={};sailing={};vessel={};schema={}",
                text_token(&base.candidate_id),
                number_token(base.captured_at_ms),
                number_token(base.latitude_e7),
                number_token(base.longitude_e7),
                number_token(base.accuracy_millimeters),
                text_token(&sailing_id),
                text_token(&vessel_id),
                base.schema_version,
            ),
        }
    }

    /// Parse and encode one object fixture.
    fn object_line(name: &str, fields: &[NativeCandidateField<'static>]) -> String {
        let value = NativeCandidateValue::Object(fields);
        format!(
            "{name}={}",
            candidate_token(parse_automatic_checkin_candidate_v1(&value))
        )
    }

    /// Parse and encode one nonobject fixture.
    fn value_line(name: &str, value: NativeCandidateValue<'static>) -> String {
        format!(
            "{name}={}",
            candidate_token(parse_automatic_checkin_candidate_v1(&value))
        )
    }

    /// Produce the cross-language semantic fixtures.
    fn oracle_vector_lines() -> Vec<String> {
        let mut lines = Vec::new();
        let terminal = terminal_fields();
        lines.push(object_line("valid-terminal", &terminal));
        let mut reversed = terminal.clone();
        reversed.reverse();
        lines.push(object_line("valid-terminal-reversed", &reversed));
        let mut vessel_jp = vessel_fields();
        replace(&mut vessel_jp, "vesselId", text("フェリー"));
        lines.push(object_line("valid-vessel-jp", &vessel_jp));
        let mut vessel_utf16 = vessel_fields();
        replace(&mut vessel_utf16, "vesselId", utf16(ROCKET));
        lines.push(object_line("valid-vessel-utf16", &vessel_utf16));
        let identifier_128 = "é".repeat(64);
        let identifier_128 = Box::leak(identifier_128.into_boxed_str());
        let mut vessel_128 = vessel_fields();
        replace(&mut vessel_128, "vesselId", text(identifier_128));
        lines.push(object_line("valid-vessel-128-bytes", &vessel_128));
        let mut maximums = terminal_fields();
        replace(
            &mut maximums,
            "capturedAtMs",
            numeric(JAVASCRIPT_MAX_SAFE_INTEGER),
        );
        replace(
            &mut maximums,
            "configGeneration",
            numeric(JAVASCRIPT_MAX_SAFE_INTEGER),
        );
        replace(&mut maximums, "accuracyMillimeters", numeric(UINT32_MAX));
        replace(&mut maximums, "latitudeE7", numeric(900_000_000.0));
        replace(&mut maximums, "longitudeE7", numeric(-1_800_000_000.0));
        lines.push(object_line("valid-maximums", &maximums));
        let mut negative_zero = terminal_fields();
        replace(&mut negative_zero, "accuracyMillimeters", numeric(-0.0));
        lines.push(object_line("valid-negative-zero-accuracy", &negative_zero));
        let mut suffix_q = terminal_fields();
        replace(&mut suffix_q, "candidateId", text("abcdefghijklmnopqrstuQ"));
        lines.push(object_line("valid-candidate-q", &suffix_q));
        let mut suffix_g = terminal_fields();
        replace(&mut suffix_g, "candidateId", text("abcdefghijklmnopqrstug"));
        lines.push(object_line("valid-candidate-g", &suffix_g));
        let mut suffix_w = terminal_fields();
        replace(&mut suffix_w, "candidateId", text("abcdefghijklmnopqrstuw"));
        lines.push(object_line("valid-candidate-w", &suffix_w));
        let mut c1 = terminal_fields();
        replace(&mut c1, "terminalId", text("\u{80}"));
        lines.push(object_line("valid-c1-identifier", &c1));
        lines.push(value_line("invalid-null", NativeCandidateValue::Null));
        lines.push(value_line("invalid-array", NativeCandidateValue::Array));
        lines.push(value_line(
            "invalid-boolean",
            NativeCandidateValue::Boolean(false),
        ));

        let mutations = [
            ("invalid-schema", "schemaVersion", numeric(2.0)),
            ("invalid-schema-string", "schemaVersion", text("1")),
            ("invalid-captured-negative", "capturedAtMs", numeric(-1.0)),
            ("invalid-captured-fraction", "capturedAtMs", numeric(1.5)),
            (
                "invalid-captured-unsafe",
                "capturedAtMs",
                numeric(9_007_199_254_740_992.0),
            ),
            (
                "invalid-accuracy-above-u32",
                "accuracyMillimeters",
                numeric(UINT32_MAX + 1.0),
            ),
            (
                "invalid-accuracy-nan",
                "accuracyMillimeters",
                numeric(f64::NAN),
            ),
            (
                "invalid-latitude-low",
                "latitudeE7",
                numeric(-900_000_001.0),
            ),
            (
                "invalid-latitude-high",
                "latitudeE7",
                numeric(900_000_001.0),
            ),
            ("invalid-latitude-fraction", "latitudeE7", numeric(1.5)),
            (
                "invalid-longitude-low",
                "longitudeE7",
                numeric(-1_800_000_001.0),
            ),
            (
                "invalid-longitude-high",
                "longitudeE7",
                numeric(1_800_000_001.0),
            ),
            ("invalid-candidate-short", "candidateId", text("short")),
            (
                "invalid-candidate-last",
                "candidateId",
                text("abcdefghijklmnopqrstuZ"),
            ),
            (
                "invalid-candidate-unicode",
                "candidateId",
                text("abcdefghijklmnopqrstéA"),
            ),
            ("invalid-config-zero", "configGeneration", numeric(0.0)),
            (
                "invalid-config-unsafe",
                "configGeneration",
                numeric(9_007_199_254_740_992.0),
            ),
            ("invalid-terminal-empty", "terminalId", text("")),
            ("invalid-terminal-nul", "terminalId", text("bad\0id")),
            ("invalid-terminal-del", "terminalId", text("bad\u{7f}id")),
            ("invalid-terminal-lone-high", "terminalId", utf16(LONE_HIGH)),
            ("invalid-terminal-lone-low", "terminalId", utf16(LONE_LOW)),
        ];
        // apply each independent terminal mutation to the canonical fixture
        for (name, key, value) in mutations {
            let mut fields = terminal_fields();
            replace(&mut fields, key, value);
            lines.push(object_line(name, &fields));
        }

        let identifier_130 = "é".repeat(65);
        let identifier_130 = Box::leak(identifier_130.into_boxed_str());
        let mut oversized = terminal_fields();
        replace(&mut oversized, "terminalId", text(identifier_130));
        lines.push(object_line("invalid-terminal-130-bytes", &oversized));
        let mut empty_sailing = vessel_fields();
        replace(&mut empty_sailing, "sailingId", text(""));
        lines.push(object_line("invalid-vessel-empty-sailing", &empty_sailing));
        let mut vessel_control = vessel_fields();
        replace(&mut vessel_control, "vesselId", text("bad\nvalue"));
        lines.push(object_line("invalid-vessel-control", &vessel_control));
        let mut vessel_surrogate = vessel_fields();
        replace(&mut vessel_surrogate, "vesselId", utf16(LONE_HIGH));
        lines.push(object_line("invalid-vessel-surrogate", &vessel_surrogate));
        let mut wrong_number_type = terminal_fields();
        replace(&mut wrong_number_type, "accuracyMillimeters", text("25"));
        lines.push(object_line("invalid-number-type", &wrong_number_type));
        let mut missing = terminal_fields();
        missing.retain(|field| field.key != "terminalId");
        lines.push(object_line("invalid-missing-key", &missing));
        let mut extra = terminal_fields();
        extra.push(field("extra", NativeCandidateValue::Null));
        lines.push(object_line("invalid-extra-key", &extra));
        let mut mixed_terminal = terminal_fields();
        mixed_terminal.push(field("vesselId", text("vessel-1")));
        lines.push(object_line("invalid-mixed-terminal", &mixed_terminal));
        let mut mixed_vessel = vessel_fields();
        mixed_vessel.push(field("configGeneration", numeric(1.0)));
        lines.push(object_line("invalid-mixed-vessel", &mixed_vessel));
        let mut unknown_kind = terminal_fields();
        replace(&mut unknown_kind, "kind", text("unknown"));
        lines.push(object_line("invalid-kind", &unknown_kind));
        let mut replaced_terminal = terminal_fields();
        replace(&mut replaced_terminal, "terminalId", text("other"));
        lines.push(object_line("valid-replaced-terminal", &replaced_terminal));
        lines
    }

    /// Bind exact source semantics and generated schema ownership.
    #[test]
    fn source_contract_preserves_candidate_semantics() {
        assert!(
            CONTRACT_SOURCE.contains("const CANDIDATE_ID_PATTERN = /^[A-Za-z0-9_-]{21}[AQgw]$/u")
        );
        assert!(CONTRACT_SOURCE.contains("const MAX_IDENTIFIER_BYTES = 128"));
        assert!(CONTRACT_SOURCE.contains("Number.isSafeInteger(value)"));
        assert!(CONTRACT_SOURCE.contains("value.latitudeE7 as number) >= -900000000"));
        assert!(CONTRACT_SOURCE.contains("value.longitudeE7 as number) <= 1800000000"));
        assert!(CONTRACT_SOURCE.contains("hasOnlyUnicodeScalars(value)"));
        assert!(CONTRACT_SOURCE.contains("hasControlCharacter(value)"));
        assert!(CONTRACT_SOURCE.contains("utf8Bytes(value).byteLength <= MAX_IDENTIFIER_BYTES"));
        assert!(GENERATED_POLICY.contains("AUTOMATIC_CHECKIN_SCHEMA_VERSION: u32 = 1"));
        assert!(NODE_ORACLE.contains("parseAutomaticCheckinCandidateV1"));
    }

    /// Preserve exact terminal keys and positive safe configuration generations.
    #[test]
    fn terminal_candidate_requires_exact_shape() {
        let fields = terminal_fields();
        let value = NativeCandidateValue::Object(&fields);
        assert!(matches!(
            parse_automatic_checkin_candidate_v1(&value),
            Some(NativeCheckinCandidate::Terminal { .. })
        ));
        let mut mixed = fields;
        mixed.push(field("vesselId", text("vessel-1")));
        let value = NativeCandidateValue::Object(&mixed);
        assert!(parse_automatic_checkin_candidate_v1(&value).is_none());
    }

    /// Preserve UTF-16 scalar rejection and UTF-8 byte limits.
    #[test]
    fn identifiers_match_javascript_scalar_and_control_policy() {
        let mut fields = vessel_fields();
        replace(&mut fields, "vesselId", utf16(ROCKET));
        let value = NativeCandidateValue::Object(&fields);
        assert!(parse_automatic_checkin_candidate_v1(&value).is_some());
        replace(&mut fields, "vesselId", utf16(LONE_HIGH));
        let value = NativeCandidateValue::Object(&fields);
        assert!(parse_automatic_checkin_candidate_v1(&value).is_none());
        replace(&mut fields, "vesselId", text("bad\u{7f}value"));
        let value = NativeCandidateValue::Object(&fields);
        assert!(parse_automatic_checkin_candidate_v1(&value).is_none());
    }

    /// Preserve JavaScript negative-zero and safe-integer decisions.
    #[test]
    fn numeric_predicates_preserve_binary64_semantics() {
        let mut fields = terminal_fields();
        replace(&mut fields, "accuracyMillimeters", numeric(-0.0));
        let value = NativeCandidateValue::Object(&fields);
        let Some(NativeCheckinCandidate::Terminal { base, .. }) =
            parse_automatic_checkin_candidate_v1(&value)
        else {
            panic!("negative-zero uint32 remains valid")
        };
        assert_eq!(base.accuracy_millimeters.to_bits(), (-0.0_f64).to_bits());
        replace(&mut fields, "configGeneration", numeric(-0.0));
        let value = NativeCandidateValue::Object(&fields);
        assert!(parse_automatic_checkin_candidate_v1(&value).is_none());
    }

    /// Emit deterministic fixtures only when the closed checker explicitly requests them.
    #[test]
    fn closed_oracle_vectors() {
        let lines = oracle_vector_lines();
        assert_eq!(lines.len(), 47);
        // normal unit runs prove fixture construction without adding captured output
        if std::env::var_os("NATIVE_CANDIDATE_SEMANTICS_EMIT_ORACLE").is_none() {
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
