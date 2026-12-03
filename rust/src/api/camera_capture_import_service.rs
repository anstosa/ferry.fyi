//! Native capture-frame import orchestration for the camera debugger.
//!
//! The retained repository owns physical containment, JSONL parsing, safe no-follow frame
//! reads, exclusive promotion and document writes. Native code owns terminal admission,
//! duplicate selection, benchmark projection and the source's mutation order.

use std::{collections::HashSet, future::Future};

use crate::{http::js_safe_integer::trim_js, ssr::snapshot_scalars::js_number_text};

use super::{
    camera_capture_validation::valid_session_id,
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
};

/// One repository-proven existing run, without exposing its physical directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraCaptureRunIdentity {
    session_id: String,
}

impl CameraCaptureRunIdentity {
    /// Seal a canonical ID only after the repository has proven its existing contained run.
    pub fn from_contained_run(session_id: String) -> Option<Self> {
        valid_session_id(&session_id).then_some(Self { session_id })
    }

    /// Borrow the exact physical directory entry selected by the repository.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
}

/// One allowlisted stored-frame identity selected from the capture JSONL manifest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraCaptureStoredFrame {
    record_file: String,
    extension: &'static str,
}

impl CameraCaptureStoredFrame {
    /// Admit the source's exact case-insensitive `frames/*.{jpg,jpeg,png}` record shape.
    pub fn from_manifest_file(record_file: String) -> Option<Self> {
        let (directory, name) = record_file.split_once('/')?;
        // the anchored source expression permits no second path separator
        if !directory.eq_ignore_ascii_case("frames") || name.contains('/') {
            return None;
        }
        let (stem, extension) = [(".jpeg", ".jpeg"), (".jpg", ".jpg"), (".png", ".png")]
            .into_iter()
            .find_map(|(suffix, canonical)| {
                name.get(name.len().checked_sub(suffix.len())?..)
                    .is_some_and(|candidate| candidate.eq_ignore_ascii_case(suffix))
                    .then_some((&name[..name.len() - suffix.len()], canonical))
            })?;
        // the stem is one ASCII alphanumeric plus at most 254 admitted characters
        if !(1..=255).contains(&stem.len())
            || !stem
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !stem
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return None;
        }
        Some(Self {
            record_file,
            extension,
        })
    }

    /// Borrow the already allowlisted manifest-relative source identity.
    pub fn record_file(&self) -> &str {
        &self.record_file
    }
}

/// One source `status === "stored"` row retained in JSONL order.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraCaptureStoredRecord {
    pub camera_id: String,
    pub camera_name: String,
    pub captured_at: String,
    pub content_type: String,
    pub frame: CameraCaptureStoredFrame,
    pub frame_size: CameraDiagnosticJsonValue,
    pub sha256: String,
    pub source_image_url: String,
}

/// One destination name proven to contain no path separator.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraCaptureBenchmarkFrame {
    file_name: String,
}

impl CameraCaptureBenchmarkFrame {
    /// Borrow the canonical benchmark basename used by the exclusive promotion owner.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// Build the manifest-relative file property without accepting a caller path.
    fn manifest_file(&self) -> String {
        format!("frames/{}", self.file_name)
    }
}

/// The two concurrent source reads settled by the retained repository boundary.
pub struct CameraCaptureImportSources {
    pub records: Vec<CameraCaptureStoredRecord>,
    pub benchmark_manifest: Option<CameraDiagnosticJsonValue>,
}

/// Held physical operations required by one import; no caller-supplied path is exposed.
pub trait CameraCaptureImportEffects {
    type Error: Send;

