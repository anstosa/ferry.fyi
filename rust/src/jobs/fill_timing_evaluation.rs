//! Pure deterministic fill-timing label derivation, evaluation, and report output.

use std::{cmp::Ordering, collections::HashSet};

use crate::{
    api::{
        fill_timing::{
            CapacityReportingState, FillTimingObservation, FillTimingObservationSourceKind,
            PredictFillTimingInput, SEGMENT_GAP_SECONDS, predict_fill_timing,
        },
        sailing_recommendations::generated_request::FillTimingCapacityState,
    },
    jobs::observability::{PercentileResult, percentile, rate},
    ssr::snapshot_scalars::{js_number_text, push_json_string},
};

/// One censor-aware capacity fill outcome.
#[derive(Clone, Debug, PartialEq)]
pub enum CapacityFillLabel {
    IntervalCensored {
        first_zero_at: f64,
        last_positive_at: f64,
    },
    AlreadyFullByFirstObservation {
        first_observation_at: f64,
    },
    NotObservedFull {
        last_observation_at: f64,
    },
    RightCensoredEarly {
        last_observation_at: f64,
    },
    Reopened {
        reopened_at: f64,
    },
}

impl CapacityFillLabel {
    /// Return the canonical TypeScript discriminant.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::IntervalCensored { .. } => "interval-censored",
            Self::AlreadyFullByFirstObservation { .. } => "already-full-by-first-observation",
            Self::NotObservedFull { .. } => "not-observed-full",
            Self::RightCensoredEarly { .. } => "right-censored-early",
            Self::Reopened { .. } => "reopened",
        }
    }
}

/// One exact reason that an observation cannot contribute label evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationExclusionReason {
    Cancelled,
    CapacityChange,
    Duplicate,
    Gap,
    Hidden,
    InactiveAllOpen,
    Invalid,
    PostDeparture,
    RepairDerived,
    Reopened,
    Unknown,
    Unusable,
    VesselChange,
}

impl CapacityObservationExclusionReason {
    /// Return the canonical TypeScript record key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::CapacityChange => "capacity-change",
            Self::Duplicate => "duplicate",
            Self::Gap => "gap",
            Self::Hidden => "hidden",
            Self::InactiveAllOpen => "inactive-all-open",
            Self::Invalid => "invalid",
            Self::PostDeparture => "post-departure",
            Self::RepairDerived => "repair-derived",
            Self::Reopened => "reopened",
            Self::Unknown => "unknown",
            Self::Unusable => "unusable",
            Self::VesselChange => "vessel-change",
        }
    }
}

/// One label and its insertion-ordered raw-row exclusion evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityFillLabelDerivation {
    pub exclusion_reasons: Vec<(CapacityObservationExclusionReason, usize)>,
    pub label: Option<CapacityFillLabel>,
}

/// One issue-time prediction case with optional segmentation labels.
#[derive(Clone, Debug, PartialEq)]
pub struct FillTimingEvaluationCase {
    pub arrival_at: f64,
    pub as_of: f64,
    pub daypart: Option<String>,
    pub departure_estimate: Option<f64>,
    pub observations: Vec<FillTimingObservation>,
    pub projected_departure_at: f64,
    pub route: Option<String>,
}

/// Exact deterministic event classification counts and rates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillTimingEventReport {
    pub accuracy: Option<f64>,
    pub false_negative: usize,
    pub false_positive: usize,
    pub precision: Option<f64>,
    pub recall: Option<f64>,
    pub true_negative: usize,
    pub true_positive: usize,
}

/// Point-error percentiles measured against observed fill intervals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillTimingIntervalErrorReport {
    pub median: Option<f64>,
    pub p90: Option<f64>,
}

