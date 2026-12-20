//! Bind strict OpenAI camera request and response semantics to verified HTTPS.

use super::fixture_https::{Authority, FixtureHttpsError, HttpsClient};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use ferry_application::jobs::{
    openai_camera_lane::{
        OpenaiCameraLaneImageResult, OpenaiCameraOccupancy, OpenaiCameraSectionResult,
    },
    openai_camera_round::OpenaiCameraClassification,
};
use hyper::Uri;
use rustls::RootCertStore;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, net::SocketAddr, time::Duration};
use tokio::time::Instant;

const ENDPOINT: &str = "https://api.openai.com/v1/responses";
const TARGET: &str = "/v1/responses";
const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 4_000;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_BASE64_CHARACTERS: usize = 40_000_000;
const MAX_IMAGES: usize = 32;
const MAX_LANES_PER_IMAGE: usize = 64;
const MAX_SAFE_USAGE_COUNTER: u64 = 9_007_199_254_740_991;
const PROMPT_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPrompt.ts");

/// Preserve the four image-detail values accepted by the current provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OpenaiCameraImageDetail {
    Auto,
    Low,
    High,
    Original,
}

impl OpenaiCameraImageDetail {
    /// Project the typed setting to the Responses API wire value.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Low => "low",
            Self::High => "high",
            Self::Original => "original",
        }
    }

    /// Decode only the camera pipeline's installed image details.
    pub(super) fn from_environment(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "low" => Some(Self::Low),
            "high" => Some(Self::High),
            "original" => Some(Self::Original),
            _ => None,
        }
    }
}

/// Carry only one already-preprocessed composite and its supplied identities.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct OpenaiCameraPromptImage {
    pub camera_id: String,
    pub image_base64: String,
    pub lane_ids: Vec<String>,
}

/// Keep provider tuning explicit and credentials confined to this owner.
#[derive(Clone, Eq, PartialEq)]
pub(super) struct OpenaiCameraProviderConfiguration {
    pub api_key: String,
    pub detail: OpenaiCameraImageDetail,
    pub max_output_tokens: u32,
    pub max_response_bytes: usize,
    pub model: String,
    pub timeout_ms: u64,
}

impl OpenaiCameraProviderConfiguration {
    /// Construct source defaults while still requiring a dedicated key and selected model.
    pub(super) fn with_defaults(api_key: String, model: String) -> Self {
        Self {
            api_key,
            detail: OpenaiCameraImageDetail::Auto,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            model,
            timeout_ms: 30_000,
        }
    }
}

/// Retain only documented aggregate counters and their useful nested subsets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct OpenaiCameraTokenUsage {
    pub cached_input_tokens: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

/// Return validated classifications with optional provider accounting counters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct OpenaiCameraProviderOutput {
    pub classifications: Vec<OpenaiCameraClassification<OpenaiCameraLaneImageResult>>,
    pub usage: OpenaiCameraTokenUsage,
}

/// Normalize the provider boundary without exposing URLs, credentials, or response text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OpenaiCameraProviderError {
    ConfigurationUnavailable,
    RequestInvalid,
    RequestTimedOut,
    RequestFailed,
    ResponseInvalid,
    Verification,
    Trace,
}

/// Retain exact inputs before dispatch and sanitized bytes before interpreting the answer.
pub(super) trait DiagnosticTrace {
    fn before_request(&mut self, body: &[u8]) -> bool;
    fn response(&mut self, body: &[u8], status: u16, complete: bool) -> bool;
}

/// Own one fixed-origin no-retry provider client.
#[derive(Clone)]
pub(super) struct OpenaiCameraProvider {
    client: HttpsClient,
    configuration: OpenaiCameraProviderConfiguration,
}

impl OpenaiCameraProvider {
    /// Bind the explicitly selected camera model and key to the real Responses API.
    pub(super) fn production(
        roots: RootCertStore,
        configuration: OpenaiCameraProviderConfiguration,
    ) -> Result<Self, OpenaiCameraProviderError> {
        validate_configuration(&configuration)?;
        let client = HttpsClient::production_openai(roots)
            .map_err(|_| OpenaiCameraProviderError::ConfigurationUnavailable)?;
        Ok(Self {
            client,
            configuration,
        })
    }
    /// Accept only explicit source-valid configuration and a verified loopback TLS peer.
    pub(super) fn local(
        endpoint: SocketAddr,
        roots: RootCertStore,
        configuration: OpenaiCameraProviderConfiguration,
    ) -> Result<Self, OpenaiCameraProviderError> {
        validate_configuration(&configuration)?;
        let client = HttpsClient::new(endpoint, roots, Authority::OpenAi)
            .map_err(|_| OpenaiCameraProviderError::ConfigurationUnavailable)?;
        Ok(Self {
            client,
            configuration,
        })
    }

