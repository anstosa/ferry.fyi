// Verify the admitted lease and detached forecast worker remain separate authorities.

use crate::{
    admin_operation_run::AdminOperationRenewalOutcome,
    contract::Vessel,
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    forecast_worker_input::{
        ForecastWorkerCrossingIdentity, ForecastWorkerPrivateCrossingObservation,
        ForecastWorkerPrivateCrossingPort,
    },
    wsf_admitted_registry_dispatch::{
        WsfAdmittedManualRegistryDispatch, WsfAdmittedSchedulerRegistryDispatch,
        dispatch_admitted_scheduler_wsf_operation, dispatch_authorized_manual_wsf_run,
    },
    wsf_admitted_short_body::{
        WsfAdmittedManualAsyncShortSettlement, WsfAdmittedManualAsyncShortStart,
        WsfAdmittedManualShortBodyStart, WsfAdmittedScheduledAsyncShortSettlement,
        WsfAdmittedScheduledAsyncShortStart,
    },
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
    wsf_schedule_pair_refresh::{WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel},
    wsf_scheduled_forecast::{
        WsfScheduledForecastAdmissionFault, WsfScheduledForecastAsyncEffects,
        WsfScheduledForecastEffects, WsfScheduledForecastSettlement, WsfScheduledForecastStart,
        WsfScheduledForecasts,
    },
    wsf_short_refresh::{WsfEnvironmentRefreshReport, WsfShortRefreshAsyncEffects},
};
use std::{
    future::{Future, ready},
    pin::Pin,
    task::{Context, Poll, Waker},
};

const EXACT_SHORT_TIME: f64 = 1_782_158_400.0;
const EXACT_SHORT_NOW: i64 = 1_800_000_000_000;

/// Poll one ready-only exact fixture without introducing an executor dependency.
fn block_on_exact_short_ready<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = std::pin::pin!(future);
    // these fixtures deliberately fail rather than spin on a pending effect
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("exact async short fixture unexpectedly pending"),
    }
}

/// Poll one externally retained exact future without selecting or cancelling it.
fn poll_exact_short_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExactShortCall {
    Vessel,
    Capacity,
    EstimateClock,
    Launch,
    LoadNotifications,
    Cancellation,
    Delay,
    SailingLifecycle,
    TideClock,
    Tide,
    WeatherClock,
    Weather,
}

struct ExactShortEffects {
    calls: Vec<ExactShortCall>,
    fail_capacity: bool,
    pending_capacity_once: bool,
    pending_vessel_once: bool,
    schedule: WsfPublicScheduleHandle,
    start: Option<WsfScheduledForecastStart>,
}

impl ExactShortEffects {
    /// Bind one retained provider schedule to inert foreground and worker effects.
    fn new(schedule: WsfPublicScheduleHandle) -> Self {
        Self {
            calls: Vec::new(),
            fail_capacity: false,
            pending_capacity_once: false,
            pending_vessel_once: false,
            schedule,
            start: None,
        }
    }

    /// Move the sole detached launch into its independently observed listener.
    fn take_start(&mut self) -> WsfScheduledForecastStart {
        self.start
            .take()
            .expect("sealed exact short fixture launched no worker")
    }
}

struct ExactVesselFuture<'a> {
    calls: &'a mut Vec<ExactShortCall>,
    first_poll: bool,
    pending_once: bool,
}

impl Future for ExactVesselFuture<'_> {
    type Output = Result<(), &'static str>;

    /// Expose one controllable await boundary without starting any real provider work.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // record the provider effect exactly once when its future is first polled
        if self.first_poll {
            self.first_poll = false;
            self.calls.push(ExactShortCall::Vessel);
            if self.pending_once {
                return Poll::Pending;
            }
        }
        Poll::Ready(Ok(()))
    }
}

struct ExactCapacityFuture<'a> {
    calls: &'a mut Vec<ExactShortCall>,
    fail: bool,
    first_poll: bool,
    pending_once: bool,
    schedule: WsfPublicScheduleHandle,
}