    /// Validate the requested ID and select its exact existing contained directory entry.
    fn existing_capture_run<'effect>(
        &'effect self,
        requested_session_id: &'effect str,
    ) -> impl Future<Output = Result<CameraCaptureRunIdentity, Self::Error>> + Send + 'effect;

    /// Read the optional current session document for the selected contained run.
    fn read_capture_session(
        &self,
        run: &CameraCaptureRunIdentity,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticJsonValue>, Self::Error>> + Send;

    /// Settle the source's concurrent filtered-record and optional-manifest reads.
    fn read_import_sources(
        &self,
        run: &CameraCaptureRunIdentity,
    ) -> impl Future<Output = Result<CameraCaptureImportSources, Self::Error>> + Send;

    /// Create the canonical benchmark frames directory, including for all-duplicate imports.
    fn ensure_benchmark_frames(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Recover an existing destination or safely read and exclusively create one promotion.
    fn promote_capture_frame(
        &self,
        run: &CameraCaptureRunIdentity,
        source: &CameraCaptureStoredFrame,
        destination: &CameraCaptureBenchmarkFrame,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Atomically replace the benchmark manifest after every selected promotion succeeds.
    fn write_benchmark_manifest(
        &self,
        manifest: CameraDiagnosticJsonValue,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Return the source-equivalent ISO timestamp after the manifest replacement succeeds.
    fn now_iso8601(&self) -> String;

    /// Replace the selected run's session bytes using the source's ordinary final write.
    fn write_capture_session(
        &self,
        run: &CameraCaptureRunIdentity,
        session: CameraDiagnosticJsonValue,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Exact domain rejections plus failures retained by the physical repository owner.
#[derive(Debug, PartialEq)]
pub enum CameraCaptureImportError<E> {
    Effect(E),
    TerminalRunRequired,
    BenchmarkManifestUnavailable,
    InvalidBenchmarkFrame,
    ScalarProjection,
}

impl<E> CameraCaptureImportError<E> {
    /// Preserve the two source-authored errors and classify internal/source-owner failures.
    pub fn message(&self) -> Option<&'static str> {
        match self {
            Self::TerminalRunRequired => {
                Some("Stop the capture run before adding frames to labeling")
            }
            Self::BenchmarkManifestUnavailable => Some("Benchmark manifest is unavailable"),
            Self::Effect(_) | Self::InvalidBenchmarkFrame | Self::ScalarProjection => None,
        }
    }
}

/// Promote every unique stored frame and update the manifest before the capture session.
pub async fn import_camera_capture_run<E: CameraCaptureImportEffects>(
    effects: &E,
    requested_session_id: &str,
) -> Result<usize, CameraCaptureImportError<E::Error>> {
    let run = effects
        .existing_capture_run(requested_session_id)
        .await
        .map_err(CameraCaptureImportError::Effect)?;
    let Some(mut session) = effects
        .read_capture_session(&run)
        .await
        .map_err(CameraCaptureImportError::Effect)?
    else {
        return Err(CameraCaptureImportError::TerminalRunRequired);
    };
    // the source admits only its three exact terminal status strings
    if !terminal_session(&session)? {
        return Err(CameraCaptureImportError::TerminalRunRequired);
    }
    let CameraCaptureImportSources {
        records,
        benchmark_manifest,
    } = effects
        .read_import_sources(&run)
        .await
        .map_err(CameraCaptureImportError::Effect)?;
    let Some(mut manifest) = benchmark_manifest else {
        return Err(CameraCaptureImportError::BenchmarkManifestUnavailable);
    };
    let frames = manifest_frames_mut(&mut manifest)
        .ok_or(CameraCaptureImportError::BenchmarkManifestUnavailable)?;
    let mut existing_keys = HashSet::with_capacity(frames.len() + records.len());
    // manifest key projection precedes the benchmark-directory effect
    for frame in frames.iter() {
        existing_keys.insert(benchmark_key(frame)?);
    }
    effects
        .ensure_benchmark_frames()
        .await
        .map_err(CameraCaptureImportError::Effect)?;
    let mut imported_frames = 0usize;
    // preserve record order and admit the first occurrence of each canonical key
    for record in records {
        let key = format!("{}:{}", record.camera_id, record.sha256);
        // canonical duplicate guard
        if existing_keys.contains(&key) {
            continue;
        }
        let frame_id = capture_frame_id(run.session_id(), &record);
        let destination = CameraCaptureBenchmarkFrame {
            file_name: format!("{frame_id}{}", record.frame.extension),
        };
        effects
            .promote_capture_frame(&run, &record.frame, &destination)
            .await
            .map_err(CameraCaptureImportError::Effect)?;
        frames.push(benchmark_frame(&record, &destination, frame_id));
        existing_keys.insert(key);
        imported_frames += 1;
    }
    effects
        .write_benchmark_manifest(manifest)
        .await
        .map_err(CameraCaptureImportError::Effect)?;
    // the source samples its clock only after the atomic manifest rename
    let imported_at = effects.now_iso8601();
    update_session(&mut session, imported_frames, imported_at);
    // this deliberately remains a non-atomic write to preserve the current source contract
    effects
        .write_capture_session(&run, session)
        .await
        .map_err(CameraCaptureImportError::Effect)?;
    Ok(imported_frames)
}

/// Match the source terminal-state property check without normalizing other fields.
fn terminal_session<E>(
    session: &CameraDiagnosticJsonValue,
) -> Result<bool, CameraCaptureImportError<E>> {
    let CameraDiagnosticJsonValue::Object(fields) = session else {
        return Ok(false);
    };
    let status = js_template_string(object_field(fields, "status"))?;
    Ok(matches!(
        status.as_str(),
        "completed" | "failed" | "stopped"
    ))
}

/// Borrow the mutable benchmark frame list only from the source's admitted envelope.
fn manifest_frames_mut(
    manifest: &mut CameraDiagnosticJsonValue,
) -> Option<&mut Vec<CameraDiagnosticJsonValue>> {
    let CameraDiagnosticJsonValue::Object(fields) = manifest else {
        return None;
    };
    let CameraDiagnosticJsonValue::Array(frames) = object_field_mut(fields, "frames")? else {
        return None;
    };
    Some(frames)
}

/// Project one existing frame through JavaScript template-literal string conversion.
fn benchmark_key<E>(
    frame: &CameraDiagnosticJsonValue,
) -> Result<String, CameraCaptureImportError<E>> {
    let (camera_id, sha256) = match frame {
        CameraDiagnosticJsonValue::Null => {
            return Err(CameraCaptureImportError::InvalidBenchmarkFrame);
        }
        CameraDiagnosticJsonValue::Object(fields) => (
            object_field(fields, "cameraId"),
            object_field(fields, "sha256"),
        ),
        CameraDiagnosticJsonValue::Bool(_)
        | CameraDiagnosticJsonValue::Number(_)
        | CameraDiagnosticJsonValue::String(_)
        | CameraDiagnosticJsonValue::Array(_) => (None, None),
    };
    Ok(format!(
        "{}:{}",
        js_template_string(camera_id)?,
        js_template_string(sha256)?
    ))
}

/// Reproduce one JSON-reachable JavaScript template-literal conversion.
fn js_template_string<E>(
    value: Option<&CameraDiagnosticJsonValue>,
) -> Result<String, CameraCaptureImportError<E>> {
    let Some(value) = value else {
        return Ok("undefined".into());
    };
    match value {
        CameraDiagnosticJsonValue::Null => Ok("null".into()),
        CameraDiagnosticJsonValue::Bool(value) => {
            // boolean text selection
            Ok(if *value { "true" } else { "false" }.into())
        }
        CameraDiagnosticJsonValue::Number(value) => js_number_text::number_to_string(*value)
            .map(|value| value.as_str().into())
            .map_err(|_| CameraCaptureImportError::ScalarProjection),
        CameraDiagnosticJsonValue::String(value) => Ok(value.clone()),
        CameraDiagnosticJsonValue::Array(values) => js_array_string(values),
        CameraDiagnosticJsonValue::Object(_) => Ok("[object Object]".into()),
    }
}

/// Reproduce Array string conversion, including empty null elements.
fn js_array_string<E>(
    values: &[CameraDiagnosticJsonValue],
) -> Result<String, CameraCaptureImportError<E>> {
    let mut output = String::new();
    // array entries retain comma positions even when null converts to empty text
    for (index, value) in values.iter().enumerate() {
        // separator insertion
        if index != 0 {
            output.push(',');
        }
        // null element elision
        if !matches!(value, CameraDiagnosticJsonValue::Null) {
            output.push_str(&js_template_string(Some(value))?);
        }
    }
    Ok(output)
}

/// Build the source's lowercased, ASCII-sanitized benchmark identifier.
fn capture_frame_id(session_id: &str, record: &CameraCaptureStoredRecord) -> String {
    let source = format!("{session_id}-{}-{}", record.camera_id, record.captured_at).to_lowercase();
    let mut output = String::with_capacity(source.len());
    let mut separator = false;
    // every maximal non-ASCII-alphanumeric run becomes one hyphen
    for character in source.chars() {
        // admitted character branch
        if character.is_ascii_lowercase() || character.is_ascii_digit() {
            // pending separator flush
            if separator && !output.is_empty() {
                output.push('-');
            }
            output.push(character);
            separator = false;
        } else {
            separator = true;
        }
    }
    output
}

/// Construct one fixed-order benchmark frame while retaining the source frame-size value.
fn benchmark_frame(
    record: &CameraCaptureStoredRecord,
    destination: &CameraCaptureBenchmarkFrame,
    frame_id: String,
) -> CameraDiagnosticJsonValue {
    CameraDiagnosticJsonValue::Object(vec![
        (
            "cameraId".into(),
            CameraDiagnosticJsonValue::String(record.camera_id.clone()),
        ),
        (
            "cameraName".into(),
            CameraDiagnosticJsonValue::String(record.camera_name.clone()),
        ),
        (
            "capturedAt".into(),
            CameraDiagnosticJsonValue::String(record.captured_at.clone()),
        ),
        (
            "contentType".into(),
            CameraDiagnosticJsonValue::String(record.content_type.clone()),
        ),
        (
            "file".into(),
            CameraDiagnosticJsonValue::String(destination.manifest_file()),
        ),
        (
            "frameId".into(),
            CameraDiagnosticJsonValue::String(frame_id),
        ),
        ("frameSize".into(), record.frame_size.clone()),
        (
            "role".into(),
            CameraDiagnosticJsonValue::String("test".into()),
        ),
        (
            "sha256".into(),
            CameraDiagnosticJsonValue::String(record.sha256.clone()),
        ),
        (
            "sourceImageUrl".into(),
            CameraDiagnosticJsonValue::String(record.source_image_url.clone()),
        ),
    ])
}

/// Apply JavaScript Number coercion and assignment to the retained session object.
fn update_session(
    session: &mut CameraDiagnosticJsonValue,
    imported_frames: usize,
    imported_at: String,
) {
    let CameraDiagnosticJsonValue::Object(fields) = session else {
        unreachable!("terminal admission proves an object session");
    };
    let current = js_number(object_field(fields, "importedFrames"));
    object_set(
        fields,
        "importedFrames",
        CameraDiagnosticJsonValue::Number(current + imported_frames as f64),
    );
    object_set(
        fields,
        "importedAt",
        CameraDiagnosticJsonValue::String(imported_at),
    );
}

/// Reproduce Number for the JSON-reachable values accepted by nullish fallback.
fn js_number(value: Option<&CameraDiagnosticJsonValue>) -> f64 {
    match value {
        None | Some(CameraDiagnosticJsonValue::Null) => 0.0,
        Some(CameraDiagnosticJsonValue::Bool(value)) => u8::from(*value).into(),
        Some(CameraDiagnosticJsonValue::Number(value)) => *value,
        Some(CameraDiagnosticJsonValue::String(value)) => js_string_number(value),
        Some(CameraDiagnosticJsonValue::Array(values)) => {
            js_array_string::<()>(values).map_or(f64::NAN, |value| js_string_number(&value))
        }
        Some(CameraDiagnosticJsonValue::Object(_)) => f64::NAN,
    }
}

/// Parse the JSON-reachable JavaScript Number string grammar, including radix prefixes.
fn js_string_number(value: &str) -> f64 {
    let value = trim_js(value);
    // empty text converts to positive zero
    if value.is_empty() {
        return 0.0;
    }
    // positive infinity literals
    if matches!(value, "Infinity" | "+Infinity") {
        return f64::INFINITY;
    }
    // negative infinity literal
    if value == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    // unsigned radix selection
    if let Some((radix, digits)) = prefixed_digits(value) {
        return radix_number(radix, digits);
    }
    // decimal syntax guard
    if !decimal_number_syntax(value) {
        return f64::NAN;
    }
    value.parse().unwrap_or(f64::NAN)
}

/// Select one unsigned nondecimal Number prefix.
fn prefixed_digits(value: &str) -> Option<(u8, &str)> {
    let bytes = value.as_bytes();
    // signed radix forms are intentionally excluded by requiring the prefix at byte zero
    match bytes.get(..2) {
        Some(b"0x" | b"0X") => Some((16, &value[2..])),
        Some(b"0o" | b"0O") => Some((8, &value[2..])),
        Some(b"0b" | b"0B") => Some((2, &value[2..])),
        _ => None,
    }
}

/// Decode one ASCII radix digit without accepting separators.
fn ascii_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Convert one power-of-two integer literal with exact binary64 ties-to-even rounding.
fn radix_number(radix: u8, digits: &str) -> f64 {
    let width = match radix {
        2 => 1,
        8 => 3,
        16 => 4,
        _ => unreachable!("only JavaScript power-of-two prefixes are selected"),
    };
    if digits.is_empty() {
        return f64::NAN;
    }
    let mut bits = Vec::with_capacity(digits.len().saturating_mul(width));
    let mut significant = false;
    // retain every bit from the first one through the literal's least significant bit
    for byte in digits.bytes() {
        let Some(digit) = ascii_digit(byte) else {
            return f64::NAN;
        };
        // radix digit guard
        if digit >= radix {
            return f64::NAN;
        }
        // fixed-width digit bit pass
        for shift in (0..width).rev() {
            let bit = digit & (1 << shift) != 0;
            // leading zero elision
            if significant || bit {
                bits.push(bit);
                significant = true;
            }
        }
    }
    // zero literal result
    if bits.is_empty() {
        return 0.0;
    }
    let mut significand = bits
        .iter()
        .take(53)
        .fold(0_u64, |value, bit| (value << 1) | u64::from(*bit));
    let mut exponent = bits.len() - 1;
    // values wider than 53 bits use the first discarded bit and sticky remainder
    if bits.len() > 53 {
        let round = bits[53];
        let sticky = bits[54..].iter().any(|bit| *bit);
        // ties-to-even increment
        if round && (sticky || significand & 1 != 0) {
            significand += 1;
            // a rounded 54th bit renormalizes the significand and exponent
            if significand == 1_u64 << 53 {
                significand >>= 1;
                exponent += 1;
            }
        }
    }
    // binary64 overflow guard
    if exponent > 1023 {
        return f64::INFINITY;
    }
    (significand as f64) * 2.0_f64.powi(exponent.saturating_sub(52) as i32)
}

/// Validate JavaScript's signed decimal/exponent Number grammar before Rust parsing.
fn decimal_number_syntax(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let integer_start = index;
    // consume the optional integer digits
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    let integer_digits = index - integer_start;
    let mut fraction_digits = 0;
    // optional fraction pass
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let fraction_start = index;
        // consume the optional fraction digits
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        fraction_digits = index - fraction_start;
    }
    // required significand digit guard
    if integer_digits + fraction_digits == 0 {
        return false;
    }
    // optional exponent pass
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        // optional exponent sign
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent_start = index;
        // an exponent marker requires at least one following digit
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        // required exponent digit guard
        if index == exponent_start {
            return false;
        }
    }
    index == bytes.len()
}

/// Borrow one exact decoded object field.
fn object_field<'value>(
    fields: &'value [(String, CameraDiagnosticJsonValue)],
    key: &str,
) -> Option<&'value CameraDiagnosticJsonValue> {
    fields
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value)
}

/// Mutably borrow one exact decoded object field.
fn object_field_mut<'value>(
    fields: &'value mut [(String, CameraDiagnosticJsonValue)],
    key: &str,
) -> Option<&'value mut CameraDiagnosticJsonValue> {
    fields
        .iter_mut()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value)
}

/// Apply JavaScript assignment while preserving an existing property's position.
fn object_set(
    fields: &mut Vec<(String, CameraDiagnosticJsonValue)>,
    key: &str,
    value: CameraDiagnosticJsonValue,
) {
    // replacement retains own-key order while a missing field appends
    if let Some(current) = object_field_mut(fields, key) {
        *current = value;
    } else {
        fields.push((key.into(), value));
    }
}

#[cfg(test)]
#[path = "camera_capture_import_service_tests.rs"]
mod tests;
