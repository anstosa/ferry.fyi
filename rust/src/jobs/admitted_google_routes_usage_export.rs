//! Execute Google Routes usage export through one already-committed operation run.

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        CalendarRegistration, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    google_routes_usage_export::{
        GOOGLE_ROUTES_USAGE_EXPORT_MINUTES, GoogleRoutesExportInstant,
        GoogleRoutesUsageExportEffects, GoogleRoutesUsageExportError,
        GoogleRoutesUsageExportResult, GoogleRoutesWriterInput, export_google_routes_usage,
    },
    schedule::TimeZone,
};
use crate::api::admin_operations_route::AdminOperationName;

/// Capture the execution-time source instant before reading or writing usage.
pub trait AdmittedGoogleRoutesUsageExportEffects: GoogleRoutesUsageExportEffects {
    /// Resolve one instant that both concrete read and write boundaries must share.
    fn capture_export_instant(&mut self) -> Result<GoogleRoutesExportInstant, Self::Error>;
}

/// Preserve real recurring metadata or explicit metadata-free manual provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedGoogleRoutesUsageExportProvenance {
    RecurringScheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// Preserve the exact scheduled actor or the original unsupported handoff.
#[must_use = "a rejected scheduled operation still owns its committed run"]
pub enum AdmittedGoogleRoutesUsageExportSelection {
    Accepted(AdmittedGoogleRoutesUsageExportBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Preserve the exact manual actor or the original unsupported committed run.
#[must_use = "a rejected manual operation still owns its committed run"]
pub enum AdmittedManualGoogleRoutesUsageExportSelection {
    Accepted(AdmittedGoogleRoutesUsageExportBody),
    Rejected(AdminOperationRun),
}

/// Name whether the body can execute or has already published its terminal decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedGoogleRoutesUsageExportPhase {
    Ready,
    Terminal(LeaseOutcome),
}

/// Retain the original run until execution publishes a terminal decision.
#[must_use = "the admitted export must execute or retain its committed run"]
pub struct AdmittedGoogleRoutesUsageExportBody {
    phase: AdmittedGoogleRoutesUsageExportPhase,
    provenance: AdmittedGoogleRoutesUsageExportProvenance,
    run: AdminOperationRun,
}

impl AdmittedGoogleRoutesUsageExportBody {
    /// Select either real configured recurring source after its worker committed the exact row.
    pub fn select_scheduled(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedGoogleRoutesUsageExportSelection {
        // wrong identity or a forged source shape remains entirely with its caller
        if !matches_google_routes_schedule(&admitted) {
            return AdmittedGoogleRoutesUsageExportSelection::Rejected(admitted);
        }
        let (run, metadata) = admitted.into_parts();
        AdmittedGoogleRoutesUsageExportSelection::Accepted(Self::new(
            run,
            AdmittedGoogleRoutesUsageExportProvenance::RecurringScheduler(metadata),
        ))
    }

    /// Select one already-authorized manual run without fabricating scheduler telemetry.
    ///
    /// Authentication, administrator authorization and confirmation belong to the caller that
    /// produced this committed run; this local selector grants none of them.
    pub fn select_authorized_manual(
        run: AdminOperationRun,
    ) -> AdmittedManualGoogleRoutesUsageExportSelection {
        // exact logical and physical identity must precede any execution-time source read
        if run.requested_operation() != AdminOperationName::GoogleRoutesUsageExport
            || run.lease_operation() != AdminOperationName::GoogleRoutesUsageExport
        {
            return AdmittedManualGoogleRoutesUsageExportSelection::Rejected(run);
        }
        AdmittedManualGoogleRoutesUsageExportSelection::Accepted(Self::new(
            run,
            AdmittedGoogleRoutesUsageExportProvenance::ManualAdmin,
        ))
    }

    /// Construct one ready body after its selector proves the complete route identity.
    fn new(run: AdminOperationRun, provenance: AdmittedGoogleRoutesUsageExportProvenance) -> Self {
        Self {
            phase: AdmittedGoogleRoutesUsageExportPhase::Ready,
            provenance,
            run,
        }
    }

    /// Return explicit scheduled or manual provenance.
    pub const fn provenance(&self) -> AdmittedGoogleRoutesUsageExportProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the source actually supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual administration deliberately has no registration or scheduled-fire telemetry
        match self.provenance {
            AdmittedGoogleRoutesUsageExportProvenance::RecurringScheduler(metadata) => {
                Some(metadata)
            }
            AdmittedGoogleRoutesUsageExportProvenance::ManualAdmin => None,
        }
    }

    /// Borrow the exact committed controller without exposing terminal mutation.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Return whether execution remains ready or has closed provider admission.
    pub const fn phase(&self) -> AdmittedGoogleRoutesUsageExportPhase {
        self.phase
    }