    /// Submit one grouped prompt once and return only exact validated identities and values.
    pub(super) async fn classify(
        &self,
        images: &[OpenaiCameraPromptImage],
    ) -> Result<OpenaiCameraProviderOutput, OpenaiCameraProviderError> {
        self.classify_with_trace(images, None).await
    }

    /// Reuse the identical request builder while optionally retaining private evidence.
    pub(super) async fn classify_with_trace(
        &self,
        images: &[OpenaiCameraPromptImage],
        mut trace: Option<&mut (dyn DiagnosticTrace + Send)>,
    ) -> Result<OpenaiCameraProviderOutput, OpenaiCameraProviderError> {
        validate_images(images)?;
        let body = serialize_request(&self.configuration, images)?;
        // a diagnostic store refusal must precede any paid transport
        if trace
            .as_mut()
            .is_some_and(|trace| !trace.before_request(&body))
        {
            return Err(OpenaiCameraProviderError::Trace);
        }
        let deadline = Instant::now() + Duration::from_millis(self.configuration.timeout_ms);
        let target = TARGET
            .parse::<Uri>()
            .map_err(|_| OpenaiCameraProviderError::ConfigurationUnavailable)?;
        let response = self
            .client
            .post_openai_json(
                target,
                &self.configuration.api_key,
                Bytes::from(body),
                deadline,
            )
            .await
            .map_err(map_header_error)?;
        let status = response.status();
        let bytes = response
            .body(self.configuration.max_response_bytes, deadline)
            .await;
        // keep a failing body separate from an unknown remote outcome
        if let Some(trace) = trace {
            let evidence = bytes.as_ref().map_or_else(
                |_| b"{\"error\":\"Response evidence unavailable\"}".to_vec(),
                |bytes| sanitized_evidence(bytes, &self.configuration.api_key),
            );
            if !trace.response(&evidence, status.as_u16(), bytes.is_ok()) {
                return Err(OpenaiCameraProviderError::Trace);
            }
        }
        let bytes = bytes.map_err(map_body_error)?;
        // match the source by consuming the bounded body before rejecting HTTP status
        if !status.is_success() {
            return Err(OpenaiCameraProviderError::RequestFailed);
        }
        parse_response(&bytes, images)
    }
}

/// redact credential-shaped names and the dedicated key before storage
fn sanitized_evidence(bytes: &[u8], api_key: &str) -> Vec<u8> {
    // malformed or unbounded data is never replayed as evidence
    let Ok(mut value) = serde_json::from_slice::<Value>(bytes) else {
        return b"{\"error\":\"Provider response was not valid JSON\"}".to_vec();
    };
    let usage = project_usage_evidence(&value);
    redact_json(&mut value, api_key);
    // restore only exact validated root usage counters after generic redaction
    if let (Some(usage), Some(envelope)) = (usage, value.as_object_mut()) {
        envelope.insert("usage".to_owned(), usage);
    }
    match serde_json::to_vec(&value) {
        Ok(value) if value.len() <= DEFAULT_MAX_RESPONSE_BYTES => value,
        _ => b"{\"error\":\"Sanitized response exceeds the evidence limit\"}".to_vec(),
    }
}

/// accept only exact nonnegative json counters
fn safe_usage_counter(value: &Value) -> Option<u64> {
    // retain ordinary unsigned json integers without floating conversion
    if let Some(count) = value.as_u64() {
        return (count <= MAX_SAFE_USAGE_COUNTER).then_some(count);
    }
    let count = value.as_f64()?;
    // accept integral decimal and exponent forms inside the shared safe range
    if count.is_finite()
        && count >= 0.0
        && count.fract() == 0.0
        && count <= MAX_SAFE_USAGE_COUNTER as f64
    {
        return Some(count as u64);
    }
    None
}

/// copy allowlisted counters and redact invalid values
fn project_usage_counters(
    source: &Map<String, Value>,
    target: &mut Map<String, Value>,
    keys: &[&str],
) {
    // inspect only the documented keys supplied by the caller
    for key in keys {
        // omit counters the provider did not return
        if let Some(value) = source.get(*key) {
            // redact values that cannot be retained as exact counters
            let retained = match safe_usage_counter(value) {
                Some(count) => Value::from(count),
                None => Value::String("[redacted]".to_owned()),
            };
            target.insert((*key).to_owned(), retained);
        }
    }
}

