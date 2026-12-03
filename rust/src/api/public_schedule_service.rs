//! Detached decisions shared by public HTTP schedules and passive Node SSR input.

use std::cell::RefCell;

use crate::jobs::{
    forecast_postgres_exact_admission::{
        ExactPostgresForecastDetail, ExactPostgresForecastExit, ExactPostgresForecastResult,
    },
    forecast_public_background_refresh::{
        PublicForecastBackgroundRefreshes, PublicForecastJob, PublicForecastRejection,
        PublicForecastWorkerStart, PublicSettlement,
    },
    forecast_public_named_zone::PublicForecastNamedZones,
    forecast_public_readiness::ForecastPublicReadinessError,
    forecast_public_request::{
        PublicForecastLiveSchedule, PublicForecastReadPlan, PublicForecastReadStatus,
        PublicForecastTimerPort, claim_public_forecast_refresh,
        needs_public_forecast_refresh_for_live, wait_for_public_forecast,
        wait_for_public_schedule_refresh,
    },
    forecast_public_wait::PublicForecastWaitOutcome,
    forecast_worker_input::{ForecastWorkerPrivateCrossingPort, ForecastWorkerRouteIdMismatch},
    public_schedule_historical_calendar::{
        PublicScheduleHistoricalBounds, completed_public_schedule_day,
    },
    public_schedule_historical_read::{
        PublicHistoricalSchedule, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        read_public_historical_schedule,
    },
    public_schedule_live_refresh::{
        PublicLiveScheduleClaim, PublicLiveScheduleRefreshes, PublicLiveScheduleWork,
        RejectedPublicLiveScheduleWork,
    },
};

/// Preserve the exact raw request segments for both cache and provider lookup.
#[derive(Clone, Copy)]
pub struct PublicScheduleInput<'a> {
    pub arriving_id: &'a str,
    pub date: &'a str,
    pub departing_id: &'a str,
}

impl PublicScheduleInput<'_> {
    /// Match Schedule.generateKey without reformatting the supplied service date.
    pub fn schedule_key(self) -> String {
        format!("{}-{}-{}", self.departing_id, self.arriving_id, self.date)
    }

    /// Preserve the source's distinct directed refresh identity.
    pub fn refresh_key(self) -> String {
        format!("{}:{}:{}", self.date, self.departing_id, self.arriving_id)
    }
}

/// Carry only the raw directed schedule fetch; forecasting has separate ownership.
pub struct PublicScheduleRefreshInput {
    pub arriving_id: String,
    pub date: String,
    pub departing_id: String,
}

impl From<PublicScheduleInput<'_>> for PublicScheduleRefreshInput {
    /// Copy the source segments for a job that may outlive its HTTP request.
    fn from(input: PublicScheduleInput<'_>) -> Self {
        Self {
            arriving_id: input.arriving_id.to_owned(),
            date: input.date.to_owned(),
            departing_id: input.departing_id.to_owned(),
        }
    }
}

/// Keep actual historical-only wire fields separate from the live model projection.
pub enum PublicSchedulePayload<L> {
    Live(L),
    Historical(PublicHistoricalSchedule),
}

/// Retain the service's four outcomes without introducing HTTP policy here.
pub enum PublicScheduleServiceResult<L> {
    Available {
        schedule: PublicSchedulePayload<L>,
        timestamp: f64,
    },
    NotFound,
    Refreshing,
    Warming,
}

/// Preserve read faults rather than substituting a successful status.
#[derive(Debug)]
pub enum PublicScheduleServiceError<E> {
    Calendar(ForecastPublicReadinessError),
    Historical(E),
    ForecastInput(ForecastWorkerRouteIdMismatch),
    ForecastAdmissionFault,
}

/// Supply only cache projection and the route's wall clock.
pub trait PublicScheduleCachePort {
    type LiveHandle;
    type LiveSnapshot;

