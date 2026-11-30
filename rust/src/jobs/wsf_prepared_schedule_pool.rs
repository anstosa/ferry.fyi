//! Bind exact outer schedule-pair custody to prepared PostgreSQL lookups.

use std::{future::Future, marker::PhantomData};

use crate::contract::Vessel;

use super::{
    ownership::SchedulerOwnership,
    wsf_admitted_schedule_child::WsfAdmittedScheduleEffects,
    wsf_admitted_startup_children::{
        AdmittedWsfStartupChildren, CompletedAdmittedWsfStartupChildren,
        CompletedWsfScheduleSurvivorObservation, WsfSchedulePairFollowUpError,
        WsfStartupSchedulePairObservation,
    },
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_public_schedule_cache::WsfPublicScheduleCache,
    wsf_schedule_pair_refresh::{
        ReadyWsfSchedulePair, RunningWsfSchedulePair, WsfScheduleCrossingEvent,
        WsfSchedulePairEffects, WsfSchedulePairStart, WsfSchedulePairStartError,
        WsfSchedulePairValidRange, start_wsf_schedule_pair_with_lookup,
    },
    wsf_schedule_provider_postgres::{
        WsfScheduleProviderPostgresCompletion, WsfScheduleProviderPostgresError,
        WsfScheduleProviderPostgresStart, WsfScheduleProviderPostgresTransport,
        start_wsf_schedule_provider_postgres_lookup,
    },
    wsf_schedule_refresh::{WsfSchedulePairToken, WsfScheduleRefreshState, WsfScheduleValidRange},
    wsf_schedule_tidal_merge::{
        WsfScheduleTidalMergePort, WsfTidalCancellation,
        merge_wsf_owned_schedule_tidal_cancellations,
    },
};

/// Preserve provider and prepared-row failures without erasing their source types.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfPreparedSchedulePairError<P, D> {
    Provider(P),
    MissingTerminalCombo,
    Postgres(WsfScheduleProviderPostgresError<D>),
}

/// Return an immediate outer completion or every initiated prepared lookup.
pub enum WsfPreparedSchedulePairStart<H, D, P> {
    Completed(WsfPreparedSchedulePairCompletion<P, D>),
    AwaitingTidal(WsfPreparedSchedulePairTidalReady<P, D>),
    Running {
        pair: WsfPreparedSchedulePairRunning,
        lookups: Vec<WsfScheduleProviderPostgresStart<H, D>>,
    },
}

/// Report one prepared callback without exposing publishable ready data.
#[must_use = "completed pairs still require admitted outer observation"]
pub enum WsfPreparedSchedulePairLookupObservation<P, D> {
    Ignored,
    Running,
    AwaitingTidal(WsfPreparedSchedulePairTidalReady<P, D>),
    Completed(WsfPreparedSchedulePairCompletion<P, D>),
    SettledAfterFailure,
    AlreadySettled,
}

/// Hold an exact outer callback and its still-unpublished pair outcome.
#[must_use = "the exact outer callback must pass through an admitted observation gate"]
pub struct WsfPreparedSchedulePairCompletion<P, D> {
    outer_token: WsfSchedulePairToken,
    outcome: Result<WsfPreparedSchedulePairReady, WsfPreparedSchedulePairError<P, D>>,
}

/// Start and finish one route-scoped parsed tidal read without selecting a runtime.
pub trait WsfPreparedScheduleTidalTransport {
    type Pending;
    type Error;

    /// Start one source-date read after the exact pair follow-up gate accepts it.
    fn start_wsf_schedule_tidal_read(
        &mut self,
        date: &str,
        terminal_id: &str,
        mate_id: &str,
    ) -> Result<Self::Pending, Self::Error>;

    /// Await the already-started read and return only parsed route-scoped rows.
    fn finish_wsf_schedule_tidal_read<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = Result<Vec<WsfTidalCancellation>, Self::Error>> + 'a
    where
        Self::Pending: 'a;
}