/// Complete insertion-ordered deterministic fill-timing evaluation report.
#[derive(Clone, Debug, PartialEq)]
pub struct FillTimingEvaluationReport {
    pub cohorts: Vec<(String, usize)>,
    pub eligible: usize,
    pub event_before_departure: FillTimingEventReport,
    pub excluded: Vec<(String, usize)>,
    pub false_available_at_fixed_horizon: usize,
    pub interval_error_seconds: FillTimingIntervalErrorReport,
    pub observation_exclusions: Vec<(CapacityObservationExclusionReason, usize)>,
    pub predicted_range_coverage: Option<f64>,
    pub predicted_range_intersection: Option<f64>,
    pub total: usize,
}

/// Explain why one raw row cannot label a fill event.
fn observation_exclusion_reason(
    observation: &FillTimingObservation,
    projected_departure_at: f64,
) -> Option<CapacityObservationExclusionReason> {
    // exclude causally late receipts
    if observation.received_at >= projected_departure_at {
        return Some(CapacityObservationExclusionReason::PostDeparture);
    }
    // exclude synthetic repairs
    if observation.source_kind != FillTimingObservationSourceKind::WsfDirect {
        return Some(CapacityObservationExclusionReason::RepairDerived);
    }
    // end segments across cancellation
    if observation.is_cancelled {
        return Some(CapacityObservationExclusionReason::Cancelled);
    }
    // end segments across hidden inventory
    if !observation.drive_up_displayed {
        return Some(CapacityObservationExclusionReason::Hidden);
    }
    // preserve reporting-state boundaries
    if observation.reporting_state_at_receipt != CapacityReportingState::Active {
        return Some(match observation.reporting_state_at_receipt {
            CapacityReportingState::InactiveAllOpen => {
                CapacityObservationExclusionReason::InactiveAllOpen
            }
            CapacityReportingState::Hidden => CapacityObservationExclusionReason::Hidden,
            CapacityReportingState::Unknown => CapacityObservationExclusionReason::Unknown,
            CapacityReportingState::Active => {
                unreachable!("non-active reporting state checked above")
            }
        });
    }
    // reject missing and malformed counts
    if !observation
        .drive_up_spaces
        .is_some_and(|spaces| spaces.is_finite() && spaces >= 0.0)
    {
        return Some(CapacityObservationExclusionReason::Invalid);
    }
    // require ingestion eligibility
    if !observation.usable_for_fill_label {
        return Some(CapacityObservationExclusionReason::Unusable);
    }
    None
}

/// Increment one insertion-ordered string record entry.
fn increment_string_count(counts: &mut Vec<(String, usize)>, key: &str, amount: usize) {
    // retain the source object's first insertion position
    if let Some((_, count)) = counts.iter_mut().find(|(candidate, _)| candidate == key) {
        *count += amount;
    } else {
        counts.push((key.to_owned(), amount));
    }
}

/// Increment one insertion-ordered exclusion record entry.
fn increment_exclusion_count(
    counts: &mut Vec<(CapacityObservationExclusionReason, usize)>,
    reason: CapacityObservationExclusionReason,
    amount: usize,
) {
    // retain the source object's first insertion position
    if let Some((_, count)) = counts
        .iter_mut()
        .find(|(candidate, _)| *candidate == reason)
    {
        *count += amount;
    } else {
        counts.push((reason, amount));
    }
}

/// Reproduce the source template-string identity for duplicate detection.
fn observation_identity(observation: &FillTimingObservation) -> String {
    let receipt = js_number_text::number_to_string(observation.received_at)
        .expect("the canonical formatter supports every binary64 value");
    let poll = observation.poll_id.as_deref().unwrap_or(receipt.as_str());
    let allocation = observation.allocation_group_id.as_deref().unwrap_or("none");
    format!("{poll}:{allocation}")
}

