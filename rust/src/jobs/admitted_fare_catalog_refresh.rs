//! execute admitted fare catalog refresh while preserving callback custody

use std::collections::{HashMap, HashSet};

use super::{
    admin_operation::{LeaseOutcome, OperationStatus},
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunFailure, AdminOperationRunInputs,
        AdminOperationRunPhase,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    fare_catalog_refresh::{
        FARE_CATALOG_DEFERRED_STARTUP_DELAY_MS, FARE_CATALOG_REFRESH_CADENCE,
        FareCatalogProviderResult, FareCatalogRefreshEffects, FareCatalogRefreshError,
        FareCatalogRefreshProgress, FareCatalogRefreshResult, FareCatalogRefreshStart,
        FareCatalogWarmEvent, FareCatalogWarmState, FareCatalogWarmToken,
        RunningFareCatalogRefresh, start_fare_catalog_refresh,
    },
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
    schedule::TimeZone,
};
use crate::api::admin_operations_route::AdminOperationName;

/// preserve exact scheduler or explicit manual origin
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedFareCatalogRefreshProvenance {
    Scheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

#[must_use = "rejected scheduled custody retains its committed run"]
pub enum AdmittedFareCatalogRefreshSelection {
    Accepted(Box<AdmittedFareCatalogRefreshBody>),
    Rejected(Box<CurrentSchedulerAdmittedOwnerOperation>),
}

#[must_use = "rejected manual custody retains its committed run"]
pub enum AdmittedManualFareCatalogRefreshSelection {
    Accepted(Box<AdmittedFareCatalogRefreshBody>),
    Rejected(Box<AdminOperationRun>),
}

/// select only the sealed deferred, hourly or daily source registrations
pub fn select_admitted_fare_catalog_refresh(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
) -> AdmittedFareCatalogRefreshSelection {
    let metadata = admitted.metadata();
    let registration = metadata.registration();
    let source_matches = match (registration.name, registration.timing, metadata.source()) {
        (
            "fare catalog cache",
            RegistrationTiming::Deferred {
                delay_ms,
                tracked: true,
                unref: true,
            },
            CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::TrackedBackground,
            },
        ) => delay_ms == FARE_CATALOG_DEFERRED_STARTUP_DELAY_MS as u64,
        (
            "hourly fare catalog cache refresh",
            RegistrationTiming::Scheduled(calendar),
            CurrentSchedulerJobSource::Recurring { .. },
        ) => {
            calendar.hour.is_none()
                && calendar.minute
                    == SchedulerMinute::Exact(FARE_CATALOG_REFRESH_CADENCE.hourly_minute)
                && calendar.second == FARE_CATALOG_REFRESH_CADENCE.hourly_second
                && calendar.time_zone == TimeZone::ServerLocal
        }
        (
            "daily fare catalog warmup",
            RegistrationTiming::Scheduled(calendar),
            CurrentSchedulerJobSource::Recurring { .. },
        ) => {
            calendar.hour == Some(FARE_CATALOG_REFRESH_CADENCE.daily_hour)
                && calendar.minute
                    == SchedulerMinute::Exact(FARE_CATALOG_REFRESH_CADENCE.daily_minute)
                && calendar.second == FARE_CATALOG_REFRESH_CADENCE.daily_second
                && calendar.time_zone == TimeZone::AmericaLosAngeles
        }
        _ => false,
    };
    let matches = source_matches
        && registration.task
            == SchedulerTask::OwnerOperation(AdminOperationName::FareCatalogRefresh)
        && admitted.run().requested_operation() == AdminOperationName::FareCatalogRefresh
        && admitted.run().lease_operation() == AdminOperationName::FareCatalogRefresh;
    // mismatched source custody remains untouched
    if !matches {
        return AdmittedFareCatalogRefreshSelection::Rejected(Box::new(admitted));
    }
    let (run, metadata) = admitted.into_parts();
    AdmittedFareCatalogRefreshSelection::Accepted(Box::new(AdmittedFareCatalogRefreshBody::new(
        run,
        AdmittedFareCatalogRefreshProvenance::Scheduler(metadata),
    )))
}