/// Hold a successful prepared pair until its scoped tidal read is admitted.
#[must_use = "successful prepared pairs must start or retain their tidal follow-up"]
pub struct WsfPreparedSchedulePairTidalReady<P, D> {
    outer_token: WsfSchedulePairToken,
    ready: ReadyWsfSchedulePair<WsfOwnedScheduleCrossing, Vessel>,
    marker: PhantomData<fn() -> (P, D)>,
}

/// Return admitted pending custody or the intact denied pair without a large error path.
#[must_use = "started and denied tidal cargo both retain unpublished pair custody"]
pub enum WsfPreparedSchedulePairTidalStart<P, D, H, E> {
    Started(WsfPreparedSchedulePairTidalPending<P, D, H, E>),
    Denied(WsfPreparedSchedulePairTidalStartDenied<P, D>),
}

impl<P, D> WsfPreparedSchedulePairTidalReady<P, D> {
    /// Return the exact outer token without exposing prepared slots.
    pub const fn outer_token(&self) -> WsfSchedulePairToken {
        self.outer_token
    }

    /// Start a normal pair's tidal read only after the live actor admits the follow-up.
    pub fn start_tidal_startup<T: WsfPreparedScheduleTidalTransport>(
        self,
        children: &mut AdmittedWsfStartupChildren,
        scheduler: &SchedulerOwnership,
        state: &WsfScheduleRefreshState,
        transport: &mut T,
    ) -> WsfPreparedSchedulePairTidalStart<P, D, T::Pending, T::Error> {
        let (date, terminal_id, mate_id) = self.ready.tidal_scope();
        let started =
            children.start_schedule_pair_follow_up(scheduler, state, self.outer_token, || {
                transport.start_wsf_schedule_tidal_read(date, terminal_id, mate_id)
            });
        self.into_pending(started)
    }

    /// Start a retained survivor's tidal read only after its stopped actor admits it.
    pub fn start_tidal_survivor<T: WsfPreparedScheduleTidalTransport>(
        self,
        children: &mut CompletedAdmittedWsfStartupChildren,
        scheduler: &SchedulerOwnership,
        state: &WsfScheduleRefreshState,
        transport: &mut T,
    ) -> WsfPreparedSchedulePairTidalStart<P, D, T::Pending, T::Error> {
        let (date, terminal_id, mate_id) = self.ready.tidal_scope();
        let started =
            children.start_schedule_pair_follow_up(scheduler, state, self.outer_token, || {
                transport.start_wsf_schedule_tidal_read(date, terminal_id, mate_id)
            });
        self.into_pending(started)
    }

    /// Preserve the unstarted cargo when admission rejects the split transport start.
    fn into_pending<H, E>(
        self,
        started: Result<Result<H, E>, WsfSchedulePairFollowUpError>,
    ) -> WsfPreparedSchedulePairTidalStart<P, D, H, E> {
        // only gate denial keeps the pair in its unstarted form
        match started {
            Ok(started) => {
                WsfPreparedSchedulePairTidalStart::Started(WsfPreparedSchedulePairTidalPending {
                    outer_token: self.outer_token,
                    ready: self.ready,
                    started,
                    marker: PhantomData,
                })
            }
            Err(source) => {
                WsfPreparedSchedulePairTidalStart::Denied(WsfPreparedSchedulePairTidalStartDenied {
                    cargo: self,
                    source,
                })
            }
        }
    }
}

/// Return denied follow-up cargo intact for renewal join or later retirement.
#[must_use = "denied tidal cargo still owns the unpublished prepared pair"]
pub struct WsfPreparedSchedulePairTidalStartDenied<P, D> {
    cargo: WsfPreparedSchedulePairTidalReady<P, D>,
    source: WsfSchedulePairFollowUpError,
}

impl<P, D> WsfPreparedSchedulePairTidalStartDenied<P, D> {
    /// Borrow the exact admission failure without consuming retryable cargo.
    pub const fn source(&self) -> &WsfSchedulePairFollowUpError {
        &self.source
    }

    /// Return both the admission failure and the still-unstarted pair.
    pub fn into_parts(
        self,
    ) -> (
        WsfSchedulePairFollowUpError,
        WsfPreparedSchedulePairTidalReady<P, D>,
    ) {
        (self.source, self.cargo)
    }
}