/// Derive one label without bridging invalid boundaries.
pub fn derive_capacity_fill_label_result(
    observations: &[FillTimingObservation],
    projected_departure_at: f64,
) -> CapacityFillLabelDerivation {
    let mut exclusion_reasons = Vec::new();
    let mut seen = HashSet::new();
    let mut ordered: Vec<_> = observations.iter().collect();
    // preserve source stability when the subtraction comparator is unordered
    ordered.sort_by(|left, right| {
        left.received_at
            .partial_cmp(&right.received_at)
            .unwrap_or(Ordering::Equal)
    });
    let mut segment: Vec<&FillTimingObservation> = Vec::new();
    let mut reopened_at = None;
    // walk raw rows so invalid observations remain boundaries
    for observation in ordered {
        let identity = observation_identity(observation);
        // ignore duplicated physical allocations
        if !seen.insert(identity) {
            increment_exclusion_count(
                &mut exclusion_reasons,
                CapacityObservationExclusionReason::Duplicate,
                1,
            );
            continue;
        }
        let exclusion_reason = observation_exclusion_reason(observation, projected_departure_at);
        // end the segment at invalid predeparture evidence
        if let Some(exclusion_reason) = exclusion_reason {
            increment_exclusion_count(&mut exclusion_reasons, exclusion_reason, 1);
            // postdeparture evidence cannot invalidate an earlier label
            if exclusion_reason != CapacityObservationExclusionReason::PostDeparture {
                segment.clear();
            }
            continue;
        }
        let Some(previous) = segment.last().copied() else {
            segment.push(observation);
            continue;
        };
        // reset after a reporting gap
        if observation.received_at - previous.received_at > SEGMENT_GAP_SECONDS {
            increment_exclusion_count(
                &mut exclusion_reasons,
                CapacityObservationExclusionReason::Gap,
                1,
            );
            segment.clear();
            segment.push(observation);
            continue;
        }
        // reset after a vessel boundary
        if observation.vessel_id != previous.vessel_id {
            increment_exclusion_count(
                &mut exclusion_reasons,
                CapacityObservationExclusionReason::VesselChange,
                1,
            );
            segment.clear();
            segment.push(observation);
            continue;
        }
        // reset after a combined-capacity boundary
        if observation.max_space_count != previous.max_space_count {
            increment_exclusion_count(
                &mut exclusion_reasons,
                CapacityObservationExclusionReason::CapacityChange,
                1,
            );
            segment.clear();
            segment.push(observation);
            continue;
        }
        let spaces = observation
            .drive_up_spaces
            .expect("valid observations have finite drive-up spaces");
        let previous_spaces = previous
            .drive_up_spaces
            .expect("valid observations have finite drive-up spaces");
        // reset after any availability increase
        if spaces > previous_spaces {
            increment_exclusion_count(
                &mut exclusion_reasons,
                CapacityObservationExclusionReason::Reopened,
                1,
            );
            // preserve an explicit zero-to-positive reopening label
            if previous_spaces == 0.0 {
                reopened_at = Some(observation.received_at);
            }
            segment.clear();
            segment.push(observation);
            continue;
        }
        segment.push(observation);
    }
    // exclude a reopened permanent-first-fill episode
    if let Some(reopened_at) = reopened_at {
        return CapacityFillLabelDerivation {
            exclusion_reasons,
            label: Some(CapacityFillLabel::Reopened { reopened_at }),
        };
    }
    let Some(first) = segment.first().copied() else {
        return CapacityFillLabelDerivation {
            exclusion_reasons,
            label: None,
        };
    };
    let first_spaces = first
        .drive_up_spaces
        .expect("valid observations have finite drive-up spaces");
    // preserve left censoring
    if first_spaces == 0.0 {
        return CapacityFillLabelDerivation {
            exclusion_reasons,
            label: Some(CapacityFillLabel::AlreadyFullByFirstObservation {
                first_observation_at: first.received_at,
            }),
        };
    }
    let mut last_positive = first;
    let mut first_zero = None;
    // find the zero bound inside the valid segment
    for observation in segment.iter().skip(1).copied() {
        let spaces = observation
            .drive_up_spaces
            .expect("valid observations have finite drive-up spaces");
        // capture the first reported zero
        if first_zero.is_none() && spaces == 0.0 {
            first_zero = Some(observation);
            continue;
        }
        // retain the latest positive bound
        if first_zero.is_none() && spaces > 0.0 {
            last_positive = observation;
        }
    }
    // return an observed interval
    if let Some(first_zero) = first_zero {
        return CapacityFillLabelDerivation {
            exclusion_reasons,
            label: Some(CapacityFillLabel::IntervalCensored {
                first_zero_at: first_zero.received_at,
                last_positive_at: last_positive.received_at,
            }),
        };
    }
    let last_observation_at = segment
        .last()
        .map_or(first.received_at, |observation| observation.received_at);
    let label = if projected_departure_at - last_observation_at > SEGMENT_GAP_SECONDS {
        CapacityFillLabel::RightCensoredEarly {
            last_observation_at,
        }
    } else {
        CapacityFillLabel::NotObservedFull {
            last_observation_at,
        }
    };
    CapacityFillLabelDerivation {
        exclusion_reasons,
        label: Some(label),
    }
}

