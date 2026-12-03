use super::*;

const KEYS: [Option<&str>; 2] = [None, Some("fixture")];

/// Construct the exact three-key presence profile without reading any environment values.
fn google(mask: usize) -> GoogleMonitoringRegistrationConfig<'static> {
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: KEYS[mask & 1],
        workload_identity_provider: KEYS[(mask >> 1) & 1],
        aws_region: KEYS[(mask >> 2) & 1],
    }
}

/// Validate every source branch and configuration subset against the generated roster.
#[test]
fn binds_every_source_profile_in_original_registration_order() {
    let mut union = Vec::new();
    // all actual production/development and active/fallback combinations
    for role in [
        SchedulerProcessRole::SchedulerOwner,
        SchedulerProcessRole::PassiveWeb,
    ] {
        // cover all subsets of the three canonical Google environment names
        for mask in 0..8 {
            let config = google(mask);
            let production =
                bind_backend_boot_registrations(BackendWebEntrypoint::Production, role, config)
                    .unwrap();
            let development =
                bind_backend_boot_registrations(BackendWebEntrypoint::Development, role, config)
                    .unwrap();
            let expected_production = match role {
                SchedulerProcessRole::SchedulerOwner => 21,
                SchedulerProcessRole::PassiveWeb => 14,
            } + usize::from(mask == 7) * 2;
            let expected_development = match role {
                SchedulerProcessRole::SchedulerOwner => 15,
                SchedulerProcessRole::PassiveWeb => 8,
            };
            assert_eq!(production.len(), expected_production);
            assert_eq!(development.len(), expected_development);
            assert_eq!(
                production
                    .iter()
                    .map(|row| row.registration)
                    .collect::<Vec<_>>(),
                current_scheduler_registrations(role, config)
            );
            let expected_development_rows = production
                .iter()
                .filter(|row| {
                    row.invocation.entrypoint_selector
                        == BackendJobEntrypointSelector::AllWebEntrypoints
                })
                .copied()
                .collect::<Vec<_>>();
            assert_eq!(development, expected_development_rows);
            assert_eq!(
                production[0].invocation.id,
                "invoke.startup.initialize-wsf-seed"
            );
            assert_eq!(
                development[0].invocation.id,
                "invoke.startup.initialize-wsf-seed"
            );
            // every generated boot identity is observed at least once across exact profiles
            for row in production {
                if !union.contains(&row.invocation.id) {
                    union.push(row.invocation.id);
                }
            }
        }
    }
    assert_eq!(union.len(), 29);
    // every request-only invocation remains outside the boot selector
    for row in BACKEND_JOB_INVOCATIONS {
        match row {
            BackendJobInvocation::Boot(row) => assert!(union.contains(&row.id)),
            BackendJobInvocation::Request(row) => assert!(!union.contains(&row.id)),
        }
    }
}

/// Preserve source JavaScript truthiness rather than parsing the configuration values as booleans.
#[test]
fn google_configuration_uses_exact_raw_presence() {
    let truthy = GoogleMonitoringRegistrationConfig {
        monitoring_project_id: Some("0"),
        workload_identity_provider: Some("false"),
        aws_region: Some(" "),
    };
    let empty = GoogleMonitoringRegistrationConfig {
        monitoring_project_id: Some("0"),
        workload_identity_provider: Some(""),
        aws_region: Some(" "),
    };
    let role = SchedulerProcessRole::SchedulerOwner;
    let truthy_roster =
        bind_backend_boot_registrations(BackendWebEntrypoint::Production, role, truthy).unwrap();
    let empty_roster =
        bind_backend_boot_registrations(BackendWebEntrypoint::Production, role, empty).unwrap();
    assert_eq!(truthy_roster.len(), 23);
    assert_eq!(empty_roster.len(), 21);
    assert_eq!(
        bind_backend_boot_registrations(BackendWebEntrypoint::Development, role, truthy).unwrap(),
        bind_backend_boot_registrations(BackendWebEntrypoint::Development, role, empty).unwrap(),
    );
}

/// Locate one actual generated supporter recovery row for defensive source drift tests.
fn supporter_index(rows: &[BackendJobInvocation]) -> usize {
    rows.iter().position(|row| matches!(
        row,
        BackendJobInvocation::Boot(row) if row.id == "invoke.schedule.scheduleSupporterMaintenance.supporter-reconciliation-recovery"
    )).expect("canonical supporter recovery row")
}

/// Compare against the real source roster without allowing a changed invocation to reach effects.
fn bind_test_rows(
    rows: &[BackendJobInvocation],
) -> Result<Vec<BoundBackendBootRegistration<'_>>, BackendBootRegistrationError> {
    let config = google(0);
    bind_roster(
        rows,
        current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, config),
        BackendWebEntrypoint::Production,
        SchedulerProcessRole::SchedulerOwner,
        config.is_configured(),
    )
}

/// A generated cadence or unsupported selection mode is never silently replaced by a legacy timer.
#[test]
fn rejects_drifted_cadence_and_mode() {
    let mut rows = BACKEND_JOB_INVOCATIONS.to_vec();
    let index = supporter_index(&rows);
    let BackendJobInvocation::Boot(row) = &mut rows[index] else {
        panic!("source boot identity")
    };
    row.cadence = "{ second: 21 }";
    assert_eq!(
        bind_test_rows(&rows),
        Err(BackendBootRegistrationError::MissingRegistration(
            "supporter reconciliation recovery"
        ))
    );
    let BackendJobInvocation::Boot(row) = &mut rows[index] else {
        panic!("source boot identity")
    };
    row.mode = "unclassified";
    assert!(matches!(
        bind_test_rows(&rows),
        Err(BackendBootRegistrationError::UnsupportedMode(_))
    ));
}

/// Missing and duplicate generated source identities cannot reach a partially valid plan.
#[test]
fn rejects_missing_duplicate_and_unbound_invocations() {
    let mut rows = BACKEND_JOB_INVOCATIONS.to_vec();
    let index = supporter_index(&rows);
    let actual = rows.remove(index);
    assert_eq!(
        bind_test_rows(&rows),
        Err(BackendBootRegistrationError::MissingRegistration(
            "supporter reconciliation recovery"
        ))
    );
    rows.insert(index, actual);
    rows.push(actual);
    assert_eq!(
        bind_test_rows(&rows),
        Err(BackendBootRegistrationError::AmbiguousRegistration(
            "supporter reconciliation recovery"
        ))
    );
    let BackendJobInvocation::Boot(extra) = rows.last_mut().unwrap() else {
        panic!("source boot identity")
    };
    extra.id = "fixture.unbound";
    extra.operation_id = "job.unbound";
    assert_eq!(
        bind_test_rows(&rows),
        Err(BackendBootRegistrationError::MissingInvocation(
            "fixture.unbound"
        ))
    );
}
