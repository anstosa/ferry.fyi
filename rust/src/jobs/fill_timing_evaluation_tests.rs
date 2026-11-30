use super::*;

const DEPARTURE_AT: f64 = 2_000_000_000.0;

/// Construct one label-eligible direct observation.
fn observation(received_at: f64, spaces: f64) -> FillTimingObservation {
    FillTimingObservation {
        allocation_group_id: Some(format!("group-{received_at}")),
        departure_time: DEPARTURE_AT,
        drive_up_displayed: true,
        drive_up_spaces: Some(spaces),
        is_cancelled: false,
        max_space_count: Some(120.0),
        poll_id: Some(format!("poll-{received_at}")),
        received_at,
        reporting_state_at_receipt: CapacityReportingState::Active,
        source_kind: FillTimingObservationSourceKind::WsfDirect,
        usable_for_fill_label: true,
        vessel_id: Some("15".to_owned()),
    }
}

/// Construct one common evaluation case.
fn evaluation_case(
    arrival_at: f64,
    as_of: f64,
    departure_estimate: Option<f64>,
    observations: Vec<FillTimingObservation>,
) -> FillTimingEvaluationCase {
    FillTimingEvaluationCase {
        arrival_at,
        as_of,
        daypart: None,
        departure_estimate,
        observations,
        projected_departure_at: DEPARTURE_AT,
        route: None,
    }
}

#[test]
fn derives_interval_left_censored_and_reopened_labels() {
    let interval = derive_capacity_fill_label(
        &[
            observation(DEPARTURE_AT - 20.0 * 60.0, 10.0),
            observation(DEPARTURE_AT - 19.0 * 60.0, 0.0),
        ],
        DEPARTURE_AT,
    );
    assert_eq!(
        interval,
        Some(CapacityFillLabel::IntervalCensored {
            first_zero_at: DEPARTURE_AT - 19.0 * 60.0,
            last_positive_at: DEPARTURE_AT - 20.0 * 60.0,
        })
    );

    let left_censored = derive_capacity_fill_label(
        &[observation(DEPARTURE_AT - 20.0 * 60.0, 0.0)],
        DEPARTURE_AT,
    );
    assert_eq!(
        left_censored,
        Some(CapacityFillLabel::AlreadyFullByFirstObservation {
            first_observation_at: DEPARTURE_AT - 20.0 * 60.0,
        })
    );

    let reopened = derive_capacity_fill_label(
        &[
            observation(DEPARTURE_AT - 20.0 * 60.0, 10.0),
            observation(DEPARTURE_AT - 19.0 * 60.0, 0.0),
            observation(DEPARTURE_AT - 18.0 * 60.0, 5.0),
        ],
        DEPARTURE_AT,
    );
    assert_eq!(
        reopened,
        Some(CapacityFillLabel::Reopened {
            reopened_at: DEPARTURE_AT - 18.0 * 60.0,
        })
    );
}

#[test]
fn preserves_invalid_boundaries_and_exclusion_insertion_order() {
    let positive = observation(DEPARTURE_AT - 20.0 * 60.0, 10.0);
    let mut hidden = observation(DEPARTURE_AT - 19.0 * 60.0, 5.0);
    hidden.drive_up_displayed = false;
    let zero_at = DEPARTURE_AT - 18.0 * 60.0;
    let mut duplicate = observation(zero_at, 0.0);
    duplicate.poll_id = hidden.poll_id.clone();
    duplicate.allocation_group_id = hidden.allocation_group_id.clone();
    let result = derive_capacity_fill_label_result(
        &[positive, hidden, duplicate, observation(zero_at, 0.0)],
        DEPARTURE_AT,
    );

    assert_eq!(
        result.label,
        Some(CapacityFillLabel::AlreadyFullByFirstObservation {
            first_observation_at: zero_at,
        })
    );
    assert_eq!(
        result.exclusion_reasons,
        vec![
            (CapacityObservationExclusionReason::Hidden, 1),
            (CapacityObservationExclusionReason::Duplicate, 1),
        ]
    );
}

#[test]
fn retains_an_earlier_label_across_postdeparture_evidence() {
    let result = derive_capacity_fill_label_result(
        &[
            observation(DEPARTURE_AT - 60.0, 4.0),
            observation(DEPARTURE_AT - 30.0, 0.0),
            observation(DEPARTURE_AT, 12.0),
        ],
        DEPARTURE_AT,
    );

    assert_eq!(
        result.label,
        Some(CapacityFillLabel::IntervalCensored {
            first_zero_at: DEPARTURE_AT - 30.0,
            last_positive_at: DEPARTURE_AT - 60.0,
        })
    );
    assert_eq!(
        result.exclusion_reasons,
        vec![(CapacityObservationExclusionReason::PostDeparture, 1)]
    );
}

#[test]
fn computes_censor_aware_interval_error() {
    assert_eq!(fill_interval_error_seconds(150.0, 100.0, 200.0), 0.0);
    assert_eq!(fill_interval_error_seconds(80.0, 100.0, 200.0), 20.0);
    assert_eq!(fill_interval_error_seconds(230.0, 100.0, 200.0), 30.0);
}

