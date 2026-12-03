//! Exact dependency-free observability calculations from the shared TypeScript authority.

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

use crate::contract::generated_observability::{
    AvailabilityInput, AvailabilityResult, OperationLagInput, OperationLagOutcome,
    OperationLagReason, OperationLagResult, OperationLagStatus, SourceAgeInput, SourceAgeResult,
    SourceAgeUnavailableOutcome, SourceTimestamp,
};

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Hold the original JavaScript Date.parse authority without substituting a Rust parser.
pub trait ObservabilityDateParse {
    /// Return the exact Date.parse numeric observation, including NaN for invalid input.
    fn date_parse_milliseconds(&mut self, value: &str) -> f64;
}

/// Preserve the TypeScript percentile runtime's number, null and reachable undefined results.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PercentileResult {
    Number(f64),
    Null,
    Undefined,
}

/// Identify the three exact TypeScript availability exceptions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AvailabilityError {
    CountsMustBeNonNegativeIntegers,
    ExclusionsExceedScheduledAttempts,
    CountsAreInconsistent,
}

impl AvailabilityError {
    /// Return the exact TypeScript Error message.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CountsMustBeNonNegativeIntegers => {
                "Availability counts must be non-negative integers"
            }
            Self::ExclusionsExceedScheduledAttempts => {
                "Availability exclusions exceed scheduled attempts"
            }
            Self::CountsAreInconsistent => "Availability counts are inconsistent",
        }
    }
}

/// Match Number.isSafeInteger plus the source nonnegative comparison.
fn is_non_negative_integer(value: f64) -> bool {
    value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER
}

/// Match Math.max(0, value), including canonical positive zero and NaN.
fn math_max_zero(value: f64) -> f64 {
    // preserve the JavaScript NaN result
    if value.is_nan() {
        return f64::NAN;
    }
    // retain positive values and replace both signed nonpositive zeros
    if value > 0.0 { value } else { 0.0 }
}

/// Apply the source null empty-trim and finite Date.parse boundary.
fn timestamp<P: ObservabilityDateParse>(parser: &mut P, value: Option<&str>) -> Option<f64> {
    let value = value?;
    // JavaScript trim recognizes more whitespace than Rust trim
    if value
        .trim_matches(js_whitespace::is_js_whitespace)
        .is_empty()
    {
        return None;
    }
    let parsed = parser.date_parse_milliseconds(value);
    // Date.parse invalidity and nonfinite port observations collapse to null
    if parsed.is_finite() {
        Some(parsed)
    } else {
        None
    }
}

/// Match the source nearest-rank percentile over finite values.
pub fn percentile(values: &[f64], quantile: f64) -> PercentileResult {
    // the source range guard precedes element validation
    if values.is_empty()
        || quantile.partial_cmp(&0.0) == Some(core::cmp::Ordering::Less)
        || quantile.partial_cmp(&1.0) == Some(core::cmp::Ordering::Greater)
    {
        return PercentileResult::Null;
    }
    // any nonfinite array member returns null before the NaN-quantile bug
    if values.iter().any(|value| !value.is_finite()) {
        return PercentileResult::Null;
    }
    let mut sorted = values.to_vec();
    // stable partial ordering preserves the source comparator's signed-zero equality
    sorted.sort_by(|left, right| {
        left.partial_cmp(right)
            .expect("validated finite percentile values must compare")
    });
    // Math.ceil(NaN) indexes the JavaScript array through the string property NaN
    if quantile.is_nan() {
        return PercentileResult::Undefined;
    }
    let rank = (quantile * sorted.len() as f64).ceil() - 1.0;
    let index = if rank > 0.0 { rank as usize } else { 0 };
    PercentileResult::Number(sorted[index])
}

/// Match the source safe-integer rate guard and floating division.
pub fn rate(numerator: f64, denominator: f64) -> Option<f64> {
    // reject each exact invalid source condition before division
    if !is_non_negative_integer(numerator)
        || !is_non_negative_integer(denominator)
        || numerator > denominator
        || denominator == 0.0
    {
        return None;
    }
    Some(numerator / denominator)
}

/// Match the source availability exclusions coverage and reportability rules.
pub fn calculate_availability(
    input: AvailabilityInput,
) -> Result<AvailabilityResult, AvailabilityError> {
    let evidenced_monitor_outage_attempts = input.evidenced_monitor_outage_attempts.unwrap_or(0.0);
    let planned_maintenance_attempts = input.planned_maintenance_attempts.unwrap_or(0.0);
    let counts = [
        evidenced_monitor_outage_attempts,
        input.observed_attempts,
        planned_maintenance_attempts,
        input.scheduled_attempts,
        input.successful_attempts,
    ];
    // validate all destructured counts after applying undefined defaults
    if counts.iter().any(|value| !is_non_negative_integer(*value)) {
        return Err(AvailabilityError::CountsMustBeNonNegativeIntegers);
    }
    // preserve source addition order before the exclusion comparison
    if planned_maintenance_attempts + evidenced_monitor_outage_attempts > input.scheduled_attempts {
        return Err(AvailabilityError::ExclusionsExceedScheduledAttempts);
    }
    let denominator = math_max_zero(
        input.scheduled_attempts - planned_maintenance_attempts - evidenced_monitor_outage_attempts,
    );
    // validate observed and successful nesting against the adjusted denominator
    if input.observed_attempts > denominator || input.successful_attempts > input.observed_attempts
    {
        return Err(AvailabilityError::CountsAreInconsistent);
    }
    let missing_attempts = denominator - input.observed_attempts;
    let coverage = rate(input.observed_attempts, denominator);
    Ok(AvailabilityResult {
        availability: rate(input.successful_attempts, denominator),
        coverage,
        denominator,
        missing_attempts,
        reportable: coverage.is_some_and(|value| value >= 0.95),
        successful_attempts: input.successful_attempts,
    })
}

