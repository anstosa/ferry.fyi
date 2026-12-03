//! OpenAI camera physical-lane aggregation and stopped-queue evidence.

use std::collections::HashMap;

use super::openai_camera_tail::OpenaiCameraQueueEvidence;

/// Preserve the provider's finite coarse occupancy vocabulary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenaiCameraOccupancy {
    Empty,
    Low,
    High,
    Full,
}

/// Retain one annotated provider section without any image bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraSectionResult {
    pub camera_id: String,
    pub lane_id: String,
    pub occupancy_state: Option<OpenaiCameraOccupancy>,
    pub passing: Option<bool>,
    pub skipped_due_to_visibility: bool,
}

/// Carry the exact whole-image classification fields consumed by planning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraLaneImageResult {
    pub camera_id: String,
    pub lanes: Vec<OpenaiCameraSectionResult>,
    pub visibility_problems: bool,
}

/// Bind one physical lane to its required annotated section identities.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraPhysicalLane {
    pub lane_id: String,
    pub section_ids: Vec<String>,
}

/// Retain only definition fields required by physical-lane aggregation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraLaneDefinition {
    pub camera_id: String,
    pub physical_lanes: Vec<OpenaiCameraPhysicalLane>,
}

/// Match the persisted physical-lane projection shape exactly.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenaiCameraPhysicalLaneResult {
    pub camera_id: String,
    pub lane_id: String,
    pub occupancy_state: Option<OpenaiCameraOccupancy>,
    pub section_ids: Vec<String>,
    pub skipped_due_to_visibility: bool,
}

/// Return the source's equal-weight score for one visible section.
const fn openai_camera_occupancy_score(occupancy: OpenaiCameraOccupancy) -> f64 {
    match occupancy {
        OpenaiCameraOccupancy::Empty => 0.0,
        OpenaiCameraOccupancy::Low => 0.25,
        OpenaiCameraOccupancy::High => 0.675,
        OpenaiCameraOccupancy::Full => 1.0,
    }
}

/// Convert an equal-weight score into the source's private vocabulary.
fn openai_camera_occupancy_from_score(score: f64) -> OpenaiCameraOccupancy {
    // preserve truly empty lanes instead of rounding them to low
    if score == 0.0 {
        return OpenaiCameraOccupancy::Empty;
    }
    // retain the strict less-than-half threshold
    if score < 0.5 {
        return OpenaiCameraOccupancy::Low;
    }
    // retain the strict approximate-full threshold
    if score < 0.85 {
        return OpenaiCameraOccupancy::High;
    }
    OpenaiCameraOccupancy::Full
}

/// Aggregate annotated sections into configured physical lanes in definition order.
pub fn aggregate_openai_camera_lanes(
    definition: &OpenaiCameraLaneDefinition,
    image: &OpenaiCameraLaneImageResult,
) -> Vec<OpenaiCameraPhysicalLaneResult> {
    let mut sections = HashMap::new();
    // match JavaScript Map construction by retaining the last duplicate section id
    for section in &image.lanes {
        sections.insert(section.lane_id.as_str(), section);
    }
    // emit exactly one result for every configured physical lane
    definition
        .physical_lanes
        .iter()
        .map(|lane| {
            let results = lane
                .section_ids
                .iter()
                .map(|section_id| sections.get(section_id.as_str()).copied())
                .collect::<Vec<_>>();
            let skipped = image.visibility_problems
                || results.is_empty()
                || results.iter().any(|section| {
                    section.is_none_or(|section| {
                        section.skipped_due_to_visibility || section.occupancy_state.is_none()
                    })
                });
            // never score a lane with a missing, hidden, or unknown required section
            let occupancy_state = if skipped {
                None
            } else {
                let score = results
                    .iter()
                    .map(|section| {
                        openai_camera_occupancy_score(
                            section
                                .expect("visible lane retains every required section")
                                .occupancy_state
                                .expect("visible section retains an occupancy state"),
                        )
                    })
                    .sum::<f64>()
                    / results.len() as f64;
                Some(openai_camera_occupancy_from_score(score))
            };
            OpenaiCameraPhysicalLaneResult {
                camera_id: definition.camera_id.clone(),
                lane_id: lane.lane_id.clone(),
                occupancy_state,
                section_ids: lane.section_ids.clone(),
                skipped_due_to_visibility: skipped,
            }
        })
        .collect()
}

