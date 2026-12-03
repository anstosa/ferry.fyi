// Verify the manual weather actor against the real core with fake provider and store effects.

use crate::{
    admitted_weather_forecast_refresh::{
        AdmittedWeatherForecastCallback, AdmittedWeatherForecastDetachedObservation,
        AdmittedWeatherForecastFinishError, AdmittedWeatherForecastObservation,
        AdmittedWeatherForecastPhase, AdmittedWeatherForecastProvenance,
        AdmittedWeatherForecastQuarantineTransition, AdmittedWeatherForecastRefresh,
        AdmittedWeatherForecastSelection, AdmittedWeatherForecastStart,
        AdmittedWeatherForecastTerminalTransition,
    },
    weather_forecast_refresh::{
        WEATHER_FORECAST_DEFAULT_TTL_HOURS, WeatherForecastCompletionOutcome,
        WeatherForecastDateRange, WeatherForecastFailureReason, WeatherForecastFetchToken,
        WeatherForecastRecord, WeatherForecastRefreshEffects, WeatherForecastRefreshOptions,
        WeatherForecastRefreshProgress, WeatherForecastRefreshReport, WeatherForecastRefreshStart,
        WeatherForecastRefreshState, WeatherForecastTerminal, WeatherForecastUpsertPolicy,
        WeatherForecastWrite, WeatherForecastWriteToken, start_weather_forecast_refresh,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WeatherEffectCall {
    Clock,
    DateRange,
    Terminals,
    Fetch(&'static str),
    Write(&'static str),
    Success(&'static str),
    Failure(&'static str, WeatherForecastFailureReason),
}

struct WeatherEffects {
    calls: Vec<WeatherEffectCall>,
    fetches: Vec<WeatherForecastFetchToken>,
    terminals: Vec<WeatherForecastTerminal>,
    writes: Vec<WeatherForecastWriteToken>,
}

impl WeatherEffects {
    /// Construct a deterministic fake with current terminal snapshots only.
    fn new(terminal_ids: &[&str]) -> Self {
        Self {
            calls: Vec::new(),
            fetches: Vec::new(),
            terminals: terminal_ids
                .iter()
                .map(|id| WeatherForecastTerminal {
                    id: (*id).to_owned(),
                    latitude: 47.0,
                    longitude: -122.0,
                })
                .collect(),
            writes: Vec::new(),
        }
    }
}

impl WeatherForecastRefreshEffects for WeatherEffects {
    type Error = &'static str;

    /// Return one fixed Pacific instant without a live clock.
    fn now_epoch_seconds(&mut self) -> f64 {
        self.calls.push(WeatherEffectCall::Clock);
        1_800_000_000.0
    }

    /// Return the fixed inclusive 16-day range while proving the source argument.
    fn forecast_date_range(
        &mut self,
        _now_epoch_seconds: f64,
        forecast_days: u8,
    ) -> WeatherForecastDateRange {
        assert_eq!(forecast_days, 16);
        self.calls.push(WeatherEffectCall::DateRange);
        WeatherForecastDateRange {
            end_date: "2027-01-29".to_owned(),
            start_date: "2027-01-14".to_owned(),
        }
    }

    /// Return the current fake terminal cache in stable enumeration order.
    fn terminals(&mut self) -> Vec<WeatherForecastTerminal> {
        self.calls.push(WeatherEffectCall::Terminals);
        self.terminals.clone()
    }

    /// Capture the generation-bound fetch token without network access.
    fn start_terminal_fetch(
        &mut self,
        terminal: &WeatherForecastTerminal,
        _date_range: &WeatherForecastDateRange,
        token: WeatherForecastFetchToken,
    ) {
        let id = match terminal.id.as_str() {
            "1" => "1",
            "2" => "2",
            _ => panic!("unexpected weather terminal"),
        };
        self.calls.push(WeatherEffectCall::Fetch(id));
        self.fetches.push(token);
    }

    /// Capture the generation-bound write token without database access.
    fn start_terminal_write(
        &mut self,
        terminal_id: &str,
        records: Vec<WeatherForecastWrite>,
        _policy: WeatherForecastUpsertPolicy,
        token: WeatherForecastWriteToken,
    ) {
        assert_eq!(records.len(), 1);
        let id = match terminal_id {
            "1" => "1",
            "2" => "2",
            _ => panic!("unexpected weather write terminal"),
        };
        self.calls.push(WeatherEffectCall::Write(id));
        self.writes.push(token);
    }

    /// Capture successful terminal telemetry without logging.
    fn report_terminal_success(&mut self, terminal_id: &str, _provider_hours: usize) {
        let id = match terminal_id {
            "1" => "1",
            "2" => "2",
            _ => panic!("unexpected weather success terminal"),
        };
        self.calls.push(WeatherEffectCall::Success(id));
    }

    /// Capture fixed failure scope without retaining provider error contents.
    fn report_terminal_failure(&mut self, terminal_id: &str, reason: WeatherForecastFailureReason) {
        let id = match terminal_id {
            "1" => "1",
            "2" => "2",
            _ => panic!("unexpected weather failure terminal"),
        };
        self.calls.push(WeatherEffectCall::Failure(id, reason));
    }
}

/// Construct one normalized provider hour for a fake terminal callback.
fn weather_record(time: i64) -> WeatherForecastRecord {
    WeatherForecastRecord {
        cloud_cover_percent: Some(50.0),
        latitude: 47.0,
        longitude: -122.0,
        precipitation_mm: Some(0.1),
        provider: "open-meteo".to_owned(),
        temperature_c: Some(12.0),
        time,
        timezone: Some("America/Los_Angeles".to_owned()),
        wind_gust_kmh: Some(20.0),
        wind_speed_kmh: Some(10.0),
    }
}

/// Acquire one explicit manual run after the real common-row transaction commits.
fn acquire_weather_manual(
    ownership: &SchedulerOwnership,
    operation: AdminOperationName,
    at_ms: i64,
    token_byte: u8,
) -> (
    crate::admin_operation_run::AdminOperationRun,
    AcquisitionInputs,
    LeaseDatabase,
) {
    let mut inputs = lifecycle_inputs(at_ms, token_byte);
    let mut database = LeaseDatabase::default();
    let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
        ownership,
        operation,
        &mut inputs,
        &mut database,
    )
    .expect("manual weather fixture acquisition must commit");
    // only a committed acquisition can expose the inert run controller
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual weather fixture must acquire its row");
    };
    let run = committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual weather fixture owner must remain active");
    (run, inputs, database)
}

/// Forced manual execution waits for every fetch and store before successful finish.
#[test]
fn admitted_weather_force_waits_for_the_full_terminal_barrier() {
    let ownership = active_scheduler(170);
    let (run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        170_000,
        0xaa,
    );
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized manual weather run must select");
    };
    assert_eq!(
        body.provenance(),
        AdmittedWeatherForecastProvenance::ManualAdmin
    );
    assert!(body.scheduler_metadata().is_none());
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&["1", "2"]);
    assert!(matches!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedWeatherForecastStart::Running { .. }
    ));
    assert_eq!(effects.fetches.len(), 2);
    let fetches = effects.fetches.clone();
    assert_eq!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Fetch {
                token: fetches[0],
                outcome: Ok(vec![weather_record(10)]),
            },
        ),
        AdmittedWeatherForecastObservation::Owned(WeatherForecastRefreshProgress::Running)
    );
    assert_eq!(effects.writes.len(), 1);
    assert_eq!(body.phase(), AdmittedWeatherForecastPhase::PendingOwned);
    assert_eq!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Fetch {
                token: fetches[1],
                outcome: Ok(vec![weather_record(10)]),
            },
        ),
        AdmittedWeatherForecastObservation::Owned(WeatherForecastRefreshProgress::Running)
    );
    let writes = effects.writes.clone();
    assert_eq!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Write {
                token: writes[0],
                outcome: Ok(()),
            },
        ),
        AdmittedWeatherForecastObservation::Owned(WeatherForecastRefreshProgress::Running)
    );
    assert!(matches!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Write {
                token: writes[1],
                outcome: Ok(()),
            },
        ),
        AdmittedWeatherForecastObservation::Owned(WeatherForecastRefreshProgress::Completed(
            WeatherForecastRefreshReport {
                records_written: 2,
                skipped: false,
            }
        ))
    ));
    assert_eq!(state.last_refresh_at(), Some(1_800_000_000.0));
    let AdmittedWeatherForecastTerminalTransition::Ready(completed) = body.into_terminal() else {
        panic!("full weather barrier must expose finish custody");
    };
    assert!(matches!(
        completed
            .completion_receipt()
            .map(|receipt| receipt.outcome()),
        Some(WeatherForecastCompletionOutcome::Completed(
            WeatherForecastRefreshReport {
                records_written: 2,
                skipped: false,
            }
        ))
    ));
    let AdmittedWeatherForecastQuarantineTransition::NotEligible(mut completed) =
        completed.into_unresolved_quarantine()
    else {
        panic!("successful weather custody must not become unresolved quarantine");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}

