/// Verify one authorized manual cleanup owns one joined SQL statement and fenced finish.
mod admitted_supporter_action_window_cleanup_cases {
    use crate::{
        api::admin_operations_route::AdminOperationName,
        jobs::admitted_supporter_action_window_cleanup::{
            AdmittedSupporterActionWindowCleanupFailure,
            AdmittedSupporterActionWindowCleanupObservation,
            AdmittedSupporterActionWindowCleanupPhase,
            AdmittedSupporterActionWindowCleanupSelection,
            AdmittedSupporterActionWindowCleanupSubmit,
            AdmittedSupporterActionWindowCleanupTerminal,
            AdmittedSupporterActionWindowCleanupTerminalTransition,
            select_admitted_supporter_action_window_cleanup,
        },
        jobs::{
            admin_operation::{LeaseOutcome, OperationStatus},
            current_scheduler_job_sink::tests::{
                AcquisitionInputs, LeaseDatabase, active_scheduler, lifecycle_inputs,
            },
            ownership::{AdmissionError, OwnerEpoch, SchedulerOwnership},
        },
        persistence::supporter_provider_action_window_cleanup_sql::DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS,
    };

    /// Acquire one explicit manual run through the real common-row transaction.
    fn acquire_cleanup_manual(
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
        .expect("manual cleanup fixture acquisition must commit");
        let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
            acquired
        else {
            panic!("manual cleanup fixture must acquire its row");
        };
        let run = committed
            .start(
                ownership,
                crate::admin_operation_run::AdminOperationRun::from_permit,
            )
            .expect("manual cleanup fixture owner must remain active");
        (run, inputs, database)
    }

    /// Submit one inert command while proving the actor reuses the exact accepted SQL contract.
    fn submit_cleanup(
        body: &mut crate::jobs::admitted_supporter_action_window_cleanup::AdmittedSupporterActionWindowCleanupBody,
        ownership: &SchedulerOwnership,
    ) -> crate::jobs::admitted_supporter_action_window_cleanup::AdmittedSupporterActionWindowCleanupSubmittedStatement
    {
        let AdmittedSupporterActionWindowCleanupSubmit::Submitted(submitted) =
            body.submit(ownership, |view| {
                assert_eq!(
                    view.statement(),
                    &DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS
                );
                Ok::<(), &'static str>(())
            })
        else {
            panic!("active manual cleanup must submit one statement");
        };
        submitted
    }

    /// The exact manual key joins one result and finishes its original row as succeeded.
    #[test]
    fn admitted_supporter_action_window_cleanup_success_joins_and_finishes() {
        let ownership = active_scheduler(820);
        let (run, mut inputs, mut database) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            820_000,
            0x91,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut body) =
            select_admitted_supporter_action_window_cleanup(run)
        else {
            panic!("canonical manual cleanup must select");
        };
        assert_eq!(
            body.phase(),
            AdmittedSupporterActionWindowCleanupPhase::Ready
        );
        let submitted = submit_cleanup(&mut body, &ownership);
        assert!(matches!(
            body.observe(&ownership, submitted.complete::<&'static str>(Ok(27))),
            AdmittedSupporterActionWindowCleanupObservation::Completed(result)
                if result.deleted == 27
        ));
        assert_eq!(
            body.terminal(),
            Some(AdmittedSupporterActionWindowCleanupTerminal::Completed(
                crate::supporter_provider_action_window_cleanup::SupporterProviderActionWindowCleanupResult {
                    deleted: 27,
                }
            ))
        );
        let AdmittedSupporterActionWindowCleanupTerminalTransition::Ready(mut completed) =
            body.into_terminal()
        else {
            panic!("joined cleanup must expose terminal finish custody");
        };
        assert_eq!(completed.outcome(), LeaseOutcome::Succeeded);
        let finished = completed.finish(&mut inputs, &mut database).unwrap();
        assert!(finished.updated);
        assert_eq!(finished.state.status, OperationStatus::Succeeded);
    }