/// project only documented root usage counter paths
fn project_usage_evidence(envelope: &Value) -> Option<Value> {
    let usage = envelope.get("usage")?.as_object()?;
    let mut projected = Map::new();
    project_usage_counters(
        usage,
        &mut projected,
        &["input_tokens", "output_tokens", "total_tokens"],
    );

    // retain only documented input detail counters
    if let Some(input_details) = usage.get("input_tokens_details").and_then(Value::as_object) {
        let mut projected_input = Map::new();
        project_usage_counters(
            input_details,
            &mut projected_input,
            &["cached_tokens", "cache_write_tokens"],
        );
        // retain only documented cache write duration counters
        if let Some(cache_write_details) = input_details
            .get("cache_write_tokens_details")
            .and_then(Value::as_object)
        {
            let mut projected_cache_write = Map::new();
            project_usage_counters(
                cache_write_details,
                &mut projected_cache_write,
                &["ttl_30m_tokens", "ttl_12h_tokens"],
            );
            // omit an empty documented detail container
            if !projected_cache_write.is_empty() {
                projected_input.insert(
                    "cache_write_tokens_details".to_owned(),
                    Value::Object(projected_cache_write),
                );
            }
        }
        // omit an empty documented detail container
        if !projected_input.is_empty() {
            projected.insert(
                "input_tokens_details".to_owned(),
                Value::Object(projected_input),
            );
        }
    }

    // retain only documented output detail counters
    if let Some(output_details) = usage
        .get("output_tokens_details")
        .and_then(Value::as_object)
    {
        let mut projected_output = Map::new();
        project_usage_counters(output_details, &mut projected_output, &["reasoning_tokens"]);
        // omit an empty documented detail container
        if !projected_output.is_empty() {
            projected.insert(
                "output_tokens_details".to_owned(),
                Value::Object(projected_output),
            );
        }
    }
    Some(Value::Object(projected))
}

/// Rebuild object keys as well as values so arbitrary provider keys cannot retain the secret.
fn redact_json(value: &mut Value, key: &str) {
    match value {
        Value::String(text) => *text = text.replace(key, "[redacted]"),
        Value::Array(entries) => entries.iter_mut().for_each(|entry| redact_json(entry, key)),
        Value::Object(entries) => {
            for (name, mut child) in std::mem::take(entries) {
                let lower = name.to_ascii_lowercase();
                // remove only credential-shaped fields and the actual dedicated secret
                if lower.contains("authorization")
                    || lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("secret")
                    || lower
                        .as_bytes()
                        .windows(7)
                        .any(|window| &window[..3] == b"api" && &window[4..] == b"key")
                    || lower.contains("apikey")
                {
                    child = Value::String("[redacted]".to_owned());
                } else {
                    redact_json(&mut child, key);
                }
                entries.insert(name.replace(key, "[redacted]"), child);
            }
        }
        _ => {}
    }
}

/// Recover the exact prompt text from its current TypeScript source of truth.
pub(super) fn prompt() -> Result<&'static str, OpenaiCameraProviderError> {
    let marker = "export const OPENAI_CAMERA_PROMPT = `";
    let (_, remainder) = PROMPT_SOURCE
        .split_once(marker)
        .ok_or(OpenaiCameraProviderError::ConfigurationUnavailable)?;
    remainder
        .strip_suffix("`;\n")
        .ok_or(OpenaiCameraProviderError::ConfigurationUnavailable)
}

/// Reject configuration the TypeScript provider would refuse before paid work.
fn validate_configuration(
    configuration: &OpenaiCameraProviderConfiguration,
) -> Result<(), OpenaiCameraProviderError> {
    let key = &configuration.api_key;
    // keep all provider resource limits finite and inside the source bounds
    if key.is_empty()
        || key.len() > 512
        || key.trim().is_empty()
        || key.contains(['\r', '\n'])
        || !valid_identifier(&configuration.model)
        || configuration.timeout_ms == 0
        || configuration.timeout_ms > 120_000
        || configuration.max_output_tokens == 0
        || configuration.max_output_tokens > 100_000
        || configuration.max_response_bytes == 0
        || configuration.max_response_bytes > DEFAULT_MAX_RESPONSE_BYTES
        || prompt().is_err()
    {
        return Err(OpenaiCameraProviderError::ConfigurationUnavailable);
    }
    Ok(())
}

/// Match the provider's bounded identifier grammar without adding a regex dependency.
fn valid_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    let Some(first) = bytes.first() else {
        return false;
    };
    // reject non-ASCII and all punctuation not named by the source grammar
    bytes.len() <= 128
        && first.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