impl Future for ExactCapacityFuture<'_> {
    type Output = Result<Vec<WsfPublicScheduleHandle>, &'static str>;

    /// Retain one typed capacity result across a controllable await boundary.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // record the capacity effect exactly once when its future is first polled
        if self.first_poll {
            self.first_poll = false;
            self.calls.push(ExactShortCall::Capacity);
            if self.pending_once {
                return Poll::Pending;
            }
        }
        if self.fail {
            Poll::Ready(Err("capacity failure"))
        } else {
            Poll::Ready(Ok(vec![self.schedule.clone()]))
        }
    }
}

impl WsfShortRefreshProviderEffects for ExactShortEffects {
    type Error = &'static str;
    type Schedules = Vec<WsfPublicScheduleHandle>;

    /// Record the first provider effect without contacting WSF.
    fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
        self.calls.push(ExactShortCall::Vessel);
        Ok(())
    }

    /// Return the same source allocation captured by the exact worker.
    fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error> {
        self.calls.push(ExactShortCall::Capacity);
        // expose one deterministic foreground failure without provider I/O
        if self.fail_capacity {
            return Err("capacity failure");
        }
        Ok(vec![self.schedule.clone()])
    }

    /// Preserve the production empty-schedule guard.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
        schedules.is_empty()
    }

    /// Record the independent estimate, tide and weather clock boundaries.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.calls.push(match kind {
            WsfBackgroundRefresh::Estimates => ExactShortCall::EstimateClock,
            WsfBackgroundRefresh::Tide => ExactShortCall::TideClock,
            WsfBackgroundRefresh::Weather => ExactShortCall::WeatherClock,
        });
        EXACT_SHORT_NOW
    }

    /// Record notification module acquisition before category sends.
    fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        self.calls.push(ExactShortCall::LoadNotifications);
        Ok(())
    }

    /// Record cancellation delivery first.
    fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        self.calls.push(ExactShortCall::Cancellation);
        Ok(())
    }

    /// Record delay delivery second.
    fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        self.calls.push(ExactShortCall::Delay);
        Ok(())
    }

    /// Record lifecycle delivery last.
    fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        self.calls.push(ExactShortCall::SailingLifecycle);
        Ok(())
    }

    /// Complete the inert tide start without external work.
    fn start_tide(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(ExactShortCall::Tide);
        Ok(WsfBackgroundStart::Completed)
    }

    /// Complete the inert weather start without external work.
    fn start_weather(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(ExactShortCall::Weather);
        Ok(WsfBackgroundStart::Completed)
    }
}

impl WsfShortRefreshAsyncEffects for ExactShortEffects {
    type Error = &'static str;
    type Schedules = Vec<WsfPublicScheduleHandle>;

    /// Await the same inert vessel effect used by the accepted synchronous fixture.
    fn update_vessel_status(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        let pending_once = core::mem::take(&mut self.pending_vessel_once);
        ExactVesselFuture {
            calls: &mut self.calls,
            first_poll: true,
            pending_once,
        }
    }

    /// Await the same retained schedules used by the accepted synchronous fixture.
    fn update_capacity(
        &mut self,
    ) -> impl Future<Output = Result<Self::Schedules, Self::Error>> + '_ {
        let pending_once = core::mem::take(&mut self.pending_capacity_once);
        ExactCapacityFuture {
            calls: &mut self.calls,
            fail: self.fail_capacity,
            first_poll: true,
            pending_once,
            schedule: self.schedule.clone(),
        }
    }

    /// Preserve the production empty-schedule guard.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
        schedules.is_empty()
    }

    /// Reuse the exact background clock boundary without asynchronous invention.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        WsfShortRefreshProviderEffects::now_ms(self, kind)
    }

    /// Await notification module loading before any category delivery.
    fn load_notification_senders(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(WsfShortRefreshProviderEffects::load_notification_senders(
            self,
        ))
    }

    /// Await cancellation delivery first.
    fn send_cancellation_notifications(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(WsfShortRefreshProviderEffects::send_cancellation_notifications(self))
    }

    /// Await delay delivery second.
    fn send_delay_notifications(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(WsfShortRefreshProviderEffects::send_delay_notifications(
            self,
        ))
    }

    /// Await sailing lifecycle delivery last.
    fn send_sailing_lifecycle_notifications(
        &mut self,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        ready(WsfShortRefreshProviderEffects::send_sailing_lifecycle_notifications(self))
    }

    /// Reuse the synchronous detached tide handoff.
    fn start_tide(&mut self, token: WsfBackgroundToken) -> Result<WsfBackgroundStart, Self::Error> {
        WsfShortRefreshProviderEffects::start_tide(self, token)
    }

    /// Reuse the synchronous detached weather handoff.
    fn start_weather(
        &mut self,
        token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        WsfShortRefreshProviderEffects::start_weather(self, token)
    }
}