/// Derive a censor-aware label for one sailing.
pub fn derive_capacity_fill_label(
    observations: &[FillTimingObservation],
    projected_departure_at: f64,
) -> Option<CapacityFillLabel> {
    derive_capacity_fill_label_result(observations, projected_departure_at).label
}

/// Measure point distance from an event interval.
pub fn fill_interval_error_seconds(
    predicted_fill_at: f64,
    last_positive_at: f64,
    first_zero_at: f64,
) -> f64 {
    // measure early predictions
    if predicted_fill_at < last_positive_at {
        return last_positive_at - predicted_fill_at;
    }
    // measure late predictions
    if predicted_fill_at > first_zero_at {
        return predicted_fill_at - first_zero_at;
    }
    0.0
}

/// Collapse the canonical percentile result into the report's nullable field.
fn report_percentile(values: &[f64], quantile: f64) -> Option<f64> {
    match percentile(values, quantile) {
        PercentileResult::Number(value) => Some(value),
        PercentileResult::Null | PercentileResult::Undefined => None,
    }
}

/// Evaluate deterministic causal cases with the actual fill-timing predictor.
pub fn evaluate_fill_timing_cases(
    cases: &[FillTimingEvaluationCase],
) -> FillTimingEvaluationReport {
    let mut cohorts = Vec::new();
    let mut excluded = Vec::new();
    let mut observation_exclusions = Vec::new();
    let mut interval_errors = Vec::new();
    let mut eligible = 0usize;
    let mut covered_ranges = 0usize;
    let mut intersecting_ranges = 0usize;
    let mut ranged_predictions = 0usize;
    let mut false_available_at_fixed_horizon = 0usize;
    let mut true_positive = 0usize;
    let mut true_negative = 0usize;
    let mut false_positive = 0usize;
    let mut false_negative = 0usize;
    // replay each issue-time snapshot independently
    for evaluation_case in cases {
        let causal_observations: Vec<_> = evaluation_case
            .observations
            .iter()
            .filter(|observation| observation.received_at <= evaluation_case.as_of)
            .collect();
        let label_result = derive_capacity_fill_label_result(
            &evaluation_case.observations,
            evaluation_case.projected_departure_at,
        );
        // aggregate raw-row exclusion evidence
        for (reason, count) in &label_result.exclusion_reasons {
            increment_exclusion_count(&mut observation_exclusions, *reason, *count);
        }
        let Some(label) = label_result.label else {
            increment_string_count(&mut excluded, "no-label", 1);
            continue;
        };
        // exclude outcomes without enough coverage to establish a non-event
        if matches!(
            label,
            CapacityFillLabel::Reopened { .. } | CapacityFillLabel::RightCensoredEarly { .. }
        ) {
            increment_string_count(&mut excluded, label.kind(), 1);
            continue;
        }
        let prediction = predict_fill_timing(PredictFillTimingInput {
            arrival_at: evaluation_case.arrival_at,
            as_of: evaluation_case.as_of,
            departure_estimate: evaluation_case.departure_estimate,
            observations: causal_observations,
            projected_departure_at: evaluation_case.projected_departure_at,
        });
        // exclude unavailable issue snapshots
        if prediction.state == FillTimingCapacityState::Unavailable {
            increment_string_count(&mut excluded, "prediction-unavailable", 1);
            continue;
        }
        eligible += 1;
        let cohort = format!(
            "{}:{}",
            evaluation_case.route.as_deref().unwrap_or("unknown-route"),
            evaluation_case
                .daypart
                .as_deref()
                .unwrap_or("unknown-daypart")
        );
        increment_string_count(&mut cohorts, &cohort, 1);
        // score point timing only against an observed interval
        if let (
            Some(fill_at),
            CapacityFillLabel::IntervalCensored {
                first_zero_at,
                last_positive_at,
            },
        ) = (prediction.fill_at, &label)
        {
            interval_errors.push(fill_interval_error_seconds(
                fill_at,
                *last_positive_at,
                *first_zero_at,
            ));
        }
        // score range intersection with the observed interval
        if let (
            Some(fill_range),
            CapacityFillLabel::IntervalCensored {
                first_zero_at,
                last_positive_at,
            },
        ) = (&prediction.fill_range, &label)
        {
            ranged_predictions += 1;
            let earliest = fill_range.earliest.unwrap_or(f64::NEG_INFINITY);
            let latest = fill_range.latest.unwrap_or(f64::INFINITY);
            // count intersecting intervals
            if earliest <= *first_zero_at && latest >= *last_positive_at {
                intersecting_ranges += 1;
            }
            // count complete interval coverage
            if earliest <= *last_positive_at && latest >= *first_zero_at {
                covered_ranges += 1;
            }
        }
        let actual_event = !matches!(label, CapacityFillLabel::NotObservedFull { .. });
        let predicted_event = matches!(
            prediction.state,
            FillTimingCapacityState::AlreadyFull | FillTimingCapacityState::PredictedFullByNow
        ) || prediction
            .fill_at
            .is_some_and(|fill_at| fill_at <= evaluation_case.projected_departure_at);
        // populate the deterministic confusion matrix
        if actual_event && predicted_event {
            true_positive += 1;
        } else if !actual_event && !predicted_event {
            true_negative += 1;
        } else if !actual_event && predicted_event {
            false_positive += 1;
        } else {
            false_negative += 1;
        }
        let observed_full_by_target = match label {
            CapacityFillLabel::IntervalCensored { first_zero_at, .. } => {
                first_zero_at <= evaluation_case.arrival_at
            }
            CapacityFillLabel::AlreadyFullByFirstObservation {
                first_observation_at,
            } => first_observation_at <= evaluation_case.arrival_at,
            CapacityFillLabel::NotObservedFull { .. }
            | CapacityFillLabel::RightCensoredEarly { .. }
            | CapacityFillLabel::Reopened { .. } => false,
        };
        // flag false availability at the fixed arrival horizon
        if prediction.predicted_spaces_at_arrival.unwrap_or(0.0) > 0.0 && observed_full_by_target {
            false_available_at_fixed_horizon += 1;
        }
    }
    let classified = true_positive + true_negative + false_positive + false_negative;
    FillTimingEvaluationReport {
        cohorts,
        eligible,
        event_before_departure: FillTimingEventReport {
            accuracy: rate((true_positive + true_negative) as f64, classified as f64),
            false_negative,
            false_positive,
            precision: rate(
                true_positive as f64,
                (true_positive + false_positive) as f64,
            ),
            recall: rate(
                true_positive as f64,
                (true_positive + false_negative) as f64,
            ),
            true_negative,
            true_positive,
        },
        excluded,
        false_available_at_fixed_horizon,
        interval_error_seconds: FillTimingIntervalErrorReport {
            median: report_percentile(&interval_errors, 0.5),
            p90: report_percentile(&interval_errors, 0.9),
        },
        observation_exclusions,
        predicted_range_coverage: rate(covered_ranges as f64, ranged_predictions as f64),
        predicted_range_intersection: rate(intersecting_ranges as f64, ranged_predictions as f64),
        total: cases.len(),
    }
}

