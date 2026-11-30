use std::borrow::Cow;
use std::cell::Cell;

use super::*;
use crate::native_candidate_semantics::NativeCandidateBase;

const CAPTURED_AT_MS: i64 = 1_725_000_000_000;
const ORACLE_BEGIN: &str = "native terminal candidate proof policy oracle begin";
const ORACLE_END: &str = "native terminal candidate proof policy oracle end";

/// Construct one TimeClip-valid fixture instant.
const fn instant(value: i64) -> NativeTerminalConfigInstant {
    match NativeTerminalConfigInstant::new(value) {
        Some(value) => value,
        None => panic!("fixture instant must be valid"),
    }
}

/// Build one strict terminal candidate centered on the retained region.
fn terminal_candidate() -> NativeCheckinCandidate<'static> {
    NativeCheckinCandidate::Terminal {
        base: NativeCandidateBase {
            accuracy_millimeters: 20_000.0,
            candidate_id: Cow::Borrowed("AAAAAAAAAAAAAAAAAAAAAA"),
            captured_at_ms: CAPTURED_AT_MS as f64,
            latitude_e7: 473_000_000.0,
            longitude_e7: -1_225_000_000.0,
            schema_version: 1,
        },
        config_generation: 7.0,
        terminal_id: Cow::Borrowed("7"),
    }
}

/// Build one parsed vessel candidate to prove the production disablement.
fn vessel_candidate() -> NativeCheckinCandidate<'static> {
    NativeCheckinCandidate::Vessel {
        base: NativeCandidateBase {
            accuracy_millimeters: 20_000.0,
            candidate_id: Cow::Borrowed("AAAAAAAAAAAAAAAAAAAAAA"),
            captured_at_ms: CAPTURED_AT_MS as f64,
            latitude_e7: 473_000_000.0,
            longitude_e7: -1_225_000_000.0,
            schema_version: 1,
        },
        sailing_id: Cow::Borrowed("sailing"),
        vessel_id: Cow::Borrowed("vessel"),
    }
}

/// Build one generation-bound immutable region.
fn region() -> AutomaticTerminalRegion<'static> {
    AutomaticTerminalRegion {
        config_generation: 7,
        latitude_e7: 473_000_000,
        longitude_e7: -1_225_000_000,
        radius_millimeters: 304_800,
        terminal_id: Cow::Borrowed("7"),
    }
}

/// Build one empty locked presence for the addressed terminal.
const fn presence() -> NativeTerminalProofPresence<'static> {
    NativeTerminalProofPresence {
        terminal_id: "7",
        exited_at: None,
        last_credited_at: None,
        last_observed_at: None,
    }
}

/// Extract the staged config request or fail the fixture.
fn request<'a>(
    candidate: &'a NativeCheckinCandidate<'a>,
    policy: NativeTerminalProofPolicy,
) -> NativeTerminalConfigProofRequest<'a> {
    // accepted terminal fixtures must reach immutable config loading
    match begin_native_terminal_candidate_proof(candidate, policy) {
        NativeTerminalProofStart::LoadConfig(request) => request,
        NativeTerminalProofStart::Complete(completion) => {
            panic!("unexpected early completion: {completion:?}")
        }
    }
}

/// Finish the explicit route-read stage with one synthetic adapter result.
fn finish_with_routes<'a>(
    decision: NativeTerminalProofDecision<'a>,
    routes: NativeTerminalCrossingDurations<'_>,
) -> NativeTerminalProofDecision<'a> {
    // only definitive inside observations may request current crossing data
    match decision {
        NativeTerminalProofDecision::ReadCrossings(request) => {
            finish_native_terminal_candidate_entry(request, routes)
        }
        complete => complete,
    }
}

/// Prove kind and accuracy precedence before retained-config loading.
#[test]
fn start_stage_rejects_vessel_and_excess_accuracy_before_config() {
    let vessel = vessel_candidate();
    let NativeTerminalProofStart::Complete(completion) =
        begin_native_terminal_candidate_proof(&vessel, NativeTerminalProofPolicy::current())
    else {
        panic!("vessel must not request terminal config")
    };
    assert_eq!(
        completion.outcome,
        AutomaticCheckinOutcome::HistoryUnavailable
    );

    let mut terminal = terminal_candidate();
    // adjust only the already-validated numeric accuracy fixture
    let NativeCheckinCandidate::Terminal { base, .. } = &mut terminal else {
        unreachable!()
    };
    base.accuracy_millimeters = 100_001.0;
    let NativeTerminalProofStart::Complete(completion) =
        begin_native_terminal_candidate_proof(&terminal, NativeTerminalProofPolicy::current())
    else {
        panic!("excess accuracy must not request terminal config")
    };
    assert_eq!(
        completion.outcome,
        AutomaticCheckinOutcome::LocationAccuracyTooLow
    );
    assert_eq!(NativeTerminalProofPolicy::new(9_007_199_254_740_992), None);
}