impl ForecastWorkerPrivateCrossingPort for ExactShortEffects {
    /// Prove the source row already owns every private forecast field.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        panic!("owned schedule crossing cannot start a second private lookup")
    }
}

impl WsfScheduledForecastEffects for ExactShortEffects {
    /// Transfer detached custody without joining it to the outer lease.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart) {
        self.calls.push(ExactShortCall::Launch);
        assert!(self.start.replace(start).is_none());
    }

    /// Reject any unexpected typed-admission failure in the composed fixture.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault) {
        panic!("sealed exact short rejected valid worker input: {fault:?}")
    }
}

impl WsfScheduledForecastAsyncEffects for ExactShortEffects {
    /// Transfer detached async custody through the same exact listener.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart) {
        WsfScheduledForecastEffects::launch_estimates(self, start);
    }

    /// Preserve the existing typed forecast-admission rejection path.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault) {
        WsfScheduledForecastEffects::reject_estimates(self, fault);
    }
}

/// Publish a same-row crossing whose private fields require no later database lookup.
fn exact_short_schedule() -> WsfPublicScheduleHandle {
    let crossing = WsfOwnedScheduleCrossing::from_postgres_row(ForecastPostgresCrossingRow {
        id: 701,
        arrival_id: Some(14),
        departure_delta: None,
        departure_id: Some(5),
        departure_time: Some(EXACT_SHORT_TIME as i32),
        drive_up_capacity: Some(80),
        capacity_report_updated_at: Some(EXACT_SHORT_TIME as i32 - 30),
        capacity_reporting_started_at: Some(EXACT_SHORT_TIME as i32 - 7_200),
        has_drive_up: Some(true),
        has_reservations: Some(true),
        is_cancelled: Some(false),
        reservable_capacity: Some(20),
        total_capacity: Some(100),
        vessel_id: Some("144".to_owned()),
        vessel_name: Some("Partial".to_owned()),
    })
    .expect("fixture row contains every required directed key");
    WsfPublicScheduleCache::default()
        .publish_owned(WsfSchedulePairData::<WsfOwnedScheduleCrossing, Vessel> {
            date: "2026-06-22".to_owned(),
            forecast_source_updated_at: None,
            key: "5-14-2026-06-22".to_owned(),
            mate_id: "14".to_owned(),
            slots: vec![WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(crossing),
                has_passed: false,
                mate_id: "14".to_owned(),
                time: EXACT_SHORT_TIME,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "Partial".to_owned(),
                    id: "144".to_owned(),
                    name: "Partial Vessel".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: 20.0,
                    vehicle_capacity: 100.0,
                    vessel_watch_url: String::new(),
                },
                vessel_position: None,
                wuid: "sealed-exact-short".to_owned(),
            }],
            source_updated_at: EXACT_SHORT_TIME - 0.125,
            terminal_id: "5".to_owned(),
            valid_range: None,
        })
        .schedule
}

