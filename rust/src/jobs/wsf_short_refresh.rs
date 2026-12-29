//! One-minute WSF status refresh with isolated forecast and notification boundaries.

use std::{
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
};

use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::schedule::TimeZone;

pub const WSF_ESTIMATE_REFRESH_INTERVAL_MS: i64 = 5 * 60 * 1_000;
pub const WSF_ENVIRONMENT_REFRESH_INTERVAL_MS: i64 = 60 * 60 * 1_000;

/// Preserve the exact every-minute server-local cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EveryMinuteCadence {
    pub second: u8,
    pub time_zone: TimeZone,
}

/// Distinguish the scheduler-owner notification path from fallback and manual paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfShortRefreshInvocation {
    SchedulerActiveNotifying,
    SchedulerFallbackNonNotifying,
    ManualNonNotifying,
}

impl WsfShortRefreshInvocation {
    /// Enable notification modules only for the scheduler-active internal operation.
    const fn sends_notifications(self) -> bool {
        matches!(self, Self::SchedulerActiveNotifying)
    }
}

/// Preserve shared registry, cadence, shutdown, and notification policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfShortRefreshJob {
    pub cadence: EveryMinuteCadence,
    pub entrypoint_selector: &'static str,
    pub lease_operation: &'static str,
    pub notifications: &'static str,
    pub notifying_job_id: &'static str,
    pub notifying_registry_operation: &'static str,
    pub non_notifying_job_id: &'static str,
    pub non_notifying_registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const WSF_SHORT_REFRESH: WsfShortRefreshJob = WsfShortRefreshJob {
    cadence: EveryMinuteCadence {
        second: 0,
        time_zone: TimeZone::ServerLocal,
    },
    entrypoint_selector: "all-web-entrypoints",
    lease_operation: "wsf-refresh",
    notifications: "scheduler active sends cancellation, delay, then sailing lifecycle; fallback and manual paths send none",
    notifying_job_id: "job.wsf-short-notifying-refresh",
    notifying_registry_operation: "wsf-short-notifying-refresh",
    non_notifying_job_id: "job.wsf-short-refresh",
    non_notifying_registry_operation: "wsf-short-refresh",
    retry: "no automatic job retry",
    shutdown: "outer registry invocation tracked; nested estimate, tide, and weather work untracked",
};

/// Identify each independently guarded best-effort background refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBackgroundRefresh {
    Estimates,
    Tide,
    Weather,
}

/// Fence a later background completion to the task that started it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfBackgroundToken {
    state_id: u64,
    sequence: u64,
}

/// Bind a foreground short invocation to its exact local state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WsfLocalShortToken {
    state_id: u64,
    sequence: u64,
}

static NEXT_WSF_SHORT_STATE_ID: AtomicU64 = AtomicU64::new(1);

/// Tell the local state whether an initiated background task remains in flight.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBackgroundStart {
    Completed,
    Pending,
}

/// Report exact admission or initiation behavior without exposing provider errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBackgroundDecision {
    NotReached,
    SkippedEmpty,
    SkippedInFlight,
    SkippedRecent,
    StartedCompleted,
    StartedPending(WsfBackgroundToken),
    Failed,
}

/// Track one process-local overlap and start-rate guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct BackgroundSlot {
    active: Option<WsfBackgroundToken>,
    last_started_at_ms: i64,
}

impl BackgroundSlot {
    /// Construct the Node module's initial null-promise and zero-clock state.
    const fn idle() -> Self {
        Self {
            active: None,
            last_started_at_ms: 0,
        }
    }
}

/// Own the process-local short, estimate, tide, and weather overlap guards.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfShortRefreshState {
    state_id: u64,
    estimate: BackgroundSlot,
    next_background_token: u64,
    next_short_token: u64,
    short_active: Option<WsfLocalShortToken>,
    tide: BackgroundSlot,
    weather: BackgroundSlot,
}

impl WsfShortRefreshState {
    /// Construct the current module-level initial state.
    pub fn idle() -> Self {
        let state_id = NEXT_WSF_SHORT_STATE_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .expect("WSF short refresh owner space exhausted");
        Self {
            state_id,
            estimate: BackgroundSlot::idle(),
            next_background_token: 1,
            next_short_token: 1,
            short_active: None,
            tide: BackgroundSlot::idle(),
            weather: BackgroundSlot::idle(),
        }
    }

    /// Clear only the exact still-active best-effort task.
    pub fn complete_background(
        &mut self,
        kind: WsfBackgroundRefresh,
        token: WsfBackgroundToken,
    ) -> bool {
        // a stale completion cannot clear a different active task
        if !self.owns_background(kind, token) {
            return false;
        }
        self.background_slot_mut(kind).active = None;
        true
    }

    /// Prove an admitted background token is current without clearing the source guard.
    pub(super) fn owns_background(
        &self,
        kind: WsfBackgroundRefresh,
        token: WsfBackgroundToken,
    ) -> bool {
        let slot = match kind {
            WsfBackgroundRefresh::Estimates => &self.estimate,
            WsfBackgroundRefresh::Tide => &self.tide,
            WsfBackgroundRefresh::Weather => &self.weather,
        };
        slot.active == Some(token)
    }

    /// Expose whether short-refresh overlap admission is currently occupied.
    pub const fn short_refresh_in_flight(&self) -> bool {
        self.short_active.is_some()
    }

    /// Select one background slot without exposing mutable fields to adapters.
    fn background_slot_mut(&mut self, kind: WsfBackgroundRefresh) -> &mut BackgroundSlot {
        // keep all background completion and admission paths centralized
        match kind {
            WsfBackgroundRefresh::Estimates => &mut self.estimate,
            WsfBackgroundRefresh::Tide => &mut self.tide,
            WsfBackgroundRefresh::Weather => &mut self.weather,
        }
    }

    /// Reserve one background token after its overlap and rate checks pass.
    fn reserve_background(
        &mut self,
        kind: WsfBackgroundRefresh,
        now_ms: i64,
        interval_ms: i64,
    ) -> Result<WsfBackgroundToken, WsfBackgroundDecision> {
        let slot = *self.background_slot_mut(kind);
        // an active promise wins before the clock is read in the Node source
        if slot.active.is_some() {
            return Err(WsfBackgroundDecision::SkippedInFlight);
        }
        // clock rollback and sub-interval elapsed time both preserve the rate limit
        if now_ms.saturating_sub(slot.last_started_at_ms) < interval_ms {
            return Err(WsfBackgroundDecision::SkippedRecent);
        }
        let token = WsfBackgroundToken {
            state_id: self.state_id,
            sequence: self.next_background_token,
        };
        self.next_background_token = self
            .next_background_token
            .checked_add(1)
            .expect("WSF background token space exhausted");
        let slot = self.background_slot_mut(kind);
        slot.active = Some(token);
        slot.last_started_at_ms = now_ms;
        Ok(token)
    }

    /// Reserve the process-local short-refresh overlap guard.
    fn reserve_short(&mut self) -> Option<WsfLocalShortToken> {
        // mirror the shared promise guard before any provider effect starts
        if self.short_active.is_some() {
            return None;
        }
        let token = WsfLocalShortToken {
            state_id: self.state_id,
            sequence: self.next_short_token,
        };
        self.next_short_token = self
            .next_short_token
            .checked_add(1)
            .expect("WSF short-refresh token space exhausted");
        self.short_active = Some(token);
        Some(token)
    }