/// Prove exact generation, activation and addressed-region binding.
#[test]
fn retained_config_failures_keep_fixed_source_classification() {
    let candidate = terminal_candidate();
    let request = request(&candidate, NativeTerminalProofPolicy::current());
    let regions = [region()];
    let presences = [presence()];
    // compare fixed invalid and transient config-store outcomes
    for (config, expected) in [
        (
            NativeTerminalProofConfigResult::Invalid,
            AutomaticCheckinOutcome::TerminalConfigUnavailable,
        ),
        (
            NativeTerminalProofConfigResult::Retryable,
            AutomaticCheckinOutcome::TemporarilyUnavailable,
        ),
        (
            NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
                activated_at: instant(CAPTURED_AT_MS),
                config_generation: 8,
                regions: &regions,
            }),
            AutomaticCheckinOutcome::TerminalConfigUnavailable,
        ),
        (
            NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
                activated_at: instant(CAPTURED_AT_MS + 1),
                config_generation: 7,
                regions: &regions,
            }),
            AutomaticCheckinOutcome::TerminalConfigUnavailable,
        ),
        (
            NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
                activated_at: instant(CAPTURED_AT_MS),
                config_generation: 7,
                regions: &[],
            }),
            AutomaticCheckinOutcome::TerminalNotFound,
        ),
    ] {
        let decision = continue_native_terminal_candidate_proof(request, config, &presences);
        assert_eq!(decision.completion().unwrap().outcome, expected);
    }
}

/// Prove complete-circle spatial classification and privacy-minimal commands.
#[test]
fn spatial_policy_emits_only_entry_or_exit_chronology_commands() {
    let regions = [region()];
    let presences = [presence()];
    let routes = [20.0];
    let config = NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
        activated_at: instant(CAPTURED_AT_MS),
        config_generation: 7,
        regions: &regions,
    });

    let inside = terminal_candidate();
    let staged = continue_native_terminal_candidate_proof(
        request(&inside, NativeTerminalProofPolicy::current()),
        config,
        &presences,
    );
    let NativeTerminalProofDecision::ReadCrossings(crossing_request) = staged else {
        panic!("definitive inside observation must stage a route read")
    };
    assert_eq!(crossing_request.terminal_id(), "7");
    let decision = finish_native_terminal_candidate_entry(
        crossing_request,
        NativeTerminalCrossingDurations::Loaded(&routes),
    );
    assert_eq!(
        decision,
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordEntry {
            event_at_ms: CAPTURED_AT_MS,
            terminal_id: "7",
        })
    );

    let mut outside = terminal_candidate();
    // move the synthetic fix far enough for full-circle exclusion
    let NativeCheckinCandidate::Terminal { base, .. } = &mut outside else {
        unreachable!()
    };
    base.longitude_e7 = -1_224_000_000.0;
    let decision = continue_native_terminal_candidate_proof(
        request(&outside, NativeTerminalProofPolicy::current()),
        config,
        &presences,
    );
    assert_eq!(
        decision,
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordExit {
            event_at_ms: CAPTURED_AT_MS,
            terminal_id: "7",
        })
    );

    let mut uncertain = terminal_candidate();
    // use the source test's boundary-crossing synthetic longitude
    let NativeCheckinCandidate::Terminal { base, .. } = &mut uncertain else {
        unreachable!()
    };
    base.longitude_e7 = -1_224_960_000.0;
    assert_eq!(
        continue_native_terminal_candidate_proof(
            request(&uncertain, NativeTerminalProofPolicy::current()),
            config,
            &presences,
        )
        .completion()
        .unwrap()
        .outcome,
        AutomaticCheckinOutcome::LocationAccuracyTooLow
    );
}