/// Ordinary per-terminal provider failure remains scoped and prevents only full TTL success.
#[test]
fn admitted_weather_partial_failure_aggregates_without_advancing_ttl() {
    let ownership = active_scheduler(171);
    let (run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        171_000,
        0xac,
    );
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized manual weather run must select");
    };
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&["1", "2"]);
    body.start(&ownership, &mut state, &mut effects);
    let fetches = effects.fetches.clone();
    assert!(matches!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Fetch {
                token: fetches[0],
                outcome: Err("network failed"),
            },
        ),
        AdmittedWeatherForecastObservation::Owned(WeatherForecastRefreshProgress::Running)
    ));
    body.observe_callback(
        &ownership,
        &mut state,
        &mut effects,
        AdmittedWeatherForecastCallback::Fetch {
            token: fetches[1],
            outcome: Ok(vec![weather_record(10)]),
        },
    );
    let write = effects.writes[0];
    assert!(matches!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Write {
                token: write,
                outcome: Ok(()),
            },
        ),
        AdmittedWeatherForecastObservation::Owned(WeatherForecastRefreshProgress::Completed(
            WeatherForecastRefreshReport {
                records_written: 1,
                skipped: false,
            }
        ))
    ));
    assert_eq!(state.last_refresh_at(), None);
    assert!(effects.calls.contains(&WeatherEffectCall::Failure(
        "1",
        WeatherForecastFailureReason::Provider,
    )));
    let AdmittedWeatherForecastTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("aggregated weather result must expose finish custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
    assert_eq!(completed.report().unwrap().records_written, 1);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}

