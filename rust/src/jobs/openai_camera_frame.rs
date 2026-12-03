//! OpenAI camera frame freshness, reuse, and observation projection.

use super::openai_camera_refresh::OPENAI_CAMERA_SLOT_MS;
use super::openai_camera_round::{
    OPENAI_CAMERA_VALIDATION_MS, OpenaiCameraFreshness, OpenaiCameraObservationError,
    OpenaiCameraPreparedSubmission, OpenaiCameraRoundState,
};

pub const OPENAI_CAMERA_FUTURE_TIMESTAMP_TOLERANCE_MS: i64 = 60_000;

/// Carry only prepared metadata and an opaque provider-bound image value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraPreparedFrame<I> {
    pub fingerprint: String,
    pub frame_token: String,
    pub frame_updated_at_ms: Option<i64>,
    pub image: I,
}

/// Report whether preprocessing produced paid work or a persisted no-submit state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenaiCameraFrameDecision<I> {
    Pending(OpenaiCameraPreparedSubmission<I>),
    Reused,
    Stale,
    PreparationFailed { expired: bool },
}

/// Project one prepared frame into durable observation state before provider submission.
pub fn project_openai_camera_frame<R, I, E>(
    state: &mut OpenaiCameraRoundState<R>,
    camera_id: &str,
    prepared: Result<OpenaiCameraPreparedFrame<I>, E>,
    checked_at_ms: i64,
    inference_key: &str,
    aborted: bool,
) -> OpenaiCameraFrameDecision<I> {
    let observation = state.cameras.entry(camera_id.to_owned()).or_default();
    // preparation failure preserves every previous inference and frame field
    let frame = match prepared {
        Ok(frame) => frame,
        Err(_) => {
            observation.checked_at_ms = checked_at_ms;
            observation.reused = false;
            // abort state distinguishes expiry from ordinary preparation failure
            observation.error = Some(if aborted {
                OpenaiCameraObservationError::RoundExpired
            } else {
                OpenaiCameraObservationError::ImagePreparationFailed
            });
            return OpenaiCameraFrameDecision::PreparationFailed { expired: aborted };
        }
    };
    let previous_checked_at_ms = observation.checked_at_ms;
    let previous_frame_token = observation.frame_token.clone();
    // only an unchanged source token carries the prior frozen-age clock forward
    let frame_unchanged_since_ms = if frame.frame_token == previous_frame_token {
        observation.frame_unchanged_since_ms
    } else {
        checked_at_ms
    };
    let source_age_stale = frame.frame_updated_at_ms.is_some_and(|updated_at_ms| {
        elapsed_milliseconds(checked_at_ms, updated_at_ms) >= i128::from(OPENAI_CAMERA_SLOT_MS)
    });
    let unchanged_stale = elapsed_milliseconds(checked_at_ms, frame_unchanged_since_ms)
        >= i128::from(OPENAI_CAMERA_SLOT_MS);
    let stale = source_age_stale || unchanged_stale;
    let reusable = observation.result.is_some()
        && observation.fingerprint.as_deref() == Some(frame.fingerprint.as_str())
        && observation.inference_key.as_deref() == Some(inference_key);

    observation.checked_at_ms = checked_at_ms;
    observation.frame_updated_at_ms = frame.frame_updated_at_ms;
    observation.frame_token = frame.frame_token;
    observation.frame_unchanged_since_ms = frame_unchanged_since_ms;
    observation.freshness = OpenaiCameraFreshness::Unknown;
    observation.reused = false;
    // stale frames retain a stronger error than pending fresh/unknown frames
    observation.error = Some(if stale {
        OpenaiCameraObservationError::CameraSourceStale
    } else {
        OpenaiCameraObservationError::ClassificationPending
    });
    // frozen or explicitly old frames never reach the paid provider boundary
    if stale {
        observation.freshness = OpenaiCameraFreshness::Stale;
        return OpenaiCameraFrameDecision::Stale;
    }
    // accept a source timestamp no more than sixty seconds in the future
    if frame.frame_updated_at_ms.is_some_and(|updated_at_ms| {
        i128::from(updated_at_ms)
            <= i128::from(checked_at_ms) + i128::from(OPENAI_CAMERA_FUTURE_TIMESTAMP_TOLERANCE_MS)
    }) {
        observation.freshness = OpenaiCameraFreshness::Fresh;
    }
    let recent_headerless_advance = frame.frame_updated_at_ms.is_none()
        && !previous_frame_token.is_empty()
        && observation.frame_token != previous_frame_token
        && elapsed_milliseconds(checked_at_ms, previous_checked_at_ms)
            <= i128::from(OPENAI_CAMERA_VALIDATION_MS);
    // a recent token change proves freshness even without a source timestamp
    if recent_headerless_advance {
        observation.freshness = OpenaiCameraFreshness::Fresh;
    }
    // identical countable pixels under the same inference key reuse prior evidence
    if reusable {
        observation.error = None;
        observation.reused = true;
        return OpenaiCameraFrameDecision::Reused;
    }
    OpenaiCameraFrameDecision::Pending(OpenaiCameraPreparedSubmission {
        camera_id: camera_id.to_owned(),
        fingerprint: frame.fingerprint,
        image: frame.image,
    })
}

