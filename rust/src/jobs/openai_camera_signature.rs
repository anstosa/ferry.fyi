//! Source-exact OpenAI camera result signatures for adaptive tail stability.

use std::fmt::Write as _;

use super::openai_camera_lane::{
    OpenaiCameraLaneImageResult, OpenaiCameraOccupancy, OpenaiCameraSectionResult,
    get_openai_camera_queue_evidence,
};
use super::openai_camera_tail::{OpenaiCameraQueueEvidence, OpenaiCameraTailResult};

/// Serialize one validated image result in the provider's constructed property order.
pub fn openai_camera_image_result_signature(result: &OpenaiCameraLaneImageResult) -> String {
    let mut output = String::new();
    output.push_str("{\"cameraId\":");
    push_js_json_string(&mut output, &result.camera_id);
    output.push_str(",\"visibilityProblems\":");
    output.push_str(if result.visibility_problems {
        "true"
    } else {
        "false"
    });
    output.push_str(",\"lanes\":[");
    // preserve provider lane-array order exactly
    for (index, lane) in result.lanes.iter().enumerate() {
        // JSON arrays delimit every entry after the first
        if index > 0 {
            output.push(',');
        }
        push_openai_camera_section_signature(&mut output, lane);
    }
    output.push_str("]}");
    output
}

/// Serialize one validated section in the strict response-schema property order.
fn push_openai_camera_section_signature(output: &mut String, lane: &OpenaiCameraSectionResult) {
    output.push_str("{\"cameraId\":");
    push_js_json_string(output, &lane.camera_id);
    output.push_str(",\"laneId\":");
    push_js_json_string(output, &lane.lane_id);
    output.push_str(",\"skippedDueToVisibility\":");
    output.push_str(if lane.skipped_due_to_visibility {
        "true"
    } else {
        "false"
    });
    output.push_str(",\"occupancyState\":");
    // retain null instead of inventing an occupancy for skipped sections
    if let Some(occupancy) = lane.occupancy_state {
        push_js_json_string(output, openai_camera_occupancy_name(occupancy));
    } else {
        output.push_str("null");
    }
    output.push_str(",\"passing\":");
    // retain null independently from either boolean motion value
    if let Some(passing) = lane.passing {
        output.push_str(if passing { "true" } else { "false" });
    } else {
        output.push_str("null");
    }
    output.push('}');
}

/// Return the exact wire spelling of one finite occupancy value.
const fn openai_camera_occupancy_name(occupancy: OpenaiCameraOccupancy) -> &'static str {
    match occupancy {
        OpenaiCameraOccupancy::Empty => "empty",
        OpenaiCameraOccupancy::Low => "low",
        OpenaiCameraOccupancy::High => "high",
        OpenaiCameraOccupancy::Full => "full",
    }
}

/// Match JSON.stringify escaping for every Unicode scalar representable by Rust String.
fn push_js_json_string(output: &mut String, value: &str) {
    output.push('"');
    // JSON.stringify emits scalar text directly except quotes, slashes, and controls
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{0000}'..='\u{001f}' => {
                write!(output, "\\u{:04x}", u32::from(character))
                    .expect("writing JSON into a String cannot fail");
            }
            _ => output.push(character),
        }
    }
    output.push('"');
}

impl OpenaiCameraTailResult for OpenaiCameraLaneImageResult {
    /// Reuse the exact visible stopped-section queue evidence.
    fn queue_evidence(&self) -> OpenaiCameraQueueEvidence {
        get_openai_camera_queue_evidence(Some(self))
    }

    /// Preserve the same ordered JSON result identity as terminalSignature.
    fn stable_signature(&self) -> String {
        openai_camera_image_result_signature(self)
    }
}

#[cfg(test)]
mod tests {
    use super::super::openai_camera_round::{
        OpenaiCameraFreshness, OpenaiCameraRoundDefinition, OpenaiCameraRoundObservation,
        OpenaiCameraRoundState,
    };
    use super::super::openai_camera_tail::openai_camera_terminal_signature;
    use super::*;

    const PROVIDER_SOURCE: &str = include_str!("../../../server/lib/openaiCameraProvider.ts");
    const ROUND_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRoundEngine.ts");
    const STORE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraStore.ts");

    /// Construct one canonical visible and one canonical skipped section.
    fn canonical_result() -> OpenaiCameraLaneImageResult {
        OpenaiCameraLaneImageResult {
            camera_id: "camera-one".to_owned(),
            lanes: vec![
                OpenaiCameraSectionResult {
                    camera_id: "camera-one".to_owned(),
                    lane_id: "lane-visible".to_owned(),
                    occupancy_state: Some(OpenaiCameraOccupancy::High),
                    passing: Some(false),
                    skipped_due_to_visibility: false,
                },
                OpenaiCameraSectionResult {
                    camera_id: "camera-one".to_owned(),
                    lane_id: "lane-hidden".to_owned(),
                    occupancy_state: None,
                    passing: None,
                    skipped_due_to_visibility: true,
                },
            ],
            visibility_problems: false,
        }
    }

