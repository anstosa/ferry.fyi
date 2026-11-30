use super::*;
use crate::contract::generated_observability::{SourceAgeOutcome, SourceTimestamp};

const NOW: &str = "2026-11-25T12:00:00.000Z";
const ORACLE_BEGIN: &str = "observability oracle begin";
const ORACLE_END: &str = "observability oracle end";

#[derive(Default)]
struct ObservedDateParse {
    calls: Vec<String>,
}

impl ObservabilityDateParse for ObservedDateParse {
    /// return fixed actual Date.parse observations for the closed source cases
    fn date_parse_milliseconds(&mut self, value: &str) -> f64 {
        self.calls.push(value.to_owned());
        match value {
            "2026-11-25T12:00:00.000Z" => 1_795_608_000_000.0,
            "2026-11-25T11:59:00.000Z" => 1_795_607_940_000.0,
            "2026-11-25T12:00:00.001Z" => 1_795_608_000_001.0,
            "2026-11-25T11:59:30.000Z" => 1_795_607_970_000.0,
            "2026-11-25T12:01:00.000Z" => 1_795_608_060_000.0,
            "2026-11-25T12:00:01.000Z" => 1_795_608_001_000.0,
            "2026-11-25T11:58:59.999Z" => 1_795_607_939_999.0,
            "2026-11-25" => 1_795_564_800_000.0,
            "2026-11-24" => 1_795_478_400_000.0,
            "not-a-date" => f64::NAN,
            _ => panic!("unobserved Date.parse fixture {value:?}"),
        }
    }
}

/// encode one JavaScript-compatible number token
fn number(value: f64) -> String {
    // preserve NaN and infinities without JSON collapse
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    // retain signed zero separately from ordinary zero
    if value == 0.0 && value.is_sign_negative() {
        return "-0".to_owned();
    }
    value.to_string()
}

/// encode one nullable number token
fn nullable(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), number)
}

/// encode one percentile result token
fn percentile_token(value: PercentileResult) -> String {
    match value {
        PercentileResult::Number(value) => number(value),
        PercentileResult::Null => "null".to_owned(),
        PercentileResult::Undefined => "undefined".to_owned(),
    }
}

/// build one availability input with source defaults absent
fn availability(observed: f64, scheduled: f64, successful: f64) -> AvailabilityInput {
    AvailabilityInput {
        evidenced_monitor_outage_attempts: None,
        observed_attempts: observed,
        planned_maintenance_attempts: None,
        scheduled_attempts: scheduled,
        successful_attempts: successful,
    }
}

/// encode one availability result or exact error
fn availability_token(value: Result<AvailabilityResult, AvailabilityError>) -> String {
    match value {
        Ok(result) => format!(
            "{{availability:{},coverage:{},denominator:{},missingAttempts:{},reportable:{},successfulAttempts:{}}}",
            nullable(result.availability),
            nullable(result.coverage),
            number(result.denominator),
            number(result.missing_attempts),
            result.reportable,
            number(result.successful_attempts),
        ),
        Err(error) => format!("error:\"{}\"", error.as_str()),
    }
}

/// encode one source age result in canonical property order
fn source_age_token(value: SourceAgeResult) -> String {
    format!(
        "{{ageMs:{},outcome:\"{}\"}}",
        nullable(value.age_ms()),
        value.outcome().as_str(),
    )
}

/// build one source age input
fn source_age(retrieved_at: &str, source_timestamp: SourceTimestamp) -> SourceAgeInput {
    SourceAgeInput {
        retrieved_at: retrieved_at.to_owned(),
        source_timestamp,
    }
}

/// build the canonical succeeded operation fixture
fn operation() -> OperationLagInput {
    OperationLagInput {
        cadence_ms: 60_000.0,
        ended_at: Some("2026-11-25T11:59:30.000Z".to_owned()),
        lease_expires_at: Some("2026-11-25T12:01:00.000Z".to_owned()),
        started_at: Some("2026-11-25T11:59:00.000Z".to_owned()),
        status: OperationLagStatus::Succeeded,
    }
}

