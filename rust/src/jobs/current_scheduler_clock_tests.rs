use super::super::current_scheduler_registrations::{
    GoogleMonitoringRegistrationConfig, RegistrationTiming, SchedulerProcessRole,
    current_scheduler_registrations,
};
use super::*;

const INVOCATION_SOURCE: &str =
    include_str!("../../../node_modules/node-schedule/lib/Invocation.js");
const NODE_ORACLE: &str = include_str!("current_scheduler_clock_node_oracle.cjs");
const ORACLE_BEGIN: &str = "current scheduler clock oracle begin";
const ORACLE_END: &str = "current scheduler clock oracle end";
const ACTUAL_BASE_MS: i64 = 1_782_864_000_123;
const ACTUAL_HORIZON_MS: i64 = 1_783_036_800_000;
const FALL_TRANSITION_MS: i64 = 1_793_523_600_000;
const FALL_HORIZON_MS: i64 = 1_793_620_800_000;
const SPRING_TRANSITION_MS: i64 = 1_772_964_000_000;
const SPRING_HORIZON_MS: i64 = 1_773_144_000_000;

#[derive(Clone)]
struct OffsetEvidence {
    initial_offset_minutes: i32,
    transitions: Vec<(i64, i32)>,
}

struct FixtureOffsetPort {
    pacific: OffsetEvidence,
    server_local: OffsetEvidence,
    requests: Vec<SchedulerOffsetSpanRequest>,
}

impl FixtureOffsetPort {
    /// Construct fixed July evidence with a non-Pacific server-local offset.
    fn july() -> Self {
        Self {
            pacific: OffsetEvidence {
                initial_offset_minutes: -420,
                transitions: vec![],
            },
            server_local: OffsetEvidence {
                initial_offset_minutes: 345,
                transitions: vec![],
            },
            requests: vec![],
        }
    }

    /// Construct one Pacific transition fixture while retaining explicit server-local evidence.
    fn pacific_transition(at_utc_ms: i64, before: i32, after: i32) -> Self {
        Self {
            pacific: OffsetEvidence {
                initial_offset_minutes: before,
                transitions: vec![(at_utc_ms, after)],
            },
            server_local: OffsetEvidence {
                initial_offset_minutes: 345,
                transitions: vec![],
            },
            requests: vec![],
        }
    }
}

impl SchedulerOffsetSpanPort for FixtureOffsetPort {
    type Error = &'static str;

    /// Clip reviewed fixture transitions to the exact requested UTC horizon.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        self.requests.push(request);
        let evidence = match request.time_zone {
            TimeZone::AmericaLosAngeles => &self.pacific,
            TimeZone::ServerLocal => &self.server_local,
        };
        let mut offset_minutes = evidence.initial_offset_minutes;
        // apply every transition already in force at the requested start
        for &(transition_ms, next_offset) in &evidence.transitions {
            if transition_ms <= request.start_utc_ms {
                offset_minutes = next_offset;
            }
        }
        let mut spans = Vec::new();
        let mut start_utc_ms = request.start_utc_ms;
        // retain only chronological transitions strictly inside the requested horizon
        for &(transition_ms, next_offset) in &evidence.transitions {
            if transition_ms <= request.start_utc_ms || transition_ms >= request.end_utc_ms {
                continue;
            }
            spans.push(SchedulerUtcOffsetSpan {
                start_utc_ms,
                end_utc_ms: transition_ms,
                offset_minutes,
            });
            start_utc_ms = transition_ms;
            offset_minutes = next_offset;
        }
        spans.push(SchedulerUtcOffsetSpan {
            start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes,
        });
        Ok(spans)
    }
}

/// Construct the exact all-configured Google registration condition.
const fn configured_google() -> GoogleMonitoringRegistrationConfig<'static> {
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: Some("project"),
        workload_identity_provider: Some("provider"),
        aws_region: Some("region"),
    }
}

/// Return the current recurring registrations for one actual startup branch.
fn scheduled_registrations(
    role: SchedulerProcessRole,
) -> Vec<(&'static str, CalendarRegistration)> {
    current_scheduler_registrations(role, configured_google())
        .into_iter()
        .filter_map(|registration| match registration.timing {
            RegistrationTiming::Scheduled(cadence) => Some((registration.name, cadence)),
            RegistrationTiming::Immediate | RegistrationTiming::Deferred { .. } => None,
        })
        .collect()
}

/// Encode every actual current scheduled cadence against the fixed July evidence.
fn actual_branch_lines(name: &str, role: SchedulerProcessRole) -> Vec<String> {
    let mut port = FixtureOffsetPort::july();
    scheduled_registrations(role)
        .into_iter()
        .enumerate()
        .map(|(index, (registration_name, cadence))| {
            let due =
                next_scheduled_invocation(cadence, ACTUAL_BASE_MS, ACTUAL_HORIZON_MS, &mut port)
                    .unwrap();
            format!("{name}|{index}|{registration_name}|{due}")
        })
        .collect()
}

/// Construct one direct test cadence.
const fn cadence(
    hour: Option<u8>,
    minute: SchedulerMinute,
    second: u8,
    time_zone: TimeZone,
) -> CalendarRegistration {
    CalendarRegistration {
        hour,
        minute,
        second,
        time_zone,
    }
}

