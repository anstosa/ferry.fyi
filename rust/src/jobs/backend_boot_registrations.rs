//! Bind the actual source-ordered scheduler roster to generated TypeScript invocation eligibility.

use super::{
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, DirectSchedulerTask, FIVE_MINUTE_MARKS,
        GoogleMonitoringRegistrationConfig, RegistrationTiming, STARTUP_MAINTENANCE_DELAY_MS,
        SchedulerMinute, SchedulerProcessRole, SchedulerTask, current_scheduler_registrations,
    },
    schedule::TimeZone,
};
use crate::contract::generated_backend_operations::{
    BACKEND_JOB_DEFINITIONS, BACKEND_JOB_INVOCATIONS, BackendBootJobInvocation,
    BackendBootJobInvocationKind, BackendJobConfigurationSelector, BackendJobEntrypointSelector,
    BackendJobInvocation, BackendRuntimeEnvironment,
};
use std::fmt::Write;

/// Entrypoint identity is independent of the process NODE_ENV or scheduler role.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendWebEntrypoint {
    Production,
    Development,
}

/// Bind a real source registration to its one generated canonical occurrence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoundBackendBootRegistration<'a> {
    pub registration: CurrentSchedulerRegistration,
    pub invocation: &'a BackendBootJobInvocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendBootRegistrationError {
    UnsupportedMode(&'static str),
    UnsupportedEnvironment(&'static str),
    MissingRegistration(&'static str),
    AmbiguousRegistration(&'static str),
    DuplicateInvocation(&'static str),
    MissingInvocation(&'static str),
}

/// Compare the source's actual scheduler role without inferring it from NODE_ENV.
fn role_matches(
    row: &BackendBootJobInvocation,
    role: SchedulerProcessRole,
) -> Result<bool, BackendBootRegistrationError> {
    // every current web boot invocation is entrypoint-governed, not NODE_ENV-governed
    if row.environment != BackendRuntimeEnvironment::All {
        return Err(BackendBootRegistrationError::UnsupportedEnvironment(row.id));
    }
    match row.mode {
        "always" => Ok(true),
        "scheduler-active" => Ok(role == SchedulerProcessRole::SchedulerOwner),
        "scheduler-fallback" => Ok(role == SchedulerProcessRole::PassiveWeb),
        _ => Err(BackendBootRegistrationError::UnsupportedMode(row.id)),
    }
}

/// Apply only the closed generated entrypoint selector.
fn entrypoint_matches(row: &BackendBootJobInvocation, entrypoint: BackendWebEntrypoint) -> bool {
    match row.entrypoint_selector {
        BackendJobEntrypointSelector::AllWebEntrypoints => true,
        BackendJobEntrypointSelector::ProductionEntrypoint => {
            entrypoint == BackendWebEntrypoint::Production
        }
    }
}

/// Apply the current canonical Google truthiness guard, never inspecting credential contents.
fn configuration_matches(row: &BackendBootJobInvocation, google: bool) -> bool {
    match row.configuration_selector {
        BackendJobConfigurationSelector::None => true,
        BackendJobConfigurationSelector::GoogleMonitoringAllThreeTruthy => google,
    }
}

/// Resolve the existing direct/registry task to the generated job definition.
fn operation_matches(task: SchedulerTask, row: &BackendBootJobInvocation) -> bool {
    match task {
        SchedulerTask::Direct(task) => {
            let id = match task {
                DirectSchedulerTask::InitializeWsfSeed => "job.initialize-wsf-seed",
                DirectSchedulerTask::AdExposureCleanup => "job.ad-exposure-cleanup",
                DirectSchedulerTask::AutomaticLeaderboardCleanup => {
                    "job.automatic-leaderboard-cleanup"
                }
                DirectSchedulerTask::SupporterReconciliationRecovery => {
                    "job.supporter-entitlement-reconcile"
                }
                DirectSchedulerTask::SupporterActionWindowCleanup => {
                    "job.supporter-provider-action-window-cleanup"
                }
            };
            row.operation_id == id
        }
        SchedulerTask::OwnerOperation(operation) => {
            BACKEND_JOB_DEFINITIONS.iter().any(|definition| {
                definition.id == row.operation_id
                    && definition.registry_operation == Some(operation.as_str())
            })
        }
    }
}

/// Render the existing typed calendar fields only for comparison with the generated source literal.
fn scheduled_cadence(
    calendar: super::current_scheduler_registrations::CalendarRegistration,
    row: &BackendBootJobInvocation,
) -> Option<String> {
    let mut text = String::from("{ ");
    // omitted source fields stay omitted rather than normalized to zero
    if let Some(hour) = calendar.hour {
        write!(text, "hour: {hour}, ").expect("String writes");
    }
    match calendar.minute {
        SchedulerMinute::Any => {}
        SchedulerMinute::Exact(minute) => {
            write!(text, "minute: {minute}, ").expect("String writes");
        }
        SchedulerMinute::Listed(minutes) => {
            // the OpenAI source names its canonical five-minute list rather than inlining it
            if row.operation_id == "job.openai-camera-line-detection-refresh" {
                if minutes != FIVE_MINUTE_MARKS {
                    return None;
                }
                text.push_str("minute: OPENAI_CAMERA_SCHEDULE_MINUTES, ");
            } else {
                write!(text, "minute: {minutes:?}, ").expect("String writes");
            }
        }
    }
    write!(text, "second: {}", calendar.second).expect("String writes");
    // the source specifies Pacific explicitly, while server-local schedules omit tz
    if calendar.time_zone == TimeZone::AmericaLosAngeles {
        text.push_str(", tz: \"America/Los_Angeles\"");
    }
    text.push_str(" }");
    Some(text)
}

/// Match exactly one source registration kind, cadence, and timezone without parsing a timer expression.
fn timing_matches(timing: RegistrationTiming, row: &BackendBootJobInvocation) -> bool {
    match (timing, row.kind) {
        (RegistrationTiming::Immediate, BackendBootJobInvocationKind::Startup) => {
            row.timezone == "process startup"
                && row.cadence
                    == match row.operation_id {
                        "job.initialize-wsf-seed" => {
                            "once after dbInit on every production or development web process"
                        }
                        _ => "immediately after scheduler selection",
                    }
        }
        (
            RegistrationTiming::Deferred {
                delay_ms,
                tracked,
                unref,
            },
            BackendBootJobInvocationKind::DeferredStartup,
        ) => {
            delay_ms == STARTUP_MAINTENANCE_DELAY_MS
                && tracked
                && unref
                && row.timezone == "relative monotonic delay"
                && row.cadence
                    == match row.operation_id {
                        "job.automatic-leaderboard-cleanup" => {
                            "60,000 ms after production-entrypoint startup; timer unref'd"
                        }
                        _ => "60,000 ms after startup; timer unref'd",
                    }
        }
        (RegistrationTiming::Scheduled(calendar), BackendBootJobInvocationKind::Scheduled) => {
            let timezone = match calendar.time_zone {
                TimeZone::AmericaLosAngeles => "America/Los_Angeles",
                TimeZone::ServerLocal => "server local time",
            };
            row.timezone == timezone
                && scheduled_cadence(calendar, row).is_some_and(|cadence| cadence == row.cadence)
        }
        _ => false,
    }
}

/// Return the source-ordered roster filtered by generated entrypoint/configuration eligibility.
///
/// Every selected canonical boot invocation must bind exactly once. No request-only row becomes a
/// timer, and an ambiguous or missing identity rejects the entire inert plan before effects.
pub fn bind_backend_boot_registrations(
    entrypoint: BackendWebEntrypoint,
    role: SchedulerProcessRole,
    google: GoogleMonitoringRegistrationConfig<'_>,
) -> Result<Vec<BoundBackendBootRegistration<'static>>, BackendBootRegistrationError> {
    bind_roster(
        BACKEND_JOB_INVOCATIONS,
        current_scheduler_registrations(role, google),
        entrypoint,
        role,
        google.is_configured(),
    )
}

/// Bind a reviewed roster to closed generated data without initiating any scheduler effects.
fn bind_roster<'a>(
    invocations: &'a [BackendJobInvocation],
    roster: Vec<CurrentSchedulerRegistration>,
    entrypoint: BackendWebEntrypoint,
    role: SchedulerProcessRole,
    google_configured: bool,
) -> Result<Vec<BoundBackendBootRegistration<'a>>, BackendBootRegistrationError> {
    let mut eligible = Vec::with_capacity(23);
    // select role/configuration from every generated boot row before considering physical registrations
    for invocation in invocations {
        if let BackendJobInvocation::Boot(row) = invocation
            && role_matches(row, role)?
            && configuration_matches(row, google_configured)
        {
            eligible.push(row);
        }
    }
    let mut seen = Vec::with_capacity(roster.len());
    let mut bound = Vec::with_capacity(roster.len());
    // preserve the actual source order, not the inventory's grouping order
    for registration in roster {
        let mut matches = eligible.iter().copied().filter(|row| {
            operation_matches(registration.task, row) && timing_matches(registration.timing, row)
        });
        let row = matches
            .next()
            .ok_or(BackendBootRegistrationError::MissingRegistration(
                registration.name,
            ))?;
        // reject multiple canonical matches instead of choosing one in inventory order
        if matches.next().is_some() {
            return Err(BackendBootRegistrationError::AmbiguousRegistration(
                registration.name,
            ));
        }
        // all canonical rows are one-shot identities, including filtered production-only rows
        if seen.contains(&row.id) {
            return Err(BackendBootRegistrationError::DuplicateInvocation(row.id));
        }
        seen.push(row.id);
        // entrypoint is selected after exact source identity binding, not inferred from NODE_ENV
        if entrypoint_matches(row, entrypoint) {
            bound.push(BoundBackendBootRegistration {
                registration,
                invocation: row,
            });
        }
    }
    // even in development the complete selected-role source roster must bind before filtering
    for row in eligible {
        if !seen.contains(&row.id) {
            return Err(BackendBootRegistrationError::MissingInvocation(row.id));
        }
    }
    Ok(bound)
}

#[cfg(test)]
#[path = "backend_boot_registrations_tests.rs"]
mod tests;