/// Derive positive, negative, or unusable queue evidence from provider sections.
pub fn get_openai_camera_queue_evidence(
    image: Option<&OpenaiCameraLaneImageResult>,
) -> OpenaiCameraQueueEvidence {
    // missing results cannot establish a queue boundary
    let Some(image) = image else {
        return OpenaiCameraQueueEvidence::Unknown;
    };
    // whole-image visibility failures and empty provider results remain unknown
    if image.visibility_problems || image.lanes.is_empty() {
        return OpenaiCameraQueueEvidence::Unknown;
    }
    // one visible nonempty stopped section establishes queue presence
    if image.lanes.iter().any(|section| {
        !section.skipped_due_to_visibility
            && section.occupancy_state.is_some_and(|occupancy| {
                occupancy != OpenaiCameraOccupancy::Empty && section.passing == Some(false)
            })
    }) {
        return OpenaiCameraQueueEvidence::Queued;
    }
    // partial visibility prevents a reliable negative boundary
    if image
        .lanes
        .iter()
        .any(|section| section.skipped_due_to_visibility)
    {
        return OpenaiCameraQueueEvidence::Unknown;
    }
    OpenaiCameraQueueEvidence::Clear
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build one inert section with source-compatible visibility fields.
    fn section(
        lane_id: &str,
        occupancy_state: Option<OpenaiCameraOccupancy>,
        passing: Option<bool>,
        skipped_due_to_visibility: bool,
    ) -> OpenaiCameraSectionResult {
        OpenaiCameraSectionResult {
            camera_id: "provider-camera".to_owned(),
            lane_id: lane_id.to_owned(),
            occupancy_state,
            passing,
            skipped_due_to_visibility,
        }
    }

    /// Build one two-section physical lane for matrix checks.
    fn paired_definition() -> OpenaiCameraLaneDefinition {
        OpenaiCameraLaneDefinition {
            camera_id: "9166".to_owned(),
            physical_lanes: vec![OpenaiCameraPhysicalLane {
                lane_id: "combined".to_owned(),
                section_ids: vec!["front".to_owned(), "back".to_owned()],
            }],
        }
    }

    /// Lock all sixteen equal-weight front/back combinations from the TS fixture.
    #[test]
    fn aggregates_the_canonical_two_section_occupancy_matrix() {
        let values = [
            OpenaiCameraOccupancy::Empty,
            OpenaiCameraOccupancy::Low,
            OpenaiCameraOccupancy::High,
            OpenaiCameraOccupancy::Full,
        ];
        let expected = [
            [
                OpenaiCameraOccupancy::Empty,
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::High,
            ],
            [
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::High,
            ],
            [
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::Low,
                OpenaiCameraOccupancy::High,
                OpenaiCameraOccupancy::High,
            ],
            [
                OpenaiCameraOccupancy::High,
                OpenaiCameraOccupancy::High,
                OpenaiCameraOccupancy::High,
                OpenaiCameraOccupancy::Full,
            ],
        ];
        // verify both orientations rather than selecting the fullest section
        for (front_index, front) in values.iter().copied().enumerate() {
            // preserve the canonical nested fixture order
            for (back_index, back) in values.iter().copied().enumerate() {
                let image = OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes: vec![
                        section("front", Some(front), Some(false), false),
                        section("back", Some(back), Some(false), false),
                    ],
                    visibility_problems: false,
                };
                let result = aggregate_openai_camera_lanes(&paired_definition(), &image);
                assert_eq!(result.len(), 1);
                assert_eq!(
                    result[0].occupancy_state,
                    Some(expected[front_index][back_index])
                );
                assert!(!result[0].skipped_due_to_visibility);
            }
        }
    }

    /// Preserve configured identity, order, section ids, and result count.
    #[test]
    fn emits_one_exact_shape_per_configured_physical_lane() {
        let definition = OpenaiCameraLaneDefinition {
            camera_id: "definition-camera".to_owned(),
            physical_lanes: vec![
                OpenaiCameraPhysicalLane {
                    lane_id: "first".to_owned(),
                    section_ids: vec!["a".to_owned()],
                },
                OpenaiCameraPhysicalLane {
                    lane_id: "second".to_owned(),
                    section_ids: vec!["b".to_owned()],
                },
            ],
        };
        let image = OpenaiCameraLaneImageResult {
            camera_id: "provider-camera".to_owned(),
            lanes: vec![
                section("a", Some(OpenaiCameraOccupancy::Low), Some(false), false),
                section("b", Some(OpenaiCameraOccupancy::Full), Some(false), false),
            ],
            visibility_problems: false,
        };

        assert_eq!(
            aggregate_openai_camera_lanes(&definition, &image),
            vec![
                OpenaiCameraPhysicalLaneResult {
                    camera_id: "definition-camera".to_owned(),
                    lane_id: "first".to_owned(),
                    occupancy_state: Some(OpenaiCameraOccupancy::Low),
                    section_ids: vec!["a".to_owned()],
                    skipped_due_to_visibility: false,
                },
                OpenaiCameraPhysicalLaneResult {
                    camera_id: "definition-camera".to_owned(),
                    lane_id: "second".to_owned(),
                    occupancy_state: Some(OpenaiCameraOccupancy::Full),
                    section_ids: vec!["b".to_owned()],
                    skipped_due_to_visibility: false,
                },
            ]
        );
    }

    /// Match JavaScript Map's final value for duplicate section identities.
    #[test]
    fn duplicate_section_ids_use_the_last_provider_result() {
        let image = OpenaiCameraLaneImageResult {
            camera_id: "9166".to_owned(),
            lanes: vec![
                section(
                    "front",
                    Some(OpenaiCameraOccupancy::Empty),
                    Some(false),
                    false,
                ),
                section(
                    "front",
                    Some(OpenaiCameraOccupancy::Full),
                    Some(false),
                    false,
                ),
                section(
                    "back",
                    Some(OpenaiCameraOccupancy::Full),
                    Some(false),
                    false,
                ),
            ],
            visibility_problems: false,
        };

        assert_eq!(
            aggregate_openai_camera_lanes(&paired_definition(), &image)[0].occupancy_state,
            Some(OpenaiCameraOccupancy::Full)
        );
    }

    /// Keep every physical lane unknown when the whole image is unusable.
    #[test]
    fn whole_image_visibility_failure_preserves_result_count_as_unknown() {
        let mut image = OpenaiCameraLaneImageResult {
            camera_id: "9166".to_owned(),
            lanes: vec![
                section(
                    "front",
                    Some(OpenaiCameraOccupancy::Full),
                    Some(false),
                    false,
                ),
                section(
                    "back",
                    Some(OpenaiCameraOccupancy::Full),
                    Some(false),
                    false,
                ),
            ],
            visibility_problems: false,
        };
        image.visibility_problems = true;

        assert_eq!(
            aggregate_openai_camera_lanes(&paired_definition(), &image),
            vec![OpenaiCameraPhysicalLaneResult {
                camera_id: "9166".to_owned(),
                lane_id: "combined".to_owned(),
                occupancy_state: None,
                section_ids: vec!["front".to_owned(), "back".to_owned()],
                skipped_due_to_visibility: true,
            }]
        );
    }

    /// Never treat a missing, hidden, or null required section as empty.
    #[test]
    fn required_section_uncertainty_skips_the_physical_lane() {
        let cases = [
            vec![section(
                "front",
                Some(OpenaiCameraOccupancy::Full),
                Some(false),
                false,
            )],
            vec![
                section(
                    "front",
                    Some(OpenaiCameraOccupancy::Full),
                    Some(false),
                    false,
                ),
                section("back", None, None, false),
            ],
            vec![
                section(
                    "front",
                    Some(OpenaiCameraOccupancy::Full),
                    Some(false),
                    false,
                ),
                section("back", Some(OpenaiCameraOccupancy::Empty), None, true),
            ],
        ];
        // prove each uncertainty shape follows the same aggregate boundary
        for lanes in cases {
            let result = aggregate_openai_camera_lanes(
                &paired_definition(),
                &OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes,
                    visibility_problems: false,
                },
            );
            assert_eq!(result[0].occupancy_state, None);
            assert!(result[0].skipped_due_to_visibility);
        }
    }

    /// Preserve queued strength over mixed unknown and passing sections.
    #[test]
    fn stopped_nonempty_section_dominates_mixed_queue_evidence() {
        let image = OpenaiCameraLaneImageResult {
            camera_id: "9166".to_owned(),
            lanes: vec![
                section(
                    "passing",
                    Some(OpenaiCameraOccupancy::High),
                    Some(true),
                    false,
                ),
                section("hidden", None, None, true),
                section(
                    "stopped",
                    Some(OpenaiCameraOccupancy::Low),
                    Some(false),
                    false,
                ),
            ],
            visibility_problems: false,
        };

        assert_eq!(
            get_openai_camera_queue_evidence(Some(&image)),
            OpenaiCameraQueueEvidence::Queued
        );
    }

    /// Match every source-owned unknown and clear queue boundary.
    #[test]
    fn distinguishes_missing_visibility_passing_and_empty_evidence() {
        let cases = [
            (None, OpenaiCameraQueueEvidence::Unknown),
            (
                Some(OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes: vec![],
                    visibility_problems: false,
                }),
                OpenaiCameraQueueEvidence::Unknown,
            ),
            (
                Some(OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes: vec![section("hidden", None, None, true)],
                    visibility_problems: false,
                }),
                OpenaiCameraQueueEvidence::Unknown,
            ),
            (
                Some(OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes: vec![section(
                        "passing",
                        Some(OpenaiCameraOccupancy::High),
                        Some(true),
                        false,
                    )],
                    visibility_problems: false,
                }),
                OpenaiCameraQueueEvidence::Clear,
            ),
            (
                Some(OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes: vec![section(
                        "empty",
                        Some(OpenaiCameraOccupancy::Empty),
                        Some(false),
                        false,
                    )],
                    visibility_problems: false,
                }),
                OpenaiCameraQueueEvidence::Clear,
            ),
            (
                Some(OpenaiCameraLaneImageResult {
                    camera_id: "9166".to_owned(),
                    lanes: vec![section("null-without-skip", None, None, false)],
                    visibility_problems: false,
                }),
                OpenaiCameraQueueEvidence::Clear,
            ),
        ];
        // exercise every source branch without provider or image access
        for (image, expected) in &cases {
            assert_eq!(get_openai_camera_queue_evidence(image.as_ref()), *expected);
        }
        let visibility_failure = OpenaiCameraLaneImageResult {
            camera_id: "9166".to_owned(),
            lanes: vec![section(
                "stopped",
                Some(OpenaiCameraOccupancy::Full),
                Some(false),
                false,
            )],
            visibility_problems: true,
        };
        assert_eq!(
            get_openai_camera_queue_evidence(Some(&visibility_failure)),
            OpenaiCameraQueueEvidence::Unknown
        );
    }
}