    /// Read the exact cached schedule object, not a projection or a replacement.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle>;

    /// Project only intentional public live fields after an available decision.
    fn project_live_schedule(&mut self, original: &Self::LiveHandle) -> Self::LiveSnapshot;

    /// Sample the wall clock at the source step that needs it.
    fn now_milliseconds(&mut self) -> f64;
}

/// Permit historical and readiness reads without providing any launch or timer operation.
pub trait PublicSchedulePassivePort:
    PublicScheduleCachePort + PublicScheduleHistoricalPort + PublicForecastNamedZones
{
    /// Sample core readiness only for a concluded empty read.
    fn core_ready(&mut self) -> bool;
}

/// Give active API reads the two distinct detached launch authorities.
pub trait PublicScheduleActivePort:
    PublicSchedulePassivePort<LiveHandle: PublicForecastLiveSchedule>
    + PublicForecastTimerPort
    + ForecastWorkerPrivateCrossingPort
{
    /// Submit the directed refresh without returning its custody to the HTTP waiter.
    fn launch_live_refresh(
        &mut self,
        raw: PublicScheduleRefreshInput,
        work: PublicLiveScheduleWork,
    );

    /// Transfer the separately admitted forecast work to its worker supervisor.
    fn launch_schedule_forecast(&mut self, worker: PublicForecastWorkerStart);
}

/// Keep mutable registries in the owner loop, never borrowed across an HTTP wait.
#[derive(Default)]
pub struct PublicScheduleService {
    live: RefCell<PublicLiveScheduleRefreshes>,
    forecast: RefCell<PublicForecastBackgroundRefreshes>,
}

impl PublicScheduleService {
    /// Serve a completed historical date without ever admitting provider or forecast work.
    pub async fn get_completed_public_schedule<P: PublicSchedulePassivePort>(
        &self,
        input: PublicScheduleInput<'_>,
        ports: &mut P,
    ) -> Result<
        Option<PublicScheduleServiceResult<P::LiveSnapshot>>,
        PublicScheduleServiceError<P::Error>,
    > {
        let Some(bounds) = historical_bounds(input.date, ports)? else {
            return Ok(None);
        };
        let key = input.schedule_key();
        // a retained completed-date cache has the same precedence as the active route
        if let Some(original) = ports.cached_schedule(&key) {
            return Ok(Some(available_live(ports, original)));
        }
        historical_result(input, &key, bounds, ports)
            .await
            .map(Some)
    }

    /// Return the pure cache lookup, with no forecast readiness check or provider work.
    pub fn get_cached_public_schedule<P: PublicScheduleCachePort>(
        &self,
        input: PublicScheduleInput<'_>,
        ports: &mut P,
    ) -> PublicScheduleServiceResult<P::LiveSnapshot> {
        let key = input.schedule_key();
        match ports.cached_schedule(&key) {
            Some(original) => available_live(ports, original),
            None => PublicScheduleServiceResult::NotFound,
        }
    }

    /// Serve a caller-proven current service date without scheduling a refresh.
    pub fn get_current_ssr_schedule<P: PublicScheduleCachePort>(
        &self,
        input: PublicScheduleInput<'_>,
        ports: &mut P,
    ) -> PublicScheduleServiceResult<P::LiveSnapshot> {
        // keep render cache misses transient rather than inventing authoritative absence
        match self.get_cached_public_schedule(input, ports) {
            PublicScheduleServiceResult::NotFound => self.ssr_cache_miss(input),
            result => result,
        }
    }