/// Prove presence state remains unobserved until config and geometry are definitive.
#[test]
fn presence_lookup_is_lazy_after_config_region_and_spatial_checks() {
    let regions = [region()];
    let config = NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
        activated_at: instant(CAPTURED_AT_MS),
        config_generation: 7,
        regions: &regions,
    });
    let candidate = terminal_candidate();
    let calls = Cell::new(0_u8);
    let invalid = continue_native_terminal_candidate_proof_with_presence(
        request(&candidate, NativeTerminalProofPolicy::current()),
        NativeTerminalProofConfigResult::Invalid,
        |_| {
            calls.set(calls.get() + 1);
            Some(presence())
        },
    );
    assert_eq!(
        invalid.completion().unwrap().outcome,
        AutomaticCheckinOutcome::TerminalConfigUnavailable
    );
    assert_eq!(calls.get(), 0);

    let mut uncertain = terminal_candidate();
    // retain the source test's boundary-crossing synthetic longitude
    let NativeCheckinCandidate::Terminal { base, .. } = &mut uncertain else {
        unreachable!()
    };
    base.longitude_e7 = -1_224_960_000.0;
    let decision = continue_native_terminal_candidate_proof_with_presence(
        request(&uncertain, NativeTerminalProofPolicy::current()),
        config,
        |_| {
            calls.set(calls.get() + 1);
            Some(presence())
        },
    );
    assert_eq!(
        decision.completion().unwrap().outcome,
        AutomaticCheckinOutcome::LocationAccuracyTooLow
    );
    assert_eq!(calls.get(), 0);

    let mut outside = terminal_candidate();
    // definitive outside geometry must then locate one locked presence
    let NativeCheckinCandidate::Terminal { base, .. } = &mut outside else {
        unreachable!()
    };
    base.longitude_e7 = -1_224_000_000.0;
    let decision = continue_native_terminal_candidate_proof_with_presence(
        request(&outside, NativeTerminalProofPolicy::current()),
        config,
        |terminal_id| {
            calls.set(calls.get() + 1);
            assert_eq!(terminal_id, "7");
            Some(presence())
        },
    );
    assert!(matches!(
        decision,
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordExit { .. })
    ));
    assert_eq!(calls.get(), 1);
}

/// Prove chronology, explicit exit, route filtering and cooldown equality.
#[test]
fn entry_chronology_and_cooldown_match_event_time_policy() {
    let candidate = terminal_candidate();
    let regions = [region()];
    let config = NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
        activated_at: instant(CAPTURED_AT_MS),
        config_generation: 7,
        regions: &regions,
    });
    let routes = [f64::NAN, f64::INFINITY, -1.0, 0.0, 40.0, 20.0];
    let cooldown = [NativeTerminalProofPresence {
        terminal_id: "7",
        exited_at: Some(instant(CAPTURED_AT_MS - 1_000)),
        last_credited_at: Some(instant(CAPTURED_AT_MS - 40 * 60_000 + 1)),
        last_observed_at: Some(instant(CAPTURED_AT_MS - 1_000)),
    }];
    assert_eq!(
        finish_with_routes(
            continue_native_terminal_candidate_proof(
                request(&candidate, NativeTerminalProofPolicy::current()),
                config,
                &cooldown,
            ),
            NativeTerminalCrossingDurations::Loaded(&routes),
        )
        .completion()
        .unwrap()
        .outcome,
        AutomaticCheckinOutcome::StaleEvent
    );

    let boundary = [NativeTerminalProofPresence {
        last_credited_at: Some(instant(CAPTURED_AT_MS - 40 * 60_000)),
        ..cooldown[0]
    }];
    assert_eq!(
        finish_with_routes(
            continue_native_terminal_candidate_proof(
                request(&candidate, NativeTerminalProofPolicy::current()),
                config,
                &boundary,
            ),
            NativeTerminalCrossingDurations::Loaded(&routes),
        )
        .completion()
        .unwrap()
        .outcome,
        AutomaticCheckinOutcome::Credited
    );

    let equal_exit = [NativeTerminalProofPresence {
        terminal_id: "7",
        exited_at: Some(instant(CAPTURED_AT_MS)),
        last_credited_at: Some(instant(CAPTURED_AT_MS - 60 * 60_000)),
        last_observed_at: Some(instant(CAPTURED_AT_MS)),
    }];
    assert_eq!(
        finish_with_routes(
            continue_native_terminal_candidate_proof(
                request(&candidate, NativeTerminalProofPolicy::current()),
                config,
                &equal_exit,
            ),
            NativeTerminalCrossingDurations::Loaded(&routes),
        )
        .completion()
        .unwrap()
        .outcome,
        AutomaticCheckinOutcome::Credited
    );
}