    /// Issue one join-tracked heartbeat before terminalization.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one exact heartbeat and fail closed before any later execution or finish.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // every non-confirmed extension downgrades even a previously successful export
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.set_terminal(LeaseOutcome::Failed);
        }
        observed
    }

    /// Capture one execution instant and invoke the concrete export under the original run gate.
    pub fn execute<E: AdmittedGoogleRoutesUsageExportEffects>(
        &mut self,
        scheduler: &super::ownership::SchedulerOwnership,
        effects: &mut E,
        writer: GoogleRoutesWriterInput<'_>,
    ) -> AdmittedGoogleRoutesUsageExportRun<E::Error> {
        // terminal bodies cannot replay writer preparation, reads or monitoring writes
        if let AdmittedGoogleRoutesUsageExportPhase::Terminal(outcome) = self.phase {
            return AdmittedGoogleRoutesUsageExportRun::AlreadyTerminal { outcome };
        }
        let executed = self.run.start_new_effect(scheduler, || {
            let instant = effects
                .capture_export_instant()
                .map_err(AdmittedGoogleRoutesUsageExportBoundaryError::CaptureInstant)?;
            let result = export_google_routes_usage(effects, writer, &instant)
                .map_err(AdmittedGoogleRoutesUsageExportBoundaryError::Export)?;
            Ok((instant, result))
        });
        // every result closes heartbeat and new provider admission without retry
        match executed {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedGoogleRoutesUsageExportRun::Failed(
                    AdmittedGoogleRoutesUsageExportError::EffectAdmission(source),
                )
            }
            Ok(Err(AdmittedGoogleRoutesUsageExportBoundaryError::CaptureInstant(source))) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedGoogleRoutesUsageExportRun::Failed(
                    AdmittedGoogleRoutesUsageExportError::CaptureInstant(source),
                )
            }
            Ok(Err(AdmittedGoogleRoutesUsageExportBoundaryError::Export(source))) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedGoogleRoutesUsageExportRun::Failed(
                    AdmittedGoogleRoutesUsageExportError::Export(source),
                )
            }
            Ok(Ok((instant, result))) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                AdmittedGoogleRoutesUsageExportRun::Completed { instant, result }
            }
        }
    }

    /// Transfer only terminal custody to the join-gated finish wrapper.
    pub fn into_terminal(self) -> AdmittedGoogleRoutesUsageExportTerminalTransition {
        // ready custody must retain its controller rather than expose early finish
        match self.phase {
            AdmittedGoogleRoutesUsageExportPhase::Ready => {
                AdmittedGoogleRoutesUsageExportTerminalTransition::Pending(self)
            }
            AdmittedGoogleRoutesUsageExportPhase::Terminal(outcome) => {
                AdmittedGoogleRoutesUsageExportTerminalTransition::Ready(
                    CompletedAdmittedGoogleRoutesUsageExport {
                        outcome,
                        provenance: self.provenance,
                        run: self.run,
                    },
                )
            }
        }
    }

    /// Stop heartbeat and provider admission before publishing a terminal decision.
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.phase = AdmittedGoogleRoutesUsageExportPhase::Terminal(outcome);
    }
}

/// Preserve capture failures separately from the concrete exporter contract.
enum AdmittedGoogleRoutesUsageExportBoundaryError<E> {
    CaptureInstant(E),
    Export(GoogleRoutesUsageExportError<E>),
}

/// Keep owner admission, clock capture and concrete export failures distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedGoogleRoutesUsageExportError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    CaptureInstant(E),
    Export(GoogleRoutesUsageExportError<E>),
}

/// Report one terminal execution result without exposing finish custody early.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedGoogleRoutesUsageExportRun<E> {
    Completed {
        instant: GoogleRoutesExportInstant,
        result: GoogleRoutesUsageExportResult,
    },
    Failed(AdmittedGoogleRoutesUsageExportError<E>),
    AlreadyTerminal {
        outcome: LeaseOutcome,
    },
}

/// Preserve the still-ready body or its completed finish controller.
#[must_use = "pending custody cannot be finished"]
pub enum AdmittedGoogleRoutesUsageExportTerminalTransition {
    Ready(CompletedAdmittedGoogleRoutesUsageExport),
    Pending(AdmittedGoogleRoutesUsageExportBody),
}

/// Retain the stopped original controller until renewal joins and fenced finish complete.
#[must_use = "completed export custody still requires token-fenced finish"]
pub struct CompletedAdmittedGoogleRoutesUsageExport {
    outcome: LeaseOutcome,
    provenance: AdmittedGoogleRoutesUsageExportProvenance,
    run: AdminOperationRun,
}

impl CompletedAdmittedGoogleRoutesUsageExport {
    /// Return the conservative terminal decision used by the fenced finish.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Return explicit recurring or manual provenance after execution.
    pub const fn provenance(&self) -> AdmittedGoogleRoutesUsageExportProvenance {
        self.provenance
    }

    /// Borrow the stopped controller for lifecycle inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Observe a late heartbeat and downgrade prior success on every unconfirmed extension.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // late loss must be reflected regardless of the completed-custody transition
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// Finish the exact original row after any issued heartbeat has been joined.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        self.run.finish(inputs, database, self.outcome)
    }
}

/// Prove one sealed handoff came from either canonical configured recurring source.
fn matches_google_routes_schedule(admitted: &CurrentSchedulerAdmittedOwnerOperation) -> bool {
    let run = admitted.run();
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    // logical, physical and registration-task identity must agree before cadence checks
    if run.requested_operation() != AdminOperationName::GoogleRoutesUsageExport
        || run.lease_operation() != AdminOperationName::GoogleRoutesUsageExport
        || registration.task
            != SchedulerTask::OwnerOperation(AdminOperationName::GoogleRoutesUsageExport)
        || !matches!(
            metadata.source(),
            CurrentSchedulerJobSource::Recurring { .. }
        )
    {
        return false;
    }
    // only the exact five-minute :15 or midnight-Pacific registration is supported
    match (registration.name, registration.timing) {
        (
            "Google Routes usage export",
            RegistrationTiming::Scheduled(CalendarRegistration {
                hour: None,
                minute: SchedulerMinute::Listed(minutes),
                second: 15,
                time_zone: TimeZone::ServerLocal,
            }),
        ) => minutes == GOOGLE_ROUTES_USAGE_EXPORT_MINUTES,
        (
            "Google Routes billing month reset",
            RegistrationTiming::Scheduled(CalendarRegistration {
                hour: Some(0),
                minute: SchedulerMinute::Exact(0),
                second: 0,
                time_zone: TimeZone::AmericaLosAngeles,
            }),
        ) => true,
        _ => false,
    }
}