/// Match retrieval-first source age evaluation through the held Date.parse port.
pub fn calculate_source_age<P: ObservabilityDateParse>(
    parser: &mut P,
    input: &SourceAgeInput,
) -> SourceAgeResult {
    let retrieval_time = timestamp(parser, Some(&input.retrieved_at));
    // invalid retrieval wins over unavailable source input
    let Some(retrieval_time) = retrieval_time else {
        return SourceAgeResult::Null {
            outcome: SourceAgeUnavailableOutcome::Invalid,
        };
    };
    let source_timestamp = match &input.source_timestamp {
        SourceTimestamp::String(value) => value.as_str(),
        SourceTimestamp::Null | SourceTimestamp::Undefined => {
            return SourceAgeResult::Null {
                outcome: SourceAgeUnavailableOutcome::Unavailable,
            };
        }
    };
    let source_time = timestamp(parser, Some(source_timestamp));
    // invalid source values remain distinct from missing values
    let Some(source_time) = source_time else {
        return SourceAgeResult::Null {
            outcome: SourceAgeUnavailableOutcome::Invalid,
        };
    };
    // future provider observations never produce a negative source age
    if source_time > retrieval_time {
        return SourceAgeResult::Null {
            outcome: SourceAgeUnavailableOutcome::Future,
        };
    }
    SourceAgeResult::Valid {
        age_ms: retrieval_time - source_time,
    }
}

/// Match operation lag branch order through the held Date.parse port.
pub fn calculate_operation_lag<P: ObservabilityDateParse>(
    parser: &mut P,
    input: &OperationLagInput,
    now: &str,
) -> OperationLagResult {
    let now_time = timestamp(parser, Some(now));
    // invalid now or cadence returns before reading any status timestamps
    let Some(now_time) =
        now_time.filter(|_| input.cadence_ms.is_finite() && input.cadence_ms > 0.0)
    else {
        return OperationLagResult {
            lag_ms: None,
            outcome: OperationLagOutcome::Stale,
            reason: Some(OperationLagReason::InvalidStatusTime),
        };
    };
    let started_at = timestamp(parser, input.started_at.as_deref());
    let ended_at = timestamp(parser, input.ended_at.as_deref());
    let lease_expires_at = timestamp(parser, input.lease_expires_at.as_deref());

    // a never-started idle operation is the only never-run state
    if input.status == OperationLagStatus::Idle && started_at.is_none() && ended_at.is_none() {
        return OperationLagResult {
            lag_ms: None,
            outcome: OperationLagOutcome::NeverRun,
            reason: None,
        };
    }
    // running operations use start and lease state before ended state
    if input.status == OperationLagStatus::Running {
        let Some(started_at) = started_at else {
            return OperationLagResult {
                lag_ms: None,
                outcome: OperationLagOutcome::Stale,
                reason: Some(OperationLagReason::InvalidStatusTime),
            };
        };
        let Some(lease_expires_at) = lease_expires_at else {
            return OperationLagResult {
                lag_ms: Some(now_time - started_at),
                outcome: OperationLagOutcome::Stale,
                reason: Some(OperationLagReason::MissingLease),
            };
        };
        // an exactly expired lease is stale and retains an unclamped lag
        if lease_expires_at <= now_time {
            return OperationLagResult {
                lag_ms: Some(now_time - started_at),
                outcome: OperationLagOutcome::Stale,
                reason: Some(OperationLagReason::ExpiredLease),
            };
        }
        return OperationLagResult {
            lag_ms: Some(math_max_zero(now_time - started_at)),
            outcome: OperationLagOutcome::Running,
            reason: None,
        };
    }
    // completed statuses require an ended time no later than now
    let Some(ended_at) = ended_at.filter(|ended_at| *ended_at <= now_time) else {
        return OperationLagResult {
            lag_ms: None,
            outcome: OperationLagOutcome::Stale,
            reason: Some(OperationLagReason::InvalidStatusTime),
        };
    };
    let lag_ms = now_time - ended_at;
    // failed status preserves its terminal outcome without cadence comparison
    if input.status == OperationLagStatus::Failed {
        return OperationLagResult {
            lag_ms: Some(lag_ms),
            outcome: OperationLagOutcome::Failed,
            reason: None,
        };
    }
    // succeeded status becomes overdue only beyond the strict cadence boundary
    if input.status == OperationLagStatus::Succeeded {
        return OperationLagResult {
            lag_ms: Some(lag_ms),
            outcome: if lag_ms > input.cadence_ms {
                OperationLagOutcome::Overdue
            } else {
                OperationLagOutcome::Succeeded
            },
            reason: None,
        };
    }
    OperationLagResult {
        lag_ms: Some(lag_ms),
        outcome: OperationLagOutcome::Stale,
        reason: Some(OperationLagReason::InvalidStatusTime),
    }
}

#[cfg(test)]
#[path = "observability_tests.rs"]
mod tests;