/// Require canonical nonempty base64 exactly like the server provider.
fn valid_base64(value: &str) -> bool {
    // canonical base64 length cannot have a remainder
    if value.is_empty()
        || !value.len().is_multiple_of(4)
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
    {
        return false;
    }
    let padding = value.bytes().rev().take_while(|byte| *byte == b'=').count();
    // padding is terminal and limited to two bytes
    if padding > 2
        || value[..value.len() - padding]
            .bytes()
            .any(|byte| byte == b'=')
    {
        return false;
    }
    BASE64
        .decode(value)
        .ok()
        .filter(|decoded| !decoded.is_empty())
        .is_some_and(|decoded| BASE64.encode(decoded) == value)
}

/// Validate batch cardinality, identities, and transient image bytes before network access.
fn validate_images(images: &[OpenaiCameraPromptImage]) -> Result<(), OpenaiCameraProviderError> {
    // one Responses request must carry a bounded nonempty batch
    if images.is_empty() || images.len() > MAX_IMAGES {
        return Err(OpenaiCameraProviderError::RequestInvalid);
    }
    let mut cameras = HashSet::new();
    let mut base64_characters = 0usize;
    // validate every image and its exact per-camera section identities
    for image in images {
        let mut lanes = HashSet::new();
        if !valid_identifier(&image.camera_id)
            || !cameras.insert(image.camera_id.as_str())
            || image.lane_ids.is_empty()
            || image.lane_ids.len() > MAX_LANES_PER_IMAGE
            || !valid_base64(&image.image_base64)
        {
            return Err(OpenaiCameraProviderError::RequestInvalid);
        }
        base64_characters = base64_characters
            .checked_add(image.image_base64.len())
            .ok_or(OpenaiCameraProviderError::RequestInvalid)?;
        // each supplied section must appear exactly once within its image
        for lane_id in &image.lane_ids {
            if !valid_identifier(lane_id) || !lanes.insert(lane_id.as_str()) {
                return Err(OpenaiCameraProviderError::RequestInvalid);
            }
        }
    }
    // preserve the source's aggregate memory and paid-payload bound
    if base64_characters > MAX_BASE64_CHARACTERS {
        return Err(OpenaiCameraProviderError::RequestInvalid);
    }
    Ok(())
}

#[derive(Serialize)]
struct LaneMarker<'a> {
    marker: usize,
    #[serde(rename = "laneId")]
    lane_id: &'a str,
}

#[derive(Serialize)]
struct ImageMetadata<'a> {
    #[serde(rename = "cameraId")]
    camera_id: &'a str,
    #[serde(rename = "laneIds")]
    lane_ids: &'a [String],
    #[serde(rename = "laneMarkers")]
    lane_markers: Vec<LaneMarker<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum InputContent {
    #[serde(rename = "input_text")]
    Text { text: String },
    #[serde(rename = "input_image")]
    Image {
        image_url: String,
        detail: &'static str,
    },
}

#[derive(Serialize)]
struct UserInput {
    role: &'static str,
    content: Vec<InputContent>,
}

#[derive(Serialize)]
struct ResponseFormat {
    r#type: &'static str,
    name: &'static str,
    strict: bool,
    schema: Value,
}

#[derive(Serialize)]
struct ResponseText {
    format: ResponseFormat,
}

#[derive(Serialize)]
struct RequestBody<'a> {
    model: &'a str,
    store: bool,
    instructions: &'static str,
    input: Vec<UserInput>,
    max_output_tokens: u32,
    text: ResponseText,
}

/// Build the exact flat text/image content sequence and strict dynamic schema.
fn serialize_request(
    configuration: &OpenaiCameraProviderConfiguration,
    images: &[OpenaiCameraPromptImage],
) -> Result<Vec<u8>, OpenaiCameraProviderError> {
    let mut content = Vec::with_capacity(images.len() * 2);
    // keep each camera identity record immediately before its composite image
    for image in images {
        let metadata = ImageMetadata {
            camera_id: &image.camera_id,
            lane_ids: &image.lane_ids,
            lane_markers: image
                .lane_ids
                .iter()
                .enumerate()
                .map(|(index, lane_id)| LaneMarker {
                    marker: index + 1,
                    lane_id,
                })
                .collect(),
        };
        let text = serde_json::to_string(&metadata)
            .map_err(|_| OpenaiCameraProviderError::RequestInvalid)?;
        content.push(InputContent::Text { text });
        content.push(InputContent::Image {
            image_url: format!("data:image/png;base64,{}", image.image_base64),
            detail: configuration.detail.as_str(),
        });
    }
    let body = RequestBody {
        model: &configuration.model,
        store: false,
        instructions: prompt()?,
        input: vec![UserInput {
            role: "user",
            content,
        }],
        max_output_tokens: configuration.max_output_tokens,
        text: ResponseText {
            format: ResponseFormat {
                r#type: "json_schema",
                name: "camera_lane_classifications",
                strict: true,
                schema: response_schema(images),
            },
        },
    };
    serde_json::to_vec(&body).map_err(|_| OpenaiCameraProviderError::RequestInvalid)
}