/// select only the explicitly authorized dedicated manual key
pub fn select_admitted_manual_fare_catalog_refresh(
    run: AdminOperationRun,
) -> AdmittedManualFareCatalogRefreshSelection {
    // logical and physical identities must both remain dedicated
    if run.requested_operation() != AdminOperationName::FareCatalogRefresh
        || run.lease_operation() != AdminOperationName::FareCatalogRefresh
    {
        return AdmittedManualFareCatalogRefreshSelection::Rejected(Box::new(run));
    }
    AdmittedManualFareCatalogRefreshSelection::Accepted(Box::new(
        AdmittedFareCatalogRefreshBody::new(run, AdmittedFareCatalogRefreshProvenance::ManualAdmin),
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedFareCatalogRefreshPhase {
    Ready,
    Running,
    Terminal,
}

enum AdmittedFareCatalogRefreshState {
    Ready,
    Running {
        active_tokens: HashSet<FareCatalogWarmToken>,
        captured_owner: AdmissionTicket,
        running: RunningFareCatalogRefresh,
    },
    Terminal {
        detached: DetachedFareCatalogWarmCustody,
        outcome: LeaseOutcome,
        result: Option<FareCatalogRefreshResult>,
    },
}

/// retain the original committed run through every awaited daily callback
#[must_use = "fare catalog body must reach terminal custody"]
pub struct AdmittedFareCatalogRefreshBody {
    provenance: AdmittedFareCatalogRefreshProvenance,
    run: AdminOperationRun,
    state: AdmittedFareCatalogRefreshState,
}

impl AdmittedFareCatalogRefreshBody {
    /// construct one common scheduled or manual body
    fn new(run: AdminOperationRun, provenance: AdmittedFareCatalogRefreshProvenance) -> Self {
        Self {
            provenance,
            run,
            state: AdmittedFareCatalogRefreshState::Ready,
        }
    }

    /// report explicit origin without fabricating scheduler metadata
    pub const fn provenance(&self) -> AdmittedFareCatalogRefreshProvenance {
        self.provenance
    }

    /// return only real scheduler metadata
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        match self.provenance {
            AdmittedFareCatalogRefreshProvenance::Scheduler(metadata) => Some(metadata),
            AdmittedFareCatalogRefreshProvenance::ManualAdmin => None,
        }
    }

    /// report current callback custody
    pub const fn phase(&self) -> AdmittedFareCatalogRefreshPhase {
        match self.state {
            AdmittedFareCatalogRefreshState::Ready => AdmittedFareCatalogRefreshPhase::Ready,
            AdmittedFareCatalogRefreshState::Running { .. } => {
                AdmittedFareCatalogRefreshPhase::Running
            }
            AdmittedFareCatalogRefreshState::Terminal { .. } => {
                AdmittedFareCatalogRefreshPhase::Terminal
            }
        }
    }

    /// issue one join-tracked renewal
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// observe lease loss and retire only exact local reservations
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        warms: &mut FareCatalogWarmState,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // matched loss closes callbacks and releases only locally owned tokens
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.fail_and_retire(warms);
        }
        observed
    }

    /// start the exact today barrier under the original run gate
    pub fn start<E: FareCatalogRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        warms: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> AdmittedFareCatalogRefreshStep<E::Error> {
        // start is single-use and never retries a terminal outcome
        if !matches!(self.state, AdmittedFareCatalogRefreshState::Ready) {
            return AdmittedFareCatalogRefreshStep::NotReady {
                phase: self.phase(),
            };
        }
        let executed = self.run.start_new_effect(scheduler, || {
            let captured_owner = scheduler
                .admit()
                .map_err(AdmittedFareCatalogRefreshError::OwnerCapture)?;
            let mut tracking = TrackingFareCatalogEffects::new(effects);
            let started = start_fare_catalog_refresh(warms, &mut tracking)
                .map_err(AdmittedFareCatalogRefreshError::Refresh)?;
            Ok((captured_owner, started, tracking.started))
        });
        match executed {
            Err(source) => {
                self.set_failed(DetachedFareCatalogWarmCustody::empty());
                AdmittedFareCatalogRefreshStep::Failed(
                    AdmittedFareCatalogRefreshError::EffectAdmission(source),
                )
            }
            Ok(Err(source)) => {
                self.set_failed(DetachedFareCatalogWarmCustody::empty());
                AdmittedFareCatalogRefreshStep::Failed(source)
            }
            Ok(Ok((captured_owner, FareCatalogRefreshStart::Running(running), started))) => {
                self.state = AdmittedFareCatalogRefreshState::Running {
                    active_tokens: started.into_iter().collect(),
                    captured_owner,
                    running,
                };
                AdmittedFareCatalogRefreshStep::Running
            }
            Ok(Ok((captured_owner, FareCatalogRefreshStart::Completed(result), started))) => {
                let detached = DetachedFareCatalogWarmCustody::new(captured_owner, started);
                self.set_succeeded(result, detached);
                AdmittedFareCatalogRefreshStep::Completed(result)
            }
        }
    }

    /// accept only an exact current daily provider callback before any store start
    pub fn complete_provider<E: FareCatalogRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: FareCatalogWarmToken,
        outcome: Result<FareCatalogProviderResult<E::Catalog>, E::Error>,
        warms: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> AdmittedFareCatalogProviderCallback<E::Catalog, E::Error> {
        let AdmittedFareCatalogRefreshState::Running {
            active_tokens,
            captured_owner,
            running,
        } = &mut self.state
        else {
            return AdmittedFareCatalogProviderCallback::Rejected { outcome, token };
        };
        // both wrapper and core membership must be exact before the callback can start a store
        if !active_tokens.contains(&token)
            || !running.owns_active_token(token)
            || !warms.is_provider_token(token)
        {
            return AdmittedFareCatalogProviderCallback::Rejected { outcome, token };
        }
        let terminal = !matches!(&outcome, Ok(FareCatalogProviderResult::Cacheable(_)));
        let mut tracking = TrackingFareCatalogEffects::new(effects);
        let executed = self.run.start_new_effect(scheduler, || {
            running.complete_provider(token, outcome, warms, &mut tracking)
        });
        match executed {
            Err(source) => {
                running.retire_active_reservations(warms);
                let detached = DetachedFareCatalogWarmCustody::empty();
                self.set_failed(detached);
                AdmittedFareCatalogProviderCallback::Failed(
                    AdmittedFareCatalogRefreshError::EffectAdmission(source),
                )
            }
            Ok(Err(source)) => {
                active_tokens.remove(&token);
                running.retire_active_reservations(warms);
                self.set_failed(DetachedFareCatalogWarmCustody::empty());
                AdmittedFareCatalogProviderCallback::Failed(
                    AdmittedFareCatalogRefreshError::Refresh(source),
                )
            }
            Ok(Ok(progress)) => {
                if terminal {
                    active_tokens.remove(&token);
                }
                let started = std::mem::take(&mut tracking.started);
                match progress {
                    FareCatalogRefreshProgress::Running => {
                        active_tokens.extend(started);
                        AdmittedFareCatalogProviderCallback::Accepted(
                            AdmittedFareCatalogRefreshStep::Running,
                        )
                    }
                    FareCatalogRefreshProgress::Completed(result) => {
                        let detached =
                            DetachedFareCatalogWarmCustody::new(*captured_owner, started);
                        self.set_succeeded(result, detached);
                        AdmittedFareCatalogProviderCallback::Accepted(
                            AdmittedFareCatalogRefreshStep::Completed(result),
                        )
                    }
                }
            }
        }
    }

    /// accept only an exact current daily store callback
    pub fn complete_store<E: FareCatalogRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: FareCatalogWarmToken,
        outcome: Result<(), E::Error>,
        warms: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> AdmittedFareCatalogStoreCallback<E::Error> {
        let AdmittedFareCatalogRefreshState::Running {
            active_tokens,
            captured_owner,
            running,
        } = &mut self.state
        else {
            return AdmittedFareCatalogStoreCallback::Rejected { outcome, token };
        };
        // a detached or stale token cannot release or advance this barrier
        if !active_tokens.contains(&token)
            || !running.owns_active_token(token)
            || !warms.is_store_token(token)
        {
            return AdmittedFareCatalogStoreCallback::Rejected { outcome, token };
        }
        let mut tracking = TrackingFareCatalogEffects::new(effects);
        let executed = self.run.start_new_effect(scheduler, || {
            running.complete_store(token, outcome, warms, &mut tracking)
        });
        match executed {
            Err(source) => {
                running.retire_active_reservations(warms);
                self.set_failed(DetachedFareCatalogWarmCustody::empty());
                AdmittedFareCatalogStoreCallback::Failed(
                    AdmittedFareCatalogRefreshError::EffectAdmission(source),
                )
            }
            Ok(Err(source)) => {
                active_tokens.remove(&token);
                running.retire_active_reservations(warms);
                self.set_failed(DetachedFareCatalogWarmCustody::empty());
                AdmittedFareCatalogStoreCallback::Failed(AdmittedFareCatalogRefreshError::Refresh(
                    source,
                ))
            }
            Ok(Ok(progress)) => {
                active_tokens.remove(&token);
                let started = std::mem::take(&mut tracking.started);
                match progress {
                    FareCatalogRefreshProgress::Running => {
                        active_tokens.extend(started);
                        AdmittedFareCatalogStoreCallback::Accepted(
                            AdmittedFareCatalogRefreshStep::Running,
                        )
                    }
                    FareCatalogRefreshProgress::Completed(result) => {
                        let detached =
                            DetachedFareCatalogWarmCustody::new(*captured_owner, started);
                        self.set_succeeded(result, detached);
                        AdmittedFareCatalogStoreCallback::Accepted(
                            AdmittedFareCatalogRefreshStep::Completed(result),
                        )
                    }
                }
            }
        }
    }

    /// transfer only stopped terminal custody
    pub fn into_terminal(self) -> AdmittedFareCatalogTerminalTransition {
        match self.state {
            AdmittedFareCatalogRefreshState::Terminal {
                detached,
                outcome,
                result,
            } => {
                AdmittedFareCatalogTerminalTransition::Ready(CompletedAdmittedFareCatalogRefresh {
                    detached,
                    outcome,
                    provenance: self.provenance,
                    result,
                    run: self.run,
                })
            }
            _ => AdmittedFareCatalogTerminalTransition::Pending(self),
        }
    }

    /// retire current reservations and close the original run
    fn fail_and_retire(&mut self, warms: &mut FareCatalogWarmState) {
        match &mut self.state {
            AdmittedFareCatalogRefreshState::Running { running, .. } => {
                running.retire_active_reservations(warms);
            }
            AdmittedFareCatalogRefreshState::Terminal { detached, .. } => {
                detached.seal_and_retire(warms);
            }
            AdmittedFareCatalogRefreshState::Ready => {}
        }
        self.set_failed(DetachedFareCatalogWarmCustody::empty());
    }

    /// publish one failed stopped state
    fn set_failed(&mut self, detached: DetachedFareCatalogWarmCustody) {
        self.run.stop_heartbeat();
        self.state = AdmittedFareCatalogRefreshState::Terminal {
            detached,
            outcome: LeaseOutcome::Failed,
            result: None,
        };
    }

    /// publish one successful stopped state with detached due custody
    fn set_succeeded(
        &mut self,
        result: FareCatalogRefreshResult,
        detached: DetachedFareCatalogWarmCustody,
    ) {
        self.run.stop_heartbeat();
        self.state = AdmittedFareCatalogRefreshState::Terminal {
            detached,
            outcome: LeaseOutcome::Succeeded,
            result: Some(result),
        };
    }
}

