//! Observe a public schedule's forecast without lending the request worker authority.

use crate::jobs::{
    forecast_exact_async_custody::{ExactForecastLiveScheduleHandle, ExactForecastLiveSource},
    forecast_public_background_refresh::{
        PublicForecastBackgroundRefreshes, PublicForecastClaim, PublicForecastWorkerStart,
    },
    forecast_public_named_zone::{PublicForecastNamedZones, ReviewedPublicForecastNamedZones},
    forecast_public_readiness::{
        ForecastPublicReadinessError, is_public_forecast_ready, is_public_service_date_future,
    },
    forecast_public_wait::{
        PUBLIC_FORECAST_WAIT_MILLIS, PublicForecastSignal, PublicForecastTimeout,
        PublicForecastWaitOutcome,
    },
    forecast_worker_input::{ForecastWorkerPrivateCrossingPort, ForecastWorkerRouteIdMismatch},
};

/// Inspect an original live schedule without freezing a public response or allocating a DTO.
pub trait PublicForecastLiveSchedule: ExactForecastLiveSource {
    /// Borrow the exact keyed refresh identity.
    fn with_forecast_key<R>(&self, inspect: impl FnOnce(&str) -> R) -> R;

    /// Borrow the original service date without normalizing it.
    fn with_forecast_date<R>(&self, inspect: impl FnOnce(&str) -> R) -> R;

    /// Check readiness on this original source object.
    fn is_forecast_ready(&self) -> bool;
}

impl PublicForecastLiveSchedule for ExactForecastLiveScheduleHandle {
    /// Read the canonical schedule key without cloning it.
    fn with_forecast_key<R>(&self, inspect: impl FnOnce(&str) -> R) -> R {
        self.read(|value| inspect(&value.schedule.key))
    }

    /// Read the canonical service date without cloning it.
    fn with_forecast_date<R>(&self, inspect: impl FnOnce(&str) -> R) -> R {
        self.read(|value| inspect(&value.schedule.date))
    }

    /// Use the same readiness rule as the generated schedule projection.
    fn is_forecast_ready(&self) -> bool {
        self.read(is_public_forecast_ready)
    }
}

/// Hold this request's original schedule and its shared settlement signal only.
#[must_use = "the public request still needs to observe readiness"]
pub struct PublicForecastRequestWait<H = ExactForecastLiveScheduleHandle> {
    original: H,
    signal: PublicForecastSignal,
}

/// Run the source wait without exposing any worker or registry authority to its timer.
pub trait PublicForecastTimerPort {
    type Handle;

    /// Register a request-local timeout notification with the source event-loop order.
    fn start_public_forecast_timer(
        &mut self,
        delay_milliseconds: u64,
        notify: PublicForecastTimeout,
    ) -> Self::Handle;
}

/// Retain available originals for the existing public wire projection.
pub enum PublicForecastReadStatus<H = ExactForecastLiveScheduleHandle> {
    Available(H),
    Refreshing,
}

/// Preserve availability and let the caller submit any new worker before waiting.
#[must_use = "the public read plan may retain a newly started worker"]
pub enum PublicForecastReadPlan<H = ExactForecastLiveScheduleHandle> {
    Available(H),
    Waiting {
        observer: PublicForecastRequestWait<H>,
        worker: Option<PublicForecastWorkerStart>,
    },
    RejectedInput {
        original: H,
        error: ForecastWorkerRouteIdMismatch,
    },
    AdmissionFault,
}

/// Read readiness before making any private worker input or setting any timeout.
pub fn plan_public_forecast_read<H: PublicForecastLiveSchedule>(
    background: &mut PublicForecastBackgroundRefreshes,
    original: H,
    now_milliseconds: f64,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> Result<PublicForecastReadPlan<H>, ForecastPublicReadinessError> {
    plan_public_forecast_read_with_named_zones(
        background,
        original,
        now_milliseconds,
        private,
        &mut ReviewedPublicForecastNamedZones,
    )
}

/// Plan a read using the caller's proven timezone authority for named ISO inputs.
pub fn plan_public_forecast_read_with_named_zones<H: PublicForecastLiveSchedule>(
    background: &mut PublicForecastBackgroundRefreshes,
    original: H,
    now_milliseconds: f64,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<PublicForecastReadPlan<H>, ForecastPublicReadinessError> {
    // past, current and already-ready schedules bypass both registry and timer
    if !needs_public_forecast_refresh_for_live(&original, now_milliseconds, named_zones)? {
        return Ok(PublicForecastReadPlan::Available(original));
    }
    Ok(claim_public_forecast_refresh(background, original, private))
}

/// Resolve named calendar evidence before taking any keyed registry borrow.
pub(crate) fn needs_public_forecast_refresh_for_live(
    original: &impl PublicForecastLiveSchedule,
    now_milliseconds: f64,
    named_zones: &mut impl PublicForecastNamedZones,
) -> Result<bool, ForecastPublicReadinessError> {
    let is_future = original.with_forecast_date(|date| {
        is_public_service_date_future(date, now_milliseconds, named_zones)
    })?;
    Ok(is_future && !original.is_forecast_ready())
}

/// Claim after the caller has proved readiness without holding the registry borrow.
pub(crate) fn claim_public_forecast_refresh<H: PublicForecastLiveSchedule>(
    background: &mut PublicForecastBackgroundRefreshes,
    original: H,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> PublicForecastReadPlan<H> {
    match background.claim(&original, private) {
        PublicForecastClaim::Started { worker, signal } => PublicForecastReadPlan::Waiting {
            observer: PublicForecastRequestWait { original, signal },
            worker: Some(worker),
        },
        PublicForecastClaim::Joined(signal) => PublicForecastReadPlan::Waiting {
            observer: PublicForecastRequestWait { original, signal },
            worker: None,
        },
        PublicForecastClaim::RejectedInput(error) => {
            PublicForecastReadPlan::RejectedInput { original, error }
        }
        PublicForecastClaim::AdmissionFault => PublicForecastReadPlan::AdmissionFault,
    }
}

/// Reread the same request object after its source promise, including a locally rejected input.
pub fn public_forecast_status_after_finish<H: PublicForecastLiveSchedule>(
    original: H,
) -> PublicForecastReadStatus<H> {
    // each joiner's original object may differ from the object the worker captured
    if original.is_forecast_ready() {
        PublicForecastReadStatus::Available(original)
    } else {
        PublicForecastReadStatus::Refreshing
    }
}

/// Observe only the HTTP budget; the active worker lives independently in the keyed registry.
pub async fn wait_for_public_forecast<H: PublicForecastLiveSchedule>(
    waiting: PublicForecastRequestWait<H>,
    timer: &mut impl PublicForecastTimerPort,
) -> PublicForecastReadStatus<H> {
    match wait_for_public_schedule_refresh(waiting.signal, timer).await {
        PublicForecastWaitOutcome::Finished => {
            public_forecast_status_after_finish(waiting.original)
        }
        // source short-circuits the recheck when the response deadline won
        PublicForecastWaitOutcome::TimedOut => PublicForecastReadStatus::Refreshing,
    }
}

/// Race one shared source promise against one request-local timer.
pub async fn wait_for_public_schedule_refresh(
    signal: PublicForecastSignal,
    timer: &mut impl PublicForecastTimerPort,
) -> PublicForecastWaitOutcome {
    let (waiter, notify) = signal.observe();
    let _timer = timer.start_public_forecast_timer(PUBLIC_FORECAST_WAIT_MILLIS, notify);
    waiter.await
}