/// Construct the source's exact finite schema enums from submitted identities.
fn response_schema(images: &[OpenaiCameraPromptImage]) -> Value {
    let camera_ids = images
        .iter()
        .map(|image| image.camera_id.as_str())
        .collect::<Vec<_>>();
    let mut seen_lanes = HashSet::new();
    let lane_ids = images
        .iter()
        .flat_map(|image| image.lane_ids.iter().map(String::as_str))
        .filter(|lane_id| seen_lanes.insert(*lane_id))
        .collect::<Vec<_>>();
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["images"],
        "properties": {
            "images": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["cameraId", "visibilityProblems", "lanes"],
                    "properties": {
                        "cameraId": { "type": "string", "enum": camera_ids },
                        "visibilityProblems": { "type": "boolean" },
                        "lanes": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "additionalProperties": false,
                                "required": [
                                    "cameraId",
                                    "laneId",
                                    "skippedDueToVisibility",
                                    "occupancyState",
                                    "passing"
                                ],
                                "properties": {
                                    "cameraId": { "type": "string", "enum": camera_ids },
                                    "laneId": { "type": "string", "enum": lane_ids },
                                    "skippedDueToVisibility": { "type": "boolean" },
                                    "occupancyState": {
                                        "type": ["string", "null"],
                                        "enum": ["empty", "low", "high", "full", null]
                                    },
                                    "passing": { "type": ["boolean", "null"] }
                                }
                            }
                        }
                    }
                }
            }
        }
    })
}

/// Keep header-stage transport failures inside the source's normalized vocabulary.
fn map_header_error(error: FixtureHttpsError) -> OpenaiCameraProviderError {
    match error {
        FixtureHttpsError::HeaderTimeout => OpenaiCameraProviderError::RequestTimedOut,
        FixtureHttpsError::Configuration => OpenaiCameraProviderError::ConfigurationUnavailable,
        _ => OpenaiCameraProviderError::RequestFailed,
    }
}

/// Keep body-stage deadlines distinct while treating malformed bodies as invalid responses.
fn map_body_error(error: FixtureHttpsError) -> OpenaiCameraProviderError {
    match error {
        FixtureHttpsError::BodyTimeout => OpenaiCameraProviderError::RequestTimedOut,
        FixtureHttpsError::BodyLimit | FixtureHttpsError::Body | FixtureHttpsError::EncodedBody => {
            OpenaiCameraProviderError::ResponseInvalid
        }
        FixtureHttpsError::Configuration => OpenaiCameraProviderError::ConfigurationUnavailable,
        _ => OpenaiCameraProviderError::RequestFailed,
    }
}

/// Parse a completed envelope, strict output JSON, and optional bounded token counters.
fn parse_response(
    bytes: &[u8],
    images: &[OpenaiCameraPromptImage],
) -> Result<OpenaiCameraProviderOutput, OpenaiCameraProviderError> {
    let envelope: Value =
        serde_json::from_slice(bytes).map_err(|_| OpenaiCameraProviderError::ResponseInvalid)?;
    let text = read_output_text(&envelope)?;
    let output: Value =
        serde_json::from_str(&text).map_err(|_| OpenaiCameraProviderError::ResponseInvalid)?;
    Ok(OpenaiCameraProviderOutput {
        classifications: validate_result(&output, images)?,
        usage: project_usage(&envelope),
    })
}