/// Acquire an authorized manual short run on the common physical WSF row.
fn acquire_exact_manual_short(
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> crate::admin_operation_run::AdminOperationRun {
    let acquired = crate::admin_operation_acquisition::acquire_admin_operation_lease(
        ownership,
        crate::api::admin_operations_route::AdminOperationName::WsfShortRefresh,
        inputs,
        database,
    )
    .expect("manual exact short acquisition must commit");
    let crate::admin_operation_acquisition::AdminOperationAcquisition::Acquired(committed) =
        acquired
    else {
        panic!("manual exact short fixture must acquire the shared row");
    };
    committed
        .start(
            ownership,
            crate::admin_operation_run::AdminOperationRun::from_permit,
        )
        .expect("manual exact short owner must remain active")
}

/// Active foreground finishes its lease before a later owner loss and worker exit.
#[test]
fn admitted_exact_active_finishes_outer_lease_before_detached_exit() {
    let mut ownership = active_scheduler(171);
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut inputs = lifecycle_inputs(171_000, 0x71);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("active recurring short must reach sealed exact custody");
    };
    let schedule = exact_short_schedule();
    let mut effects = ExactShortEffects::new(schedule);
    let mut forecasts = WsfScheduledForecasts::new();
    let WsfAdmittedShortBodyStart::Executed(body) =
        forecasts.run_admitted_scheduler_short(ready, &ownership, &mut effects)
    else {
        panic!("active exact short must preserve its admitted controller");
    };
    let WsfAdmittedShortBodyOutcome::Completed(report) = body.outcome() else {
        panic!("active exact short foreground must complete");
    };
    assert!(matches!(
        report.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
    assert_eq!(report.notifications_sent, 3);
    assert_eq!(
        effects.calls,
        [
            ExactShortCall::Vessel,
            ExactShortCall::Capacity,
            ExactShortCall::EstimateClock,
            ExactShortCall::Launch,
            ExactShortCall::LoadNotifications,
            ExactShortCall::Cancellation,
            ExactShortCall::Delay,
            ExactShortCall::SailingLifecycle,
            ExactShortCall::TideClock,
            ExactShortCall::Tide,
            ExactShortCall::WeatherClock,
            ExactShortCall::Weather,
        ]
    );
    assert!(body.run().is_stopped());
    let start = effects.take_start();
    let (run, _, outcome) = body.into_parts();
    finish_run(run, outcome.lease_outcome(), &mut inputs, &mut database);
    assert_eq!(database.finish_calls, 1);

    ownership.lose_owner(OwnerEpoch::new(171)).unwrap();
    let exit = start.exit_receipt.observe_terminal_exit(143);
    let settlement = match forecasts.finish_exit(&start.job, exit) {
        Ok(settlement) => settlement,
        Err(_) => panic!("detached worker exit must retain its exact listener"),
    };
    assert!(matches!(
        settlement,
        WsfScheduledForecastSettlement::Finished { .. }
    ));
}

/// Async recurring work retains its lease controller until its bound receipt settles.
#[test]
fn admitted_exact_async_recurring_binds_controller_permit_and_completion() {
    let ownership = active_scheduler(176);
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut inputs = lifecycle_inputs(176_000, 0x76);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("async recurring short must retain its sealed ready token");
    };
    let WsfAdmittedScheduledAsyncShortStart::Started { controller, permit } =
        WsfScheduledForecasts::start_admitted_scheduler_short_async(ready, &ownership)
    else {
        panic!("async recurring short must retain controller and permit custody");
    };
    assert!(!controller.run().is_stopped());

    let mut effects = ExactShortEffects::new(exact_short_schedule());
    let mut forecasts = WsfScheduledForecasts::new();
    let completion = block_on_exact_short_ready(forecasts.run_admitted_scheduler_short_async_body(
        permit,
        &ownership,
        &mut effects,
    ));
    let WsfAdmittedScheduledAsyncShortSettlement::Settled(body) = controller.settle(completion)
    else {
        panic!("bound async receipt must settle its original controller");
    };
    assert!(matches!(
        body.outcome(),
        WsfAdmittedShortBodyOutcome::Completed(_)
    ));
    assert!(body.run().is_stopped());
    assert!(effects.calls.contains(&ExactShortCall::Launch));
    assert!(effects.calls.contains(&ExactShortCall::SailingLifecycle));
    let (run, _, outcome) = body.into_parts();
    finish_run(run, outcome.lease_outcome(), &mut inputs, &mut database);
    assert_eq!(database.finish_calls, 1);
}

/// Renewal loss during an awaited provider error preserves the typed provider failure.
#[test]
fn admitted_exact_async_recurring_loss_preserves_pending_capacity_error() {
    let ownership = active_scheduler(178);
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut inputs = lifecycle_inputs(178_000, 0x79);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("pending async short must retain its sealed ready token");
    };
    let WsfAdmittedScheduledAsyncShortStart::Started {
        mut controller,
        permit,
    } = WsfScheduledForecasts::start_admitted_scheduler_short_async(ready, &ownership)
    else {
        panic!("pending async short must start with a retained controller");
    };
    let mut effects = ExactShortEffects::new(exact_short_schedule());
    effects.fail_capacity = true;
    effects.pending_capacity_once = true;
    let mut forecasts = WsfScheduledForecasts::new();
    let completion = {
        let mut future = std::pin::pin!(forecasts.run_admitted_scheduler_short_async_body(
            permit,
            &ownership,
            &mut effects
        ));
        assert!(matches!(
            poll_exact_short_once(future.as_mut()),
            Poll::Pending
        ));

        let renewal = controller.begin_renewal().unwrap();
        database.row.as_mut().unwrap().lease_token = Some("stolen-token".to_owned());
        let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
        assert!(matches!(
            controller.observe_renewal(receipt).unwrap(),
            AdminOperationRenewalOutcome::Lost(_)
        ));
        let Poll::Ready(completion) = poll_exact_short_once(future.as_mut()) else {
            panic!("capacity error must settle after its retained await boundary");
        };
        completion
    };
    let WsfAdmittedScheduledAsyncShortSettlement::Settled(body) = controller.settle(completion)
    else {
        panic!("typed capacity error must route to its original controller");
    };
    let WsfAdmittedShortBodyOutcome::Failed(WsfAdmittedShortBodyError::ShortRun(
        WsfShortRefreshRunError::Effect(error),
    )) = body.outcome()
    else {
        panic!("revocation must not replace the typed capacity error");
    };
    assert_eq!(error.phase, WsfShortRefreshPhase::Capacity);
    assert_eq!(error.source, "capacity failure");
    assert_eq!(
        error.environment,
        WsfEnvironmentRefreshReport {
            tide: WsfBackgroundDecision::NotReached,
            weather: WsfBackgroundDecision::NotReached,
        }
    );
    assert_eq!(
        effects.calls,
        [ExactShortCall::Vessel, ExactShortCall::Capacity]
    );
    assert!(body.run().is_stopped());
}