/// preserve admission, owner capture and required due-selection failures
pub enum AdmittedFareCatalogRefreshError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    OwnerCapture(AdmissionError),
    Refresh(FareCatalogRefreshError<E>),
}

#[must_use = "callback progress controls terminal custody"]
pub enum AdmittedFareCatalogRefreshStep<E> {
    Running,
    Completed(FareCatalogRefreshResult),
    Failed(AdmittedFareCatalogRefreshError<E>),
    NotReady {
        phase: AdmittedFareCatalogRefreshPhase,
    },
}

#[must_use = "a rejected provider callback retains its outcome"]
pub enum AdmittedFareCatalogProviderCallback<C, E> {
    Accepted(AdmittedFareCatalogRefreshStep<E>),
    Failed(AdmittedFareCatalogRefreshError<E>),
    Rejected {
        outcome: Result<FareCatalogProviderResult<C>, E>,
        token: FareCatalogWarmToken,
    },
}

#[must_use = "a rejected store callback retains its outcome"]
pub enum AdmittedFareCatalogStoreCallback<E> {
    Accepted(AdmittedFareCatalogRefreshStep<E>),
    Failed(AdmittedFareCatalogRefreshError<E>),
    Rejected {
        outcome: Result<(), E>,
        token: FareCatalogWarmToken,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DetachedFareCatalogWarmStage {
    Provider,
    Store,
}

/// retain exact untracked due tokens under the captured original owner
pub struct DetachedFareCatalogWarmCustody {
    captured_owner: Option<AdmissionTicket>,
    sealed: bool,
    tokens: HashMap<FareCatalogWarmToken, DetachedFareCatalogWarmStage>,
}

impl DetachedFareCatalogWarmCustody {
    /// construct empty custody for a run with no detached work
    fn empty() -> Self {
        Self {
            captured_owner: None,
            sealed: false,
            tokens: HashMap::new(),
        }
    }

    /// capture every exact due provider token under the validated owner
    fn new(captured_owner: AdmissionTicket, tokens: Vec<FareCatalogWarmToken>) -> Self {
        Self {
            captured_owner: Some(captured_owner),
            sealed: false,
            tokens: tokens
                .into_iter()
                .map(|token| (token, DetachedFareCatalogWarmStage::Provider))
                .collect(),
        }
    }

    /// report the number of exact outstanding local reservations
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// report whether detached custody is empty
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// retire every exact reservation without claiming provider cancellation
    fn seal_and_retire(&mut self, warms: &mut FareCatalogWarmState) {
        self.sealed = true;
        // local reservation cleanup leaves unrelated and already-handed work untouched
        for token in self.tokens.keys().copied().collect::<Vec<_>>() {
            warms.retire_exact(token);
        }
        self.tokens.clear();
    }
}

#[must_use = "terminal fare catalog custody still requires fenced finish"]
pub struct CompletedAdmittedFareCatalogRefresh {
    detached: DetachedFareCatalogWarmCustody,
    outcome: LeaseOutcome,
    provenance: AdmittedFareCatalogRefreshProvenance,
    result: Option<FareCatalogRefreshResult>,
    run: AdminOperationRun,
}

impl CompletedAdmittedFareCatalogRefresh {
    /// borrow exact detached due custody
    pub const fn detached(&self) -> &DetachedFareCatalogWarmCustody {
        &self.detached
    }

    /// return outer operation outcome
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// return explicit scheduled or manual provenance
    pub const fn provenance(&self) -> AdmittedFareCatalogRefreshProvenance {
        self.provenance
    }

    /// return successful outer result without detached outcomes
    pub const fn result(&self) -> Option<FareCatalogRefreshResult> {
        self.result
    }

    /// observe late lease loss and seal detached provider-to-store starts
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        warms: &mut FareCatalogWarmState,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // late matched loss overrides success and retires exact detached reservations
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
            self.detached.seal_and_retire(warms);
        }
        observed
    }