/// Concatenate only completed output-text fragments and reject any refusal.
fn read_output_text(envelope: &Value) -> Result<String, OpenaiCameraProviderError> {
    let object = envelope
        .as_object()
        .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
    // completed status, explicit null error, and output array are all mandatory
    if object.get("status").and_then(Value::as_str) != Some("completed")
        || object.get("error") != Some(&Value::Null)
    {
        return Err(OpenaiCameraProviderError::ResponseInvalid);
    }
    let output = object
        .get("output")
        .and_then(Value::as_array)
        .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
    let mut text = String::new();
    // ignore provider metadata items while validating every message item
    for item in output {
        let Some(item) = item.as_object() else {
            continue;
        };
        if item.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let content = item
            .get("content")
            .and_then(Value::as_array)
            .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
        // refuse malformed content and all model refusals without retaining their text
        for part in content {
            let part = part
                .as_object()
                .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
            match part.get("type").and_then(Value::as_str) {
                Some("refusal") => return Err(OpenaiCameraProviderError::ResponseInvalid),
                Some("output_text") => {
                    let fragment = part
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|fragment| !fragment.is_empty())
                        .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
                    text.push_str(fragment);
                }
                _ => {}
            }
        }
    }
    // at least one nonempty output-text fragment is required
    if text.is_empty() {
        return Err(OpenaiCameraProviderError::ResponseInvalid);
    }
    Ok(text)
}

/// Accept only the five exact model-output properties for one section.
fn validate_lane(
    value: &Value,
    camera_id: &str,
    expected_lanes: &HashSet<&str>,
    seen_lanes: &mut HashSet<String>,
) -> Result<OpenaiCameraSectionResult, OpenaiCameraProviderError> {
    let lane = exact_object(
        value,
        &[
            "cameraId",
            "laneId",
            "skippedDueToVisibility",
            "occupancyState",
            "passing",
        ],
    )?;
    let returned_camera = lane.get("cameraId").and_then(Value::as_str);
    let lane_id = lane.get("laneId").and_then(Value::as_str);
    let skipped = lane.get("skippedDueToVisibility").and_then(Value::as_bool);
    // identity, duplicate, and type mismatches fail the entire grouped response
    if returned_camera != Some(camera_id)
        || lane_id.is_none_or(|lane_id| !expected_lanes.contains(lane_id))
        || lane_id.is_some_and(|lane_id| seen_lanes.contains(lane_id))
        || skipped.is_none()
    {
        return Err(OpenaiCameraProviderError::ResponseInvalid);
    }
    let lane_id = lane_id.expect("validated lane identity");
    let skipped = skipped.expect("validated visibility flag");
    let occupancy_value = lane
        .get("occupancyState")
        .expect("exact object retains occupancy");
    let passing_value = lane.get("passing").expect("exact object retains passing");
    let (occupancy_state, passing) = if skipped {
        // hidden sections cannot carry guessed classification values
        if !occupancy_value.is_null() || !passing_value.is_null() {
            return Err(OpenaiCameraProviderError::ResponseInvalid);
        }
        (None, None)
    } else {
        let occupancy_state = match occupancy_value.as_str() {
            Some("empty") => OpenaiCameraOccupancy::Empty,
            Some("low") => OpenaiCameraOccupancy::Low,
            Some("high") => OpenaiCameraOccupancy::High,
            Some("full") => OpenaiCameraOccupancy::Full,
            _ => return Err(OpenaiCameraProviderError::ResponseInvalid),
        };
        let passing = passing_value
            .as_bool()
            .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
        // an empty section cannot simultaneously provide motion evidence
        if occupancy_state == OpenaiCameraOccupancy::Empty && passing {
            return Err(OpenaiCameraProviderError::ResponseInvalid);
        }
        (Some(occupancy_state), Some(passing))
    };
    seen_lanes.insert(lane_id.to_owned());
    Ok(OpenaiCameraSectionResult {
        camera_id: camera_id.to_owned(),
        lane_id: lane_id.to_owned(),
        occupancy_state,
        passing,
        skipped_due_to_visibility: skipped,
    })
}