    /// Clear only the short invocation that owns the local overlap guard.
    fn finish_short(&mut self, token: WsfLocalShortToken) {
        // stale cleanup cannot release a newer invocation
        if self.short_active == Some(token) {
            self.short_active = None;
        }
    }
}

/// Keep the source short-refresh providers independently injectable from forecast launch.
pub trait WsfShortRefreshProviderEffects {
    type Error;
    type Schedules;

    /// Refresh vessel status before capacity or notification work.
    fn update_vessel_status(&mut self) -> Result<(), Self::Error>;

    /// Refresh capacity and return the exact schedules passed to estimates.
    fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error>;

    /// Report whether capacity returned no schedules.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool;

    /// Read the local clock at the exact background guard that requests it.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64;

    /// Load all three notification modules before the first category send.
    fn load_notification_senders(&mut self) -> Result<(), Self::Error>;

    /// Send eligible cancellation notifications first.
    fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error>;

    /// Send eligible delay notifications second.
    fn send_delay_notifications(&mut self) -> Result<(), Self::Error>;

    /// Send eligible sailing-lifecycle notifications third.
    fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error>;

    /// Initiate best-effort tide refresh from the foreground `finally` path.
    fn start_tide(&mut self, token: WsfBackgroundToken) -> Result<WsfBackgroundStart, Self::Error>;

    /// Initiate best-effort weather refresh independently after tide admission.
    fn start_weather(
        &mut self,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error>;
}

/// Bind the legacy injected launch to the same foreground and background guards.
pub trait WsfShortRefreshEffects: WsfShortRefreshProviderEffects {
    /// Initiate isolated estimate work without joining it to the short refresh.
    fn start_estimates(
        &mut self,
        schedules: Self::Schedules,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error>;
}

/// Supply true asynchronous foreground effects while retaining synchronous background custody.
pub trait WsfShortRefreshAsyncEffects {
    type Error;
    type Schedules;

    /// Await vessel status before capacity or notification work begins.
    fn update_vessel_status(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await capacity and retain its exact affected schedules for detached estimates.
    fn update_capacity(
        &mut self,
    ) -> impl Future<Output = Result<Self::Schedules, Self::Error>> + '_;

    /// Report whether capacity returned no schedules.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool;

    /// Read the local clock only after the corresponding background guard permits it.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64;

    /// Await loading all notification senders before the first category send.
    fn load_notification_senders(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await eligible cancellation notifications first.
    fn send_cancellation_notifications(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await eligible delay notifications second.
    fn send_delay_notifications(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Await eligible sailing-lifecycle notifications third.
    fn send_sailing_lifecycle_notifications(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// Initiate best-effort tide refresh from the shared finally admission path.
    fn start_tide(&mut self, token: WsfBackgroundToken) -> Result<WsfBackgroundStart, Self::Error>;

    /// Initiate best-effort weather refresh independently after tide admission.
    fn start_weather(
        &mut self,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error>;
}

/// Name foreground phases whose errors reject the outer registry operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfShortRefreshPhase {
    VesselStatus,
    Capacity,
    LoadNotificationSenders,
    CancellationNotifications,
    DelayNotifications,
    SailingLifecycleNotifications,
}

/// Preserve the independent tide and weather decisions from the finally path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfEnvironmentRefreshReport {
    pub tide: WsfBackgroundDecision,
    pub weather: WsfBackgroundDecision,
}

/// Report successful foreground work and nonblocking background decisions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfShortRefreshReport {
    pub estimates: WsfBackgroundDecision,
    pub environment: WsfEnvironmentRefreshReport,
    pub notifications_sent: u8,
}

/// Preserve a foreground failure while proving the finally path still ran.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfShortRefreshError<E> {
    pub environment: WsfEnvironmentRefreshReport,
    pub phase: WsfShortRefreshPhase,
    pub source: E,
}

/// Hold an admitted local overlap token until the foreground and finally paths finish.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started short refresh must run or explicitly release its local overlap guard"]
pub struct RunningWsfShortRefresh {
    invocation: WsfShortRefreshInvocation,
    short_token: WsfLocalShortToken,
    ticket: AdmissionTicket,
}

impl RunningWsfShortRefresh {
    /// Release a never-run local guard without initiating provider work.
    pub fn cancel(self, state: &mut WsfShortRefreshState) {
        state.finish_short(self.short_token);
    }

    /// Revalidate ownership, run the ordered foreground, then always admit environment work.
    pub fn run<E: WsfShortRefreshEffects>(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        effects: &mut E,
    ) -> Result<WsfShortRefreshReport, WsfShortRefreshRunError<E::Error>> {
        self.run_with_estimates(scheduler, state, effects, E::start_estimates)
    }

    /// Await the true foreground while retaining the same local guard through final cleanup.
    ///
    /// Once called, this future owns the move-only invocation and must be driven to completion.
    /// Dropping it cannot prove whether an awaited effect continued, so the local guard remains
    /// occupied and callers must not reuse that state as if cleanup or cancellation completed.
    pub async fn run_async<E: WsfShortRefreshAsyncEffects, S>(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        effects: &mut E,
        start_estimates: impl FnOnce(
            &mut E,
            E::Schedules,
            WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, S>,
    ) -> Result<WsfShortRefreshReport, WsfShortRefreshRunError<E::Error>> {
        self.run_async_guarded(scheduler, state, effects, start_estimates, || false)
            .await
    }

    /// Await each outer phase only while the retained lease controller remains live.
    ///
    /// The probe gates new phase handoffs; an already-admitted inner future still owns its own
    /// terminal custody and must be driven to completion by the runtime supervisor.
    pub async fn run_async_guarded<E: WsfShortRefreshAsyncEffects, S>(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        effects: &mut E,
        start_estimates: impl FnOnce(
            &mut E,
            E::Schedules,
            WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, S>,
        mut is_revoked: impl FnMut() -> bool,
    ) -> Result<WsfShortRefreshReport, WsfShortRefreshRunError<E::Error>> {
        // a same-sequence invocation from another state cannot start provider work
        if state.short_active != Some(self.short_token) {
            return Err(WsfShortRefreshRunError::ForeignLocalState(self));
        }
        // ownership loss before the first await proves no provider effect started
        if let Err(error) = scheduler.validate(self.ticket) {
            state.finish_short(self.short_token);
            return Err(WsfShortRefreshRunError::Admission(error));
        }
        let foreground = run_foreground_async_guarded(
            self.invocation,
            state,
            effects,
            start_estimates,
            &mut is_revoked,
        )
        .await;
        let environment = match &foreground {
            // preserve a typed provider error but forbid new environment handoffs after loss
            Err(WsfAsyncForegroundError::Effect(_, _)) if is_revoked() => {
                Ok(WsfEnvironmentRefreshReport {
                    tide: WsfBackgroundDecision::NotReached,
                    weather: WsfBackgroundDecision::NotReached,
                })
            }
            Err(WsfAsyncForegroundError::LeaseRevoked(stage)) => Err(WsfShortRefreshLeaseRevoked {
                environment: WsfEnvironmentRefreshReport {
                    tide: WsfBackgroundDecision::NotReached,
                    weather: WsfBackgroundDecision::NotReached,
                },
                stage: *stage,
            }),
            _ => run_environment_finally_async_guarded(state, effects, &mut is_revoked),
        };
        state.finish_short(self.short_token);
        // attach shared finally decisions to the completed foreground result
        match (foreground, environment) {
            (Ok((estimates, notifications_sent)), Ok(environment)) => Ok(WsfShortRefreshReport {
                estimates,
                environment,
                notifications_sent,
            }),
            (Err(WsfAsyncForegroundError::Effect(phase, source)), Ok(environment)) => {
                Err(WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                    environment,
                    phase,
                    source,
                }))
            }
            (Err(WsfAsyncForegroundError::LeaseRevoked(_)), Err(revoked))
            | (Ok(_), Err(revoked)) => Err(WsfShortRefreshRunError::LeaseRevoked(revoked)),
            (Err(WsfAsyncForegroundError::Effect(phase, source)), Err(revoked)) => {
                Err(WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                    environment: revoked.environment,
                    phase,
                    source,
                }))
            }
            (Err(WsfAsyncForegroundError::LeaseRevoked(stage)), Ok(environment)) => {
                Err(WsfShortRefreshRunError::LeaseRevoked(
                    WsfShortRefreshLeaseRevoked { environment, stage },
                ))
            }
        }
    }