/// Retain the prepared pair beside either a started handle or typed start failure.
#[must_use = "the tidal read must be awaited before outer callback observation"]
pub struct WsfPreparedSchedulePairTidalPending<P, D, H, E> {
    outer_token: WsfSchedulePairToken,
    ready: ReadyWsfSchedulePair<WsfOwnedScheduleCrossing, Vessel>,
    started: Result<H, E>,
    marker: PhantomData<fn() -> (P, D)>,
}

impl<P, D, H, E> WsfPreparedSchedulePairTidalPending<P, D, H, E> {
    /// Await the admitted read and preserve best-effort failure as a separate diagnostic.
    pub async fn finish<T>(self, transport: &mut T) -> WsfPreparedSchedulePairTidalReceipt<P, D, E>
    where
        T: WsfPreparedScheduleTidalTransport<Pending = H, Error = E>,
    {
        // either transport failure becomes the source's best-effort empty input
        let (cancellations, diagnostic) = match self.started {
            Ok(pending) => match transport.finish_wsf_schedule_tidal_read(pending).await {
                Ok(cancellations) => (cancellations, None),
                Err(source) => (Vec::new(), Some(source)),
            },
            Err(source) => (Vec::new(), Some(source)),
        };
        WsfPreparedSchedulePairTidalReceipt {
            completion: WsfPreparedSchedulePairCompletion {
                outer_token: self.outer_token,
                outcome: Ok(WsfPreparedSchedulePairReady::Publish {
                    cancellations,
                    ready: self.ready,
                }),
            },
            diagnostic,
        }
    }
}

/// Keep best-effort source failure separate from the publishable exact callback cargo.
#[must_use = "the completed tidal receipt still requires exact outer callback observation"]
pub struct WsfPreparedSchedulePairTidalReceipt<P, D, E> {
    completion: WsfPreparedSchedulePairCompletion<P, D>,
    diagnostic: Option<E>,
}

impl<P, D, E> WsfPreparedSchedulePairTidalReceipt<P, D, E> {
    /// Borrow a start or await failure retained for source-compatible diagnostics.
    pub const fn diagnostic(&self) -> Option<&E> {
        self.diagnostic.as_ref()
    }

    /// Separate the opaque callback cargo from its nonfatal tidal diagnostic.
    pub fn into_parts(self) -> (WsfPreparedSchedulePairCompletion<P, D>, Option<E>) {
        (self.completion, self.diagnostic)
    }
}

impl<P, D> WsfPreparedSchedulePairCompletion<P, D> {
    /// Return the exact outer token without exposing the unpublished payload.
    pub const fn outer_token(&self) -> WsfSchedulePairToken {
        self.outer_token
    }

    /// Route private completion cargo through the normal admitted actor gate.
    pub fn observe_startup<E>(
        self,
        children: &mut AdmittedWsfStartupChildren,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        cache: &WsfPublicScheduleCache,
        effects: &mut E,
    ) -> WsfStartupSchedulePairObservation<
        WsfPreparedSchedulePairError<P, D>,
        WsfPreparedSchedulePairCompletion<P, D>,
    >
    where
        E: WsfAdmittedScheduleEffects<Error = WsfPreparedSchedulePairError<P, D>>
            + WsfSchedulePairEffects<
                Crossing = WsfOwnedScheduleCrossing,
                Error = WsfPreparedSchedulePairError<P, D>,
                Vessel = Vessel,
            > + WsfScheduleTidalMergePort,
    {
        let token = self.outer_token;
        children.observe_schedule_pair_with(
            scheduler,
            state,
            effects,
            token,
            self,
            |completion, effects| completion.materialize(cache, effects),
        )
    }

    /// Route private completion cargo through the captured survivor gate.
    pub fn observe_survivor<E>(
        self,
        children: &mut CompletedAdmittedWsfStartupChildren,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        cache: &WsfPublicScheduleCache,
        effects: &mut E,
    ) -> CompletedWsfScheduleSurvivorObservation<
        WsfPreparedSchedulePairError<P, D>,
        WsfPreparedSchedulePairCompletion<P, D>,
    >
    where
        E: WsfAdmittedScheduleEffects<Error = WsfPreparedSchedulePairError<P, D>>
            + WsfSchedulePairEffects<
                Crossing = WsfOwnedScheduleCrossing,
                Error = WsfPreparedSchedulePairError<P, D>,
                Vessel = Vessel,
            > + WsfScheduleTidalMergePort,
    {
        let token = self.outer_token;
        children.observe_schedule_survivor_with(
            scheduler,
            state,
            effects,
            token,
            self,
            |completion, effects| completion.materialize(cache, effects),
        )
    }

