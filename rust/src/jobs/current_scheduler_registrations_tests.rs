use super::*;

const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
const ADMIN_OPERATION_SOURCE: &str = include_str!("../api/admin_operations_route.rs");
const NODE_ORACLE: &str = include_str!("current_scheduler_registrations_node_oracle.cjs");
const ORACLE_BEGIN: &str = "current scheduler registrations oracle begin";
const ORACLE_END: &str = "current scheduler registrations oracle end";

/// Construct a configuration that reaches both Google registrations.
const fn configured_google() -> GoogleMonitoringRegistrationConfig<'static> {
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: Some("project"),
        workload_identity_provider: Some("provider"),
        aws_region: Some("region"),
    }
}

/// Construct a configuration that reaches neither Google registration.
const fn absent_google() -> GoogleMonitoringRegistrationConfig<'static> {
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    }
}

/// Encode one typed task without duplicating owner-operation literals.
fn task_token(task: SchedulerTask) -> String {
    match task {
        SchedulerTask::Direct(task) => format!("direct:{}", task.as_str()),
        SchedulerTask::OwnerOperation(operation) => format!("owner:{}", operation.as_str()),
    }
}

/// Encode an exact minute selector including omitted fields.
fn minute_token(minute: SchedulerMinute) -> String {
    match minute {
        SchedulerMinute::Any => "*".into(),
        SchedulerMinute::Exact(value) => value.to_string(),
        SchedulerMinute::Listed(values) => values
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// Encode one exact registration for closed TypeScript comparison.
fn registration_token(registration: CurrentSchedulerRegistration) -> String {
    let task = task_token(registration.task);
    match registration.timing {
        RegistrationTiming::Immediate => {
            format!("immediate|{}|{task}", registration.name)
        }
        RegistrationTiming::Deferred {
            delay_ms,
            tracked,
            unref,
        } => format!(
            "deferred|{}|{task}|delay={delay_ms}|tracked={}|unref={}",
            registration.name,
            u8::from(tracked),
            u8::from(unref)
        ),
        RegistrationTiming::Scheduled(cadence) => format!(
            "scheduled|{}|{task}|hour={}|minute={}|second={}|tz={}",
            registration.name,
            cadence
                .hour
                .map_or_else(|| "*".into(), |value| value.to_string()),
            minute_token(cadence.minute),
            cadence.second,
            match cadence.time_zone {
                TimeZone::AmericaLosAngeles => "America/Los_Angeles",
                TimeZone::ServerLocal => "server-local",
            }
        ),
    }
}

/// Encode one complete startup case in source registration order.
fn case_lines(
    name: &str,
    role: SchedulerProcessRole,
    google: GoogleMonitoringRegistrationConfig<'_>,
) -> Vec<String> {
    current_scheduler_registrations(role, google)
        .into_iter()
        .enumerate()
        .map(|(index, registration)| format!("{name}|{index}|{}", registration_token(registration)))
        .collect()
}

/// Produce all exact branch and conditional observations.
fn oracle_lines() -> Vec<String> {
    let mut lines = Vec::new();
    lines.extend(case_lines(
        "passive-none",
        SchedulerProcessRole::PassiveWeb,
        absent_google(),
    ));
    lines.extend(case_lines(
        "owner-none",
        SchedulerProcessRole::SchedulerOwner,
        absent_google(),
    ));
    lines.extend(case_lines(
        "passive-google",
        SchedulerProcessRole::PassiveWeb,
        configured_google(),
    ));
    lines.extend(case_lines(
        "owner-google",
        SchedulerProcessRole::SchedulerOwner,
        configured_google(),
    ));
    // every partial or empty environment configuration must remain disabled
    for (name, google) in [
        (
            "owner-missing-project",
            GoogleMonitoringRegistrationConfig {
                monitoring_project_id: None,
                ..configured_google()
            },
        ),
        (
            "owner-missing-provider",
            GoogleMonitoringRegistrationConfig {
                workload_identity_provider: None,
                ..configured_google()
            },
        ),
        (
            "owner-empty-region",
            GoogleMonitoringRegistrationConfig {
                aws_region: Some(""),
                ..configured_google()
            },
        ),
    ] {
        lines.extend(case_lines(
            name,
            SchedulerProcessRole::SchedulerOwner,
            google,
        ));
    }
    lines
}

/// Bind this planner to actual startup call and branch order.
#[test]
fn source_contract_preserves_registration_boundaries() {
    assert!(SERVER_SOURCE.contains("initializeWsfSeed();\n  scheduleBoatMaintenance();"));
    assert!(SERVER_SOURCE.contains("scheduleBoatMaintenance();\n  scheduleAdExposureCleanup();"));
    assert!(
        SERVER_SOURCE
            .contains("scheduleAdExposureCleanup();\n  scheduleAutomaticLeaderboardCleanup();")
    );
    assert!(
        SERVER_SOURCE
            .contains("scheduleAutomaticLeaderboardCleanup();\n  scheduleSupporterMaintenance();")
    );
    assert!(SERVER_SOURCE.contains("if (shouldRunScheduler()) {\n    startScheduler();"));
    assert!(SERVER_SOURCE.contains("startWsfCacheRefreshJobs();"));
    assert!(SERVER_SOURCE.contains("const STARTUP_MAINTENANCE_DELAY_MS = 60_000"));
    assert!(
        SERVER_SOURCE.contains("timeout.unref();\n  serverBackgroundRegistry.trackTimer(timeout);")
    );
    assert!(ADMIN_OPERATION_SOURCE.contains("pub enum AdminOperationName"));
    assert!(NODE_ORACLE.contains("startServer"));
}

/// Prove exact branch sizes and common-prefix source order.
#[test]
fn common_and_wsf_branches_remain_disjoint_and_ordered() {
    let passive =
        current_scheduler_registrations(SchedulerProcessRole::PassiveWeb, absent_google());
    let owner =
        current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, absent_google());
    assert_eq!(passive.len(), 14);
    assert_eq!(owner.len(), 21);
    assert_eq!(&passive[..7], &owner[..7]);
    assert_eq!(
        passive[7].task,
        SchedulerTask::OwnerOperation(AdminOperationName::WsfRefresh)
    );
    assert_eq!(
        owner[7].task,
        SchedulerTask::OwnerOperation(AdminOperationName::WsfNotifyingRefresh)
    );
}

/// Prove exact Google all-fields truthiness and Pacific reset semantics.
#[test]
fn google_registrations_require_every_truthy_field() {
    let enabled =
        current_scheduler_registrations(SchedulerProcessRole::PassiveWeb, configured_google());
    assert_eq!(enabled.len(), 16);
    assert_eq!(
        enabled[2].task,
        SchedulerTask::OwnerOperation(AdminOperationName::GoogleRoutesUsageExport)
    );
    assert_eq!(
        enabled[3].timing,
        RegistrationTiming::Scheduled(CalendarRegistration {
            hour: Some(0),
            minute: SchedulerMinute::Exact(0),
            second: 0,
            time_zone: TimeZone::AmericaLosAngeles,
        })
    );
    let empty = current_scheduler_registrations(
        SchedulerProcessRole::PassiveWeb,
        GoogleMonitoringRegistrationConfig {
            monitoring_project_id: Some("project"),
            workload_identity_provider: Some("provider"),
            aws_region: Some(""),
        },
    );
    assert_eq!(empty.len(), 14);
}

/// Prove every deferred timer retains the current tracked and unreferenced behavior.
#[test]
fn deferred_timers_preserve_exact_delay_and_lifecycle_flags() {
    let owner =
        current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, absent_google());
    let deferred = owner
        .iter()
        .filter_map(|registration| match registration.timing {
            RegistrationTiming::Deferred {
                delay_ms,
                tracked,
                unref,
            } => Some((delay_ms, tracked, unref)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(deferred, vec![(60_000, true, true); 4]);
}

/// Emit vectors only for the isolated no-network differential checker.
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 137);
    // normal unit runs validate construction without protocol output
    if std::env::var_os("CURRENT_SCHEDULER_REGISTRATIONS_EMIT_ORACLE").is_none() {
        return;
    }
    println!("\n{ORACLE_BEGIN}");
    // print every exact observation once for byte comparison
    for line in lines {
        println!("{line}");
    }
    println!("{ORACLE_END}");
}