/// Enforce exact grouped output cardinality and image-wide visibility semantics.
fn validate_result(
    value: &Value,
    images: &[OpenaiCameraPromptImage],
) -> Result<Vec<OpenaiCameraClassification<OpenaiCameraLaneImageResult>>, OpenaiCameraProviderError>
{
    let root = exact_object(value, &["images"])?;
    let returned = root
        .get("images")
        .and_then(Value::as_array)
        .filter(|returned| returned.len() == images.len())
        .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
    let mut seen_cameras = HashSet::new();
    let mut classifications = Vec::with_capacity(returned.len());
    // validate every returned image against its exact submitted identity set
    for value_image in returned {
        let image = exact_object(value_image, &["cameraId", "visibilityProblems", "lanes"])?;
        let camera_id = image.get("cameraId").and_then(Value::as_str);
        let visibility_problems = image.get("visibilityProblems").and_then(Value::as_bool);
        let lanes = image.get("lanes").and_then(Value::as_array);
        if camera_id.is_none()
            || visibility_problems.is_none()
            || lanes.is_none()
            || camera_id.is_some_and(|camera_id| seen_cameras.contains(camera_id))
        {
            return Err(OpenaiCameraProviderError::ResponseInvalid);
        }
        let camera_id = camera_id.expect("validated camera identity");
        let submitted = images
            .iter()
            .find(|submitted| submitted.camera_id == camera_id)
            .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
        let lanes = lanes.expect("validated lanes array");
        // exact per-image cardinality prevents partial classification publication
        if lanes.len() != submitted.lane_ids.len() {
            return Err(OpenaiCameraProviderError::ResponseInvalid);
        }
        let expected_lanes = submitted
            .lane_ids
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let mut seen_lanes = HashSet::new();
        let lanes = lanes
            .iter()
            .map(|lane| validate_lane(lane, camera_id, &expected_lanes, &mut seen_lanes))
            .collect::<Result<Vec<_>, _>>()?;
        // image-wide visibility must stop all section classifications
        if visibility_problems.expect("validated visibility flag")
            && lanes.iter().any(|lane| {
                !lane.skipped_due_to_visibility
                    || lane.occupancy_state.is_some()
                    || lane.passing.is_some()
            })
        {
            return Err(OpenaiCameraProviderError::ResponseInvalid);
        }
        seen_cameras.insert(camera_id.to_owned());
        let result = OpenaiCameraLaneImageResult {
            camera_id: camera_id.to_owned(),
            lanes,
            visibility_problems: visibility_problems.expect("validated visibility flag"),
        };
        classifications.push(OpenaiCameraClassification {
            camera_id: camera_id.to_owned(),
            result,
        });
    }
    // every submitted camera must appear exactly once
    if seen_cameras.len() != images.len() {
        return Err(OpenaiCameraProviderError::ResponseInvalid);
    }
    Ok(classifications)
}

/// Require exactly the named keys before projecting any model output record.
fn exact_object<'a>(
    value: &'a Value,
    keys: &[&str],
) -> Result<&'a Map<String, Value>, OpenaiCameraProviderError> {
    let object = value
        .as_object()
        .ok_or(OpenaiCameraProviderError::ResponseInvalid)?;
    // cardinality plus membership rejects both missing and additional properties
    if object.len() != keys.len() || keys.iter().any(|key| !object.contains_key(*key)) {
        return Err(OpenaiCameraProviderError::ResponseInvalid);
    }
    Ok(object)
}

/// project safe token counts without failing on metadata
fn project_usage(envelope: &Value) -> OpenaiCameraTokenUsage {
    let usage = envelope.get("usage");
    let input_details = usage.and_then(|value| value.get("input_tokens_details"));
    let output_details = usage.and_then(|value| value.get("output_tokens_details"));
    OpenaiCameraTokenUsage {
        cached_input_tokens: input_details
            .and_then(|value| value.get("cached_tokens"))
            .and_then(safe_usage_counter),
        input_tokens: usage
            .and_then(|value| value.get("input_tokens"))
            .and_then(safe_usage_counter),
        output_tokens: usage
            .and_then(|value| value.get("output_tokens"))
            .and_then(safe_usage_counter),
        reasoning_output_tokens: output_details
            .and_then(|value| value.get("reasoning_tokens"))
            .and_then(safe_usage_counter),
        total_tokens: usage
            .and_then(|value| value.get("total_tokens"))
            .and_then(safe_usage_counter),
    }
}

#[derive(Clone, Copy)]
enum Expected {
    Success,
    Error(OpenaiCameraProviderError),
}

/// Construct one canonical PNG fixture image and its single annotated section.
fn fixture_image(camera_id: &str) -> OpenaiCameraPromptImage {
    OpenaiCameraPromptImage {
        camera_id: camera_id.to_owned(),
        image_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".to_owned(),
        lane_ids: vec![format!("lane-{camera_id}")],
    }
}