    /// accept an exact detached provider callback only under captured owner validation
    pub fn complete_detached_provider<E: FareCatalogRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: FareCatalogWarmToken,
        outcome: Result<FareCatalogProviderResult<E::Catalog>, E::Error>,
        warms: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> DetachedFareCatalogProviderCallback<E::Catalog, E::Error> {
        // only exact provider-stage tokens can cross the store boundary
        if self.run.renewal_in_flight()
            || self.detached.sealed
            || self.detached.tokens.get(&token) != Some(&DetachedFareCatalogWarmStage::Provider)
            || !warms.is_provider_token(token)
        {
            return DetachedFareCatalogProviderCallback::Rejected { outcome, token };
        }
        let Some(ticket) = self.detached.captured_owner else {
            return DetachedFareCatalogProviderCallback::Rejected { outcome, token };
        };
        // owner loss seals every remaining due token before any store start
        if let Err(source) = scheduler.validate(ticket) {
            self.detached.seal_and_retire(warms);
            return DetachedFareCatalogProviderCallback::OwnerLost {
                outcome,
                source,
                token,
            };
        }
        let cacheable = matches!(&outcome, Ok(FareCatalogProviderResult::Cacheable(_)));
        let event = warms.complete_provider(token, outcome, effects);
        // only a cacheable exact callback remains owned through its store callback
        if cacheable && matches!(event, FareCatalogWarmEvent::Saving { .. }) {
            self.detached
                .tokens
                .insert(token, DetachedFareCatalogWarmStage::Store);
        } else {
            self.detached.tokens.remove(&token);
        }
        DetachedFareCatalogProviderCallback::Accepted(event)
    }