    /// Serve SSR without dispatching live refresh, forecast work, or reference timers.
    pub async fn get_public_ssr_schedule<P: PublicSchedulePassivePort>(
        &self,
        input: PublicScheduleInput<'_>,
        ports: &mut P,
    ) -> Result<PublicScheduleServiceResult<P::LiveSnapshot>, PublicScheduleServiceError<P::Error>>
    {
        let key = input.schedule_key();
        // a cache hit is served even without an estimate for its current revision
        if let Some(original) = ports.cached_schedule(&key) {
            return Ok(available_live(ports, original));
        }
        // persisted historical reads are allowed but can never start an upstream refresh
        if let Some(bounds) = historical_bounds(input.date, ports)? {
            return historical_result(input, &key, bounds, ports).await;
        }
        // a current miss is warming unless another caller already owns this exact refresh
        Ok(self.ssr_cache_miss(input))
    }

    /// Distinguish an owned active refresh from a currently cold source.
    fn ssr_cache_miss<S>(&self, input: PublicScheduleInput<'_>) -> PublicScheduleServiceResult<S> {
        if self.live.borrow().is_active(&input.refresh_key()) {
            PublicScheduleServiceResult::Refreshing
        } else {
            PublicScheduleServiceResult::Warming
        }
    }

    /// Read active browser/API schedules while retaining independent detached worker ownership.
    pub async fn get_public_schedule<P: PublicScheduleActivePort>(
        &self,
        input: PublicScheduleInput<'_>,
        ports: &mut P,
    ) -> Result<PublicScheduleServiceResult<P::LiveSnapshot>, PublicScheduleServiceError<P::Error>>
    {
        let key = input.schedule_key();
        // the original hit is used for forecast projection even if the cache later changes
        if let Some(original) = ports.cached_schedule(&key) {
            return self.read_forecast_ready(original, ports).await;
        }
        // historical emptiness falls through to readiness and never invokes WSF
        if let Some(bounds) = historical_bounds(input.date, ports)? {
            return historical_result(input, &key, bounds, ports).await;
        }
        let claim = self.live.borrow_mut().claim(input.refresh_key());
        let signal = match claim {
            PublicLiveScheduleClaim::Joined(signal) => signal,
            PublicLiveScheduleClaim::Start { signal, work } => {
                ports.launch_live_refresh(input.into(), work);
                signal
            }
        };
        let outcome = wait_for_public_schedule_refresh(signal, ports).await;
        // source rereads the cache even after a timeout, but never serves that late hit
        let reread = ports.cached_schedule(&key);
        if outcome == PublicForecastWaitOutcome::TimedOut {
            return Ok(PublicScheduleServiceResult::Refreshing);
        }
        match reread {
            Some(original) => self.read_forecast_ready(original, ports).await,
            None => Ok(empty_result(ports)),
        }
    }

    /// Retire an authoritative live completion after the runtime reports any rejection.
    pub fn finish_live_refresh(
        &self,
        work: PublicLiveScheduleWork,
    ) -> Result<(), RejectedPublicLiveScheduleWork> {
        let finished = self.live.borrow_mut().retire(work)?;
        finished.notify();
        Ok(())
    }

    /// Reconcile a proven forecast worker response before notifying its waiting requests.
    pub fn finish_forecast<E>(
        &self,
        job: &PublicForecastJob,
        completion: ExactPostgresForecastResult<E>,
    ) -> PublicSettlement<ExactPostgresForecastDetail<E>, ExactPostgresForecastResult<E>> {
        let finished = self.forecast.borrow_mut().retire(job, completion)?;
        Ok(finished.notify())
    }

    /// Reconcile a proven worker exit without equating it to a request timeout.
    pub fn finish_forecast_exit(
        &self,
        job: &PublicForecastJob,
        completion: ExactPostgresForecastExit,
    ) -> PublicSettlement<(), ExactPostgresForecastExit> {
        let finished = self.forecast.borrow_mut().retire_exit(job, completion)?;
        Ok(finished.notify())
    }

    /// Keep a forecast entry active while the supervisor cannot prove a terminal observation.
    pub fn hold_forecast(
        &self,
        job: &PublicForecastJob,
        reason: String,
    ) -> Result<(), PublicForecastRejection> {
        self.forecast.borrow_mut().quarantine(job, reason)
    }

