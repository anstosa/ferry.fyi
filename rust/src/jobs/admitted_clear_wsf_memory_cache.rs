//! Execute the schedule-only memory-cache purge through one committed operation run.

use std::{collections::BTreeMap, convert::Infallible, sync::Arc};

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    clear_wsf_memory_cache::{CLEAR_WSF_MEMORY_CACHE, WsfMemoryCache},
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        CalendarRegistration, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// Name the one TypeScript cache key represented by this typed partition.
pub const SCHEDULE_CACHE_KEY: &str = "schedules";

/// Hold the currently published schedule mapping without owning any other cache catalog.
pub struct ScheduleCachePartition<Schedule> {
    current: Arc<BTreeMap<String, Schedule>>,
}

impl<Schedule> ScheduleCachePartition<Schedule> {
    /// Publish an initial schedule mapping under the schedule-only partition.
    pub fn new(entries: BTreeMap<String, Schedule>) -> Self {
        Self {
            current: Arc::new(entries),
        }
    }

    /// Hand out an immutable snapshot whose lifetime is independent of later purges.
    pub fn snapshot(&self) -> ScheduleCacheSnapshot<Schedule> {
        ScheduleCacheSnapshot {
            entries: Arc::clone(&self.current),
        }
    }

    /// Report the number of schedules in only the currently published mapping.
    pub fn len(&self) -> usize {
        self.current.len()
    }

    /// Report whether only the current schedule mapping is empty.
    pub fn is_empty(&self) -> bool {
        self.current.is_empty()
    }
}

impl<Schedule> WsfMemoryCache for ScheduleCachePartition<Schedule> {
    type Error = Infallible;

    /// Replace the schedule partition atomically while preserving held snapshots.
    fn purge(&mut self) -> Result<(), Self::Error> {
        self.current = Arc::new(BTreeMap::new());
        Ok(())
    }
}

/// Retain one immutable schedule mapping across later partition replacement.
#[derive(Clone)]
pub struct ScheduleCacheSnapshot<Schedule> {
    entries: Arc<BTreeMap<String, Schedule>>,
}

impl<Schedule> ScheduleCacheSnapshot<Schedule> {
    /// Look up one schedule in the mapping that was current when this snapshot was taken.
    pub fn get(&self, key: &str) -> Option<&Schedule> {
        self.entries.get(key)
    }

    /// Report the held mapping size independently from the current partition.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Report whether the held mapping is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Preserve real recurring metadata or explicit metadata-free manual provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedClearWsfMemoryCacheProvenance {
    RecurringScheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// Preserve the exact scheduled actor or the original unsupported handoff.
#[must_use = "a rejected scheduled operation still owns its committed run"]
pub enum AdmittedClearWsfMemoryCacheSelection {
    Accepted(AdmittedClearWsfMemoryCacheBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Preserve the exact manual actor or the original unsupported committed run.
#[must_use = "a rejected manual operation still owns its committed run"]
pub enum AdmittedManualClearWsfMemoryCacheSelection {
    Accepted(AdmittedClearWsfMemoryCacheBody),
    Rejected(AdminOperationRun),
}

/// Name whether the body can purge or has already published its terminal decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedClearWsfMemoryCachePhase {
    Ready,
    Terminal(LeaseOutcome),
}

/// Retain the original run until one synchronous purge publishes a terminal decision.
#[must_use = "the admitted purge must execute or retain its committed run"]
pub struct AdmittedClearWsfMemoryCacheBody {
    phase: AdmittedClearWsfMemoryCachePhase,
    provenance: AdmittedClearWsfMemoryCacheProvenance,
    run: AdminOperationRun,
}

impl AdmittedClearWsfMemoryCacheBody {
    /// Select only the exact active recurring 04:00 server-local occurrence.
    pub fn select_scheduled(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedClearWsfMemoryCacheSelection {
        // wrong identities or source shapes remain entirely with the caller
        if !matches_clear_wsf_memory_cache_schedule(&admitted) {
            return AdmittedClearWsfMemoryCacheSelection::Rejected(admitted);
        }
        let (run, metadata) = admitted.into_parts();
        AdmittedClearWsfMemoryCacheSelection::Accepted(Self::new(
            run,
            AdmittedClearWsfMemoryCacheProvenance::RecurringScheduler(metadata),
        ))
    }

    /// Select one already-authorized manual run without fabricating scheduler telemetry.
    ///
    /// Authentication, administrator authorization and destructive confirmation belong to the
    /// caller that produced this committed run; this local selector grants none of them.
    pub fn select_authorized_manual(
        run: AdminOperationRun,
    ) -> AdmittedManualClearWsfMemoryCacheSelection {
        // exact logical and physical identity must precede any cache mutation
        if run.requested_operation() != AdminOperationName::ClearWsfMemoryCache
            || run.lease_operation() != AdminOperationName::ClearWsfMemoryCache
        {
            return AdmittedManualClearWsfMemoryCacheSelection::Rejected(run);
        }
        AdmittedManualClearWsfMemoryCacheSelection::Accepted(Self::new(
            run,
            AdmittedClearWsfMemoryCacheProvenance::ManualAdmin,
        ))
    }

    /// Construct one ready body after its selector proves the complete route identity.
    fn new(run: AdminOperationRun, provenance: AdmittedClearWsfMemoryCacheProvenance) -> Self {
        Self {
            phase: AdmittedClearWsfMemoryCachePhase::Ready,
            provenance,
            run,
        }
    }

    /// Return explicit scheduled or manual provenance.
    pub const fn provenance(&self) -> AdmittedClearWsfMemoryCacheProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the source actually supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual administration deliberately has no registration or scheduled-fire telemetry
        match self.provenance {
            AdmittedClearWsfMemoryCacheProvenance::RecurringScheduler(metadata) => Some(metadata),
            AdmittedClearWsfMemoryCacheProvenance::ManualAdmin => None,
        }
    }