/// Produce actual-spec, cutoff and DST observations in stable order.
fn oracle_lines() -> Vec<String> {
    let mut lines = actual_branch_lines("actual-passive", SchedulerProcessRole::PassiveWeb);
    lines.extend(actual_branch_lines(
        "actual-owner",
        SchedulerProcessRole::SchedulerOwner,
    ));

    let every_minute = cadence(None, SchedulerMinute::Any, 0, TimeZone::ServerLocal);
    let mut exact_port = FixtureOffsetPort::july();
    let exact = next_scheduled_invocation(
        every_minute,
        1_782_864_000_000,
        ACTUAL_HORIZON_MS,
        &mut exact_port,
    )
    .unwrap();
    lines.push(format!("exact-equality|{exact}"));
    let subsecond = next_scheduled_invocation(
        every_minute,
        1_782_864_059_800,
        ACTUAL_HORIZON_MS,
        &mut exact_port,
    )
    .unwrap();
    lines.push(format!("subsecond|{subsecond}"));

    let fall_cadence = cadence(
        Some(1),
        SchedulerMinute::Exact(0),
        0,
        TimeZone::AmericaLosAngeles,
    );
    let mut fall_port = FixtureOffsetPort::pacific_transition(FALL_TRANSITION_MS, -420, -480);
    let fall = next_scheduled_invocation(
        fall_cadence,
        1_793_523_599_800,
        FALL_HORIZON_MS,
        &mut fall_port,
    )
    .unwrap();
    lines.push(format!("fall-repeated|{fall}"));
    let fall_between = next_scheduled_invocation(
        fall_cadence,
        1_793_521_800_000,
        FALL_HORIZON_MS,
        &mut fall_port,
    )
    .unwrap();
    lines.push(format!("fall-between-occurrences|{fall_between}"));

    let spring_cadence = cadence(
        Some(2),
        SchedulerMinute::Exact(0),
        0,
        TimeZone::AmericaLosAngeles,
    );
    let mut spring_port = FixtureOffsetPort::pacific_transition(SPRING_TRANSITION_MS, -480, -420);
    let spring = next_scheduled_invocation(
        spring_cadence,
        1_772_963_999_800,
        SPRING_HORIZON_MS,
        &mut spring_port,
    )
    .unwrap();
    lines.push(format!("spring-skipped|{spring}"));
    let spring_before = next_scheduled_invocation(
        spring_cadence,
        1_772_962_200_000,
        SPRING_HORIZON_MS,
        &mut spring_port,
    )
    .unwrap();
    lines.push(format!("spring-before-gap|{spring_before}"));
    lines
}

/// Bind strict-cutoff semantics to the installed node-schedule implementation.
#[test]
fn source_contract_preserves_next_invocation_boundary() {
    assert!(INVOCATION_SOURCE.contains("RecurrenceRule.prototype.nextInvocationDate"));
    assert!(INVOCATION_SOURCE.contains("next.addSecond();"));
    assert!(INVOCATION_SOURCE.contains("next.addHour();"));
    assert!(NODE_ORACLE.contains("new RecurrenceRule()"));
    assert!(NODE_ORACLE.contains("rule.nextInvocationDate"));
}

/// Prove the actual current specs use explicit non-Pacific server-local evidence.
#[test]
fn actual_current_specs_resolve_with_explicit_zone_ports() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 35);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Google Routes usage export"))
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("daily fare catalog warmup"))
    );
    assert!(lines.iter().any(|line| line.contains("short WSF refresh")));
}

/// Prove repeated and skipped Pacific wall times follow chronological UTC spans.
#[test]
fn transition_spans_preserve_repeated_and_skipped_local_times() {
    let lines = oracle_lines();
    assert!(lines.contains(&"fall-repeated|1793523600000".into()));
    assert!(lines.contains(&"fall-between-occurrences|1793523600000".into()));
    assert!(lines.contains(&"spring-skipped|1773046800000".into()));
    assert!(lines.contains(&"spring-before-gap|1773046800000".into()));
}

struct InvalidCoveragePort;

impl SchedulerOffsetSpanPort for InvalidCoveragePort {
    type Error = ();

    /// Return a deliberate one-millisecond gap for fail-closed validation.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        let middle = request.start_utc_ms + 60_000;
        Ok(vec![
            SchedulerUtcOffsetSpan {
                start_utc_ms: request.start_utc_ms,
                end_utc_ms: middle,
                offset_minutes: 0,
            },
            SchedulerUtcOffsetSpan {
                start_utc_ms: middle + 1,
                end_utc_ms: request.end_utc_ms,
                offset_minutes: 0,
            },
        ])
    }
}

/// Prove horizon and offset evidence fail closed rather than guessing transitions.
#[test]
fn invalid_or_exhausted_evidence_never_fabricates_a_due_time() {
    let daily = cadence(Some(4), SchedulerMinute::Exact(0), 0, TimeZone::ServerLocal);
    assert_eq!(
        next_scheduled_invocation(
            daily,
            ACTUAL_BASE_MS,
            ACTUAL_HORIZON_MS,
            &mut InvalidCoveragePort,
        ),
        Err(CurrentSchedulerClockError::InvalidOffsetSpanCoverage)
    );
    let mut port = FixtureOffsetPort::july();
    assert_eq!(
        next_scheduled_invocation(daily, ACTUAL_BASE_MS, ACTUAL_BASE_MS + 1_000, &mut port,),
        Err(CurrentSchedulerClockError::HorizonExhausted)
    );
    assert_eq!(
        next_scheduled_invocation(
            cadence(None, SchedulerMinute::Listed(&[]), 0, TimeZone::ServerLocal),
            ACTUAL_BASE_MS,
            ACTUAL_HORIZON_MS,
            &mut port,
        ),
        Err(CurrentSchedulerClockError::InvalidCadence)
    );
}

/// Emit vectors only for the isolated no-network differential checker.
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 35);
    // normal unit runs validate fixture construction without protocol output
    if std::env::var_os("CURRENT_SCHEDULER_CLOCK_EMIT_ORACLE").is_none() {
        return;
    }
    println!("\n{ORACLE_BEGIN}");
    // print every exact observation once for byte comparison
    for line in lines {
        println!("{line}");
    }
    println!("{ORACLE_END}");
}