    /// Reuse exact forecast admission and observe its own separate response budget.
    async fn read_forecast_ready<P: PublicScheduleActivePort>(
        &self,
        original: P::LiveHandle,
        ports: &mut P,
    ) -> Result<PublicScheduleServiceResult<P::LiveSnapshot>, PublicScheduleServiceError<P::Error>>
    {
        let now = ports.now_milliseconds();
        // readiness can inspect named calendar evidence before holding any registry borrow
        if !needs_public_forecast_refresh_for_live(&original, now, ports)
            .map_err(PublicScheduleServiceError::Calendar)?
        {
            return Ok(available_live(ports, original));
        }
        let plan = claim_public_forecast_refresh(&mut self.forecast.borrow_mut(), original, ports);
        let original = match plan {
            PublicForecastReadPlan::Available(original) => original,
            PublicForecastReadPlan::Waiting { observer, worker } => {
                // a joiner never submits a second forecast job
                if let Some(worker) = worker {
                    ports.launch_schedule_forecast(worker);
                }
                match wait_for_public_forecast(observer, ports).await {
                    PublicForecastReadStatus::Available(original) => original,
                    PublicForecastReadStatus::Refreshing => {
                        return Ok(PublicScheduleServiceResult::Refreshing);
                    }
                }
            }
            PublicForecastReadPlan::RejectedInput { error, .. } => {
                return Err(PublicScheduleServiceError::ForecastInput(error));
            }
            PublicForecastReadPlan::AdmissionFault => {
                return Err(PublicScheduleServiceError::ForecastAdmissionFault);
            }
        };
        Ok(available_live(ports, original))
    }
}

/// Resolve historical classification within the caller's checked timezone authority.
fn historical_bounds<P: PublicSchedulePassivePort>(
    date: &str,
    ports: &mut P,
) -> Result<Option<PublicScheduleHistoricalBounds>, PublicScheduleServiceError<P::Error>> {
    let now = ports.now_milliseconds();
    completed_public_schedule_day(date, now, ports).map_err(PublicScheduleServiceError::Calendar)
}

/// Query once through the directed historical interval and then project service availability.
async fn historical_result<P: PublicSchedulePassivePort>(
    input: PublicScheduleInput<'_>,
    key: &str,
    bounds: PublicScheduleHistoricalBounds,
    ports: &mut P,
) -> Result<PublicScheduleServiceResult<P::LiveSnapshot>, PublicScheduleServiceError<P::Error>> {
    let query = PublicScheduleHistoricalQuery {
        arriving_id: input.arriving_id,
        departing_id: input.departing_id,
        from_seconds: bounds.from_seconds,
        to_seconds: bounds.to_seconds,
    };
    match read_public_historical_schedule(query, input.date, key, ports)
        .await
        .map_err(PublicScheduleServiceError::Historical)?
    {
        Some(schedule) => Ok(PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Historical(schedule),
            timestamp: ports.now_milliseconds() / 1_000.0,
        }),
        None => Ok(empty_result(ports)),
    }
}

/// Project a cached or forecast-ready live object before sampling its response timestamp.
fn available_live<P: PublicScheduleCachePort>(
    ports: &mut P,
    original: P::LiveHandle,
) -> PublicScheduleServiceResult<P::LiveSnapshot> {
    let schedule = ports.project_live_schedule(&original);
    PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(schedule),
        timestamp: ports.now_milliseconds() / 1_000.0,
    }
}

/// Preserve the source's not-found versus warming distinction for concluded misses.
fn empty_result<P: PublicSchedulePassivePort>(
    ports: &mut P,
) -> PublicScheduleServiceResult<P::LiveSnapshot> {
    if ports.core_ready() {
        PublicScheduleServiceResult::NotFound
    } else {
        PublicScheduleServiceResult::Warming
    }
}

#[cfg(test)]
#[path = "public_schedule_service_tests.rs"]
mod tests;