#[test]
fn excludes_early_censoring_and_scores_complete_non_events() {
    let early_at = DEPARTURE_AT - 301.0;
    let early = evaluation_case(
        early_at,
        early_at,
        Some(21.0),
        vec![observation(early_at, 26.0)],
    );

    let anchor_at = DEPARTURE_AT - 40.0 * 60.0;
    let mut complete_observations = vec![observation(anchor_at, 30.0)];
    // keep the nonfill episode contiguous through departure
    for lead_minutes in (5..=35).rev().step_by(5) {
        complete_observations.push(observation(
            DEPARTURE_AT - f64::from(lead_minutes) * 60.0,
            20.0,
        ));
    }
    let complete = evaluation_case(
        DEPARTURE_AT - 20.0 * 60.0,
        anchor_at,
        Some(10.0),
        complete_observations,
    );
    let report = evaluate_fill_timing_cases(&[early, complete]);

    assert_eq!(report.eligible, 1);
    assert_eq!(
        report.excluded,
        vec![("right-censored-early".to_owned(), 1)]
    );
    assert_eq!(report.event_before_departure.accuracy, Some(1.0));
    assert_eq!(report.event_before_departure.true_negative, 1);
    assert_eq!(
        report.interval_error_seconds,
        FillTimingIntervalErrorReport {
            median: None,
            p90: None,
        }
    );
}

#[test]
fn matches_the_canonical_fixture_report_bytes() {
    let observations = vec![
        FillTimingObservation {
            allocation_group_id: Some("00000000-0000-4000-8000-000000000001".to_owned()),
            poll_id: Some("00000000-0000-4000-8000-000000000002".to_owned()),
            ..observation(1_999_997_600.0, 30.0)
        },
        FillTimingObservation {
            allocation_group_id: Some("00000000-0000-4000-8000-000000000005".to_owned()),
            poll_id: Some("00000000-0000-4000-8000-000000000006".to_owned()),
            ..observation(1_999_997_900.0, 20.0)
        },
        FillTimingObservation {
            allocation_group_id: Some("00000000-0000-4000-8000-000000000007".to_owned()),
            poll_id: Some("00000000-0000-4000-8000-000000000008".to_owned()),
            ..observation(1_999_998_200.0, 10.0)
        },
        FillTimingObservation {
            allocation_group_id: Some("00000000-0000-4000-8000-000000000003".to_owned()),
            poll_id: Some("00000000-0000-4000-8000-000000000004".to_owned()),
            ..observation(1_999_998_500.0, 0.0)
        },
    ];
    let case = FillTimingEvaluationCase {
        arrival_at: 1_999_998_800.0,
        as_of: 1_999_997_600.0,
        daypart: Some("am".to_owned()),
        departure_estimate: Some(0.0),
        observations,
        projected_departure_at: DEPARTURE_AT,
        route: Some("5-14".to_owned()),
    };
    let report = evaluate_fill_timing_cases(&[case]);
    let output = render_fill_timing_evaluation_report(&report);

    assert_eq!(
        output,
        br#"{
  "cohorts": {
    "5-14:am": 1
  },
  "eligible": 1,
  "eventBeforeDeparture": {
    "accuracy": 1,
    "falseNegative": 0,
    "falsePositive": 0,
    "precision": 1,
    "recall": 1,
    "trueNegative": 0,
    "truePositive": 1
  },
  "excluded": {},
  "falseAvailableAtFixedHorizon": 1,
  "intervalErrorSeconds": {
    "median": 900,
    "p90": 900
  },
  "modelVersion": "fill-linear-v1",
  "observationExclusions": {},
  "predictedRangeCoverage": 0,
  "predictedRangeIntersection": 0,
  "total": 1,
  "validationClaim": "deterministic-baseline-only"
}
"#
    );
}

#[test]
fn renders_empty_evaluation_with_nullable_metrics() {
    let report = evaluate_fill_timing_cases(&[]);
    let output = String::from_utf8(render_fill_timing_evaluation_report(&report)).unwrap();

    assert!(output.contains("\"accuracy\": null"));
    assert!(output.contains("\"intervalErrorSeconds\": {\n    \"median\": null"));
    assert!(output.contains("\"predictedRangeCoverage\": null"));
    assert!(output.ends_with("\n"));
}

struct FixtureEffects {
    value: Option<FillTimingFixtureValue>,
    path: Option<String>,
    output: Vec<u8>,
}
impl FillTimingBacktestEffects for FixtureEffects {
    type Error = ();
    /// retain the exact source resolution owner without reading a file
    fn read_fixture(
        &mut self,
        path: FillTimingFixturePath<'_>,
    ) -> Result<FillTimingFixtureValue, Self::Error> {
        self.path = Some(match path {
            FillTimingFixturePath::RelativeToScript(path) => format!("script:{path}"),
            FillTimingFixturePath::RelativeToWorkingDirectory(path) => format!("cwd:{path}"),
        });
        self.value.take().ok_or(())
    }
    /// capture fixture-only report bytes
    fn emit_report(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        self.output.extend_from_slice(bytes);
        Ok(())
    }
}

/// preserve the actual script argv index and reject malformed fixture arrays before output
#[test]
fn direct_fixture_command_preserves_path_and_bounded_array_guard() {
    let mut effects = FixtureEffects {
        value: Some(FillTimingFixtureValue::Cases(vec![])),
        path: None,
        output: vec![],
    };
    let report = run_fill_timing_backtest(&[], &mut effects).unwrap();
    assert_eq!(
        effects.path.as_deref(),
        Some("script:../../tests/fixtures/fill-timing-backtest.json")
    );
    assert_eq!(
        effects.output,
        render_fill_timing_evaluation_report(&report)
    );
    let mut effects = FixtureEffects {
        value: Some(FillTimingFixtureValue::NonArray),
        path: None,
        output: vec![],
    };
    let error = run_fill_timing_backtest(
        &[
            "node".into(),
            "register".into(),
            "entry".into(),
            "fixture.json".into(),
        ],
        &mut effects,
    )
    .unwrap_err();
    assert_eq!(
        error.source_diagnostic(),
        Some("Fill timing fixture must be an array of at most 10000 cases")
    );
    assert_eq!(effects.path.as_deref(), Some("cwd:fixture.json"));
    assert!(effects.output.is_empty());
}