/// An overlapping forced manual run waits for the exact original generation result.
#[test]
fn admitted_weather_join_waits_for_exact_original_generation() {
    let ownership = active_scheduler(172);
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&["1"]);
    let WeatherForecastRefreshStart::Running(mut leader) = start_weather_forecast_refresh(
        &mut state,
        WeatherForecastRefreshOptions::default(),
        &mut effects,
    ) else {
        panic!("fixture leader must start");
    };
    let original_generation = leader.generation();
    let prior_calls = effects.calls.len();
    let (run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        172_000,
        0xad,
    );
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized joined weather run must select");
    };
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedWeatherForecastStart::Joined {
            generation: original_generation,
        }
    );
    assert_eq!(effects.calls.len(), prior_calls);
    assert_eq!(body.phase(), AdmittedWeatherForecastPhase::PendingJoined);

    let fetch = effects.fetches[0];
    assert_eq!(
        leader.complete_fetch(
            fetch,
            Ok::<_, &'static str>(vec![weather_record(10)]),
            &mut state,
            &mut effects,
        ),
        WeatherForecastRefreshProgress::Running
    );
    let write = effects.writes[0];
    let WeatherForecastRefreshProgress::Completed(original_report) =
        leader.complete_write(write, Ok::<_, &'static str>(()), &mut state, &mut effects)
    else {
        panic!("fixture leader must complete its full barrier");
    };
    let original_receipt = leader
        .completion_receipt()
        .expect("real completed leader must mint a join receipt");
    assert_eq!(original_report.records_written, 1);
    let WeatherForecastRefreshStart::Running(replacement) = start_weather_forecast_refresh(
        &mut state,
        WeatherForecastRefreshOptions {
            force: true,
            ttl_hours: WEATHER_FORECAST_DEFAULT_TTL_HOURS,
        },
        &mut effects,
    ) else {
        panic!("replacement generation must start after original completion");
    };
    let replacement_receipt = replacement
        .abandon(&mut state)
        .completion_receipt()
        .expect("exact replacement owner abandonment must mint a join receipt");
    assert!(matches!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Joined {
                receipt: replacement_receipt,
            },
        ),
        AdmittedWeatherForecastObservation::Ignored { .. }
    ));
    assert_eq!(body.phase(), AdmittedWeatherForecastPhase::PendingJoined);
    assert_eq!(
        body.observe_callback(
            &ownership,
            &mut state,
            &mut effects,
            AdmittedWeatherForecastCallback::Joined {
                receipt: original_receipt,
            },
        ),
        AdmittedWeatherForecastObservation::Joined {
            receipt: original_receipt,
        }
    );
    let AdmittedWeatherForecastTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("exact joined result must expose finish custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}

/// Owner loss releases the exact generation but joins every handed callback before finish.
#[test]
fn admitted_weather_owner_loss_starts_no_new_writes_and_joins_handed_callbacks() {
    let mut ownership = active_scheduler(173);
    let (run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        173_000,
        0xae,
    );
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized manual weather run must select");
    };
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&["1", "2"]);
    body.start(&ownership, &mut state, &mut effects);
    let fetches = effects.fetches.clone();
    body.observe_callback(
        &ownership,
        &mut state,
        &mut effects,
        AdmittedWeatherForecastCallback::Fetch {
            token: fetches[0],
            outcome: Ok(vec![weather_record(10)]),
        },
    );
    let write = effects.writes[0];
    let prior_writes = effects.writes.len();
    ownership.lose_owner(OwnerEpoch::new(173)).unwrap();
    let lost_callback = match body.observe_callback(
        &ownership,
        &mut state,
        &mut effects,
        AdmittedWeatherForecastCallback::Fetch {
            token: fetches[1],
            outcome: Ok(vec![weather_record(11)]),
        },
    ) {
        AdmittedWeatherForecastObservation::AuthorityLost { callback, .. } => callback,
        _ => panic!("lost owner must retain the denied fetch callback"),
    };
    assert!(!state.is_in_flight());
    assert_eq!(effects.writes.len(), prior_writes);
    let AdmittedWeatherForecastTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("lost owner must expose failed callback-join custody");
    };
    assert_eq!(
        completed
            .completion_receipt()
            .map(|receipt| receipt.outcome()),
        Some(WeatherForecastCompletionOutcome::Abandoned)
    );
    assert_eq!(completed.pending_callback_counts(), (1, 1));
    assert!(matches!(
        completed.finish(&mut inputs, &mut database),
        Err(AdmittedWeatherForecastFinishError::PendingCallbacks)
    ));
    assert_eq!(
        completed.observe_detached_callback(lost_callback),
        AdmittedWeatherForecastDetachedObservation::Observed { observed: true }
    );
    assert_eq!(effects.writes.len(), prior_writes);
    assert_eq!(
        completed.observe_detached_callback(AdmittedWeatherForecastCallback::Write {
            token: write,
            outcome: Ok::<_, &'static str>(()),
        }),
        AdmittedWeatherForecastDetachedObservation::Observed { observed: true }
    );
    assert!(completed.callbacks_settled());
    let AdmittedWeatherForecastQuarantineTransition::NotEligible(mut completed) =
        completed.into_unresolved_quarantine()
    else {
        panic!("settled failed custody must remain directly finishable");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// Unsettled failed custody transfers to explicit quarantine without finish or effect authority.
#[test]
fn admitted_weather_unresolved_quarantine_retains_exact_generation_and_renewal_join() {
    let mut ownership = active_scheduler(177);
    let (mut run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        177_000,
        0xb2,
    );
    let renewal = run.begin_renewal().unwrap();
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized manual weather run must select");
    };
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&["1"]);
    let AdmittedWeatherForecastStart::Running { generation } =
        body.start(&ownership, &mut state, &mut effects)
    else {
        panic!("weather quarantine fixture must own a running generation");
    };
    let fetch = effects.fetches[0];
    ownership.lose_owner(OwnerEpoch::new(177)).unwrap();
    let retained_callback = match body.observe_callback(
        &ownership,
        &mut state,
        &mut effects,
        AdmittedWeatherForecastCallback::Fetch {
            token: fetch,
            outcome: Ok(vec![weather_record(10)]),
        },
    ) {
        AdmittedWeatherForecastObservation::AuthorityLost { callback, .. } => callback,
        _ => panic!("lost owner must retain unresolved provider callback custody"),
    };
    let AdmittedWeatherForecastTerminalTransition::Ready(completed) = body.into_terminal() else {
        panic!("lost weather generation must expose stopped failed custody");
    };
    let AdmittedWeatherForecastQuarantineTransition::Quarantined(mut quarantine) =
        completed.into_unresolved_quarantine()
    else {
        panic!("failed unresolved exact generation must enter quarantine");
    };
    assert_eq!(quarantine.outcome(), LeaseOutcome::Failed);
    assert_eq!(quarantine.generation(), generation);
    assert_eq!(quarantine.completion_receipt().generation(), generation);
    assert_eq!(quarantine.pending_callback_counts(), (1, 0));
    assert!(quarantine.run().is_stopped());
    assert!(!quarantine.run().admission_open());
    assert!(quarantine.run().renewal_in_flight());

    let mut foreign_state = WeatherForecastRefreshState::new();
    let mut foreign_effects = WeatherEffects::new(&["1"]);
    let WeatherForecastRefreshStart::Running(_foreign) = start_weather_forecast_refresh(
        &mut foreign_state,
        WeatherForecastRefreshOptions::default(),
        &mut foreign_effects,
    ) else {
        panic!("foreign weather generation must start");
    };
    assert_eq!(
        quarantine.observe_callback(AdmittedWeatherForecastCallback::Fetch {
            token: foreign_effects.fetches[0],
            outcome: Ok::<_, &'static str>(vec![weather_record(11)]),
        }),
        AdmittedWeatherForecastDetachedObservation::Observed { observed: false }
    );
    assert_eq!(quarantine.pending_callback_counts(), (1, 0));
    assert_eq!(
        quarantine.observe_callback(retained_callback),
        AdmittedWeatherForecastDetachedObservation::Observed { observed: true }
    );
    assert!(quarantine.callbacks_settled());
    assert!(effects.writes.is_empty());

    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        quarantine.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert!(!quarantine.run().renewal_in_flight());
    assert!(!quarantine.run().finish_attempted());
}