    /// Bind forecast launch to the actual outer admission without another cadence guard.
    pub(super) fn run_with_estimates<E: WsfShortRefreshProviderEffects, S>(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        effects: &mut E,
        start_estimates: impl FnOnce(
            &mut E,
            E::Schedules,
            WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, S>,
    ) -> Result<WsfShortRefreshReport, WsfShortRefreshRunError<E::Error>> {
        // a same-sequence invocation from another state cannot start provider work
        if state.short_active != Some(self.short_token) {
            return Err(WsfShortRefreshRunError::ForeignLocalState(self));
        }
        // ownership loss before vessel status proves no provider effect started
        if let Err(error) = scheduler.validate(self.ticket) {
            state.finish_short(self.short_token);
            return Err(WsfShortRefreshRunError::Admission(error));
        }
        let foreground = run_foreground(self.invocation, state, effects, start_estimates);
        let environment = run_environment_finally(state, effects);
        state.finish_short(self.short_token);
        // attach finally decisions to either the successful or failed foreground result
        match foreground {
            Ok((estimates, notifications_sent)) => Ok(WsfShortRefreshReport {
                estimates,
                environment,
                notifications_sent,
            }),
            Err((phase, source)) => Err(WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                environment,
                phase,
                source,
            })),
        }
    }
}

/// Keep stale admission separate from WSF/provider/notification failure.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfShortRefreshRunError<E> {
    Admission(AdmissionError),
    ForeignLocalState(RunningWsfShortRefresh),
    Effect(WsfShortRefreshError<E>),
    LeaseRevoked(WsfShortRefreshLeaseRevoked),
}

/// Name the next outer async handoff suppressed by observed lease loss.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfShortRefreshLeaseRevocationStage {
    VesselStatus,
    Capacity,
    Estimates,
    LoadNotificationSenders,
    CancellationNotifications,
    DelayNotifications,
    SailingLifecycleNotifications,
    Tide,
    Weather,
}

/// Preserve partial background evidence without claiming a revoked phase ran.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfShortRefreshLeaseRevoked {
    pub environment: WsfEnvironmentRefreshReport,
    pub stage: WsfShortRefreshLeaseRevocationStage,
}

/// Return either a new local invocation or the existing overlap guard.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfShortRefreshStart {
    Started(RunningWsfShortRefresh),
    Overlapping,
}

impl WsfShortRefreshJob {
    /// Admit one registry invocation and reserve the process-local overlap guard.
    pub fn start(
        self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        invocation: WsfShortRefreshInvocation,
    ) -> Result<WsfShortRefreshStart, AdmissionError> {
        let ticket = scheduler.admit()?;
        // overlap returns success-with-skip in the current Node function
        let Some(short_token) = state.reserve_short() else {
            return Ok(WsfShortRefreshStart::Overlapping);
        };
        Ok(WsfShortRefreshStart::Started(RunningWsfShortRefresh {
            invocation,
            short_token,
            ticket,
        }))
    }
}

/// Run the rejecting vessel/capacity/notification path before environment cleanup.
fn run_foreground<E: WsfShortRefreshProviderEffects, S>(
    invocation: WsfShortRefreshInvocation,
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    start_estimates: impl FnOnce(
        &mut E,
        E::Schedules,
        WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, S>,
) -> Result<(WsfBackgroundDecision, u8), (WsfShortRefreshPhase, E::Error)> {
    effects
        .update_vessel_status()
        .map_err(|source| (WsfShortRefreshPhase::VesselStatus, source))?;
    let schedules = effects
        .update_capacity()
        .map_err(|source| (WsfShortRefreshPhase::Capacity, source))?;
    let estimates = start_estimates_best_effort(state, effects, schedules, start_estimates);
    // fallback and manual operations must never load or call notification code
    if !invocation.sends_notifications() {
        return Ok((estimates, 0));
    }
    effects
        .load_notification_senders()
        .map_err(|source| (WsfShortRefreshPhase::LoadNotificationSenders, source))?;
    effects
        .send_cancellation_notifications()
        .map_err(|source| (WsfShortRefreshPhase::CancellationNotifications, source))?;
    effects
        .send_delay_notifications()
        .map_err(|source| (WsfShortRefreshPhase::DelayNotifications, source))?;
    effects
        .send_sailing_lifecycle_notifications()
        .map_err(|source| (WsfShortRefreshPhase::SailingLifecycleNotifications, source))?;
    Ok((estimates, 3))
}

enum WsfAsyncForegroundError<E> {
    Effect(WsfShortRefreshPhase, E),
    LeaseRevoked(WsfShortRefreshLeaseRevocationStage),
}

/// Await the rejecting foreground in source order while gating each new outer handoff.
async fn run_foreground_async_guarded<E: WsfShortRefreshAsyncEffects, S>(
    invocation: WsfShortRefreshInvocation,
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    start_estimates: impl FnOnce(
        &mut E,
        E::Schedules,
        WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, S>,
    is_revoked: &mut impl FnMut() -> bool,
) -> Result<(WsfBackgroundDecision, u8), WsfAsyncForegroundError<E::Error>> {
    // no provider may start after the retained lease controller closes
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::VesselStatus,
        ));
    }
    WsfShortRefreshAsyncEffects::update_vessel_status(effects)
        .await
        .map_err(|source| {
            WsfAsyncForegroundError::Effect(WsfShortRefreshPhase::VesselStatus, source)
        })?;
    // capacity is a separate source await and needs a fresh lease observation
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::Capacity,
        ));
    }
    let schedules = WsfShortRefreshAsyncEffects::update_capacity(effects)
        .await
        .map_err(|source| {
            WsfAsyncForegroundError::Effect(WsfShortRefreshPhase::Capacity, source)
        })?;
    // detached estimates are a new handoff after capacity has settled
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::Estimates,
        ));
    }
    let estimates = start_estimates_async_best_effort(state, effects, schedules, start_estimates);
    // non-notifying operations never load or await notification modules
    if !invocation.sends_notifications() {
        return Ok((estimates, 0));
    }
    // notification module loading is a separately admitted asynchronous phase
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::LoadNotificationSenders,
        ));
    }
    WsfShortRefreshAsyncEffects::load_notification_senders(effects)
        .await
        .map_err(|source| {
            WsfAsyncForegroundError::Effect(WsfShortRefreshPhase::LoadNotificationSenders, source)
        })?;
    // each category send remains a distinct external effect boundary
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::CancellationNotifications,
        ));
    }
    WsfShortRefreshAsyncEffects::send_cancellation_notifications(effects)
        .await
        .map_err(|source| {
            WsfAsyncForegroundError::Effect(WsfShortRefreshPhase::CancellationNotifications, source)
        })?;
    // delay delivery cannot start after a loss observed during cancellation delivery
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::DelayNotifications,
        ));
    }
    WsfShortRefreshAsyncEffects::send_delay_notifications(effects)
        .await
        .map_err(|source| {
            WsfAsyncForegroundError::Effect(WsfShortRefreshPhase::DelayNotifications, source)
        })?;
    // lifecycle delivery is last but remains independently gated
    if is_revoked() {
        return Err(WsfAsyncForegroundError::LeaseRevoked(
            WsfShortRefreshLeaseRevocationStage::SailingLifecycleNotifications,
        ));
    }
    WsfShortRefreshAsyncEffects::send_sailing_lifecycle_notifications(effects)
        .await
        .map_err(|source| {
            WsfAsyncForegroundError::Effect(
                WsfShortRefreshPhase::SailingLifecycleNotifications,
                source,
            )
        })?;
    Ok((estimates, 3))
}