#[derive(Clone, Copy)]
enum OracleCase {
    Vessel,
    AccuracyOver,
    ConfigInvalid,
    ConfigRetryable,
    ConfigMismatch,
    ConfigFuture,
    MissingRegion,
    RegionMismatch,
    Inside,
    AccuracyBoundary,
    Uncertain,
    Outside,
    MissingPresence,
    ChronologyOlder,
    EqualOutside,
    EqualEntry,
    NoExit,
    CooldownBefore,
    CooldownBoundary,
    RoutesUnavailable,
    InvalidRoutes,
    HugeRoute,
}

const ORACLE_CASES: [(&str, OracleCase); 22] = [
    ("vessel-disabled", OracleCase::Vessel),
    ("accuracy-over", OracleCase::AccuracyOver),
    ("config-invalid", OracleCase::ConfigInvalid),
    ("config-retryable", OracleCase::ConfigRetryable),
    ("config-generation-mismatch", OracleCase::ConfigMismatch),
    ("config-activation-future", OracleCase::ConfigFuture),
    ("missing-region", OracleCase::MissingRegion),
    ("region-generation-mismatch", OracleCase::RegionMismatch),
    ("inside-center", OracleCase::Inside),
    ("inside-accuracy-boundary", OracleCase::AccuracyBoundary),
    ("spatial-uncertain", OracleCase::Uncertain),
    ("spatial-outside", OracleCase::Outside),
    ("missing-presence", OracleCase::MissingPresence),
    ("chronology-older", OracleCase::ChronologyOlder),
    ("equal-outside", OracleCase::EqualOutside),
    ("equal-exit-entry", OracleCase::EqualEntry),
    ("reentry-without-exit", OracleCase::NoExit),
    ("cooldown-before", OracleCase::CooldownBefore),
    ("cooldown-boundary", OracleCase::CooldownBoundary),
    ("routes-unavailable", OracleCase::RoutesUnavailable),
    ("routes-invalid", OracleCase::InvalidRoutes),
    ("route-invalid-date", OracleCase::HugeRoute),
];

