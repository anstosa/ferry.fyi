use super::*;

const NOW: i64 = 100_000_000;
const FUTURE_TOLERANCE: f64 = 60_000.0;

/// Construct one TimeClip-safe fixture time.
const fn time(value: i64) -> Time {
    match Time::new(value) {
        Some(value) => value,
        None => panic!("fixture time must be TimeClip-safe"),
    }
}

/// Build one admitted flag unless a case overrides its fields.
const fn enabled_flag() -> NativeCandidateServiceFlag {
    NativeCandidateServiceFlag {
        enabled: true,
        kill_switch: false,
        allowlisted: false,
    }
}

/// Build one fully admitted candidate policy.
fn admitted_policy() -> NativeCandidateServicePolicy<'static> {
    NativeCandidateServicePolicy {
        parent: enabled_flag(),
        automatic: enabled_flag(),
        profile: Some(NativeCandidateServiceProfile {
            automatic_checkins_enabled: true,
            opted_out: false,
        }),
        enrollment: NativeCandidateServiceEnrollment {
            enrollment_id: "enrollment",
            detector_enabled: true,
            health_is_healthy: true,
            revoked_at: None,
            token_expires_at: time(NOW + 1),
        },
    }
}

/// Construct the required caller-owned candidate scope.
fn scope() -> NativeCandidateWriteScope {
    NativeCandidateWriteScope::from_scopes(&[AutomaticCheckinNativeScope::CandidatesWrite])
        .expect("candidate scope")
}