/// Pending renewal loss abandons the exact generation and starts no callback successors.
#[test]
fn admitted_weather_pending_renewal_loss_suppresses_new_writes() {
    let ownership = active_scheduler(176);
    let (mut run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        176_000,
        0xb1,
    );
    let renewal = run.begin_renewal().unwrap();
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized manual weather run must select");
    };
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&["1"]);
    body.start(&ownership, &mut state, &mut effects);
    let fetch = effects.fetches[0];
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt, &mut state).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert!(!state.is_in_flight());
    let AdmittedWeatherForecastTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("renewal loss must expose detached callback custody");
    };
    assert_eq!(completed.pending_callback_counts(), (1, 0));
    assert_eq!(
        completed.observe_detached_callback(AdmittedWeatherForecastCallback::Fetch {
            token: fetch,
            outcome: Ok::<_, &'static str>(vec![weather_record(10)]),
        }),
        AdmittedWeatherForecastDetachedObservation::Observed { observed: true }
    );
    assert!(effects.writes.is_empty());
    inputs.lease_times.push_back(176_005);
    inputs.model_times.push_back(176_006);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
}

/// Late renewal loss downgrades full-barrier success before the token-fenced finish.
#[test]
fn admitted_weather_late_renewal_loss_forces_failed_terminal_outcome() {
    let ownership = active_scheduler(174);
    let (mut run, mut inputs, mut database) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WeatherForecastRefresh,
        174_000,
        0xaf,
    );
    let renewal = run.begin_renewal().unwrap();
    let AdmittedWeatherForecastSelection::Accepted(mut body) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("authorized manual weather run must select");
    };
    let mut state = WeatherForecastRefreshState::new();
    let mut effects = WeatherEffects::new(&[]);
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedWeatherForecastStart::Completed(WeatherForecastRefreshReport {
            records_written: 0,
            skipped: false,
        })
    );
    let AdmittedWeatherForecastTerminalTransition::Ready(mut completed) = body.into_terminal()
    else {
        panic!("empty full barrier must expose terminal custody");
    };
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt).unwrap(),
        crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    inputs.lease_times.push_back(174_005);
    inputs.model_times.push_back(174_006);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
}

/// Unsupported manual custody remains open and untouched.
#[test]
fn admitted_weather_rejects_unrelated_manual_custody_intact() {
    let ownership = active_scheduler(175);
    let (run, _, _) = acquire_weather_manual(
        &ownership,
        AdminOperationName::WsfLongRefresh,
        175_000,
        0xb0,
    );
    let AdmittedWeatherForecastSelection::Rejected(run) =
        AdmittedWeatherForecastRefresh::select_authorized_manual(run)
    else {
        panic!("manual WSF long custody must not become a weather refresh");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);
    assert!(run.admission_open());
}