/// encode one operation result with optional reason omission
fn operation_token(value: OperationLagResult) -> String {
    let reason = value.reason.map_or_else(String::new, |reason| {
        format!(",reason:\"{}\"", reason.as_str())
    });
    format!(
        "{{lagMs:{},outcome:\"{}\"{reason}}}",
        nullable(value.lag_ms),
        value.outcome.as_str(),
    )
}

/// append one named protocol result
fn row(lines: &mut Vec<String>, name: &str, value: String) {
    lines.push(format!("{name}\t{value}"));
}

/// produce the exact source differential protocol
fn oracle_protocol() -> String {
    let mut lines = Vec::new();
    // nearest-rank percentile and reachable undefined behavior
    row(
        &mut lines,
        "percentile-empty",
        percentile_token(percentile(&[], 0.5)),
    );
    row(
        &mut lines,
        "percentile-zero",
        percentile_token(percentile(&[3.0, 1.0, 2.0], 0.0)),
    );
    row(
        &mut lines,
        "percentile-middle",
        percentile_token(percentile(&[3.0, 1.0, 2.0], 0.5)),
    );
    row(
        &mut lines,
        "percentile-one",
        percentile_token(percentile(&[3.0, 1.0, 2.0], 1.0)),
    );
    row(
        &mut lines,
        "percentile-nan-quantile",
        percentile_token(percentile(&[3.0, 1.0, 2.0], f64::NAN)),
    );
    row(
        &mut lines,
        "percentile-infinite-quantile",
        percentile_token(percentile(&[3.0, 1.0, 2.0], f64::INFINITY)),
    );
    row(
        &mut lines,
        "percentile-nan-value",
        percentile_token(percentile(&[1.0, f64::NAN], 0.5)),
    );
    row(
        &mut lines,
        "percentile-infinite-value",
        percentile_token(percentile(&[1.0, f64::INFINITY], 0.5)),
    );
    row(
        &mut lines,
        "percentile-signed-zero",
        percentile_token(percentile(&[-0.0, 0.0], 0.0)),
    );

    // safe-integer rate validation and signed-zero division
    let rate_cases = [
        ("rate-half", rate(1.0, 2.0)),
        ("rate-signed-zero", rate(-0.0, 2.0)),
        ("rate-zero-denominator", rate(0.0, -0.0)),
        ("rate-negative", rate(-1.0, 2.0)),
        ("rate-fraction", rate(0.5, 2.0)),
        ("rate-nan", rate(f64::NAN, 2.0)),
        ("rate-infinite", rate(1.0, f64::INFINITY)),
        ("rate-unsafe", rate(1.0, 9_007_199_254_740_992.0)),
        ("rate-reversed", rate(3.0, 2.0)),
        (
            "rate-safe-boundary",
            rate(9_007_199_254_740_991.0, 9_007_199_254_740_991.0),
        ),
    ];
    // preserve fixture order exactly
    for (name, result) in rate_cases {
        row(&mut lines, name, nullable(result));
    }

    // availability results and each exact exception class
    row(
        &mut lines,
        "availability-reportable",
        availability_token(calculate_availability(availability(95.0, 100.0, 90.0))),
    );
    row(
        &mut lines,
        "availability-exclusions",
        availability_token(calculate_availability(AvailabilityInput {
            evidenced_monitor_outage_attempts: Some(5.0),
            observed_attempts: 80.0,
            planned_maintenance_attempts: Some(10.0),
            scheduled_attempts: 100.0,
            successful_attempts: 79.0,
        })),
    );
    row(
        &mut lines,
        "availability-empty",
        availability_token(calculate_availability(availability(0.0, 0.0, -0.0))),
    );
    row(
        &mut lines,
        "availability-invalid-count",
        availability_token(calculate_availability(availability(1.5, 2.0, 1.0))),
    );
    row(
        &mut lines,
        "availability-exclusions-error",
        availability_token(calculate_availability(AvailabilityInput {
            evidenced_monitor_outage_attempts: Some(2.0),
            observed_attempts: 0.0,
            planned_maintenance_attempts: Some(1.0),
            scheduled_attempts: 2.0,
            successful_attempts: 0.0,
        })),
    );
    row(
        &mut lines,
        "availability-inconsistent",
        availability_token(calculate_availability(availability(3.0, 2.0, 1.0))),
    );

    let mut parser = ObservedDateParse::default();
    // source age ordering nullish and Date.parse breadth
    let source_cases = [
        (
            "source-age-valid",
            source_age(
                NOW,
                SourceTimestamp::String("2026-11-25T11:59:00.000Z".to_owned()),
            ),
        ),
        (
            "source-age-future",
            source_age(
                NOW,
                SourceTimestamp::String("2026-11-25T12:00:00.001Z".to_owned()),
            ),
        ),
        (
            "source-age-invalid-retrieval",
            source_age("not-a-date", SourceTimestamp::Null),
        ),
        ("source-age-null", source_age(NOW, SourceTimestamp::Null)),
        (
            "source-age-undefined",
            source_age(NOW, SourceTimestamp::Undefined),
        ),
        (
            "source-age-invalid-source",
            source_age(NOW, SourceTimestamp::String("not-a-date".to_owned())),
        ),
        (
            "source-age-js-whitespace",
            source_age("\u{feff}", SourceTimestamp::String(NOW.to_owned())),
        ),
        (
            "source-age-date-only",
            source_age(
                "2026-11-25",
                SourceTimestamp::String("2026-11-24".to_owned()),
            ),
        ),
    ];
    // evaluate each source fixture through one held parser
    for (name, input) in source_cases {
        let result = calculate_source_age(&mut parser, &input);
        row(&mut lines, name, source_age_token(result));
    }

    // operation lag validation status and strict cadence branches
    let mut input = operation();
    row(
        &mut lines,
        "operation-invalid-now",
        operation_token(calculate_operation_lag(&mut parser, &input, "not-a-date")),
    );
    input.cadence_ms = 0.0;
    row(
        &mut lines,
        "operation-zero-cadence",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input.cadence_ms = f64::NAN;
    row(
        &mut lines,
        "operation-nan-cadence",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.ended_at = None;
    input.lease_expires_at = None;
    input.started_at = None;
    input.status = OperationLagStatus::Idle;
    row(
        &mut lines,
        "operation-idle-never-run",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.started_at = None;
    input.status = OperationLagStatus::Running;
    row(
        &mut lines,
        "operation-running-no-start",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.lease_expires_at = None;
    input.started_at = Some("2026-11-25T12:00:01.000Z".to_owned());
    input.status = OperationLagStatus::Running;
    row(
        &mut lines,
        "operation-running-no-lease",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input.lease_expires_at = Some(NOW.to_owned());
    row(
        &mut lines,
        "operation-running-expired",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input.lease_expires_at = Some("2026-11-25T12:01:00.000Z".to_owned());
    row(
        &mut lines,
        "operation-running-future-start",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.ended_at = Some("2026-11-25T12:00:01.000Z".to_owned());
    row(
        &mut lines,
        "operation-future-end",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.status = OperationLagStatus::Failed;
    row(
        &mut lines,
        "operation-failed",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.ended_at = Some("2026-11-25T11:59:00.000Z".to_owned());
    row(
        &mut lines,
        "operation-succeeded-boundary",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input.ended_at = Some("2026-11-25T11:58:59.999Z".to_owned());
    row(
        &mut lines,
        "operation-overdue",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    input = operation();
    input.status = OperationLagStatus::Idle;
    row(
        &mut lines,
        "operation-idle-with-end",
        operation_token(calculate_operation_lag(&mut parser, &input, NOW)),
    );
    lines.join("\n")
}

/// hold percentile and rate finite safe-integer edge behavior
#[test]
fn percentile_and_rate_match_javascript_edges() {
    assert_eq!(
        percentile(&[3.0, 1.0, 2.0], 0.5),
        PercentileResult::Number(2.0)
    );
    assert_eq!(percentile(&[1.0], f64::NAN), PercentileResult::Undefined);
    assert_eq!(percentile(&[f64::NAN], f64::NAN), PercentileResult::Null);
    assert_eq!(
        rate(-0.0, 2.0).map(f64::to_bits),
        Some((-0.0_f64).to_bits())
    );
    assert_eq!(rate(1.0, 9_007_199_254_740_992.0), None);
}

/// hold availability defaults exclusion order and exact errors
#[test]
fn availability_matches_source_guards() {
    let report = calculate_availability(availability(95.0, 100.0, 90.0))
        .expect("valid availability fixture");
    assert_eq!(report.coverage, Some(0.95));
    assert!(report.reportable);
    assert_eq!(
        calculate_availability(availability(1.5, 2.0, 1.0)),
        Err(AvailabilityError::CountsMustBeNonNegativeIntegers)
    );
    assert_eq!(
        calculate_availability(availability(3.0, 2.0, 1.0)),
        Err(AvailabilityError::CountsAreInconsistent)
    );
}

/// hold source retrieval priority nullish distinction and parser custody
#[test]
fn source_age_preserves_date_parse_order() {
    let mut parser = ObservedDateParse::default();
    let invalid = source_age("not-a-date", SourceTimestamp::Null);
    assert_eq!(
        calculate_source_age(&mut parser, &invalid).outcome(),
        SourceAgeOutcome::Invalid
    );
    assert_eq!(parser.calls, ["not-a-date"]);

    parser.calls.clear();
    let unavailable = source_age(NOW, SourceTimestamp::Undefined);
    assert_eq!(
        calculate_source_age(&mut parser, &unavailable).outcome(),
        SourceAgeOutcome::Unavailable
    );
    assert_eq!(parser.calls, [NOW]);
}

/// hold status timestamp reads before operation branch selection
#[test]
fn operation_lag_preserves_date_parse_order() {
    let mut parser = ObservedDateParse::default();
    let mut input = operation();
    input.started_at = None;
    input.status = OperationLagStatus::Running;
    let result = calculate_operation_lag(&mut parser, &input, NOW);
    assert_eq!(result.reason, Some(OperationLagReason::InvalidStatusTime));
    assert_eq!(
        parser.calls,
        [NOW, "2026-11-25T11:59:30.000Z", "2026-11-25T12:01:00.000Z"]
    );

    parser.calls.clear();
    input = operation();
    input.cadence_ms = 0.0;
    let _ = calculate_operation_lag(&mut parser, &input, NOW);
    assert_eq!(parser.calls, [NOW]);
}

/// hold generated enum wire contacts and source union accessors
#[test]
fn generated_contract_preserves_wire_literals() {
    assert_eq!(
        OperationLagOutcome::parse("never-run"),
        Some(OperationLagOutcome::NeverRun)
    );
    assert_eq!(OperationLagStatus::parse("paused"), None);
    assert_eq!(
        SourceAgeResult::Null {
            outcome: SourceAgeUnavailableOutcome::Future,
        }
        .outcome(),
        SourceAgeOutcome::Future
    );
}

/// emit and self-check the closed actual-source oracle vectors
#[test]
fn closed_oracle_vectors() {
    let protocol = oracle_protocol();
    assert_eq!(protocol.lines().count(), 46);
    // emit only for the isolated differential checker
    if std::env::var_os("OBSERVABILITY_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}\n{protocol}\n{ORACLE_END}");
    }
}