/// A completion from another admitted controller retains both sides for correct routing.
#[test]
fn admitted_exact_async_recurring_rejects_cross_controller_completion() {
    let ownership = active_scheduler(177);
    let mut first_inputs = lifecycle_inputs(177_000, 0x77);
    let mut first_database = LeaseDatabase::default();
    let first_admitted = acquire_owner_operation(
        recurring_owner_operation(&ownership, "short WSF refresh"),
        &ownership,
        &mut first_inputs,
        &mut first_database,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(first_ready) =
        dispatch_admitted_scheduler_wsf_operation(first_admitted)
    else {
        panic!("first async short must retain sealed custody");
    };
    let WsfAdmittedScheduledAsyncShortStart::Started {
        controller: first_controller,
        permit: first_permit,
    } = WsfScheduledForecasts::start_admitted_scheduler_short_async(first_ready, &ownership)
    else {
        panic!("first async short must start");
    };

    let mut second_inputs = lifecycle_inputs(177_100, 0x78);
    let mut second_database = LeaseDatabase::default();
    let second_admitted = acquire_owner_operation(
        recurring_owner_operation(&ownership, "short WSF refresh"),
        &ownership,
        &mut second_inputs,
        &mut second_database,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(second_ready) =
        dispatch_admitted_scheduler_wsf_operation(second_admitted)
    else {
        panic!("second async short must retain sealed custody");
    };
    let WsfAdmittedScheduledAsyncShortStart::Started {
        controller: second_controller,
        permit: second_permit,
    } = WsfScheduledForecasts::start_admitted_scheduler_short_async(second_ready, &ownership)
    else {
        panic!("second async short must start");
    };

    let mut forecasts = WsfScheduledForecasts::new();
    let mut first_effects = ExactShortEffects::new(exact_short_schedule());
    let first_completion =
        block_on_exact_short_ready(forecasts.run_admitted_scheduler_short_async_body(
            first_permit,
            &ownership,
            &mut first_effects,
        ));
    let WsfAdmittedScheduledAsyncShortSettlement::Mismatch {
        controller: second_controller,
        completion: first_completion,
    } = second_controller.settle(first_completion)
    else {
        panic!("foreign completion must retain both controller and receipt");
    };
    let WsfAdmittedScheduledAsyncShortSettlement::Settled(first_body) =
        first_controller.settle(first_completion)
    else {
        panic!("rerouted completion must settle its original controller");
    };

    let mut second_effects = ExactShortEffects::new(exact_short_schedule());
    let second_completion =
        block_on_exact_short_ready(forecasts.run_admitted_scheduler_short_async_body(
            second_permit,
            &ownership,
            &mut second_effects,
        ));
    let WsfAdmittedScheduledAsyncShortSettlement::Settled(second_body) =
        second_controller.settle(second_completion)
    else {
        panic!("second completion must settle its original controller");
    };
    assert!(first_body.run().is_stopped());
    assert!(second_body.run().is_stopped());
    let (first_run, _, first_outcome) = first_body.into_parts();
    finish_run(
        first_run,
        first_outcome.lease_outcome(),
        &mut first_inputs,
        &mut first_database,
    );
    let (second_run, _, second_outcome) = second_body.into_parts();
    finish_run(
        second_run,
        second_outcome.lease_outcome(),
        &mut second_inputs,
        &mut second_database,
    );
}

/// Async manual short work preserves the explicit no-notification branch.
#[test]
fn admitted_exact_async_manual_never_starts_notification_effects() {
    let ownership = active_scheduler(179);
    let mut inputs = lifecycle_inputs(179_000, 0x80);
    let mut database = LeaseDatabase::default();
    let run = acquire_exact_manual_short(&ownership, &mut inputs, &mut database);
    let WsfAdmittedManualRegistryDispatch::Short(ready) = dispatch_authorized_manual_wsf_run(run)
    else {
        panic!("async manual short must retain its authorized ready token");
    };
    let WsfAdmittedManualAsyncShortStart::Started { controller, permit } =
        WsfScheduledForecasts::start_admitted_manual_short_async(ready, &ownership)
    else {
        panic!("async manual short must retain controller and permit custody");
    };
    let mut effects = ExactShortEffects::new(exact_short_schedule());
    let mut forecasts = WsfScheduledForecasts::new();
    let completion = block_on_exact_short_ready(forecasts.run_admitted_manual_short_async_body(
        permit,
        &ownership,
        &mut effects,
    ));
    let WsfAdmittedManualAsyncShortSettlement::Settled(mut body) = controller.settle(completion)
    else {
        panic!("manual async receipt must settle its original controller");
    };
    let WsfAdmittedShortBodyOutcome::Completed(report) = body.outcome() else {
        panic!("manual async foreground must complete");
    };
    assert_eq!(report.notifications_sent, 0);
    assert!(!effects.calls.contains(&ExactShortCall::LoadNotifications));
    assert!(!effects.calls.contains(&ExactShortCall::Cancellation));
    assert!(!effects.calls.contains(&ExactShortCall::Delay));
    assert!(!effects.calls.contains(&ExactShortCall::SailingLifecycle));
    body.finish(&mut inputs, &mut database)
        .expect("manual async short must finish its original lease row");
}

/// Owner loss before the admitted effect reaches no provider or worker boundary.
#[test]
fn admitted_exact_owner_loss_before_start_has_no_effects() {
    let mut ownership = active_scheduler(172);
    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut inputs = lifecycle_inputs(172_000, 0x72);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("active recurring short must reach sealed exact custody");
    };
    ownership.lose_owner(OwnerEpoch::new(172)).unwrap();
    let mut effects = ExactShortEffects::new(exact_short_schedule());
    let mut forecasts = WsfScheduledForecasts::new();
    let WsfAdmittedShortBodyStart::Executed(body) =
        forecasts.run_admitted_scheduler_short(ready, &ownership, &mut effects)
    else {
        panic!("owner loss must retain the original stopped controller");
    };
    assert!(matches!(
        body.outcome(),
        WsfAdmittedShortBodyOutcome::Failed(WsfAdmittedShortBodyError::EffectAdmission(_))
    ));
    assert!(effects.calls.is_empty());
    assert!(body.run().is_stopped());
    let (run, _, outcome) = body.into_parts();
    finish_run(run, outcome.lease_outcome(), &mut inputs, &mut database);
    assert_eq!(database.finish_calls, 1);
}

/// Manual work cannot notify and shares the same detached-worker overlap guard.
#[test]
fn admitted_exact_manual_and_active_share_worker_guard_without_notification_leak() {
    let ownership = active_scheduler(173);
    let mut manual_inputs = lifecycle_inputs(173_000, 0x73);
    let mut manual_database = LeaseDatabase::default();
    let manual_run =
        acquire_exact_manual_short(&ownership, &mut manual_inputs, &mut manual_database);
    let WsfAdmittedManualRegistryDispatch::Short(manual_ready) =
        dispatch_authorized_manual_wsf_run(manual_run)
    else {
        panic!("authorized manual short must retain non-notifying custody");
    };
    let schedule = exact_short_schedule();
    let mut manual_effects = ExactShortEffects::new(schedule.clone());
    let mut forecasts = WsfScheduledForecasts::new();
    let WsfAdmittedManualShortBodyStart::Executed(manual_body) =
        forecasts.run_admitted_manual_short(manual_ready, &ownership, &mut manual_effects)
    else {
        panic!("manual exact short must preserve its admitted controller");
    };
    let WsfAdmittedShortBodyOutcome::Completed(manual_report) = manual_body.outcome() else {
        panic!("manual exact short foreground must complete");
    };
    assert_eq!(manual_report.notifications_sent, 0);
    assert!(
        !manual_effects
            .calls
            .contains(&ExactShortCall::LoadNotifications)
    );
    let detached = manual_effects.take_start();
    let manual_outcome = manual_body.lease_outcome();
    let mut manual_body = manual_body;
    manual_body
        .finish(&mut manual_inputs, &mut manual_database)
        .expect("manual exact short must finish the common physical row");
    assert_eq!(
        manual_outcome,
        crate::admin_operation::LeaseOutcome::Succeeded
    );
    assert_eq!(manual_database.mark_calls, 1);
    assert_eq!(manual_database.finish_calls, 1);

    let work = recurring_owner_operation(&ownership, "short WSF refresh");
    let mut active_inputs = lifecycle_inputs(173_100, 0x74);
    let admitted =
        acquire_owner_operation(work, &ownership, &mut active_inputs, &mut manual_database);
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(active_ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("active recurring short must reach sealed exact custody");
    };
    let mut active_effects = ExactShortEffects::new(schedule);
    let WsfAdmittedShortBodyStart::Executed(active_body) =
        forecasts.run_admitted_scheduler_short(active_ready, &ownership, &mut active_effects)
    else {
        panic!("active exact short must preserve its admitted controller");
    };
    let WsfAdmittedShortBodyOutcome::Completed(active_report) = active_body.outcome() else {
        panic!("active exact short foreground must complete");
    };
    assert_eq!(
        active_report.estimates,
        WsfBackgroundDecision::SkippedInFlight
    );
    assert_eq!(active_report.notifications_sent, 3);
    assert!(!active_effects.calls.contains(&ExactShortCall::Launch));
    let (run, _, outcome) = active_body.into_parts();
    finish_run(
        run,
        outcome.lease_outcome(),
        &mut active_inputs,
        &mut manual_database,
    );
    assert_eq!(manual_database.mark_calls, 2);
    assert_eq!(manual_database.finish_calls, 2);

    let exit = detached.exit_receipt.observe_terminal_exit(0);
    let settlement = match forecasts.finish_exit(&detached.job, exit) {
        Ok(settlement) => settlement,
        Err(_) => panic!("manual detached worker exit must retain its exact listener"),
    };
    assert!(matches!(
        settlement,
        WsfScheduledForecastSettlement::Finished { .. }
    ));
}