    /// Borrow the exact committed controller without exposing terminal mutation.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Return whether execution remains ready or has closed effect admission.
    pub const fn phase(&self) -> AdmittedClearWsfMemoryCachePhase {
        self.phase
    }

    /// Issue one join-tracked heartbeat before terminalization.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one exact heartbeat and fail closed before any later purge or finish.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // every non-confirmed extension downgrades even a previously successful purge
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.set_terminal(LeaseOutcome::Failed);
        }
        observed
    }

    /// Invoke one synchronous local schedule purge under the original owner and lease gate.
    pub fn execute<C: WsfMemoryCache>(
        &mut self,
        scheduler: &super::ownership::SchedulerOwnership,
        cache: &mut C,
    ) -> AdmittedClearWsfMemoryCacheRun<C::Error> {
        // terminal bodies never replay the destructive local effect
        if let AdmittedClearWsfMemoryCachePhase::Terminal(outcome) = self.phase {
            return AdmittedClearWsfMemoryCacheRun::AlreadyTerminal { outcome };
        }
        let executed = self.run.start_new_effect(scheduler, || cache.purge());
        // every result closes heartbeat and new-effect admission without retry
        match executed {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedClearWsfMemoryCacheRun::Failed(
                    AdmittedClearWsfMemoryCacheError::EffectAdmission(source),
                )
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed);
                AdmittedClearWsfMemoryCacheRun::Failed(AdmittedClearWsfMemoryCacheError::Purge(
                    source,
                ))
            }
            Ok(Ok(())) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                AdmittedClearWsfMemoryCacheRun::Completed
            }
        }
    }

    /// Transfer only terminal custody to the join-gated finish wrapper.
    pub fn into_terminal(self) -> AdmittedClearWsfMemoryCacheTerminalTransition {
        // ready custody must retain its controller rather than expose early finish
        match self.phase {
            AdmittedClearWsfMemoryCachePhase::Ready => {
                AdmittedClearWsfMemoryCacheTerminalTransition::Pending(self)
            }
            AdmittedClearWsfMemoryCachePhase::Terminal(outcome) => {
                AdmittedClearWsfMemoryCacheTerminalTransition::Ready(
                    CompletedAdmittedClearWsfMemoryCache {
                        outcome,
                        provenance: self.provenance,
                        run: self.run,
                    },
                )
            }
        }
    }

    /// Stop heartbeat and effect admission before publishing a terminal decision.
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.phase = AdmittedClearWsfMemoryCachePhase::Terminal(outcome);
    }
}

/// Keep owner admission and cache-boundary failures distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedClearWsfMemoryCacheError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    Purge(E),
}

/// Report the one terminal execution result without exposing finish custody early.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedClearWsfMemoryCacheRun<E> {
    Completed,
    Failed(AdmittedClearWsfMemoryCacheError<E>),
    AlreadyTerminal { outcome: LeaseOutcome },
}

/// Preserve the still-ready body or its completed finish controller.
#[must_use = "pending custody cannot be finished"]
pub enum AdmittedClearWsfMemoryCacheTerminalTransition {
    Ready(CompletedAdmittedClearWsfMemoryCache),
    Pending(AdmittedClearWsfMemoryCacheBody),
}

/// Retain the stopped original controller until renewal joins and fenced finish complete.
#[must_use = "completed cache purge custody still requires token-fenced finish"]
pub struct CompletedAdmittedClearWsfMemoryCache {
    outcome: LeaseOutcome,
    provenance: AdmittedClearWsfMemoryCacheProvenance,
    run: AdminOperationRun,
}

impl CompletedAdmittedClearWsfMemoryCache {
    /// Return the conservative terminal decision used by the fenced finish.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Return explicit recurring or manual provenance after execution.
    pub const fn provenance(&self) -> AdmittedClearWsfMemoryCacheProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the source actually supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual administration deliberately retains no synthetic scheduler metadata
        match self.provenance {
            AdmittedClearWsfMemoryCacheProvenance::RecurringScheduler(metadata) => Some(metadata),
            AdmittedClearWsfMemoryCacheProvenance::ManualAdmin => None,
        }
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

/// Prove one sealed handoff came from the canonical active 04:00 server-local source.
fn matches_clear_wsf_memory_cache_schedule(
    admitted: &CurrentSchedulerAdmittedOwnerOperation,
) -> bool {
    let run = admitted.run();
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    let cadence = CLEAR_WSF_MEMORY_CACHE.cadence;
    // logical, physical, task and active recurring source identity must all agree
    if run.requested_operation() != AdminOperationName::ClearWsfMemoryCache
        || run.lease_operation() != AdminOperationName::ClearWsfMemoryCache
        || registration.name != "daily in-memory cache purge"
        || registration.task
            != SchedulerTask::OwnerOperation(AdminOperationName::ClearWsfMemoryCache)
        || !matches!(
            metadata.source(),
            CurrentSchedulerJobSource::Recurring { .. }
        )
    {
        return false;
    }
    // only the current canonical daily cadence can activate the destructive body
    matches!(
        registration.timing,
        RegistrationTiming::Scheduled(CalendarRegistration {
            hour: Some(hour),
            minute: SchedulerMinute::Exact(minute),
            second,
            time_zone,
        }) if hour == cadence.hour
            && minute == cadence.minute
            && second == cadence.second
            && time_zone == cadence.time_zone
    )
}