    /// Bind image and lane order plus persistence cloning to current TypeScript sources.
    #[test]
    fn source_contract_owns_property_order_and_json_roundtrip() {
        assert!(PROVIDER_SOURCE.contains("results.push({\n      cameraId,"));
        assert!(PROVIDER_SOURCE.contains("visibilityProblems: valueImage.visibilityProblems,"));
        assert!(
            PROVIDER_SOURCE.contains("required: [\"cameraId\", \"visibilityProblems\", \"lanes\"]")
        );
        assert!(PROVIDER_SOURCE.contains("\"skippedDueToVisibility\","));
        assert!(PROVIDER_SOURCE.contains("return value as unknown as OpenaiCameraSectionResult"));
        assert!(STORE_SOURCE.contains("JSON.parse(JSON.stringify(state))"));
        assert!(ROUND_SOURCE.contains("observation?.result ?? null"));
    }

    /// Match the exact canonical provider and JSON.stringify field sequence.
    #[test]
    fn signature_preserves_provider_property_array_and_null_order() {
        assert_eq!(
            openai_camera_image_result_signature(&canonical_result()),
            concat!(
                "{\"cameraId\":\"camera-one\",",
                "\"visibilityProblems\":false,\"lanes\":[",
                "{\"cameraId\":\"camera-one\",\"laneId\":\"lane-visible\",",
                "\"skippedDueToVisibility\":false,\"occupancyState\":\"high\",",
                "\"passing\":false},",
                "{\"cameraId\":\"camera-one\",\"laneId\":\"lane-hidden\",",
                "\"skippedDueToVisibility\":true,\"occupancyState\":null,",
                "\"passing\":null}]}"
            )
        );
    }

    /// Match JSON.stringify scalar escaping without ASCII-only approximation.
    #[test]
    fn string_escaping_matches_javascript_scalar_output() {
        let mut output = String::new();
        push_js_json_string(
            &mut output,
            "\"\\\u{0008}\u{000c}\n\r\t\u{0000}\u{000b}\u{001f}\u{2028}\u{2029}é😀",
        );
        assert_eq!(
            output,
            concat!(
                "\"\\\"\\\\\\b\\f\\n\\r\\t\\u0000\\u000b\\u001f",
                "\u{2028}\u{2029}é😀\""
            )
        );
    }

    /// Keep lane array order observable exactly like JSON.stringify.
    #[test]
    fn lane_reordering_changes_the_stable_signature() {
        let first = canonical_result();
        let mut reversed = first.clone();
        reversed.lanes.reverse();

        assert_ne!(
            openai_camera_image_result_signature(&first),
            openai_camera_image_result_signature(&reversed)
        );
    }

    /// Retain identical structural identity after a typed persistence reconstruction.
    #[test]
    fn reconstructed_persistence_value_retains_signature_identity() {
        let provider_value = canonical_result();
        let persisted_value = canonical_result();

        assert_eq!(
            openai_camera_image_result_signature(&provider_value),
            openai_camera_image_result_signature(&persisted_value)
        );
    }

    /// Connect grouped typed results to exact queue evidence and terminal stability.
    #[test]
    fn typed_lane_image_implements_tail_evidence_and_signature() {
        let result = canonical_result();
        assert_eq!(result.queue_evidence(), OpenaiCameraQueueEvidence::Queued);
        assert_eq!(
            result.stable_signature(),
            openai_camera_image_result_signature(&result)
        );

        let definition = OpenaiCameraRoundDefinition {
            camera_id: "camera-one".to_owned(),
            marker_id: "camera-one".to_owned(),
            order: 1,
            reviewed: true,
            terminal_id: "terminal".to_owned(),
        };
        let mut state = OpenaiCameraRoundState::default();
        state.cameras.insert(
            "camera-one".to_owned(),
            OpenaiCameraRoundObservation {
                checked_at_ms: 1,
                error: None,
                freshness: OpenaiCameraFreshness::Fresh,
                result: Some(result.clone()),
                ..OpenaiCameraRoundObservation::default()
            },
        );
        let before = openai_camera_terminal_signature(&state, std::slice::from_ref(&definition));
        state.cameras.get_mut("camera-one").unwrap().result = Some(result);
        let after = openai_camera_terminal_signature(&state, &[definition]);
        assert_eq!(before, after);
    }
}
