//! Strict typed renderer envelopes over the existing bounded frame decoder.

use ferry_application::{
    contract::generated_backend_operations::BACKEND_OPERATIONS_MANIFEST_VERSION,
    ssr::{
        protocol::generated_renderer_contract::{
            PUBLIC_SSR_RENDER_DOCUMENT_MODE, PUBLIC_SSR_RENDERER_ARTIFACT_VERSION,
            SSR_RENDERER_PROTOCOL_VERSION,
        },
        protocol::{
            FrameDecoder, ProtocolError, SSR_RENDERER_MAX_FRAME_BYTES, validate_correlation_id,
        },
        supervisor::RenderReply,
    },
};
use serde::{Deserialize, Serialize};

const MAX_BUILD_IDENTITY_BYTES: usize = 128;

/// Classify protocol failures without retaining renderer-controlled bytes or parser details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RendererWireError {
    Frame(ProtocolError),
    InvalidBuildIdentity,
    Malformed,
    IdentityMismatch,
    CorrelationMismatch,
}

/// Retain the existing poison-on-framing-failure behavior behind a runtime-owned type.
#[derive(Default)]
pub(super) struct RendererFrameDecoder(FrameDecoder);

impl RendererFrameDecoder {
    /// Start one bounded stdout frame stream.
    pub(super) const fn new() -> Self {
        Self(FrameDecoder::new())
    }

    /// Decode every complete frame while retaining at most one bounded partial frame.
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, RendererWireError> {
        self.0.push(bytes).map_err(RendererWireError::Frame)
    }