    /// Replaced ownership stops before the callback can receive the cleanup statement.
    #[test]
    fn admitted_supporter_action_window_cleanup_stale_owner_starts_no_statement() {
        let mut ownership = active_scheduler(821);
        let (run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            821_000,
            0x92,
        );
        ownership.lose_owner(OwnerEpoch::new(821)).unwrap();
        ownership
            .finish_takeover_quarantine(OwnerEpoch::new(821))
            .unwrap();
        ownership.activate(OwnerEpoch::new(822)).unwrap();
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut body) =
            select_admitted_supporter_action_window_cleanup(run)
        else {
            panic!("canonical identity must select before live-owner validation");
        };
        let mut calls = 0;
        assert!(matches!(
            body.submit(&ownership, |_| {
                calls += 1;
                Ok::<(), &'static str>(())
            }),
            AdmittedSupporterActionWindowCleanupSubmit::AuthorityLost(
                crate::admin_operation_run::AdminOperationEffectAdmissionError::Admission(
                    AdmissionError::EpochMismatch { .. }
                )
            )
        ));
        assert_eq!(calls, 0);
        assert_eq!(
            body.phase(),
            AdmittedSupporterActionWindowCleanupPhase::Terminal
        );
    }

    /// Ambiguous submission and statement outcomes close admission without retry.
    #[test]
    fn admitted_supporter_action_window_cleanup_uncertainty_is_terminal() {
        let ownership = active_scheduler(823);
        let (driver_run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            823_000,
            0x93,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut driver_body) =
            select_admitted_supporter_action_window_cleanup(driver_run)
        else {
            panic!("driver fixture must select");
        };
        assert!(matches!(
            driver_body.submit(&ownership, |_| Err::<(), _>("submit uncertain")),
            AdmittedSupporterActionWindowCleanupSubmit::DriverFailed {
                source: "submit uncertain"
            }
        ));
        assert_eq!(
            driver_body.terminal(),
            Some(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                AdmittedSupporterActionWindowCleanupFailure::SubmissionOutcomeUnknown
            ))
        );

        let (statement_run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            824_000,
            0x94,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut statement_body) =
            select_admitted_supporter_action_window_cleanup(statement_run)
        else {
            panic!("statement fixture must select");
        };
        let submitted = submit_cleanup(&mut statement_body, &ownership);
        assert!(matches!(
            statement_body.observe(
                &ownership,
                submitted.complete(Err::<u64, _>("statement uncertain")),
            ),
            AdmittedSupporterActionWindowCleanupObservation::StatementFailed {
                source: "statement uncertain"
            }
        ));
        assert_eq!(
            statement_body.terminal(),
            Some(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                AdmittedSupporterActionWindowCleanupFailure::StatementOutcomeUnknown
            ))
        );
    }

    /// Foreign receipts retain both joins until each returns to its original controller.
    #[test]
    fn admitted_supporter_action_window_cleanup_rejects_foreign_receipts() {
        let ownership = active_scheduler(825);
        let (first_run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            825_000,
            0x95,
        );
        let (second_run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            826_000,
            0x96,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut first) =
            select_admitted_supporter_action_window_cleanup(first_run)
        else {
            panic!("first cleanup must select");
        };
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut second) =
            select_admitted_supporter_action_window_cleanup(second_run)
        else {
            panic!("second cleanup must select");
        };
        let first_submitted = submit_cleanup(&mut first, &ownership);
        let second_submitted = submit_cleanup(&mut second, &ownership);
        let AdmittedSupporterActionWindowCleanupObservation::Rejected(second_receipt) =
            first.observe(&ownership, second_submitted.complete::<&'static str>(Ok(2)))
        else {
            panic!("foreign receipt must remain intact");
        };
        assert!(matches!(
            second.observe(&ownership, second_receipt),
            AdmittedSupporterActionWindowCleanupObservation::Completed(result)
                if result.deleted == 2
        ));
        assert!(matches!(
            first.observe(
                &ownership,
                first_submitted.complete::<&'static str>(Ok(1)),
            ),
            AdmittedSupporterActionWindowCleanupObservation::Completed(result)
                if result.deleted == 1
        ));
    }

    /// Counts beyond the fixed SQL batch limit fail closed without integer narrowing.
    #[test]
    fn admitted_supporter_action_window_cleanup_rejects_impossible_count() {
        let ownership = active_scheduler(827);
        let (run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            827_000,
            0x97,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut body) =
            select_admitted_supporter_action_window_cleanup(run)
        else {
            panic!("count fixture must select");
        };
        let submitted = submit_cleanup(&mut body, &ownership);
        assert!(matches!(
            body.observe(&ownership, submitted.complete::<&'static str>(Ok(5_001)),),
            AdmittedSupporterActionWindowCleanupObservation::InvalidCount(
                AdmittedSupporterActionWindowCleanupFailure::CountOutOfRange { observed: 5_001 }
            )
        ));
        assert_eq!(
            body.phase(),
            AdmittedSupporterActionWindowCleanupPhase::Terminal
        );
    }

    /// Renewal loss retains the submitted join and forces the final row to failed.
    #[test]
    fn admitted_supporter_action_window_cleanup_renewal_loss_joins_before_finish() {
        let mut ownership = active_scheduler(829);
        let (run, mut inputs, mut database) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::SupporterProviderActionWindowCleanup,
            829_000,
            0x99,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Accepted(mut body) =
            select_admitted_supporter_action_window_cleanup(run)
        else {
            panic!("renewal fixture must select");
        };
        let submitted = submit_cleanup(&mut body, &ownership);
        let renewal = body.begin_renewal().unwrap();
        ownership.lose_owner(OwnerEpoch::new(829)).unwrap();
        ownership
            .finish_takeover_quarantine(OwnerEpoch::new(829))
            .unwrap();
        ownership.activate(OwnerEpoch::new(830)).unwrap();
        let renewal_receipt = renewal.execute(&ownership, &mut inputs, &mut database);
        assert!(matches!(
            body.observe_renewal(renewal_receipt).unwrap(),
            crate::admin_operation_run::AdminOperationRenewalOutcome::Lost(_)
        ));
        assert!(matches!(
            body.observe(&ownership, submitted.complete::<&'static str>(Ok(4)),),
            AdmittedSupporterActionWindowCleanupObservation::RenewalLost { outcome: Ok(4) }
        ));
        assert_eq!(
            body.terminal(),
            Some(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                AdmittedSupporterActionWindowCleanupFailure::RenewalLost
            ))
        );
        let AdmittedSupporterActionWindowCleanupTerminalTransition::Ready(mut completed) =
            body.into_terminal()
        else {
            panic!("joined renewal-loss cleanup must expose terminal custody");
        };
        let finished = completed.finish(&mut inputs, &mut database).unwrap();
        assert!(finished.updated);
        assert_eq!(finished.state.status, OperationStatus::Failed);
    }

    /// A different manual operation remains untouched and gains no cleanup statement access.
    #[test]
    fn admitted_supporter_action_window_cleanup_rejects_other_registry_key() {
        let ownership = active_scheduler(828);
        let (run, _, _) = acquire_cleanup_manual(
            &ownership,
            AdminOperationName::LeaderboardRebuild,
            828_000,
            0x98,
        );
        let AdmittedSupporterActionWindowCleanupSelection::Rejected(run) =
            select_admitted_supporter_action_window_cleanup(run)
        else {
            panic!("unrelated registry key must retain its committed run");
        };
        assert_eq!(
            run.requested_operation(),
            AdminOperationName::LeaderboardRebuild
        );
        assert_eq!(
            run.lease_operation(),
            AdminOperationName::LeaderboardRebuild
        );
        assert!(run.admission_open());
    }
}