/// Return a stable token for one pure admission result.
fn admission_token(result: NativeCandidateServiceAdmission<'_>) -> &'static str {
    match result {
        NativeCandidateServiceAdmission::ObserveExpiry(command) => {
            command.completion_outcome().as_str()
        }
        NativeCandidateServiceAdmission::Denied(outcome) => outcome.as_str(),
        NativeCandidateServiceAdmission::Admitted => "admitted",
    }
}

/// Build the shared clock differential matrix without storing expected decisions.
fn clock_cases() -> [(&'static str, f64, f64, f64); 14] {
    let retention = AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS as f64;
    [
        ("valid", 100.0, 100.0, 0.0),
        ("negative-zero", -0.0, 0.0, 0.0),
        ("captured-negative", -1.0, 0.0, 0.0),
        ("captured-fraction", 0.5, 1.0, 0.0),
        ("captured-nan", f64::NAN, 1.0, 0.0),
        ("captured-infinity", f64::INFINITY, 1.0, 0.0),
        (
            "captured-unsafe",
            JAVASCRIPT_MAX_SAFE_INTEGER + 1.0,
            JAVASCRIPT_MAX_SAFE_INTEGER,
            1.0,
        ),
        ("now-negative", 0.0, -1.0, 0.0),
        ("tolerance-negative", 0.0, 0.0, -1.0),
        ("tolerance-fraction", 0.0, 0.0, 0.5),
        ("future-inclusive", 60_000.0, 0.0, 60_000.0),
        ("future-beyond", 60_001.0, 0.0, 60_000.0),
        ("expiry-before", 1.0, retention, 0.0),
        ("expiry-inclusive", 0.0, retention, 0.0),
    ]
}

#[test]
fn server_clock_matches_safe_integer_and_inclusive_boundaries() {
    use NativeCandidateServerTimeDecision as Decision;
    let expected = [
        Decision::Admitted,
        Decision::Admitted,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::FutureTimestamp,
        Decision::Admitted,
        Decision::FutureTimestamp,
        Decision::Admitted,
        Decision::Expired,
    ];
    // compare every closed boundary without numeric coercion
    for ((label, captured, now, tolerance), expected) in clock_cases().into_iter().zip(expected) {
        assert_eq!(
            classify_automatic_candidate_server_time_v1(captured, now, tolerance),
            expected,
            "{label}"
        );
    }
}

#[test]
fn scope_is_required_before_any_service_policy() {
    assert_eq!(NativeCandidateWriteScope::from_scopes(&[]), None);
    assert_eq!(
        NativeCandidateWriteScope::from_scopes(&[AutomaticCheckinNativeScope::StatusRead]),
        None
    );
    assert!(
        NativeCandidateWriteScope::from_scopes(&[
            AutomaticCheckinNativeScope::StatusRead,
            AutomaticCheckinNativeScope::CandidatesWrite,
        ])
        .is_some()
    );
}

#[test]
fn candidate_time_precedes_expiry_and_expiry_precedes_revocation() {
    let mut policy = admitted_policy();
    policy.enrollment.token_expires_at = time(NOW);
    policy.enrollment.revoked_at = Some(time(NOW - 1));
    let expired_candidate = evaluate_native_candidate_service_admission(
        scope(),
        (NOW as u64 - AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS) as f64,
        time(NOW),
        FUTURE_TOLERANCE,
        policy,
    );
    assert_eq!(
        expired_candidate,
        NativeCandidateServiceAdmission::Denied(AutomaticCheckinOutcome::Expired)
    );

    let observed = evaluate_native_candidate_service_admission(
        scope(),
        NOW as f64,
        time(NOW),
        FUTURE_TOLERANCE,
        policy,
    );
    let NativeCandidateServiceAdmission::ObserveExpiry(command) = observed else {
        panic!("inclusive credential expiry must be caller-owned")
    };
    assert_eq!(command.enrollment_id, "enrollment");
    assert_eq!(command.expected_token_expires_at, time(NOW));
    assert_eq!(command.observed_at, time(NOW));
    assert_eq!(
        command.completion_outcome(),
        AutomaticCheckinOutcome::EnrollmentExpired
    );
}

#[test]
fn revocation_detector_and_policy_denials_keep_source_precedence() {
    let mut policy = admitted_policy();
    policy.enrollment.revoked_at = Some(time(NOW - 1));
    policy.enrollment.detector_enabled = false;
    policy.parent.kill_switch = true;
    assert_eq!(
        admission_token(evaluate_native_candidate_service_admission(
            scope(),
            NOW as f64,
            time(NOW),
            FUTURE_TOLERANCE,
            policy,
        )),
        "enrollment_revoked"
    );

    policy.enrollment.revoked_at = None;
    assert_eq!(
        admission_token(evaluate_native_candidate_service_admission(
            scope(),
            NOW as f64,
            time(NOW),
            FUTURE_TOLERANCE,
            policy,
        )),
        "detector_disabled"
    );

    policy.enrollment.detector_enabled = true;
    assert_eq!(
        admission_token(evaluate_native_candidate_service_admission(
            scope(),
            NOW as f64,
            time(NOW),
            FUTURE_TOLERANCE,
            policy,
        )),
        "policy_disabled"
    );
}

/// Carry one exact-source service fixture through the outer scope boundary.
#[derive(Clone, Copy)]
struct Fixture {
    label: &'static str,
    scopes: &'static [AutomaticCheckinNativeScope],
    captured_at_ms: f64,
    future_tolerance_ms: f64,
    policy: NativeCandidateServicePolicy<'static>,
}

/// Evaluate one fixture and preserve the externally observable call order.
fn fixture_token(fixture: Fixture) -> String {
    let mut trace = String::from("scope");
    // a missing caller-owned scope prevents all service policy observation
    let Some(scope) = NativeCandidateWriteScope::from_scopes(fixture.scopes) else {
        return format!("{}|authentication_failed|trace={trace}", fixture.label);
    };
    let result = evaluate_native_candidate_service_admission(
        scope,
        fixture.captured_at_ms,
        time(NOW),
        fixture.future_tolerance_ms,
        fixture.policy,
    );
    // expiry remains an explicit command while admitted work reaches proof next
    let outcome = match result {
        NativeCandidateServiceAdmission::ObserveExpiry(command) => {
            trace.push_str(",expiry");
            command.completion_outcome().as_str()
        }
        NativeCandidateServiceAdmission::Denied(outcome) => outcome.as_str(),
        NativeCandidateServiceAdmission::Admitted => {
            trace.push_str(",proof");
            "admitted"
        }
    };
    format!("{}|{outcome}|trace={trace}", fixture.label)
}

/// Build the differential fixture matrix without sharing expected outputs.
fn fixtures() -> Vec<Fixture> {
    const CANDIDATE_SCOPE: &[AutomaticCheckinNativeScope] =
        &[AutomaticCheckinNativeScope::CandidatesWrite];
    let base = admitted_policy();
    let mut fixtures = vec![Fixture {
        label: "scope-before-expiry",
        scopes: &[],
        captured_at_ms: NOW as f64,
        future_tolerance_ms: FUTURE_TOLERANCE,
        policy: NativeCandidateServicePolicy {
            enrollment: NativeCandidateServiceEnrollment {
                token_expires_at: time(NOW),
                revoked_at: Some(time(NOW - 1)),
                ..base.enrollment
            },
            ..base
        },
    }];
    let cases = [
        ("future-over", (NOW + 60_001) as f64, base),
        ("future-inclusive", (NOW + 60_000) as f64, base),
        (
            "candidate-expired",
            (NOW as u64 - AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS) as f64,
            NativeCandidateServicePolicy {
                enrollment: NativeCandidateServiceEnrollment {
                    token_expires_at: time(NOW),
                    revoked_at: Some(time(NOW - 1)),
                    ..base.enrollment
                },
                ..base
            },
        ),
        (
            "credential-expired-revoked",
            NOW as f64,
            NativeCandidateServicePolicy {
                enrollment: NativeCandidateServiceEnrollment {
                    token_expires_at: time(NOW),
                    revoked_at: Some(time(NOW - 1)),
                    ..base.enrollment
                },
                ..base
            },
        ),
        (
            "revoked-before-detector",
            NOW as f64,
            NativeCandidateServicePolicy {
                parent: NativeCandidateServiceFlag {
                    kill_switch: true,
                    ..base.parent
                },
                enrollment: NativeCandidateServiceEnrollment {
                    detector_enabled: false,
                    revoked_at: Some(time(NOW - 1)),
                    ..base.enrollment
                },
                ..base
            },
        ),
        (
            "detector-before-policy",
            NOW as f64,
            NativeCandidateServicePolicy {
                parent: NativeCandidateServiceFlag {
                    kill_switch: true,
                    ..base.parent
                },
                enrollment: NativeCandidateServiceEnrollment {
                    detector_enabled: false,
                    ..base.enrollment
                },
                ..base
            },
        ),
        (
            "parent-kill",
            NOW as f64,
            NativeCandidateServicePolicy {
                parent: NativeCandidateServiceFlag {
                    kill_switch: true,
                    ..base.parent
                },
                ..base
            },
        ),
        (
            "parent-allowlist",
            NOW as f64,
            NativeCandidateServicePolicy {
                parent: NativeCandidateServiceFlag {
                    enabled: false,
                    allowlisted: true,
                    ..base.parent
                },
                ..base
            },
        ),
        (
            "automatic-kill",
            NOW as f64,
            NativeCandidateServicePolicy {
                automatic: NativeCandidateServiceFlag {
                    kill_switch: true,
                    ..base.automatic
                },
                ..base
            },
        ),
        (
            "automatic-allowlist",
            NOW as f64,
            NativeCandidateServicePolicy {
                automatic: NativeCandidateServiceFlag {
                    enabled: false,
                    allowlisted: true,
                    ..base.automatic
                },
                ..base
            },
        ),
        (
            "missing-profile",
            NOW as f64,
            NativeCandidateServicePolicy {
                profile: None,
                ..base
            },
        ),
        (
            "profile-opted-out",
            NOW as f64,
            NativeCandidateServicePolicy {
                profile: Some(NativeCandidateServiceProfile {
                    opted_out: true,
                    automatic_checkins_enabled: true,
                }),
                ..base
            },
        ),
        (
            "automatic-preference-off",
            NOW as f64,
            NativeCandidateServicePolicy {
                profile: Some(NativeCandidateServiceProfile {
                    opted_out: false,
                    automatic_checkins_enabled: false,
                }),
                ..base
            },
        ),
        (
            "unhealthy-enrollment",
            NOW as f64,
            NativeCandidateServicePolicy {
                enrollment: NativeCandidateServiceEnrollment {
                    health_is_healthy: false,
                    ..base.enrollment
                },
                ..base
            },
        ),
        ("admitted", NOW as f64, base),
    ];
    // append every scope-admitted policy fixture in stable protocol order
    for (label, captured_at_ms, policy) in cases {
        fixtures.push(Fixture {
            label,
            scopes: CANDIDATE_SCOPE,
            captured_at_ms,
            future_tolerance_ms: FUTURE_TOLERANCE,
            policy,
        });
    }
    fixtures
}

#[test]
fn closed_oracle_vectors() {
    // ordinary unit runs keep the differential protocol out of test output
    if std::env::var_os("NATIVE_CANDIDATE_SERVICE_ADMISSION_EMIT_ORACLE").is_none() {
        return;
    }
    println!("native candidate service admission oracle begin");
    // emit direct clock decisions before composed admission fixtures
    for (label, captured, now, tolerance) in clock_cases() {
        let decision = classify_automatic_candidate_server_time_v1(captured, now, tolerance);
        println!("clock-{label}|{}", decision.as_str());
    }
    // emit every independently evaluated fixture exactly once
    for fixture in fixtures() {
        println!("{}", fixture_token(fixture));
    }
    println!("native candidate service admission oracle end");
}
