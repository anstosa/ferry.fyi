//! execute the detached WSF forecast worker through an already-admitted short lease.

use super::{
    ownership::SchedulerOwnership,
    wsf_admitted_registry_dispatch::{WsfAdmittedManualShortReady, WsfAdmittedScheduledShortReady},
    wsf_admitted_short_body::{
        WsfAdmittedManualAsyncShortCompletion, WsfAdmittedManualAsyncShortPermit,
        WsfAdmittedManualAsyncShortStart, WsfAdmittedManualShortBodyStart,
        WsfAdmittedScheduledAsyncShortCompletion, WsfAdmittedScheduledAsyncShortPermit,
        WsfAdmittedScheduledAsyncShortStart, WsfAdmittedShortBodyError, WsfAdmittedShortBodyStart,
        run_admitted_wsf_manual_short_with, run_admitted_wsf_scheduler_short_with,
        start_admitted_wsf_manual_short_async, start_admitted_wsf_scheduler_short_async,
    },
    wsf_admitted_startup_children::{
        AdmittedWsfStartupChildren, WsfStartupAsyncShortReady, WsfStartupAsyncShortReceipt,
        WsfStartupShortError, WsfStartupShortRun,
    },
    wsf_scheduled_forecast::{
        WsfScheduledForecastAsyncEffects, WsfScheduledForecastEffects,
        WsfScheduledForecastRunError, WsfScheduledForecasts,
    },
    wsf_short_refresh::WsfShortRefreshInvocation,
};

impl WsfScheduledForecasts {
    /// Retain one recurring lease controller outside the asynchronous provider future.
    pub fn start_admitted_scheduler_short_async(
        ready: WsfAdmittedScheduledShortReady,
        scheduler: &SchedulerOwnership,
    ) -> WsfAdmittedScheduledAsyncShortStart {
        start_admitted_wsf_scheduler_short_async(ready.into_admitted(), scheduler)
    }

    /// Await the notifying short body without consuming its separately retained controller.
    pub async fn run_admitted_scheduler_short_async_body<E: WsfScheduledForecastAsyncEffects>(
        &mut self,
        permit: WsfAdmittedScheduledAsyncShortPermit,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfAdmittedScheduledAsyncShortCompletion<E::Error> {
        // a renewal loss observed before first poll forbids every provider effect
        if permit.is_revoked() {
            return permit.complete(Err(WsfAdmittedShortBodyError::EffectAdmission(
                super::admin_operation_run::AdminOperationEffectAdmissionError::Closed,
            )));
        }
        let result = self
            .run_short_staged_async_guarded(
                scheduler,
                WsfShortRefreshInvocation::SchedulerActiveNotifying,
                effects,
                || permit.is_revoked(),
            )
            .await
            .map_err(admitted_short_error);
        permit.complete(result)
    }

    /// Retain one manual lease controller outside the asynchronous provider future.
    pub fn start_admitted_manual_short_async(
        ready: WsfAdmittedManualShortReady,
        scheduler: &SchedulerOwnership,
    ) -> WsfAdmittedManualAsyncShortStart {
        start_admitted_wsf_manual_short_async(ready.into_run(), scheduler)
    }

    /// Await the non-notifying short body without consuming its retained controller.
    pub async fn run_admitted_manual_short_async_body<E: WsfScheduledForecastAsyncEffects>(
        &mut self,
        permit: WsfAdmittedManualAsyncShortPermit,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfAdmittedManualAsyncShortCompletion<E::Error> {
        // a renewal loss observed before first poll forbids every provider effect
        if permit.is_revoked() {
            return permit.complete(Err(WsfAdmittedShortBodyError::EffectAdmission(
                super::admin_operation_run::AdminOperationEffectAdmissionError::Closed,
            )));
        }
        let result = self
            .run_short_staged_async_guarded(
                scheduler,
                WsfShortRefreshInvocation::ManualNonNotifying,
                effects,
                || permit.is_revoked(),
            )
            .await
            .map_err(admitted_short_error);
        permit.complete(result)
    }

    /// run one active recurring refresh without replacing its admitted lease controller.
    pub fn run_admitted_scheduler_short<E: WsfScheduledForecastEffects>(
        &mut self,
        ready: WsfAdmittedScheduledShortReady,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfAdmittedShortBodyStart<E::Error> {
        run_admitted_wsf_scheduler_short_with(ready.into_admitted(), scheduler, || {
            self.run_short_staged(
                scheduler,
                WsfShortRefreshInvocation::SchedulerActiveNotifying,
                effects,
            )
            .map_err(admitted_short_error)
        })
    }

    /// run one authorized manual refresh without enabling notification effects.
    pub fn run_admitted_manual_short<E: WsfScheduledForecastEffects>(
        &mut self,
        ready: WsfAdmittedManualShortReady,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfAdmittedManualShortBodyStart<E::Error> {
        run_admitted_wsf_manual_short_with(ready.into_run(), scheduler, || {
            self.run_short_staged(
                scheduler,
                WsfShortRefreshInvocation::ManualNonNotifying,
                effects,
            )
            .map_err(admitted_short_error)
        })
    }

    /// run the full-refresh short child without ending its shared lease before schedules.
    pub fn run_admitted_full_short<E: WsfScheduledForecastEffects>(
        &mut self,
        children: &mut AdmittedWsfStartupChildren,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfStartupShortRun<E::Error> {
        children.run_short_with(scheduler, |invocation| {
            self.run_short_staged(scheduler, invocation, effects)
                .map(|_| ())
                .map_err(|source| match source {
                    WsfScheduledForecastRunError::StartAdmission(source) => {
                        WsfStartupShortError::Admission(source)
                    }
                    WsfScheduledForecastRunError::Run(source) => WsfStartupShortError::Run(source),
                })
        })
    }

    /// Await one admitted startup short while its shared lease controller remains external.
    pub async fn run_admitted_full_short_async_body<E: WsfScheduledForecastAsyncEffects>(
        &mut self,
        ready: WsfStartupAsyncShortReady,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> WsfStartupAsyncShortReceipt<E::Error> {
        // a renewal loss observed before first poll forbids every provider effect
        if ready.is_revoked() {
            return ready.complete(Err(WsfStartupShortError::EffectAdmission(
                super::admin_operation_run::AdminOperationEffectAdmissionError::Closed,
            )));
        }
        let invocation = ready.invocation();
        let result = self
            .run_short_staged_async_guarded(scheduler, invocation, effects, || ready.is_revoked())
            .await
            .map(|_| ())
            .map_err(|source| match source {
                WsfScheduledForecastRunError::StartAdmission(source) => {
                    WsfStartupShortError::Admission(source)
                }
                WsfScheduledForecastRunError::Run(source) => WsfStartupShortError::Run(source),
            });
        ready.complete(result)
    }
}

/// map the exact supervisor's stage into the admitted body's matching category.
fn admitted_short_error<E>(
    source: WsfScheduledForecastRunError<E>,
) -> WsfAdmittedShortBodyError<E> {
    match source {
        WsfScheduledForecastRunError::StartAdmission(source) => {
            WsfAdmittedShortBodyError::ShortAdmission(source)
        }
        WsfScheduledForecastRunError::Run(source) => WsfAdmittedShortBodyError::ShortRun(source),
    }
}