    /// Materialize only after an actor gate accepts this exact private completion.
    fn materialize<E>(
        self,
        cache: &WsfPublicScheduleCache,
        effects: &mut E,
    ) -> Result<usize, WsfPreparedSchedulePairError<P, D>>
    where
        E: WsfSchedulePairEffects<
                Crossing = WsfOwnedScheduleCrossing,
                Error = WsfPreparedSchedulePairError<P, D>,
                Vessel = Vessel,
            > + WsfScheduleTidalMergePort,
    {
        self.outcome
            .and_then(|ready| ready.materialize(cache, effects))
    }
}

/// Retain the inner barrier while prepared siblings settle in any order.
#[must_use = "prepared lookup callbacks must complete or drain this pair"]
pub struct WsfPreparedSchedulePairRunning {
    inner: Option<RunningWsfSchedulePair<WsfOwnedScheduleCrossing, Vessel>>,
    outer_token: WsfSchedulePairToken,
}

impl WsfPreparedSchedulePairRunning {
    /// Accept one typed prepared-row completion and preserve failed sibling draining.
    pub fn complete_lookup<P, D, E>(
        &mut self,
        completion: WsfScheduleProviderPostgresCompletion<D>,
        effects: &mut E,
    ) -> WsfPreparedSchedulePairLookupObservation<P, D>
    where
        E: WsfSchedulePairEffects<
                Crossing = WsfOwnedScheduleCrossing,
                Error = WsfPreparedSchedulePairError<P, D>,
                Vessel = Vessel,
            >,
    {
        // a successful or fully drained pair rejects replayed row callbacks
        let Some(running) = self.inner.as_mut() else {
            return WsfPreparedSchedulePairLookupObservation::AlreadySettled;
        };
        let outcome = completion
            .result
            .map_err(WsfPreparedSchedulePairError::Postgres);
        let event = running.complete_crossing(completion.token, outcome, effects);
        match event {
            WsfScheduleCrossingEvent::Ignored => WsfPreparedSchedulePairLookupObservation::Ignored,
            WsfScheduleCrossingEvent::Running => WsfPreparedSchedulePairLookupObservation::Running,
            WsfScheduleCrossingEvent::Succeeded => {
                let ready = self
                    .inner
                    .take()
                    .and_then(RunningWsfSchedulePair::into_ready)
                    .expect("successful WSF prepared barrier owns complete ready data");
                WsfPreparedSchedulePairLookupObservation::AwaitingTidal(
                    WsfPreparedSchedulePairTidalReady {
                        outer_token: self.outer_token,
                        ready,
                        marker: PhantomData,
                    },
                )
            }
            WsfScheduleCrossingEvent::Failure {
                background_settled,
                first,
                source,
            } => {
                // the first nested rejection settles the outer callback exactly once
                if first {
                    // a final rejecting callback leaves no sibling custody to retain
                    if background_settled {
                        self.inner.take();
                    }
                    return WsfPreparedSchedulePairLookupObservation::Completed(
                        WsfPreparedSchedulePairCompletion {
                            outer_token: self.outer_token,
                            outcome: Err(source),
                        },
                    );
                }
                // later failures only drain the already-rejected inner barrier
                if background_settled {
                    self.inner.take();
                    WsfPreparedSchedulePairLookupObservation::SettledAfterFailure
                } else {
                    WsfPreparedSchedulePairLookupObservation::Running
                }
            }
            WsfScheduleCrossingEvent::SettledAfterFailure => {
                self.inner.take();
                WsfPreparedSchedulePairLookupObservation::SettledAfterFailure
            }
        }
    }
}