/// Append one finite number or JSON null with ECMAScript number spelling.
fn push_json_number(output: &mut Vec<u8>, value: Option<f64>) {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        output.extend_from_slice(b"null");
        return;
    };
    let number = js_number_text::number_to_string(value)
        .expect("the canonical formatter supports every finite binary64 value");
    output.extend_from_slice(number.as_str().as_bytes());
}

/// Append one insertion-ordered string count object at the requested indentation.
fn push_string_counts(output: &mut Vec<u8>, counts: &[(String, usize)], indent: &[u8]) {
    output.push(b'{');
    // preserve JSON.stringify's empty-object spelling
    if counts.is_empty() {
        output.push(b'}');
        return;
    }
    // render each first-insertion property
    for (index, (key, count)) in counts.iter().enumerate() {
        output.push(b'\n');
        output.extend_from_slice(indent);
        push_json_string(output, key);
        output.extend_from_slice(b": ");
        output.extend_from_slice(count.to_string().as_bytes());
        // separate all but the final property
        if index + 1 != counts.len() {
            output.push(b',');
        }
    }
    output.push(b'\n');
    output.extend_from_slice(&indent[..indent.len() - 2]);
    output.push(b'}');
}

/// Append one insertion-ordered exclusion count object.
fn push_exclusion_counts(
    output: &mut Vec<u8>,
    counts: &[(CapacityObservationExclusionReason, usize)],
    indent: &[u8],
) {
    output.push(b'{');
    // preserve JSON.stringify's empty-object spelling
    if counts.is_empty() {
        output.push(b'}');
        return;
    }
    // render each first-insertion property
    for (index, (reason, count)) in counts.iter().enumerate() {
        output.push(b'\n');
        output.extend_from_slice(indent);
        push_json_string(output, reason.as_str());
        output.extend_from_slice(b": ");
        output.extend_from_slice(count.to_string().as_bytes());
        // separate all but the final property
        if index + 1 != counts.len() {
            output.push(b',');
        }
    }
    output.push(b'\n');
    output.extend_from_slice(&indent[..indent.len() - 2]);
    output.push(b'}');
}