/// Apply empty, overlap, and five-minute guards before isolated estimate initiation.
fn start_estimates_best_effort<E: WsfShortRefreshProviderEffects, S>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    schedules: E::Schedules,
    start_estimates: impl FnOnce(
        &mut E,
        E::Schedules,
        WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, S>,
) -> WsfBackgroundDecision {
    let token =
        match reserve_estimates_best_effort(state, E::schedules_are_empty(&schedules), || {
            effects.now_ms(WsfBackgroundRefresh::Estimates)
        }) {
            Ok(token) => token,
            Err(decision) => return decision,
        };
    let started = start_estimates(effects, schedules, token);
    resolve_background_start(state, WsfBackgroundRefresh::Estimates, token, started)
}

/// Apply the shared estimate empty, overlap, and five-minute admission guards.
fn reserve_estimates_best_effort(
    state: &mut WsfShortRefreshState,
    schedules_are_empty: bool,
    now_ms: impl FnOnce() -> i64,
) -> Result<WsfBackgroundToken, WsfBackgroundDecision> {
    // empty schedules skip before the estimate clock is read
    if schedules_are_empty {
        return Err(WsfBackgroundDecision::SkippedEmpty);
    }
    // overlap also skips before the estimate clock is read
    if state.estimate.active.is_some() {
        return Err(WsfBackgroundDecision::SkippedInFlight);
    }
    state.reserve_background(
        WsfBackgroundRefresh::Estimates,
        now_ms(),
        WSF_ESTIMATE_REFRESH_INTERVAL_MS,
    )
}

/// Admit and launch detached estimates after the awaited capacity result.
fn start_estimates_async_best_effort<E: WsfShortRefreshAsyncEffects, S>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    schedules: E::Schedules,
    start_estimates: impl FnOnce(
        &mut E,
        E::Schedules,
        WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, S>,
) -> WsfBackgroundDecision {
    let token =
        match reserve_estimates_best_effort(state, E::schedules_are_empty(&schedules), || {
            WsfShortRefreshAsyncEffects::now_ms(effects, WsfBackgroundRefresh::Estimates)
        }) {
            Ok(token) => token,
            Err(decision) => return decision,
        };
    let started = start_estimates(effects, schedules, token);
    resolve_background_start(state, WsfBackgroundRefresh::Estimates, token, started)
}

/// Abstract only the common synchronous environment initiation boundary.
trait WsfShortEnvironmentEffects {
    type Error;

    /// Read one environment guard clock.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64;

    /// Initiate the selected environment task without awaiting its completion.
    fn start_environment(
        &mut self,
        kind: WsfBackgroundRefresh,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error>;
}

/// Adapt the accepted synchronous provider effects to the shared environment helper.
struct SyncEnvironmentEffects<'a, E>(&'a mut E);

impl<E: WsfShortRefreshProviderEffects> WsfShortEnvironmentEffects
    for SyncEnvironmentEffects<'_, E>
{
    type Error = E::Error;

    /// Delegate the exact selected background clock.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.0.now_ms(kind)
    }

    /// Delegate tide and weather initiation without merging their failures.
    fn start_environment(
        &mut self,
        kind: WsfBackgroundRefresh,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        // estimates retain their schedule-bearing path
        match kind {
            WsfBackgroundRefresh::Tide => self.0.start_tide(token),
            WsfBackgroundRefresh::Weather => self.0.start_weather(token),
            WsfBackgroundRefresh::Estimates => {
                unreachable!("estimates use their schedule-bearing path")
            }
        }
    }
}

/// Adapt true async foreground effects to the same synchronous environment helper.
struct AsyncEnvironmentEffects<'a, E>(&'a mut E);

impl<E: WsfShortRefreshAsyncEffects> WsfShortEnvironmentEffects for AsyncEnvironmentEffects<'_, E> {
    type Error = E::Error;

    /// Delegate the exact selected background clock.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        WsfShortRefreshAsyncEffects::now_ms(self.0, kind)
    }

    /// Delegate tide and weather initiation without merging their failures.
    fn start_environment(
        &mut self,
        kind: WsfBackgroundRefresh,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        // estimates retain their schedule-bearing path
        match kind {
            WsfBackgroundRefresh::Tide => WsfShortRefreshAsyncEffects::start_tide(self.0, token),
            WsfBackgroundRefresh::Weather => {
                WsfShortRefreshAsyncEffects::start_weather(self.0, token)
            }
            WsfBackgroundRefresh::Estimates => {
                unreachable!("estimates use their schedule-bearing path")
            }
        }
    }
}

/// Start tide then weather independently from the synchronous foreground finally path.
fn run_environment_finally<E: WsfShortRefreshProviderEffects>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
) -> WsfEnvironmentRefreshReport {
    run_environment_finally_with(state, &mut SyncEnvironmentEffects(effects))
}

/// Start tide then weather only while the retained lease remains open.
fn run_environment_finally_async_guarded<E: WsfShortRefreshAsyncEffects>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    is_revoked: &mut impl FnMut() -> bool,
) -> Result<WsfEnvironmentRefreshReport, WsfShortRefreshLeaseRevoked> {
    // tide is the first new effect after the completed foreground
    if is_revoked() {
        return Err(WsfShortRefreshLeaseRevoked {
            environment: WsfEnvironmentRefreshReport {
                tide: WsfBackgroundDecision::NotReached,
                weather: WsfBackgroundDecision::NotReached,
            },
            stage: WsfShortRefreshLeaseRevocationStage::Tide,
        });
    }
    let mut environment = AsyncEnvironmentEffects(effects);
    let tide = start_environment_best_effort(state, &mut environment, WsfBackgroundRefresh::Tide);
    // weather is independently suppressed if loss arrived during tide initiation
    if is_revoked() {
        return Err(WsfShortRefreshLeaseRevoked {
            environment: WsfEnvironmentRefreshReport {
                tide,
                weather: WsfBackgroundDecision::NotReached,
            },
            stage: WsfShortRefreshLeaseRevocationStage::Weather,
        });
    }
    let weather =
        start_environment_best_effort(state, &mut environment, WsfBackgroundRefresh::Weather);
    Ok(WsfEnvironmentRefreshReport { tide, weather })
}