/// Keep a successful pair opaque until exact outer admission runs its write closure.
enum WsfPreparedSchedulePairReady {
    MissingResponse,
    Publish {
        cancellations: Vec<WsfTidalCancellation>,
        ready: ReadyWsfSchedulePair<WsfOwnedScheduleCrossing, Vessel>,
    },
}

impl WsfPreparedSchedulePairReady {
    /// Publish only from an already-validated synchronous gate using local tidal inputs.
    fn materialize<P, D, E>(
        self,
        cache: &WsfPublicScheduleCache,
        effects: &mut E,
    ) -> Result<usize, WsfPreparedSchedulePairError<P, D>>
    where
        E: WsfSchedulePairEffects<
                Crossing = WsfOwnedScheduleCrossing,
                Error = WsfPreparedSchedulePairError<P, D>,
                Vessel = Vessel,
            > + WsfScheduleTidalMergePort,
    {
        // a missing provider response preserves the source's zero-work result
        let Self::Publish {
            cancellations,
            ready,
        } = self
        else {
            return Ok(0);
        };
        // commit consumes only rows captured before the exact callback gate
        let data = ready.into_publication_with_merge(
            effects,
            |slots, _date, terminal_id, mate_id, effects| {
                merge_wsf_owned_schedule_tidal_cancellations(
                    slots,
                    &cancellations,
                    terminal_id,
                    mate_id,
                    effects,
                )
            },
        );
        let publication = cache.publish_owned(data);
        Ok(publication.schedule.snapshot().slots.len())
    }
}

/// Fetch one pair and start every real prepared row lookup before returning.
pub fn start_wsf_prepared_schedule_pair<P, D, E, T>(
    outer_token: WsfSchedulePairToken,
    terminal_id: &str,
    mate_id: &str,
    date: &str,
    valid_range: Option<WsfScheduleValidRange>,
    effects: &mut E,
    transport: &mut T,
) -> WsfPreparedSchedulePairStart<T::Pending, D, P>
where
    E: WsfSchedulePairEffects<
            Crossing = WsfOwnedScheduleCrossing,
            Error = WsfPreparedSchedulePairError<P, D>,
            Vessel = Vessel,
        >,
    T: WsfScheduleProviderPostgresTransport<Error = D>,
{
    // preserve the outer parsed bounds without reparsing or normalizing them
    let valid_range = valid_range.map(|range| WsfSchedulePairValidRange {
        from: range.from,
        to: range.to,
    });
    let mut lookups = Vec::new();
    let started = start_wsf_schedule_pair_with_lookup(
        terminal_id,
        mate_id,
        date,
        valid_range,
        effects,
        |_effects, _time_index, terminal_id, mate_id, departure_time, token| {
            lookups.push(start_wsf_schedule_provider_postgres_lookup(
                transport,
                terminal_id,
                mate_id,
                departure_time,
                token,
            ));
        },
    );
    match started {
        Ok(WsfSchedulePairStart::SkippedNoResponse) => {
            WsfPreparedSchedulePairStart::Completed(WsfPreparedSchedulePairCompletion {
                outer_token,
                outcome: Ok(WsfPreparedSchedulePairReady::MissingResponse),
            })
        }
        Ok(WsfSchedulePairStart::Ready(ready)) => {
            WsfPreparedSchedulePairStart::AwaitingTidal(WsfPreparedSchedulePairTidalReady {
                outer_token,
                ready,
                marker: PhantomData,
            })
        }
        Ok(WsfSchedulePairStart::Running(inner)) => WsfPreparedSchedulePairStart::Running {
            pair: WsfPreparedSchedulePairRunning {
                inner: Some(inner),
                outer_token,
            },
            lookups,
        },
        Err(WsfSchedulePairStartError::Fetch(source)) => {
            WsfPreparedSchedulePairStart::Completed(WsfPreparedSchedulePairCompletion {
                outer_token,
                outcome: Err(source),
            })
        }
        Err(WsfSchedulePairStartError::MissingTerminalCombo) => {
            WsfPreparedSchedulePairStart::Completed(WsfPreparedSchedulePairCompletion {
                outer_token,
                outcome: Err(WsfPreparedSchedulePairError::MissingTerminalCombo),
            })
        }
    }
}