/// Render the exact pretty JSON bytes emitted by the fixture backtest script.
pub fn render_fill_timing_evaluation_report(report: &FillTimingEvaluationReport) -> Vec<u8> {
    let mut output = Vec::new();
    output.extend_from_slice(b"{\n  \"cohorts\": ");
    push_string_counts(&mut output, &report.cohorts, b"    ");
    output.extend_from_slice(b",\n  \"eligible\": ");
    output.extend_from_slice(report.eligible.to_string().as_bytes());
    output.extend_from_slice(b",\n  \"eventBeforeDeparture\": {\n    \"accuracy\": ");
    push_json_number(&mut output, report.event_before_departure.accuracy);
    output.extend_from_slice(b",\n    \"falseNegative\": ");
    output.extend_from_slice(
        report
            .event_before_departure
            .false_negative
            .to_string()
            .as_bytes(),
    );
    output.extend_from_slice(b",\n    \"falsePositive\": ");
    output.extend_from_slice(
        report
            .event_before_departure
            .false_positive
            .to_string()
            .as_bytes(),
    );
    output.extend_from_slice(b",\n    \"precision\": ");
    push_json_number(&mut output, report.event_before_departure.precision);
    output.extend_from_slice(b",\n    \"recall\": ");
    push_json_number(&mut output, report.event_before_departure.recall);
    output.extend_from_slice(b",\n    \"trueNegative\": ");
    output.extend_from_slice(
        report
            .event_before_departure
            .true_negative
            .to_string()
            .as_bytes(),
    );
    output.extend_from_slice(b",\n    \"truePositive\": ");
    output.extend_from_slice(
        report
            .event_before_departure
            .true_positive
            .to_string()
            .as_bytes(),
    );
    output.extend_from_slice(b"\n  },\n  \"excluded\": ");
    push_string_counts(&mut output, &report.excluded, b"    ");
    output.extend_from_slice(b",\n  \"falseAvailableAtFixedHorizon\": ");
    output.extend_from_slice(
        report
            .false_available_at_fixed_horizon
            .to_string()
            .as_bytes(),
    );
    output.extend_from_slice(b",\n  \"intervalErrorSeconds\": {\n    \"median\": ");
    push_json_number(&mut output, report.interval_error_seconds.median);
    output.extend_from_slice(b",\n    \"p90\": ");
    push_json_number(&mut output, report.interval_error_seconds.p90);
    output.extend_from_slice(
        b"\n  },\n  \"modelVersion\": \"fill-linear-v1\",\n  \"observationExclusions\": ",
    );
    push_exclusion_counts(&mut output, &report.observation_exclusions, b"    ");
    output.extend_from_slice(b",\n  \"predictedRangeCoverage\": ");
    push_json_number(&mut output, report.predicted_range_coverage);
    output.extend_from_slice(b",\n  \"predictedRangeIntersection\": ");
    push_json_number(&mut output, report.predicted_range_intersection);
    output.extend_from_slice(b",\n  \"total\": ");
    output.extend_from_slice(report.total.to_string().as_bytes());
    output.extend_from_slice(b",\n  \"validationClaim\": \"deterministic-baseline-only\"\n}\n");
    output
}