/// Return one exact protocol token for a synthetic proof case.
fn oracle_case_token(label: &str, case: OracleCase) -> String {
    let mut candidate = terminal_candidate();
    let mut regions = vec![region()];
    let mut presences = vec![presence()];
    let mut routes = vec![20.0];
    let mut policy = NativeTerminalProofPolicy::current();
    let mut config_kind = 0_u8;
    let mut config_generation = 7_u64;
    let mut activated_at = CAPTURED_AT_MS;
    // apply only the named synthetic perturbation
    match case {
        OracleCase::Vessel => candidate = vessel_candidate(),
        OracleCase::AccuracyOver => {
            let NativeCheckinCandidate::Terminal { base, .. } = &mut candidate else {
                unreachable!()
            };
            base.accuracy_millimeters = 100_001.0;
        }
        OracleCase::ConfigInvalid => config_kind = 1,
        OracleCase::ConfigRetryable => config_kind = 2,
        OracleCase::ConfigMismatch => config_generation = 8,
        OracleCase::ConfigFuture => activated_at += 1,
        OracleCase::MissingRegion => regions.clear(),
        OracleCase::RegionMismatch => regions[0].config_generation = 8,
        OracleCase::Inside => {}
        OracleCase::AccuracyBoundary => {
            policy = NativeTerminalProofPolicy::new(400_000).unwrap();
            let NativeCheckinCandidate::Terminal { base, .. } = &mut candidate else {
                unreachable!()
            };
            base.accuracy_millimeters = 304_800.0;
        }
        OracleCase::Uncertain => {
            let NativeCheckinCandidate::Terminal { base, .. } = &mut candidate else {
                unreachable!()
            };
            base.longitude_e7 = -1_224_960_000.0;
        }
        OracleCase::Outside | OracleCase::EqualOutside => {
            let NativeCheckinCandidate::Terminal { base, .. } = &mut candidate else {
                unreachable!()
            };
            base.longitude_e7 = -1_224_000_000.0;
            // equality is stale only in its dedicated case
            if matches!(case, OracleCase::EqualOutside) {
                presences[0].exited_at = Some(instant(CAPTURED_AT_MS));
                presences[0].last_observed_at = Some(instant(CAPTURED_AT_MS));
            }
        }
        OracleCase::MissingPresence => presences.clear(),
        OracleCase::ChronologyOlder => {
            presences[0].last_observed_at = Some(instant(CAPTURED_AT_MS + 1));
        }
        OracleCase::EqualEntry => {
            presences[0].exited_at = Some(instant(CAPTURED_AT_MS));
            presences[0].last_credited_at = Some(instant(CAPTURED_AT_MS - 60 * 60_000));
            presences[0].last_observed_at = Some(instant(CAPTURED_AT_MS));
        }
        OracleCase::NoExit => {
            presences[0].last_credited_at = Some(instant(CAPTURED_AT_MS - 60 * 60_000));
            presences[0].last_observed_at = presences[0].last_credited_at;
        }
        OracleCase::CooldownBefore | OracleCase::CooldownBoundary => {
            let offset = i64::from(matches!(case, OracleCase::CooldownBefore));
            presences[0].exited_at = Some(instant(CAPTURED_AT_MS - 1_000));
            presences[0].last_credited_at = Some(instant(CAPTURED_AT_MS - 40 * 60_000 + offset));
            presences[0].last_observed_at = presences[0].exited_at;
        }
        OracleCase::RoutesUnavailable => routes.clear(),
        OracleCase::InvalidRoutes => {
            routes = vec![f64::NAN, f64::INFINITY, 0.0, -1.0];
        }
        OracleCase::HugeRoute => {
            presences[0].exited_at = Some(instant(CAPTURED_AT_MS - 1_000));
            presences[0].last_credited_at = Some(instant(CAPTURED_AT_MS - 100_000));
            presences[0].last_observed_at = presences[0].exited_at;
            routes = vec![1.0e308];
        }
    }
    let start = begin_native_terminal_candidate_proof(&candidate, policy);
    // only accepted terminal starts consume config, presence and route fixtures
    let decision = match start {
        NativeTerminalProofStart::Complete(completion) => {
            NativeTerminalProofDecision::Complete(completion)
        }
        NativeTerminalProofStart::LoadConfig(request) => {
            let config_result = match config_kind {
                1 => NativeTerminalProofConfigResult::Invalid,
                2 => NativeTerminalProofConfigResult::Retryable,
                _ => NativeTerminalProofConfigResult::Loaded(NativeTerminalProofConfig {
                    activated_at: instant(activated_at),
                    config_generation,
                    regions: &regions,
                }),
            };
            let crossings = if matches!(case, OracleCase::RoutesUnavailable) {
                NativeTerminalCrossingDurations::Unavailable
            } else {
                NativeTerminalCrossingDurations::Loaded(&routes)
            };
            let decision =
                continue_native_terminal_candidate_proof(request, config_result, &presences);
            finish_with_routes(decision, crossings)
        }
    };
    let completion = decision.completion().unwrap();
    // serialize only the command's terminal and event time, never location
    let effect = match decision {
        NativeTerminalProofDecision::Complete(_) => "none".to_owned(),
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordExit {
            event_at_ms,
            terminal_id,
        }) => format!("exit:{terminal_id}:{event_at_ms}"),
        NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordEntry {
            event_at_ms,
            terminal_id,
        }) => format!("entry:{terminal_id}:{event_at_ms}"),
        NativeTerminalProofDecision::ReadCrossings(_) => {
            panic!("oracle fixture must finish every route request")
        }
    };
    format!(
        "{label}|{}|{}|effect={effect}",
        completion.disposition.as_str(),
        completion.outcome.as_str()
    )
}

/// Emit the complete Rust protocol for the closed TypeScript differential.
#[test]
fn closed_oracle_vectors() {
    let protocol = ORACLE_CASES
        .into_iter()
        .map(|(label, case)| oracle_case_token(label, case))
        .collect::<Vec<_>>()
        .join("\n");
    // normal test runs remain quiet while the checker requests exact protocol output
    if std::env::var_os("NATIVE_TERMINAL_PROOF_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}\n{protocol}\n{ORACLE_END}");
    }
    assert_eq!(protocol.lines().count(), ORACLE_CASES.len());
}