    /// accept one exact detached store callback for cleanup only
    pub fn complete_detached_store<E>(
        &mut self,
        token: FareCatalogWarmToken,
        outcome: Result<(), E>,
        warms: &mut FareCatalogWarmState,
    ) -> DetachedFareCatalogStoreCallback<E> {
        // provider-stage, sealed or unrelated callbacks retain caller custody
        if self.detached.sealed
            || self.detached.tokens.get(&token) != Some(&DetachedFareCatalogWarmStage::Store)
            || !warms.is_store_token(token)
        {
            return DetachedFareCatalogStoreCallback::Rejected { outcome, token };
        }
        let event = warms.complete_store(token, outcome);
        self.detached.tokens.remove(&token);
        DetachedFareCatalogStoreCallback::Accepted(event)
    }

    /// perform the original token-fenced terminal write
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
        warms: &mut FareCatalogWarmState,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        let original_started_at_ms = self.run.state().started_at_ms;
        let result = self.run.finish(inputs, database, self.outcome);
        let expected_status = match self.outcome {
            LeaseOutcome::Succeeded => OperationStatus::Succeeded,
            LeaseOutcome::Failed => OperationStatus::Failed,
        };
        // known replacement or irreversible finish uncertainty seals detached starts
        let retire_detached = match &result {
            Ok(finished) => {
                !finished.updated
                    || finished.state.started_at_ms != original_started_at_ms
                    || finished.state.status != expected_status
            }
            Err(AdminOperationFinishError::Failure(source)) => {
                finish_failure_crossed_irreversible_boundary(source)
            }
            Err(
                AdminOperationFinishError::NotStopped
                | AdminOperationFinishError::RenewalOutstanding
                | AdminOperationFinishError::AlreadyAttempted,
            ) => false,
        };
        // local retirement never claims already-handed provider or store cancellation
        if retire_detached {
            self.detached.seal_and_retire(warms);
        }
        result
    }
}