/// Share environment admission, order, and rate guards across both foreground modes.
fn run_environment_finally_with<E: WsfShortEnvironmentEffects>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
) -> WsfEnvironmentRefreshReport {
    let tide = start_environment_best_effort(state, effects, WsfBackgroundRefresh::Tide);
    let weather = start_environment_best_effort(state, effects, WsfBackgroundRefresh::Weather);
    WsfEnvironmentRefreshReport { tide, weather }
}

/// Apply the one-hour guard and initiate one environment refresh without propagation.
fn start_environment_best_effort<E: WsfShortEnvironmentEffects>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    kind: WsfBackgroundRefresh,
) -> WsfBackgroundDecision {
    // environment overlap skips before its clock is read
    if state.background_slot_mut(kind).active.is_some() {
        return WsfBackgroundDecision::SkippedInFlight;
    }
    let now_ms = effects.now_ms(kind);
    let token = match state.reserve_background(kind, now_ms, WSF_ENVIRONMENT_REFRESH_INTERVAL_MS) {
        Ok(token) => token,
        Err(decision) => return decision,
    };
    let started = effects.start_environment(kind, token);
    resolve_background_start(state, kind, token, started)
}

/// Clear completed or failed guards while leaving pending tasks explicitly active.
fn resolve_background_start<E>(
    state: &mut WsfShortRefreshState,
    kind: WsfBackgroundRefresh,
    token: WsfBackgroundToken,
    started: Result<WsfBackgroundStart, E>,
) -> WsfBackgroundDecision {
    // provider failures are isolated and clear the exact in-flight guard
    match started {
        Ok(WsfBackgroundStart::Pending) => WsfBackgroundDecision::StartedPending(token),
        Ok(WsfBackgroundStart::Completed) => {
            state.complete_background(kind, token);
            WsfBackgroundDecision::StartedCompleted
        }
        Err(_) => {
            state.complete_background(kind, token);
            WsfBackgroundDecision::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::{OwnerEpoch, SchedulerState};
    use std::{
        cell::Cell,
        future::ready,
        task::{Context, Poll, Waker},
    };

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const NODE_OPERATIONS: &str = include_str!("../../../server/lib/admin/operations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");
    const WSF_TEST: &str = include_str!("../../../tests/server/wsf-refresh.test.ts");

    /// Poll one synthetic ready future without adding an executor dependency.
    fn block_on_ready<F: Future>(future: F) -> F::Output {
        let mut context = Context::from_waker(Waker::noop());
        let mut future = std::pin::pin!(future);
        // these fixtures intentionally expose a pending result as a test failure
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("synthetic short-refresh future unexpectedly pending"),
        }
    }

    // prove active and fallback invocations share cadence and lease but not notifications
    #[test]
    fn metadata_matches_scheduler_and_registry_sources() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.wsf-short-notifying-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.wsf-short-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains("cadence: \"{ second: 0 }\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"scheduler-active\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"scheduler-fallback\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "stages public crossing observations under the refresh lease; committed handoff wakes tracked notification expansion and submission"
        ));
        assert!(
            CANONICAL_OPERATIONS.contains("notifications: \"explicit no-notification WSF path\"")
        );
        assert!(NODE_OPERATIONS.contains("WSF_LEASE_OPERATIONS"));
        assert!(NODE_OPERATIONS.contains("? \"wsf-refresh\" : operation"));
        assert!(
            SERVER_SOURCE.contains("runOperationInBackground(\"wsf-short-notifying-refresh\")")
        );
        assert!(SERVER_SOURCE.contains("runOperationInBackground(\"wsf-short-refresh\")"));
        assert_eq!(WSF_SHORT_REFRESH.cadence.second, 0);
        assert_eq!(WSF_SHORT_REFRESH.lease_operation, "wsf-refresh");
    }

    // prove the notifying foreground order and nonblocking background boundaries
    #[test]
    fn notifying_refresh_preserves_exact_effect_order() {
        let scheduler = active_scheduler(80);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(vec![1]);
        let report = running.run(&scheduler, &mut state, &mut effects).unwrap();
        assert_eq!(report.notifications_sent, 3);
        assert_eq!(report.estimates, WsfBackgroundDecision::StartedCompleted);
        assert_eq!(
            effects.calls,
            vec![
                Call::VesselStatus,
                Call::Capacity,
                Call::Clock(WsfBackgroundRefresh::Estimates),
                Call::Estimates,
                Call::LoadNotifications,
                Call::Cancellation,
                Call::Delay,
                Call::Lifecycle,
                Call::Clock(WsfBackgroundRefresh::Tide),
                Call::Tide,
                Call::Clock(WsfBackgroundRefresh::Weather),
                Call::Weather,
            ]
        );
        assert!(!state.short_refresh_in_flight());
        // refresh vessel status and capacity before handing public observations to the capture
        let (_, refresh) = WSF_SOURCE.split_once("const runShortRefresh = async").unwrap();
        let (refresh, _) = refresh.split_once("\n};").unwrap();
        let vessel = refresh.find("await updateVesselStatus();").unwrap();
        let capacity = refresh.find("const updatedSchedules = await updateCapacity();").unwrap();
        let capture = refresh
            .find("await captureNotificationSource(options.notifications);")
            .unwrap();
        assert!(vessel < capacity && capacity < capture);

        // preserve cancellation, delay and legacy lifecycle order when registering sends
        let (_, projection) = WSF_SOURCE.split_once("const captureNotificationSource = async").unwrap();
        let (projection, _) = projection.split_once("\n};").unwrap();
        let due = projection.find("capture.phases.push(...phases.due);").unwrap();
        let cancellation = projection.find("cancellation.sendCancellationNotifications(").unwrap();
        let delay = projection
            .find("delay.sendDelayNotifications(delays.events, until, owned)")
            .unwrap();
        let lifecycle = projection
            .find("lifecycle.sendSailingLifecycleNotifications(phases.legacy, until, owned)")
            .unwrap();
        assert!(due < cancellation && cancellation < delay && delay < lifecycle);
        assert_eq!(projection.matches("capture.deliveries.push(").count(), 3);
    }

    /// Await the foreground in source order and release the original local guard after finally.
    #[test]
    fn async_notifying_refresh_preserves_order_and_guard_custody() {
        let scheduler = active_scheduler(180);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(vec![1]);
        let report = block_on_ready(running.run_async(
            &scheduler,
            &mut state,
            &mut effects,
            |effects, schedules, token| {
                WsfShortRefreshEffects::start_estimates(effects, schedules, token)
            },
        ))
        .unwrap();
        assert_eq!(report.notifications_sent, 3);
        assert_eq!(report.estimates, WsfBackgroundDecision::StartedCompleted);
        assert_eq!(
            effects.calls,
            vec![
                Call::VesselStatus,
                Call::Capacity,
                Call::Clock(WsfBackgroundRefresh::Estimates),
                Call::Estimates,
                Call::LoadNotifications,
                Call::Cancellation,
                Call::Delay,
                Call::Lifecycle,
                Call::Clock(WsfBackgroundRefresh::Tide),
                Call::Tide,
                Call::Clock(WsfBackgroundRefresh::Weather),
                Call::Weather,
            ],
        );
        assert!(!state.short_refresh_in_flight());
        print_current_short_trace("short-success", &effects.calls);
    }

    /// Run shared environment finally after an awaited foreground rejection.
    #[test]
    fn async_foreground_failure_runs_shared_finally() {
        let scheduler = active_scheduler(181);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(vec![1]);
        effects.fail = Some(Call::Capacity);
        let error = block_on_ready(running.run_async(
            &scheduler,
            &mut state,
            &mut effects,
            |effects, schedules, token| {
                WsfShortRefreshEffects::start_estimates(effects, schedules, token)
            },
        ))
        .unwrap_err();
        assert!(matches!(
            error,
            WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                phase: WsfShortRefreshPhase::Capacity,
                ..
            }),
        ));
        assert_eq!(
            effects.calls,
            vec![
                Call::VesselStatus,
                Call::Capacity,
                Call::Clock(WsfBackgroundRefresh::Tide),
                Call::Tide,
                Call::Clock(WsfBackgroundRefresh::Weather),
                Call::Weather,
            ],
        );
        assert!(!state.short_refresh_in_flight());
    }

    /// Stop async notification categories at the first rejection but still run finally.
    #[test]
    fn async_notification_failure_is_sequential_and_finalized() {
        let scheduler = active_scheduler(183);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(Vec::new());
        effects.fail = Some(Call::Cancellation);
        let error = block_on_ready(running.run_async(
            &scheduler,
            &mut state,
            &mut effects,
            |effects, schedules, token| {
                WsfShortRefreshEffects::start_estimates(effects, schedules, token)
            },
        ))
        .unwrap_err();
        assert!(matches!(
            error,
            WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                phase: WsfShortRefreshPhase::CancellationNotifications,
                ..
            }),
        ));
        assert!(effects.calls.contains(&Call::Cancellation));
        assert!(!effects.calls.contains(&Call::Delay));
        assert!(!effects.calls.contains(&Call::Lifecycle));
        assert!(effects.calls.contains(&Call::Tide));
        assert!(effects.calls.contains(&Call::Weather));
        assert!(!state.short_refresh_in_flight());
        print_current_short_trace("short-capture-error", &effects.calls);
    }

    /// Suppress every later handoff when the lease closes between awaited categories.
    #[test]
    fn async_lease_revocation_stops_later_phases_and_releases_local_guard() {
        let scheduler = active_scheduler(185);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(vec![1]);
        let probes = Cell::new(0);
        let error = block_on_ready(running.run_async_guarded(
            &scheduler,
            &mut state,
            &mut effects,
            |effects, schedules, token| {
                WsfShortRefreshEffects::start_estimates(effects, schedules, token)
            },
            || {
                let next = probes.get() + 1;
                probes.set(next);
                next >= 6
            },
        ))
        .unwrap_err();
        assert!(matches!(
            error,
            WsfShortRefreshRunError::LeaseRevoked(WsfShortRefreshLeaseRevoked {
                stage: WsfShortRefreshLeaseRevocationStage::DelayNotifications,
                environment: WsfEnvironmentRefreshReport {
                    tide: WsfBackgroundDecision::NotReached,
                    weather: WsfBackgroundDecision::NotReached,
                },
            }),
        ));
        assert!(effects.calls.contains(&Call::Cancellation));
        assert!(!effects.calls.contains(&Call::Delay));
        assert!(!effects.calls.contains(&Call::Lifecycle));
        assert!(!effects.calls.contains(&Call::Tide));
        assert!(!effects.calls.contains(&Call::Weather));
        assert!(!state.short_refresh_in_flight());
    }

    /// Reject stale async admission before effects and without entering finally.
    #[test]
    fn async_stale_owner_runs_no_effect_or_finally() {
        let mut scheduler = active_scheduler(184);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        scheduler.lose_owner(OwnerEpoch::new(184)).unwrap();
        let mut effects = FakeEffects::success(vec![1]);
        let error = block_on_ready(running.run_async(
            &scheduler,
            &mut state,
            &mut effects,
            |effects, schedules, token| {
                WsfShortRefreshEffects::start_estimates(effects, schedules, token)
            },
        ))
        .unwrap_err();
        assert_eq!(
            error,
            WsfShortRefreshRunError::Admission(AdmissionError::Closed(
                SchedulerState::SchedulerLost,
            )),
        );
        assert!(effects.calls.is_empty());
        assert!(!state.short_refresh_in_flight());
    }

    /// Dropping the unpolled async owner keeps the local guard fail-closed.
    #[test]
    fn dropped_async_future_does_not_claim_cleanup_or_reuse() {
        let scheduler = active_scheduler(182);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::ManualNonNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(vec![1]);
        let future = running.run_async(
            &scheduler,
            &mut state,
            &mut effects,
            |effects, schedules, token| {
                WsfShortRefreshEffects::start_estimates(effects, schedules, token)
            },
        );
        drop(future);
        assert!(state.short_refresh_in_flight());
        assert!(effects.calls.is_empty());
    }

    // prove fallback and manual status work cannot cross the notification boundary
    #[test]
    fn non_notifying_invocations_never_load_notification_modules() {
        let scheduler = active_scheduler(81);
        // cover both public no-notification entry paths
        for invocation in [
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            WsfShortRefreshInvocation::ManualNonNotifying,
        ] {
            let mut state = WsfShortRefreshState::idle();
            let running = started(
                WSF_SHORT_REFRESH
                    .start(&scheduler, &mut state, invocation)
                    .unwrap(),
            );
            let mut effects = FakeEffects::success(Vec::new());
            let report = running.run(&scheduler, &mut state, &mut effects).unwrap();
            assert_eq!(report.notifications_sent, 0);
            assert!(!effects.calls.iter().any(|call| matches!(
                call,
                Call::LoadNotifications | Call::Cancellation | Call::Delay | Call::Lifecycle
            )));
            // emit the manual side of the current handoff comparison
            if invocation == WsfShortRefreshInvocation::ManualNonNotifying {
                print_current_short_trace("short-manual", &effects.calls);
            }
        }
        // the user-facing wrapper supplies no capture to the empty-options default
        let (_, wrapper) = WSF_SOURCE
            .split_once("export const updateUserFacingStatus = async")
            .unwrap();
        let (wrapper, _) = wrapper.split_once("\n};").unwrap();
        assert!(wrapper.contains("await runShortRefreshWithOverlapGuard();"));
        let (_, overlap) = WSF_SOURCE
            .split_once("const runShortRefreshWithOverlapGuard = async")
            .unwrap();
        let (overlap, _) = overlap.split_once("\n};").unwrap();
        assert!(overlap.contains("options: ShortRefreshOptions = {}"));
        assert!(overlap.contains("runShortRefresh(options)"));
        let (_, refresh) = WSF_SOURCE.split_once("const runShortRefresh = async").unwrap();
        let (refresh, _) = refresh.split_once("\n};").unwrap();
        assert!(refresh.contains("options: ShortRefreshOptions = {}"));
        assert!(refresh.contains(concat!(
            "if (options.notifications) {\n",
            "      await captureNotificationSource(options.notifications);"
        )));
        assert_eq!(WSF_SOURCE.matches("await captureNotificationSource(").count(), 1);

        // each short category is lazy and reachable only inside the guarded capture
        let (_, projection) = WSF_SOURCE.split_once("const captureNotificationSource = async").unwrap();
        let (projection, _) = projection.split_once("\n};").unwrap();
        for category in [
            "cancellationNotifications", "delayNotifications", "sailingLifecycleNotifications"
        ] {
            let import = format!("import(\"../{category}\")");
            assert!(projection.contains(&import));
            assert_eq!(WSF_SOURCE.matches(&import).count(), 1);
        }
    }

    /// emit the source capture boundary and shared foreground ordering
    fn print_current_short_trace(label: &str, calls: &[Call]) {
        let observed = calls.iter().filter_map(|call| {
            // include only calls shared by the two source owner traces
            match call {
                Call::VesselStatus => Some("vessel"),
                Call::Capacity => Some("capacity"),
                Call::LoadNotifications => Some("capture"),
                Call::Tide => Some("tide"),
                Call::Weather => Some("weather"),
                _ => None
            }
        }).collect::<Vec<_>>();
        println!("\nCURRENT [{label:?},{observed:?}]");
    }

    // prove a foreground failure still initiates tide and weather then releases overlap
    #[test]
    fn foreground_failure_runs_environment_finally_and_releases_guard() {
        let scheduler = active_scheduler(82);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(vec![1]);
        effects.fail = Some(Call::VesselStatus);
        let error = running
            .run(&scheduler, &mut state, &mut effects)
            .unwrap_err();
        assert!(matches!(
            error,
            WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                phase: WsfShortRefreshPhase::VesselStatus,
                ..
            })
        ));
        assert_eq!(
            effects.calls,
            vec![
                Call::VesselStatus,
                Call::Clock(WsfBackgroundRefresh::Tide),
                Call::Tide,
                Call::Clock(WsfBackgroundRefresh::Weather),
                Call::Weather,
            ]
        );
        assert!(!state.short_refresh_in_flight());
        assert!(WSF_SOURCE.contains("} finally {"));
        assert!(WSF_SOURCE.contains("refreshTideForecastsBestEffort();"));
        assert!(WSF_SOURCE.contains("refreshWeatherForecastsBestEffort();"));
    }

    // prove notification failure stops later categories but cannot suppress environment work
    #[test]
    fn notification_failure_is_ordered_and_environment_isolated() {
        let scheduler = active_scheduler(83);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        let mut effects = FakeEffects::success(Vec::new());
        effects.fail = Some(Call::Cancellation);
        let error = running
            .run(&scheduler, &mut state, &mut effects)
            .unwrap_err();
        assert!(matches!(
            error,
            WsfShortRefreshRunError::Effect(WsfShortRefreshError {
                phase: WsfShortRefreshPhase::CancellationNotifications,
                ..
            })
        ));
        assert!(effects.calls.contains(&Call::Cancellation));
        assert!(!effects.calls.contains(&Call::Delay));
        assert!(!effects.calls.contains(&Call::Lifecycle));
        assert!(effects.calls.contains(&Call::Tide));
        assert!(effects.calls.contains(&Call::Weather));
    }

    // prove estimate overlap and five-minute start-rate guards are independent
    #[test]
    fn estimate_pending_and_rate_guards_match_boundaries() {
        let scheduler = active_scheduler(84);
        let mut state = WsfShortRefreshState::idle();
        let started_at = 1_800_000_000_000;
        let mut effects = FakeEffects::success(vec![1]);
        effects.estimate_start = Ok(WsfBackgroundStart::Pending);
        effects.clock_ms = started_at;
        let first = run_once(&scheduler, &mut state, &mut effects);
        let WsfBackgroundDecision::StartedPending(token) = first.estimates else {
            panic!("first estimate must remain pending");
        };
        effects.calls.clear();
        let overlapping = run_once(&scheduler, &mut state, &mut effects);
        assert_eq!(
            overlapping.estimates,
            WsfBackgroundDecision::SkippedInFlight
        );
        assert!(
            !effects
                .calls
                .contains(&Call::Clock(WsfBackgroundRefresh::Estimates))
        );
        assert!(state.complete_background(WsfBackgroundRefresh::Estimates, token));
        effects.calls.clear();
        effects.clock_ms = started_at + WSF_ESTIMATE_REFRESH_INTERVAL_MS - 1;
        let recent = run_once(&scheduler, &mut state, &mut effects);
        assert_eq!(recent.estimates, WsfBackgroundDecision::SkippedRecent);
        effects.clock_ms = started_at + WSF_ESTIMATE_REFRESH_INTERVAL_MS;
        effects.estimate_start = Ok(WsfBackgroundStart::Completed);
        let admitted = run_once(&scheduler, &mut state, &mut effects);
        assert_eq!(admitted.estimates, WsfBackgroundDecision::StartedCompleted);
        assert!(WSF_TEST.contains("startedAt + 299_999"));
        assert!(WSF_TEST.contains("startedAt + 300_000"));
    }

    // prove the process-local overlap guard skips before any provider effect
    #[test]
    fn overlapping_short_refresh_exposes_no_effect_handle() {
        let scheduler = active_scheduler(85);
        let mut state = WsfShortRefreshState::idle();
        let first = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        assert_eq!(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
            WsfShortRefreshStart::Overlapping
        );
        first.cancel(&mut state);
        assert!(!state.short_refresh_in_flight());
    }

    /// Reject same-sequence foreground and background tokens from another local owner.
    #[test]
    fn local_tokens_cannot_cross_between_short_refresh_states() {
        let scheduler = active_scheduler(88);
        let mut first = WsfShortRefreshState::idle();
        let mut other = WsfShortRefreshState::idle();
        let mut effects = FakeEffects::success(vec![1]);
        let original = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut first,
                    WsfShortRefreshInvocation::ManualNonNotifying,
                )
                .unwrap(),
        );
        let fresh = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut other,
                    WsfShortRefreshInvocation::ManualNonNotifying,
                )
                .unwrap(),
        );
        // a foreign state preserves the original move-only handle for recovery
        let Err(WsfShortRefreshRunError::ForeignLocalState(original)) =
            original.run(&scheduler, &mut other, &mut effects)
        else {
            panic!("foreign short owner must not start provider effects");
        };
        original.cancel(&mut first);
        assert!(!first.short_refresh_in_flight());
        assert!(other.short_refresh_in_flight());
        assert!(effects.calls.is_empty());
        fresh.cancel(&mut other);

        effects.estimate_start = Ok(WsfBackgroundStart::Pending);
        let mut independent = WsfShortRefreshState::idle();
        let WsfBackgroundDecision::StartedPending(other_token) =
            run_once(&scheduler, &mut other, &mut effects).estimates
        else {
            panic!("other short owner must hold an estimate token");
        };
        let WsfBackgroundDecision::StartedPending(independent_token) =
            run_once(&scheduler, &mut independent, &mut effects).estimates
        else {
            panic!("independent short owner must hold an estimate token");
        };
        assert_eq!(other_token.sequence, independent_token.sequence);
        assert!(!other.complete_background(WsfBackgroundRefresh::Estimates, independent_token));
        assert!(other.complete_background(WsfBackgroundRefresh::Estimates, other_token));
        assert!(
            independent.complete_background(WsfBackgroundRefresh::Estimates, independent_token)
        );
    }

    // prove ownership loss before run clears local custody without provider work
    #[test]
    fn stale_owner_closes_provider_initiation() {
        let mut scheduler = active_scheduler(86);
        let mut state = WsfShortRefreshState::idle();
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    &scheduler,
                    &mut state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        scheduler.lose_owner(OwnerEpoch::new(86)).unwrap();
        let mut effects = FakeEffects::success(Vec::new());
        assert_eq!(
            running.run(&scheduler, &mut state, &mut effects),
            Err(WsfShortRefreshRunError::Admission(AdmissionError::Closed(
                SchedulerState::SchedulerLost
            )))
        );
        assert!(effects.calls.is_empty());
        assert!(!state.short_refresh_in_flight());
    }

    // prove tide failure remains isolated and does not block weather initiation
    #[test]
    fn environment_failures_are_independent_and_sanitized() {
        let scheduler = active_scheduler(87);
        let mut state = WsfShortRefreshState::idle();
        let mut effects = FakeEffects::success(Vec::new());
        effects.tide_start = Err("private tide failure");
        let report = run_once(&scheduler, &mut state, &mut effects);
        assert_eq!(report.environment.tide, WsfBackgroundDecision::Failed);
        assert_eq!(
            report.environment.weather,
            WsfBackgroundDecision::StartedCompleted
        );
        assert!(effects.calls.contains(&Call::Weather));
        assert!(!format!("{report:?}").contains("private tide failure"));
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        VesselStatus,
        Capacity,
        Clock(WsfBackgroundRefresh),
        Estimates,
        LoadNotifications,
        Cancellation,
        Delay,
        Lifecycle,
        Tide,
        Weather,
    }

    #[derive(Debug)]
    struct FakeEffects {
        calls: Vec<Call>,
        capacity: Vec<u8>,
        clock_ms: i64,
        estimate_start: Result<WsfBackgroundStart, &'static str>,
        fail: Option<Call>,
        tide_start: Result<WsfBackgroundStart, &'static str>,
        weather_start: Result<WsfBackgroundStart, &'static str>,
    }

    impl FakeEffects {
        /// Construct successful synchronous background fixtures.
        fn success(capacity: Vec<u8>) -> Self {
            Self {
                calls: Vec::new(),
                capacity,
                clock_ms: 1_800_000_000_000,
                estimate_start: Ok(WsfBackgroundStart::Completed),
                fail: None,
                tide_start: Ok(WsfBackgroundStart::Completed),
                weather_start: Ok(WsfBackgroundStart::Completed),
            }
        }

        /// Record one foreground effect and apply its scripted failure.
        fn foreground(&mut self, call: Call) -> Result<(), &'static str> {
            self.calls.push(call);
            // fail only the exact selected foreground boundary
            if self.fail == Some(call) {
                return Err("private foreground failure");
            }
            Ok(())
        }
    }

    impl WsfShortRefreshProviderEffects for FakeEffects {
        type Error = &'static str;
        type Schedules = Vec<u8>;

        /// Record vessel status refresh.
        fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
            self.foreground(Call::VesselStatus)
        }

        /// Record capacity refresh and clone its opaque schedule fixture.
        fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error> {
            self.foreground(Call::Capacity)?;
            Ok(self.capacity.clone())
        }

        /// Match the source's schedule-array empty guard.
        fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
            schedules.is_empty()
        }

        /// Record each independently requested background clock.
        fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
            self.calls.push(Call::Clock(kind));
            self.clock_ms
        }

        /// Record notification module loading.
        fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
            self.foreground(Call::LoadNotifications)
        }

        /// Record cancellation notification send.
        fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
            self.foreground(Call::Cancellation)
        }

        /// Record delay notification send.
        fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
            self.foreground(Call::Delay)
        }

        /// Record sailing-lifecycle notification send.
        fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
            self.foreground(Call::Lifecycle)
        }

        /// Record isolated tide initiation.
        fn start_tide(
            &mut self,
            _token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.calls.push(Call::Tide);
            self.tide_start
        }

        /// Record independent weather initiation.
        fn start_weather(
            &mut self,
            _token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.calls.push(Call::Weather);
            self.weather_start
        }
    }

    impl WsfShortRefreshAsyncEffects for FakeEffects {
        type Error = &'static str;
        type Schedules = Vec<u8>;

        /// Return an immediately ready vessel-status effect.
        fn update_vessel_status(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            ready(self.foreground(Call::VesselStatus))
        }

        /// Return an immediately ready capacity effect with the opaque schedules.
        fn update_capacity(
            &mut self,
        ) -> impl Future<Output = Result<Self::Schedules, Self::Error>> + '_ {
            ready(
                self.foreground(Call::Capacity)
                    .map(|()| self.capacity.clone()),
            )
        }

        /// Match the source's schedule-array empty guard.
        fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
            schedules.is_empty()
        }

        /// Record the selected background guard clock.
        fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
            WsfShortRefreshProviderEffects::now_ms(self, kind)
        }

        /// Return immediately ready notification-module loading.
        fn load_notification_senders(
            &mut self,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            ready(self.foreground(Call::LoadNotifications))
        }

        /// Return an immediately ready cancellation send.
        fn send_cancellation_notifications(
            &mut self,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            ready(self.foreground(Call::Cancellation))
        }

        /// Return an immediately ready delay send.
        fn send_delay_notifications(
            &mut self,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            ready(self.foreground(Call::Delay))
        }

        /// Return an immediately ready sailing-lifecycle send.
        fn send_sailing_lifecycle_notifications(
            &mut self,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            ready(self.foreground(Call::Lifecycle))
        }

        /// Delegate isolated tide initiation.
        fn start_tide(
            &mut self,
            token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            WsfShortRefreshProviderEffects::start_tide(self, token)
        }

        /// Delegate independent weather initiation.
        fn start_weather(
            &mut self,
            token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            WsfShortRefreshProviderEffects::start_weather(self, token)
        }
    }

    impl WsfShortRefreshEffects for FakeEffects {
        /// Record nonblocking estimate initiation.
        fn start_estimates(
            &mut self,
            _schedules: Self::Schedules,
            _token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.calls.push(Call::Estimates);
            self.estimate_start
        }
    }

    /// Unwrap one local start without accepting the overlap branch.
    fn started(start: WsfShortRefreshStart) -> RunningWsfShortRefresh {
        match start {
            WsfShortRefreshStart::Started(running) => running,
            WsfShortRefreshStart::Overlapping => panic!("test refresh must start"),
        }
    }

    /// Run one successful notifying invocation through the public job boundary.
    fn run_once(
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        effects: &mut FakeEffects,
    ) -> WsfShortRefreshReport {
        let running = started(
            WSF_SHORT_REFRESH
                .start(
                    scheduler,
                    state,
                    WsfShortRefreshInvocation::SchedulerActiveNotifying,
                )
                .unwrap(),
        );
        running.run(scheduler, state, effects).unwrap()
    }

    /// Construct an active owner for either scheduler mode.
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }
}