/// exercise exact provider behavior without external traffic
pub(super) async fn verify_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), OpenaiCameraProviderError> {
    let exponent_counter = serde_json::from_str::<Value>("1e3")
        .map_err(|_| OpenaiCameraProviderError::Verification)?;
    let maximum_counter = serde_json::from_str::<Value>("9007199254740991.0")
        .map_err(|_| OpenaiCameraProviderError::Verification)?;
    // match javascript safe integer handling across json numeric forms
    if safe_usage_counter(&json!(1000.0)) != Some(1_000)
        || safe_usage_counter(&exponent_counter) != Some(1_000)
        || safe_usage_counter(&maximum_counter) != Some(MAX_SAFE_USAGE_COUNTER)
        || safe_usage_counter(&json!(-1)) != None
        || safe_usage_counter(&json!(1.5)) != None
        || safe_usage_counter(&json!(9_007_199_254_740_992.0)) != None
    {
        return Err(OpenaiCameraProviderError::Verification);
    }
    // retain every accepted detail value and the exact fixed provider endpoint
    if self::endpoint() != ENDPOINT
        || [
            OpenaiCameraImageDetail::Auto.as_str(),
            OpenaiCameraImageDetail::Low.as_str(),
            OpenaiCameraImageDetail::High.as_str(),
            OpenaiCameraImageDetail::Original.as_str(),
        ] != ["auto", "low", "high", "original"]
    {
        return Err(OpenaiCameraProviderError::Verification);
    }
    let configuration = OpenaiCameraProviderConfiguration::with_defaults(
        "disposable-openai-camera-key".to_owned(),
        "synthetic-camera-model".to_owned(),
    );
    let mut short_configuration = configuration.clone();
    short_configuration.timeout_ms = 300;
    let provider = OpenaiCameraProvider::local(endpoint, roots.clone(), configuration)?;
    let short_provider = OpenaiCameraProvider::local(endpoint, roots, short_configuration)?;
    let cases = [
        ("success-a", Expected::Success),
        (
            "http-status",
            Expected::Error(OpenaiCameraProviderError::RequestFailed),
        ),
        (
            "invalid-json",
            Expected::Error(OpenaiCameraProviderError::ResponseInvalid),
        ),
        (
            "refusal",
            Expected::Error(OpenaiCameraProviderError::ResponseInvalid),
        ),
        (
            "extra-property",
            Expected::Error(OpenaiCameraProviderError::ResponseInvalid),
        ),
        (
            "header-timeout",
            Expected::Error(OpenaiCameraProviderError::RequestTimedOut),
        ),
        (
            "body-timeout",
            Expected::Error(OpenaiCameraProviderError::RequestTimedOut),
        ),
        (
            "oversized-body",
            Expected::Error(OpenaiCameraProviderError::ResponseInvalid),
        ),
    ];
    // execute each terminal once so the fixture can prove there is no inline retry
    for (camera_id, expected) in cases {
        let mut images = vec![fixture_image(camera_id)];
        // the accepted case also proves flat multi-image schema and identity handling
        if camera_id == "success-a" {
            images.push(fixture_image("success-b"));
        }
        let selected = if matches!(camera_id, "header-timeout" | "body-timeout") {
            &short_provider
        } else {
            &provider
        };
        let result = selected.classify(&images).await;
        match expected {
            Expected::Success => verify_success(result?)?,
            Expected::Error(error) if result.err() == Some(error) => {}
            Expected::Error(_) => return Err(OpenaiCameraProviderError::Verification),
        }
    }
    // malformed work must fail before creating a ninth physical request
    if provider.classify(&[]).await != Err(OpenaiCameraProviderError::RequestInvalid) {
        return Err(OpenaiCameraProviderError::Verification);
    }
    // construction also rejects unsafe credentials without connecting
    let invalid = OpenaiCameraProviderConfiguration::with_defaults(
        "unsafe\nkey".to_owned(),
        "synthetic-camera-model".to_owned(),
    );
    if OpenaiCameraProvider::local(endpoint, RootCertStore::empty(), invalid).err()
        != Some(OpenaiCameraProviderError::ConfigurationUnavailable)
    {
        return Err(OpenaiCameraProviderError::Verification);
    }
    Ok(())
}

/// Confirm typed lane projection and every retained usage counter from the accepted case.
fn verify_success(output: OpenaiCameraProviderOutput) -> Result<(), OpenaiCameraProviderError> {
    // the fixture returns response order opposite submission order on purpose
    if output.classifications.len() != 2
        || output.classifications[0].camera_id != "success-b"
        || output.classifications[1].camera_id != "success-a"
        || output.classifications[0].result.lanes[0].occupancy_state
            != Some(OpenaiCameraOccupancy::Empty)
        || output.classifications[1].result.lanes[0].occupancy_state
            != Some(OpenaiCameraOccupancy::High)
        || output.classifications[1].result.lanes[0].passing != Some(false)
        || output.usage
            != (OpenaiCameraTokenUsage {
                cached_input_tokens: Some(11),
                input_tokens: Some(101),
                output_tokens: Some(17),
                reasoning_output_tokens: Some(3),
                total_tokens: Some(118),
            })
    {
        return Err(OpenaiCameraProviderError::Verification);
    }
    Ok(())
}

/// Keep the reviewed endpoint literal reachable for integration parity checks.
pub(super) const fn endpoint() -> &'static str {
    ENDPOINT
}