/// report whether finish may have changed or lost authoritative token ownership
fn finish_failure_crossed_irreversible_boundary<I, D>(
    failure: &AdminOperationRunFailure<I, D>,
) -> bool {
    // only mutation and authoritative readback phases cross the irreversible boundary
    match failure {
        AdminOperationRunFailure::Database { phase, .. }
        | AdminOperationRunFailure::FenceLost { phase }
        | AdminOperationRunFailure::Cardinality { phase, .. }
        | AdminOperationRunFailure::RowMismatch { phase, .. } => matches!(
            phase,
            AdminOperationRunPhase::Finish | AdminOperationRunPhase::ReadState
        ),
        AdminOperationRunFailure::Admission(_)
        | AdminOperationRunFailure::Input { .. }
        | AdminOperationRunFailure::InvalidDate { .. }
        | AdminOperationRunFailure::LeaseDeadlineOverflow => false,
    }
}

#[must_use = "pending fare catalog custody cannot finish"]
pub enum AdmittedFareCatalogTerminalTransition {
    Ready(CompletedAdmittedFareCatalogRefresh),
    Pending(AdmittedFareCatalogRefreshBody),
}

#[must_use = "rejected detached provider callbacks retain their outcome"]
pub enum DetachedFareCatalogProviderCallback<C, E> {
    Accepted(FareCatalogWarmEvent),
    OwnerLost {
        outcome: Result<FareCatalogProviderResult<C>, E>,
        source: AdmissionError,
        token: FareCatalogWarmToken,
    },
    Rejected {
        outcome: Result<FareCatalogProviderResult<C>, E>,
        token: FareCatalogWarmToken,
    },
}