/// Compare Date-millisecond values without overflowing the wider Rust carrier.
fn elapsed_milliseconds(current_ms: i64, previous_ms: i64) -> i128 {
    i128::from(current_ms) - i128::from(previous_ms)
}

#[cfg(test)]
mod tests {
    use super::super::openai_camera_round::OpenaiCameraRoundObservation;
    use super::*;

    const ROUND_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRoundEngine.ts");
    const PIPELINE_TEST_SOURCE: &str =
        include_str!("../../../tests/server/openai-camera-pipeline.test.ts");
    const BASE: i64 = 1_798_192_800_000;

    /// Construct one opaque prepared frame fixture.
    fn frame(
        token: &str,
        updated_at_ms: Option<i64>,
        fingerprint: &str,
    ) -> OpenaiCameraPreparedFrame<&'static str> {
        OpenaiCameraPreparedFrame {
            fingerprint: fingerprint.to_owned(),
            frame_token: token.to_owned(),
            frame_updated_at_ms: updated_at_ms,
            image: "opaque-image",
        }
    }

    /// Construct one prior classified observation without image bytes.
    fn classified() -> OpenaiCameraRoundObservation<&'static str> {
        OpenaiCameraRoundObservation {
            checked_at_ms: BASE,
            error: None,
            fingerprint: Some("same-fingerprint".to_owned()),
            frame_unchanged_since_ms: BASE,
            frame_updated_at_ms: Some(BASE),
            frame_token: "old-token".to_owned(),
            freshness: OpenaiCameraFreshness::Fresh,
            inference_key: Some("model-a:prompt-a".to_owned()),
            inferred_at_ms: Some(BASE),
            last_submitted_slot_ms: Some(BASE),
            lanes: vec![],
            result: Some("prior-result"),
            reused: false,
        }
    }

    /// Bind every projected branch to the audited TypeScript source and tests.
    #[test]
    fn source_contract_matches_freshness_reuse_and_failure_branches() {
        assert!(ROUND_SOURCE.contains("checkedAt - frame.frameUpdatedAt >= OPENAI_CAMERA_SLOT_MS"));
        assert!(ROUND_SOURCE.contains("checkedAt - frameUnchangedSince >= OPENAI_CAMERA_SLOT_MS"));
        assert!(ROUND_SOURCE.contains("frame.frameUpdatedAt <= checkedAt + 60_000"));
        assert!(
            ROUND_SOURCE.contains("checkedAt - previous.checkedAt <= OPENAI_CAMERA_VALIDATION_MS")
        );
        assert!(ROUND_SOURCE.contains("previous.fingerprint === frame.image.fingerprint"));
        assert!(ROUND_SOURCE.contains("previous.inferenceKey === this.options.inferenceKey"));
        assert!(
            PIPELINE_TEST_SOURCE
                .contains("reuses unchanged lane fingerprints during a required full scan")
        );
        assert!(
            PIPELINE_TEST_SOURCE.contains("skips paid calls for stale and frozen camera feeds")
        );
    }

    /// Treat the five-minute stale boundary as inclusive for age and frozen tokens.
    #[test]
    fn exact_stale_boundaries_never_return_paid_work() {
        let mut source_age = OpenaiCameraRoundState::<()>::default();
        assert_eq!(
            project_openai_camera_frame(
                &mut source_age,
                "a",
                Ok::<_, ()>(frame(
                    "new",
                    Some(BASE - OPENAI_CAMERA_SLOT_MS),
                    "fresh-pixels"
                )),
                BASE,
                "model-a:prompt-a",
                false,
            ),
            OpenaiCameraFrameDecision::Stale
        );
        assert_eq!(
            source_age.cameras["a"].freshness,
            OpenaiCameraFreshness::Stale
        );
        assert_eq!(
            source_age.cameras["a"].error,
            Some(OpenaiCameraObservationError::CameraSourceStale)
        );

        let mut just_current = OpenaiCameraRoundState::<()>::default();
        assert!(matches!(
            project_openai_camera_frame(
                &mut just_current,
                "a",
                Ok::<_, ()>(frame(
                    "new",
                    Some(BASE - OPENAI_CAMERA_SLOT_MS + 1),
                    "fresh-pixels"
                )),
                BASE,
                "model-a:prompt-a",
                false,
            ),
            OpenaiCameraFrameDecision::Pending(_)
        ));
        assert_eq!(
            just_current.cameras["a"].freshness,
            OpenaiCameraFreshness::Fresh
        );

        let mut frozen = OpenaiCameraRoundState::<()>::default();
        frozen.cameras.insert(
            "a".to_owned(),
            OpenaiCameraRoundObservation {
                frame_token: "same".to_owned(),
                frame_unchanged_since_ms: BASE - OPENAI_CAMERA_SLOT_MS,
                ..OpenaiCameraRoundObservation::default()
            },
        );
        assert_eq!(
            project_openai_camera_frame(
                &mut frozen,
                "a",
                Ok::<_, ()>(frame("same", Some(BASE), "fresh-pixels")),
                BASE,
                "model-a:prompt-a",
                false,
            ),
            OpenaiCameraFrameDecision::Stale
        );
    }

    /// Preserve confirmed, tolerated-future, and unknown timestamp states exactly.
    #[test]
    fn source_timestamp_freshness_keeps_future_tolerance_inclusive() {
        let fixtures = [
            (Some(BASE), OpenaiCameraFreshness::Fresh),
            (
                Some(BASE + OPENAI_CAMERA_FUTURE_TIMESTAMP_TOLERANCE_MS),
                OpenaiCameraFreshness::Fresh,
            ),
            (
                Some(BASE + OPENAI_CAMERA_FUTURE_TIMESTAMP_TOLERANCE_MS + 1),
                OpenaiCameraFreshness::Unknown,
            ),
            (None, OpenaiCameraFreshness::Unknown),
        ];
        // each cold frame stays pending while freshness is projected independently
        for (index, (updated_at_ms, expected)) in fixtures.into_iter().enumerate() {
            let mut state = OpenaiCameraRoundState::<()>::default();
            assert!(matches!(
                project_openai_camera_frame(
                    &mut state,
                    "a",
                    Ok::<_, ()>(frame(
                        &format!("token-{index}"),
                        updated_at_ms,
                        "new-fingerprint"
                    )),
                    BASE,
                    "model-a:prompt-a",
                    false,
                ),
                OpenaiCameraFrameDecision::Pending(_)
            ));
            assert_eq!(state.cameras["a"].freshness, expected);
        }
    }

    /// Let only a recent nonempty headerless token advance establish freshness.
    #[test]
    fn headerless_token_advance_respects_validation_boundary() {
        let fixtures = [
            (OPENAI_CAMERA_VALIDATION_MS, OpenaiCameraFreshness::Fresh),
            (
                OPENAI_CAMERA_VALIDATION_MS + 1,
                OpenaiCameraFreshness::Unknown,
            ),
        ];
        // test the exact inclusive recent-check boundary
        for (age_ms, expected) in fixtures {
            let mut state = OpenaiCameraRoundState::<()>::default();
            state.cameras.insert(
                "a".to_owned(),
                OpenaiCameraRoundObservation {
                    checked_at_ms: BASE - age_ms,
                    frame_token: "previous".to_owned(),
                    frame_unchanged_since_ms: BASE - age_ms,
                    ..OpenaiCameraRoundObservation::default()
                },
            );
            assert!(matches!(
                project_openai_camera_frame(
                    &mut state,
                    "a",
                    Ok::<_, ()>(frame("advanced", None, "new-fingerprint")),
                    BASE,
                    "model-a:prompt-a",
                    false,
                ),
                OpenaiCameraFrameDecision::Pending(_)
            ));
            assert_eq!(state.cameras["a"].freshness, expected);
        }
    }

    /// Reuse only equal countable fingerprints under the exact inference key.
    #[test]
    fn fingerprint_reuse_returns_no_paid_submission_and_preserves_result() {
        let mut state = OpenaiCameraRoundState::default();
        state.cameras.insert("a".to_owned(), classified());
        assert_eq!(
            project_openai_camera_frame(
                &mut state,
                "a",
                Ok::<_, ()>(frame(
                    "advanced-token",
                    Some(BASE + OPENAI_CAMERA_SLOT_MS),
                    "same-fingerprint",
                )),
                BASE + OPENAI_CAMERA_SLOT_MS,
                "model-a:prompt-a",
                false,
            ),
            OpenaiCameraFrameDecision::Reused
        );
        assert_eq!(state.cameras["a"].result, Some("prior-result"));
        assert_eq!(state.cameras["a"].error, None);
        assert!(state.cameras["a"].reused);

        let mut changed = OpenaiCameraRoundState::default();
        changed.cameras.insert("a".to_owned(), classified());
        assert!(matches!(
            project_openai_camera_frame(
                &mut changed,
                "a",
                Ok::<_, ()>(frame(
                    "advanced-token",
                    Some(BASE + OPENAI_CAMERA_SLOT_MS),
                    "changed-fingerprint",
                )),
                BASE + OPENAI_CAMERA_SLOT_MS,
                "model-a:prompt-a",
                false,
            ),
            OpenaiCameraFrameDecision::Pending(_)
        ));
        assert!(!changed.cameras["a"].reused);

        let mut new_inference = OpenaiCameraRoundState::default();
        new_inference.cameras.insert("a".to_owned(), classified());
        assert!(matches!(
            project_openai_camera_frame(
                &mut new_inference,
                "a",
                Ok::<_, ()>(frame(
                    "advanced-token",
                    Some(BASE + OPENAI_CAMERA_SLOT_MS),
                    "same-fingerprint",
                )),
                BASE + OPENAI_CAMERA_SLOT_MS,
                "model-b:prompt-b",
                false,
            ),
            OpenaiCameraFrameDecision::Pending(_)
        ));
        assert!(!new_inference.cameras["a"].reused);
        assert_eq!(
            new_inference.cameras["a"].error,
            Some(OpenaiCameraObservationError::ClassificationPending)
        );
    }

    /// Preparation failure changes only check/error state and never fabricates inference.
    #[test]
    fn preparation_failure_preserves_prior_inference_and_reports_abort_exactly() {
        let fixtures = [
            (false, OpenaiCameraObservationError::ImagePreparationFailed),
            (true, OpenaiCameraObservationError::RoundExpired),
        ];
        // distinguish ordinary preparation rejection from an expired round
        for (aborted, expected_error) in fixtures {
            let previous = classified();
            let mut state = OpenaiCameraRoundState::default();
            state.cameras.insert("a".to_owned(), previous.clone());
            assert_eq!(
                project_openai_camera_frame::<_, &'static str, _>(
                    &mut state,
                    "a",
                    Err("private preparation failure"),
                    BASE + 1,
                    "model-a:prompt-a",
                    aborted,
                ),
                OpenaiCameraFrameDecision::PreparationFailed { expired: aborted }
            );
            let current = &state.cameras["a"];
            assert_eq!(current.checked_at_ms, BASE + 1);
            assert_eq!(current.error, Some(expected_error));
            assert_eq!(current.result, previous.result);
            assert_eq!(current.fingerprint, previous.fingerprint);
            assert_eq!(current.inference_key, previous.inference_key);
            assert!(!current.reused);
        }
    }
}