    /// Require child EOF to occur exactly between frames.
    pub(super) fn finish(&mut self) -> Result<(), RendererWireError> {
        self.0.finish().map_err(RendererWireError::Frame)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadyEnvelope {
    artifact_version: u16,
    build_identity: String,
    kind: ReadyKind,
    operation_manifest_version: String,
    protocol_version: u16,
}

#[derive(Deserialize)]
enum ReadyKind {
    #[serde(rename = "ready")]
    Ready,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", tag = "kind")]
enum ReplyEnvelope {
    #[serde(rename = "result")]
    Result {
        #[serde(rename = "correlationId")]
        correlation_id: String,
        #[serde(rename = "protocolVersion")]
        protocol_version: u16,
        result: RenderResult,
    },
    #[serde(rename = "error")]
    Error {
        code: FailureCode,
        #[serde(rename = "correlationId")]
        correlation_id: String,
        message: FailureMessage,
        #[serde(rename = "protocolVersion")]
        protocol_version: u16,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RenderResult {
    html: String,
    mode: RenderMode,
}

#[derive(Deserialize, Serialize)]
enum RenderMode {
    #[serde(rename = "snapshot")]
    Snapshot,
}

impl RenderMode {
    /// Expose only the generated wire spelling represented by this closed enum.
    const fn as_str(&self) -> &'static str {
        match self {
            Self::Snapshot => "snapshot",
        }
    }
}

#[derive(Deserialize)]
enum FailureCode {
    #[serde(rename = "RENDER_FAILED")]
    RenderFailed,
}

#[derive(Deserialize)]
enum FailureMessage {
    #[serde(rename = "SSR render failed")]
    RenderFailed,
}

/// Validate one startup envelope against the exact selected release identities.
pub(super) fn parse_ready(
    frame: &[u8],
    expected_build_identity: &str,
) -> Result<(), RendererWireError> {
    // reject an invalid expected value before comparing any child-controlled bytes
    if !valid_build_identity(expected_build_identity) {
        return Err(RendererWireError::InvalidBuildIdentity);
    }
    let ready: ReadyEnvelope = decode(frame)?;
    // a child-supplied identity must independently satisfy the startup token grammar
    if !valid_build_identity(&ready.build_identity) {
        return Err(RendererWireError::Malformed);
    }
    // every current generated identity is required; no compatibility fallback is admitted
    if ready.artifact_version != PUBLIC_SSR_RENDERER_ARTIFACT_VERSION
        || ready.protocol_version != SSR_RENDERER_PROTOCOL_VERSION
        || ready.operation_manifest_version != BACKEND_OPERATIONS_MANIFEST_VERSION
        || ready.build_identity != expected_build_identity
    {
        return Err(RendererWireError::IdentityMismatch);
    }
    let ReadyKind::Ready = ready.kind;
    Ok(())
}

/// Validate one correlated result or the sole sanitized renderer failure envelope.
pub(super) fn parse_reply(
    frame: &[u8],
    expected_correlation: &str,
) -> Result<RenderReply, RendererWireError> {
    validate_correlation_id(expected_correlation).map_err(RendererWireError::Frame)?;
    let reply: ReplyEnvelope = decode(frame)?;
    match reply {
        ReplyEnvelope::Result {
            correlation_id,
            protocol_version,
            result,
        } => {
            validate_reply_identity(&correlation_id, protocol_version, expected_correlation)?;
            // keep the handwritten enum pinned to the generated contract value
            if result.mode.as_str() != PUBLIC_SSR_RENDER_DOCUMENT_MODE {
                return Err(RendererWireError::Malformed);
            }
            // serialize only the validated two-field result rather than retaining its envelope
            let result = serde_json::to_vec(&result).map_err(|_| RendererWireError::Malformed)?;
            Ok(RenderReply::ResultJson(result))
        }
        ReplyEnvelope::Error {
            code,
            correlation_id,
            message,
            protocol_version,
        } => {
            validate_reply_identity(&correlation_id, protocol_version, expected_correlation)?;
            let (FailureCode::RenderFailed, FailureMessage::RenderFailed) = (code, message);
            Ok(RenderReply::RenderFailed)
        }
    }
}

/// Reject malformed lengths before an untrusted JSON parser can allocate from the payload.
fn decode<'a, T: Deserialize<'a>>(frame: &'a [u8]) -> Result<T, RendererWireError> {
    if frame.is_empty() || frame.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(RendererWireError::Frame(if frame.is_empty() {
            ProtocolError::EmptyFrame
        } else {
            ProtocolError::FrameTooLarge
        }));
    }
    serde_json::from_slice(frame).map_err(|_| RendererWireError::Malformed)
}

/// Compare only after validating both the generated version and correlation token grammar.
fn validate_reply_identity(
    correlation: &str,
    version: u16,
    expected_correlation: &str,
) -> Result<(), RendererWireError> {
    if version != SSR_RENDERER_PROTOCOL_VERSION || validate_correlation_id(correlation).is_err() {
        return Err(RendererWireError::Malformed);
    }
    if correlation != expected_correlation {
        return Err(RendererWireError::CorrelationMismatch);
    }
    Ok(())
}

/// Match the renderer process's bounded ASCII build token exactly.
fn valid_build_identity(value: &str) -> bool {
    let bytes = value.as_bytes();
    let Some(first) = bytes.first() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.len() <= MAX_BUILD_IDENTITY_BYTES
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "release-2026.11.29";
    const CORRELATION: &str = "request:1";

    /// Construct one exact current ready envelope for focused parser tests.
    fn ready() -> Vec<u8> {
        format!(
            "{{\"artifactVersion\":{PUBLIC_SSR_RENDERER_ARTIFACT_VERSION},\"buildIdentity\":\"{BUILD}\",\"kind\":\"ready\",\"operationManifestVersion\":\"{BACKEND_OPERATIONS_MANIFEST_VERSION}\",\"protocolVersion\":{SSR_RENDERER_PROTOCOL_VERSION}}}"
        )
        .into_bytes()
    }

    /// Require every startup identity and reject unreviewed or duplicate fields.
    #[test]
    fn ready_requires_exact_unique_identity_fields() {
        assert_eq!(parse_ready(&ready(), BUILD), Ok(()));
        assert_eq!(
            parse_ready(&ready(), "other-release"),
            Err(RendererWireError::IdentityMismatch)
        );
        assert_eq!(
            parse_ready(
                br#"{"artifactVersion":1,"artifactVersion":1,"buildIdentity":"release","kind":"ready","operationManifestVersion":"p2-0000000000000000000000000000000000000000000000000000000000000000","protocolVersion":1}"#,
                "release"
            ),
            Err(RendererWireError::Malformed)
        );
        assert_eq!(
            parse_ready(&[b'{', 0xff, b'}'], BUILD),
            Err(RendererWireError::Malformed)
        );
    }

    /// Return only the validated result object and the one fixed failure class.
    #[test]
    fn reply_is_strict_correlated_and_payload_bounded() {
        let result = format!(
            "{{\"correlationId\":\"{CORRELATION}\",\"kind\":\"result\",\"protocolVersion\":{SSR_RENDERER_PROTOCOL_VERSION},\"result\":{{\"html\":\"<main>ok</main>\",\"mode\":\"{PUBLIC_SSR_RENDER_DOCUMENT_MODE}\"}}}}"
        );
        assert_eq!(
            parse_reply(result.as_bytes(), CORRELATION),
            Ok(RenderReply::ResultJson(
                br#"{"html":"<main>ok</main>","mode":"snapshot"}"#.to_vec()
            ))
        );
        let failure = format!(
            "{{\"code\":\"RENDER_FAILED\",\"correlationId\":\"{CORRELATION}\",\"kind\":\"error\",\"message\":\"SSR render failed\",\"protocolVersion\":{SSR_RENDERER_PROTOCOL_VERSION}}}"
        );
        assert_eq!(
            parse_reply(failure.as_bytes(), CORRELATION),
            Ok(RenderReply::RenderFailed)
        );
        assert_eq!(
            parse_reply(result.as_bytes(), "request:2"),
            Err(RendererWireError::CorrelationMismatch)
        );
        assert_eq!(
            parse_reply(b"", CORRELATION),
            Err(RendererWireError::Frame(ProtocolError::EmptyFrame))
        );
    }

    /// Poison a partial or oversized frame stream at the existing decoder boundary.
    #[test]
    fn frame_decoder_rejects_partial_and_oversized_frames() {
        let mut decoder = RendererFrameDecoder::new();
        assert_eq!(decoder.push(&[0, 0]), Ok(Vec::new()));
        assert_eq!(
            decoder.finish(),
            Err(RendererWireError::Frame(ProtocolError::TruncatedFrame))
        );
        let mut decoder = RendererFrameDecoder::new();
        let oversized = ((SSR_RENDERER_MAX_FRAME_BYTES + 1) as u32).to_be_bytes();
        assert_eq!(
            decoder.push(&oversized),
            Err(RendererWireError::Frame(ProtocolError::FrameTooLarge))
        );
    }
}