#[must_use = "rejected detached store callbacks retain their outcome"]
pub enum DetachedFareCatalogStoreCallback<E> {
    Accepted(FareCatalogWarmEvent),
    Rejected {
        outcome: Result<(), E>,
        token: FareCatalogWarmToken,
    },
}

/// record provider tokens while forwarding the concrete effect port unchanged
struct TrackingFareCatalogEffects<'a, E> {
    inner: &'a mut E,
    started: Vec<FareCatalogWarmToken>,
}

impl<'a, E> TrackingFareCatalogEffects<'a, E> {
    /// bind one forwarding effect port
    fn new(inner: &'a mut E) -> Self {
        Self {
            inner,
            started: Vec::new(),
        }
    }
}

impl<E: FareCatalogRefreshEffects> FareCatalogRefreshEffects for TrackingFareCatalogEffects<'_, E> {
    type Catalog = E::Catalog;
    type Error = E::Error;

    /// forward the Pacific business date
    fn current_pacific_trip_date(&mut self) -> String {
        self.inner.current_pacific_trip_date()
    }

    /// record exact provider token before forwarding its start
    fn start_catalog_provider(
        &mut self,
        request: &super::fare_catalog_refresh::FareCatalogRequest,
        token: FareCatalogWarmToken,
    ) {
        self.started.push(token);
        self.inner.start_catalog_provider(request, token);
    }

    /// forward one exact store start
    fn start_catalog_store(&mut self, catalog: Self::Catalog, token: FareCatalogWarmToken) {
        self.inner.start_catalog_store(catalog, token);
    }

    /// forward the due-phase clock
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.inner.now_epoch_milliseconds()
    }

    /// forward bounded due selection
    fn find_refresh_candidates(
        &mut self,
        before_epoch_seconds: i64,
        limit: usize,
    ) -> Result<Vec<super::fare_catalog_refresh::FareCatalogRequest>, Self::Error> {
        self.inner
            .find_refresh_candidates(before_epoch_seconds, limit)
    }
}

#[cfg(test)]
#[path = "admitted_fare_catalog_refresh_tests.rs"]
mod tests;