/// preserve the direct fixture path's original lexical resolution owner
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FillTimingFixturePath<'a> {
    RelativeToScript(&'static str),
    RelativeToWorkingDirectory(&'a str),
}

/// retain the source JSON array guard separately from typed case projection
pub enum FillTimingFixtureValue {
    Cases(Vec<FillTimingEvaluationCase>),
    NonArray,
}

/// bind only the fixture-file and console effects, never a live observation store
pub trait FillTimingBacktestEffects {
    type Error;

    /// resolve the exact source path and read/parse the supplied UTF-8 fixture
    fn read_fixture(
        &mut self,
        path: FillTimingFixturePath<'_>,
    ) -> Result<FillTimingFixtureValue, Self::Error>;

    /// emit the complete deterministic fixture-only report
    fn emit_report(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;
}

/// preserve the original array bound refusal and separate held effect errors
#[derive(Debug, PartialEq)]
pub enum FillTimingBacktestError<E> {
    Read(E),
    InvalidFixtureArray,
    Output(E),
}

impl<E> FillTimingBacktestError<E> {
    /// expose the source's fixed diagnostic for a non-array or oversized fixture
    pub const fn source_diagnostic(&self) -> Option<&'static str> {
        match self {
            Self::InvalidFixtureArray => {
                Some("Fill timing fixture must be an array of at most 10000 cases")
            }
            _ => None,
        }
    }
}

/// execute the exact script's argv[3], array guard, evaluation and output ordering
pub fn run_fill_timing_backtest<E: FillTimingBacktestEffects>(
    argv: &[String],
    effects: &mut E,
) -> Result<FillTimingEvaluationReport, FillTimingBacktestError<E::Error>> {
    let path = match argv.get(3).filter(|value| !value.is_empty()) {
        Some(path) => FillTimingFixturePath::RelativeToWorkingDirectory(path),
        None => FillTimingFixturePath::RelativeToScript(
            "../../tests/fixtures/fill-timing-backtest.json",
        ),
    };
    let fixture = effects
        .read_fixture(path)
        .map_err(FillTimingBacktestError::Read)?;
    // only the source's bounded fixture array is admitted to the deterministic evaluator
    let FillTimingFixtureValue::Cases(cases) = fixture else {
        return Err(FillTimingBacktestError::InvalidFixtureArray);
    };
    if cases.len() > 10_000 {
        return Err(FillTimingBacktestError::InvalidFixtureArray);
    }
    let report = evaluate_fill_timing_cases(&cases);
    effects
        .emit_report(&render_fill_timing_evaluation_report(&report))
        .map_err(FillTimingBacktestError::Output)?;
    Ok(report)
}

#[cfg(test)]
#[path = "fill_timing_evaluation_tests.rs"]
mod tests;
