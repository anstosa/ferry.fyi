// verify admitted short refreshes call the real notification actors through static Rust linkage.

mod notification_short_refresh_launch {
    use super::*;
    use std::rc::Rc;

    use crate::{
        forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
            ForecastWorkerRawRouteId,
        },
        push_queue_submit::{AccountDevice, PushSendResult},
        wsf_admitted_registry_dispatch::{
            WsfAdmittedManualRegistryDispatch, WsfAdmittedSchedulerRegistryDispatch,
            dispatch_admitted_scheduler_wsf_operation, dispatch_authorized_manual_wsf_run,
        },
        wsf_admitted_short_body::{
            WsfAdmittedManualAsyncShortSettlement, WsfAdmittedManualAsyncShortStart,
            WsfAdmittedScheduledAsyncShortSettlement, WsfAdmittedScheduledAsyncShortStart,
        },
        wsf_cancellation_notifications::WsfNotificationTerminal,
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_delay_notifications::{WsfDelayNotificationDirectory, WsfDelayNotificationTerminal},
        wsf_notification_actor_composition::{
            WsfCancellationActorCompositionError, WsfNotificationActorComposition,
            WsfNotificationCategorySource,
        },
        wsf_notification_recipients::{
            WsfNotificationRecipientsPort, WsfNotificationUserSettings, WsfRecipientPushMessage,
        },
        wsf_notification_short_refresh_launch::{
            WsfNotificationShortRefreshLaunch, WsfNotificationShortRefreshLaunchError,
        },
        wsf_public_schedule_cache::WsfPublicScheduleHandle,
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_sailing_lifecycle_notifications::{
            WsfSailingLifecycleBaseUrl, WsfSailingLifecycleCache, WsfSailingLifecycleClock,
            WsfSailingLifecycleTerminal,
        },
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
        wsf_scheduled_forecast::{
            WsfScheduledForecastAdmissionFault, WsfScheduledForecastAsyncEffects,
            WsfScheduledForecastStart, WsfScheduledForecasts,
        },
        wsf_short_refresh::{
            WsfBackgroundRefresh, WsfBackgroundStart, WsfBackgroundToken,
            WsfShortRefreshAsyncEffects, WsfShortRefreshInvocation, WsfShortRefreshPhase,
            WsfShortRefreshRunError,
        },
        wsf_short_refresh_async_effects::WsfShortRefreshAsyncLaunchEffects,
    };

    const NOTIFICATION_DATE: &str = "2026-07-05";
    const NOTIFICATION_DEPARTURE: f64 = 1_000.0;

    /// share exact observable order across foreground, actor, recipient, and finally ports.
    type NotificationLaunchTrace = std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>;

    /// remove fixture-only clock and recipient detail from the actual short-refresh trace.
    fn notification_launch_source_projection(trace: &[&'static str]) -> Vec<&'static str> {
        trace
            .iter()
            .copied()
            .filter(|event| {
                !matches!(
                    *event,
                    "tide-clock" | "weather-clock" | "recipient-scan" | "push"
                )
            })
            .collect()
    }

    /// retain only the empty lifecycle snapshot required by the generic category boundary.
    struct EmptyLifecycleSnapshot;

    impl WsfSailingLifecycleCache for EmptyLifecycleSnapshot {
        /// the launch fixture emits no lifecycle schedules.
        fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>] {
            &[]
        }

        /// empty lifecycle schedules never request terminal metadata.
        fn terminal(&self, _terminal_id: &str) -> Option<WsfSailingLifecycleTerminal<'_>> {
            None
        }

        /// empty lifecycle schedules never request current vessels.
        fn vessel(
            &self,
            _vessel_id: &str,
        ) -> Option<crate::jobs::wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation>
        {
            None
        }
    }

    /// supply source-ordered snapshots while keeping category clocks deterministic.
    struct NotificationLaunchSource {
        cancellations:
            std::collections::VecDeque<Result<Vec<Rc<WsfPublicScheduleRecord>>, &'static str>>,
        delays: std::collections::VecDeque<Result<Vec<WsfPublicScheduleHandle>, &'static str>>,
        lifecycle: std::collections::VecDeque<Result<EmptyLifecycleSnapshot, &'static str>>,
        lifecycle_base_url: WsfSailingLifecycleBaseUrl,
        trace: NotificationLaunchTrace,
    }

    impl NotificationLaunchSource {
        /// construct empty category queues around one validated synthetic origin.
        fn new(trace: NotificationLaunchTrace) -> Self {
            Self {
                cancellations: std::collections::VecDeque::new(),
                delays: std::collections::VecDeque::new(),
                lifecycle: std::collections::VecDeque::new(),
                lifecycle_base_url: WsfSailingLifecycleBaseUrl::new("https://ferry.test")
                    .expect("fixture origin"),
                trace,
            }
        }
    }

    impl WsfCapacityProjectedTimingClock for NotificationLaunchSource {
        type Error = &'static str;
        type PacificServiceDate = u8;

        /// return one inert delay clock because every fixture delay snapshot is empty.
        fn local_now_seconds(&mut self) -> f64 {
            NOTIFICATION_DEPARTURE
        }

        /// return one inert service date because every fixture delay snapshot is empty.
        fn pacific_service_date(
            &mut self,
            _epoch_seconds: f64,
        ) -> Result<Self::PacificServiceDate, Self::Error> {
            Ok(1)
        }
    }

    impl WsfDelayNotificationDirectory for NotificationLaunchSource {
        /// empty delay snapshots never request terminal metadata.
        fn delay_notification_terminal(
            &self,
            _terminal_id: &str,
        ) -> Option<WsfDelayNotificationTerminal> {
            None
        }

        /// borrow the reviewed fixture origin without normalization.
        fn delay_notification_base_url(&self) -> &str {
            "https://ferry.test"
        }
    }

    impl WsfSailingLifecycleClock for NotificationLaunchSource {
        /// return one inert lifecycle clock because its snapshot is empty.
        fn local_now_seconds(&mut self) -> f64 {
            NOTIFICATION_DEPARTURE
        }

        /// return the fixture service day if lifecycle projection ever gains a record.
        fn service_date(&mut self) -> String {
            NOTIFICATION_DATE.to_owned()
        }

        /// return one inert formatting clock because its snapshot is empty.
        fn date_now_millis(&mut self) -> i64 {
            1_800_000_999_999
        }
    }

    impl WsfNotificationCategorySource for NotificationLaunchSource {
        type CancellationSnapshotError = &'static str;
        type DelaySnapshotError = &'static str;
        type LifecycleSnapshotError = &'static str;
        type CancellationRuntimeError = &'static str;
        type LifecycleSnapshot = EmptyLifecycleSnapshot;

        /// remove one independently observed cancellation record list.
        fn cancellation_records(
            &mut self,
        ) -> Result<Vec<Rc<WsfPublicScheduleRecord>>, Self::CancellationSnapshotError> {
            self.trace.borrow_mut().push("cancellation");
            self.cancellations
                .pop_front()
                .expect("queued cancellation snapshot")
        }

        /// remove one independently observed delay handle list.
        fn delay_handles(
            &mut self,
        ) -> Result<Vec<WsfPublicScheduleHandle>, Self::DelaySnapshotError> {
            self.trace.borrow_mut().push("delay");
            self.delays.pop_front().expect("queued delay snapshot")
        }

        /// remove one independently observed lifecycle cache snapshot.
        fn lifecycle_snapshot(
            &mut self,
        ) -> Result<Self::LifecycleSnapshot, Self::LifecycleSnapshotError> {
            self.trace.borrow_mut().push("lifecycle");
            self.lifecycle
                .pop_front()
                .expect("queued lifecycle snapshot")
        }

        /// return the cancellation fixture service day.
        fn cancellation_service_date(&mut self) -> Result<String, Self::CancellationRuntimeError> {
            Ok(NOTIFICATION_DATE.to_owned())
        }

        /// resolve only the directed fixture route terminals.
        fn cancellation_terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal> {
            match terminal_id {
                "14" => Some(WsfNotificationTerminal {
                    name: "Mukilteo".to_owned(),
                    slug: "mukilteo".to_owned(),
                }),
                "5" => Some(WsfNotificationTerminal {
                    name: "Clinton".to_owned(),
                    slug: "clinton".to_owned(),
                }),
                _ => None,
            }
        }

        /// format the sole fixture departure without runtime timezone access.
        fn cancellation_sailing_time_label(
            &mut self,
            _time: f64,
        ) -> Result<String, Self::CancellationRuntimeError> {
            Ok("12:00 AM".to_owned())
        }

        /// borrow the exact synthetic origin.
        fn cancellation_base_url(&self) -> &str {
            "https://ferry.test"
        }

        /// sample one deterministic cancellation notification timestamp.
        fn cancellation_now_epoch_millis(&mut self) -> i64 {
            1_800_000_999_999
        }

        /// sample one deterministic delay notification timestamp.
        fn delay_now_epoch_millis(&mut self) -> i64 {
            1_800_000_999_999
        }

        /// borrow the validated lifecycle origin.
        fn lifecycle_base_url(&self) -> &WsfSailingLifecycleBaseUrl {
            &self.lifecycle_base_url
        }
    }

    /// scan one actual normalized recipient row without external persistence or push I/O.
    struct NotificationLaunchRecipientPort {
        metadata: crate::alert_metadata_normalization::AlertMetadataJsonObject,
        route_groups: Vec<Vec<String>>,
        trace: NotificationLaunchTrace,
    }

    impl crate::alert_subscription_rules::AlertRulePacificClock for NotificationLaunchRecipientPort {
        type Error = &'static str;

        /// project every explicit fixture departure to its full-day subscription window.
        fn project_pacific_time(
            &mut self,
            _epoch_seconds: f64,
        ) -> Result<Option<crate::alert_subscription_rules::AlertRuleSourceTime>, Self::Error>
        {
            Ok(crate::alert_subscription_rules::AlertRuleSourceTime::new(
                NOTIFICATION_DATE.to_owned(),
                7,
                0,
                0,
                0,
            ))
        }

        /// category queries always carry a nonempty departure list.
        fn current_local_time(
            &mut self,
        ) -> Result<Option<crate::alert_subscription_rules::AlertRuleSourceTime>, Self::Error>
        {
            panic!("notification category query unexpectedly requested current local time")
        }
    }

    impl WsfNotificationRecipientsPort for NotificationLaunchRecipientPort {
        type RuntimeError = &'static str;

        /// return one synthetic user in deterministic source order.
        fn load_user_settings(
            &mut self,
        ) -> impl std::future::Future<
            Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>,
        > + '_ {
            self.trace.borrow_mut().push("recipient-scan");
            std::future::ready(Ok(vec![WsfNotificationUserSettings {
                subject: "fixture-user".to_owned(),
                app_metadata: Some(self.metadata.clone()),
            }]))
        }

        /// keep normalized metadata locally without simulating a database.
        fn write_app_metadata(
            &mut self,
            _subject: &str,
            app_metadata: &crate::alert_metadata_normalization::AlertMetadataJsonObject,
        ) -> impl std::future::Future<Output = Result<(), Self::RuntimeError>> + '_ {
            self.metadata = app_metadata.clone();
            std::future::ready(Ok(()))
        }

        /// borrow the canonical fixture route group.
        fn route_terminal_groups(&self) -> &[Vec<String>] {
            &self.route_groups
        }

        /// preserve the source absolute fixture URL.
        fn project_web_link(&mut self, url: &str) -> Option<String> {
            Some(url.to_owned())
        }

        /// resolve the test-owned device identities for this fixture
        fn load_ready_devices<'a>(
            &'a mut self,
            _subject: &'a str,
        ) -> impl std::future::Future<Output = Result<Vec<AccountDevice>, Self::RuntimeError>> + 'a
        {
            std::future::ready(Ok(vec![AccountDevice {
                installation_id: "synthetic-token".into(),
                token_revision: 1,
                binding_revision: 1,
            }]))
        }

        /// a subscribed fixture always has a token.
        fn warn_missing_fcm_token(&mut self, _subject: &str) {
            panic!("fixture recipient unexpectedly lost its token")
        }

        /// record the actual recipient scanner's final queue handoff.
        fn submit_recipient_push(
            &mut self,
            _message: WsfRecipientPushMessage,
        ) -> impl std::future::Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_
        {
            self.trace.borrow_mut().push("push");
            std::future::ready(Ok(PushSendResult::AcceptedByProvider))
        }
    }

    /// build one actual recipient runtime subscribed to cancellation events on the fixture route.
    fn notification_launch_recipient_port(
        trace: NotificationLaunchTrace,
    ) -> NotificationLaunchRecipientPort {
        let rule = crate::alert_subscription_rules::create_full_day_alert_rule(
            vec![crate::alert_subscription_rules::AlertSubscriptionChannel::Cancellations],
            "fixture-rule".to_owned(),
            "14:5".to_owned(),
            vec!["14".to_owned()],
        );
        let metadata = crate::alert_metadata_normalization::AlertMetadataJsonObject::new(vec![
            (
                "alertRules".to_owned(),
                crate::alert_metadata_normalization::AlertMetadataJsonValue::Array(vec![
                    rule.raw().clone(),
                ]),
            ),
            (
                "fcmToken".to_owned(),
                crate::alert_metadata_normalization::AlertMetadataJsonValue::String(
                    "synthetic-token".to_owned(),
                ),
            ),
        ]);
        NotificationLaunchRecipientPort {
            metadata,
            route_groups: vec![vec!["14".to_owned(), "5".to_owned()]],
            trace,
        }
    }

    /// build one clear or cancelled canonical source observation.
    fn notification_launch_cancellation_record(cancelled: bool) -> WsfPublicScheduleRecord {
        WsfPublicScheduleRecord {
            date: NOTIFICATION_DATE.to_owned(),
            forecast_source_updated_at: None,
            key: format!("14-5-{NOTIFICATION_DATE}"),
            mate_id: "5".to_owned(),
            slots: vec![WsfPublicScheduleSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(ForecastLiveCrossing {
                    arrival_id: "5".to_owned(),
                    departure_delta: None,
                    departure_id: "14".to_owned(),
                    departure_time: NOTIFICATION_DEPARTURE,
                    drive_up_capacity: LiveCrossingValue::Value(10.0),
                    capacity_report_updated_at: None,
                    has_drive_up: LiveCrossingValue::Value(true),
                    has_reservations: LiveCrossingValue::Value(false),
                    is_cancelled: LiveCrossingValue::Value(cancelled),
                    reservable_capacity: LiveCrossingValue::Value(0.0),
                    total_capacity: LiveCrossingValue::Value(100.0),
                    vessel_id: Some(None),
                    vessel_name: Some(None),
                }),
                estimate: None,
                estimate_capacity: None,
                has_passed: false,
                mate_id: "5".to_owned(),
                time: NOTIFICATION_DEPARTURE,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "TOK".to_owned(),
                    id: "68".to_owned(),
                    name: "Tokitae".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: 0.0,
                    vehicle_capacity: 100.0,
                    vessel_watch_url: String::new(),
                },
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "fixture-cancellation".to_owned(),
            }],
            source_updated_at: Some(Some(1.0)),
            terminal_id: "14".to_owned(),
            valid_range: None,
        }
    }

    /// retain non-notification custody and reject any attempt to call its legacy notification hooks.
    struct NotificationLaunchDelegate {
        trace: NotificationLaunchTrace,
    }

    impl ForecastWorkerPrivateCrossingPort for NotificationLaunchDelegate {
        /// return one inert private observation for the delegated forecast seam.
        fn observe_private_crossing(
            &mut self,
            _identity: ForecastWorkerCrossingIdentity<'_>,
        ) -> ForecastWorkerPrivateCrossingObservation {
            ForecastWorkerPrivateCrossingObservation {
                arrival_id: ForecastWorkerRawRouteId::Int4(0),
                capacity_reporting_started_at:
                    ForecastCapacityReportingStartedAtObservation::Absent,
                departure_id: ForecastWorkerRawRouteId::Int4(0),
            }
        }
    }

    impl WsfShortRefreshAsyncLaunchEffects for NotificationLaunchDelegate {
        type Error = &'static str;

        /// record only environment clocks admitted by the outer guard.
        fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
            self.trace.borrow_mut().push(match kind {
                WsfBackgroundRefresh::Estimates => "estimate-clock",
                WsfBackgroundRefresh::Tide => "tide-clock",
                WsfBackgroundRefresh::Weather => "weather-clock",
            });
            4_000_000
        }

        /// static linkage must not call the delegate's dynamic loading seam.
        async fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
            panic!("static notification modules delegated dynamic loading")
        }

        /// actual cancellation dispatch belongs to the composition.
        async fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
            panic!("actual cancellation dispatch reached the delegate")
        }

        /// actual delay dispatch belongs to the composition.
        async fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
            panic!("actual delay dispatch reached the delegate")
        }

        /// actual lifecycle dispatch belongs to the composition.
        async fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
            panic!("actual lifecycle dispatch reached the delegate")
        }

        /// record a detached estimate handoff if a future fixture supplies schedules.
        fn launch_estimates(&mut self, _start: WsfScheduledForecastStart) {
            self.trace.borrow_mut().push("estimate");
        }

        /// record typed estimate rejection without altering notification state.
        fn reject_estimates(&mut self, _fault: &WsfScheduledForecastAdmissionFault) {
            self.trace.borrow_mut().push("estimate-rejected");
        }

        /// record admitted tide initiation from the shared finally path.
        fn start_tide(
            &mut self,
            _token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.trace.borrow_mut().push("tide");
            Ok(WsfBackgroundStart::Completed)
        }

        /// record independently admitted weather initiation after tide.
        fn start_weather(
            &mut self,
            _token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.trace.borrow_mut().push("weather");
            Ok(WsfBackgroundStart::Completed)
        }
    }

    /// drive the existing async short-refresh sequence through one launch implementation.
    struct NotificationLaunchShortEffects<'a, L> {
        launch: &'a mut L,
        trace: NotificationLaunchTrace,
    }

    impl<L: WsfShortRefreshAsyncLaunchEffects> WsfShortRefreshAsyncEffects
        for NotificationLaunchShortEffects<'_, L>
    {
        type Error = L::Error;
        type Schedules = Vec<WsfPublicScheduleHandle>;

        /// complete the synthetic vessel boundary without provider I/O.
        async fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
            self.trace.borrow_mut().push("vessel");
            Ok(())
        }

        /// complete the synthetic capacity boundary with the real empty-estimate guard.
        async fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error> {
            self.trace.borrow_mut().push("capacity");
            Ok(Vec::new())
        }

        /// preserve the real empty-schedule estimate guard.
        fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
            schedules.is_empty()
        }

        /// delegate only the exact clock admitted by the outer short-refresh guard.
        fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
            self.launch.now_ms(kind)
        }

        /// await the adapter's static module-readiness boundary.
        async fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
            self.launch.load_notification_senders().await
        }

        /// await actual cancellation composition first.
        async fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
            self.launch.send_cancellation_notifications().await
        }

        /// await actual delay composition second.
        async fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
            self.launch.send_delay_notifications().await
        }

        /// await actual lifecycle composition last.
        async fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
            self.launch.send_sailing_lifecycle_notifications().await
        }

        /// delegate tide initiation from the existing finally path.
        fn start_tide(
            &mut self,
            token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.launch.start_tide(token)
        }

        /// delegate weather initiation independently after tide.
        fn start_weather(
            &mut self,
            token: WsfBackgroundToken,
        ) -> Result<WsfBackgroundStart, Self::Error> {
            self.launch.start_weather(token)
        }
    }

    impl<L: WsfShortRefreshAsyncLaunchEffects> ForecastWorkerPrivateCrossingPort
        for NotificationLaunchShortEffects<'_, L>
    {
        /// delegate forecast-private observation to the existing launch owner.
        fn observe_private_crossing(
            &mut self,
            identity: ForecastWorkerCrossingIdentity<'_>,
        ) -> ForecastWorkerPrivateCrossingObservation {
            self.launch.observe_private_crossing(identity)
        }
    }

    impl<L: WsfShortRefreshAsyncLaunchEffects> WsfScheduledForecastAsyncEffects
        for NotificationLaunchShortEffects<'_, L>
    {
        /// delegate detached forecast custody to the existing listener.
        fn launch_estimates(&mut self, start: WsfScheduledForecastStart) {
            self.launch.launch_estimates(start);
        }

        /// delegate typed forecast admission evidence to the existing supervisor.
        fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault) {
            self.launch.reject_estimates(fault);
        }
    }

    /// run one real admitted async recurring short body and finish its original physical lease row.
    fn run_notification_launch_admitted(
        ownership: &crate::ownership::SchedulerOwnership,
        inputs: &mut AcquisitionInputs,
        database: &mut LeaseDatabase,
        forecasts: &mut WsfScheduledForecasts,
        launch: &mut impl WsfShortRefreshAsyncLaunchEffects,
        trace: NotificationLaunchTrace,
    ) -> Result<crate::wsf_short_refresh::WsfShortRefreshReport, &'static str> {
        let work = recurring_owner_operation(ownership, "short WSF refresh");
        let admitted = acquire_owner_operation(work, ownership, inputs, database);
        let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
            dispatch_admitted_scheduler_wsf_operation(admitted)
        else {
            panic!("recurring short fixture must reach admitted custody");
        };
        let WsfAdmittedScheduledAsyncShortStart::Started { controller, permit } =
            WsfScheduledForecasts::start_admitted_scheduler_short_async(ready, ownership)
        else {
            panic!("admitted recurring short must retain its controller and permit");
        };
        let mut effects = NotificationLaunchShortEffects { launch, trace };
        let completion = block_on_exact_short_ready(
            forecasts.run_admitted_scheduler_short_async_body(permit, ownership, &mut effects),
        );
        let WsfAdmittedScheduledAsyncShortSettlement::Settled(body) = controller.settle(completion)
        else {
            panic!("admitted recurring completion must settle its controller");
        };
        let result = match body.outcome() {
            crate::wsf_admitted_short_body::WsfAdmittedShortBodyOutcome::Completed(report) => {
                Ok(*report)
            }
            crate::wsf_admitted_short_body::WsfAdmittedShortBodyOutcome::Failed(_) => {
                Err("short body failed")
            }
            crate::wsf_admitted_short_body::WsfAdmittedShortBodyOutcome::Overlapping => {
                Err("short body overlapped")
            }
        };
        let (run, _, outcome) = body.into_parts();
        finish_run(run, outcome.lease_outcome(), inputs, database);
        result
    }

    /// preserve actor state across admitted runs and dispatch the transition in source order.
    #[test]
    fn source_short_notification_launch_trace_uses_real_category_composition() {
        let trace = NotificationLaunchTrace::default();
        let mut source = NotificationLaunchSource::new(trace.clone());
        source.cancellations.extend([
            Ok(vec![Rc::new(notification_launch_cancellation_record(
                false,
            ))]),
            Ok(vec![Rc::new(notification_launch_cancellation_record(true))]),
        ]);
        source.delays.extend([Ok(Vec::new()), Ok(Vec::new())]);
        source
            .lifecycle
            .extend([Ok(EmptyLifecycleSnapshot), Ok(EmptyLifecycleSnapshot)]);
        let recipient = notification_launch_recipient_port(trace.clone());
        let mut notifications = WsfNotificationActorComposition::new(recipient);
        let mut delegate = NotificationLaunchDelegate {
            trace: trace.clone(),
        };
        let mut launch =
            WsfNotificationShortRefreshLaunch::new(&mut delegate, &mut source, &mut notifications);
        let ownership = active_scheduler(281);
        let mut forecasts = WsfScheduledForecasts::new();
        let mut database = LeaseDatabase::default();

        // two admitted invocations preserve cancellation transition state across the adapter
        for (at_ms, token) in [(281_000, 0x81), (282_000, 0x82)] {
            let mut inputs = lifecycle_inputs(at_ms, token);
            let report = run_notification_launch_admitted(
                &ownership,
                &mut inputs,
                &mut database,
                &mut forecasts,
                &mut launch,
                trace.clone(),
            )
            .expect("admitted notification short");
            assert_eq!(report.notifications_sent, 3);
        }
        assert_eq!(
            trace.borrow().as_slice(),
            [
                "vessel",
                "capacity",
                "cancellation",
                "delay",
                "lifecycle",
                "tide-clock",
                "tide",
                "weather-clock",
                "weather",
                "vessel",
                "capacity",
                "cancellation",
                "recipient-scan",
                "push",
                "delay",
                "lifecycle",
                "tide-clock",
                "weather-clock",
            ]
        );
        let trace = trace.borrow();
        let projected = notification_launch_source_projection(&trace[..9]);
        println!(
            "\nTRACE [\"notification-launch-success\",[\"{}\"]]",
            projected.join("\",\"")
        );
    }

    /// stop later categories after a typed cancellation failure while preserving finally effects.
    #[test]
    fn cancellation_failure_stops_later_categories_but_not_environment_finally() {
        let trace = NotificationLaunchTrace::default();
        let mut source = NotificationLaunchSource::new(trace.clone());
        source.cancellations.push_back(Err("cancellation snapshot"));
        let recipient = notification_launch_recipient_port(trace.clone());
        let mut notifications = WsfNotificationActorComposition::new(recipient);
        let mut delegate = NotificationLaunchDelegate {
            trace: trace.clone(),
        };
        let mut launch =
            WsfNotificationShortRefreshLaunch::new(&mut delegate, &mut source, &mut notifications);
        let ownership = active_scheduler(283);
        let mut inputs = lifecycle_inputs(283_000, 0x83);
        let mut database = LeaseDatabase::default();
        let admitted = acquire_owner_operation(
            recurring_owner_operation(&ownership, "short WSF refresh"),
            &ownership,
            &mut inputs,
            &mut database,
        );
        let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
            dispatch_admitted_scheduler_wsf_operation(admitted)
        else {
            panic!("error fixture must reach admitted custody");
        };
        let WsfAdmittedScheduledAsyncShortStart::Started { controller, permit } =
            WsfScheduledForecasts::start_admitted_scheduler_short_async(ready, &ownership)
        else {
            panic!("error fixture must retain controller and permit");
        };
        let mut effects = NotificationLaunchShortEffects {
            launch: &mut launch,
            trace: trace.clone(),
        };
        let mut forecasts = WsfScheduledForecasts::new();
        let completion = block_on_exact_short_ready(
            forecasts.run_admitted_scheduler_short_async_body(permit, &ownership, &mut effects),
        );
        let WsfAdmittedScheduledAsyncShortSettlement::Settled(body) = controller.settle(completion)
        else {
            panic!("typed error completion must settle its controller");
        };
        assert!(matches!(
            body.outcome(),
            crate::wsf_admitted_short_body::WsfAdmittedShortBodyOutcome::Failed(
                crate::wsf_admitted_short_body::WsfAdmittedShortBodyError::ShortRun(
                    WsfShortRefreshRunError::Effect(error)
                )
            ) if error.phase == WsfShortRefreshPhase::CancellationNotifications
                && matches!(
                    &error.source,
                    WsfNotificationShortRefreshLaunchError::Cancellation(
                        WsfCancellationActorCompositionError::Snapshot("cancellation snapshot")
                    )
                )
        ));
        let (run, _, outcome) = body.into_parts();
        finish_run(run, outcome.lease_outcome(), &mut inputs, &mut database);
        assert_eq!(
            trace.borrow().as_slice(),
            [
                "vessel",
                "capacity",
                "cancellation",
                "tide-clock",
                "tide",
                "weather-clock",
                "weather",
            ]
        );
        let trace = trace.borrow();
        let projected = notification_launch_source_projection(&trace);
        println!(
            "\nTRACE [\"notification-launch-cancellation-error\",[\"{}\"]]",
            projected.join("\",\"")
        );
    }

    /// keep both admitted manual and scheduler fallback paths outside notification state.
    #[test]
    fn manual_and_fallback_short_paths_never_touch_notification_actors() {
        let trace = NotificationLaunchTrace::default();
        let mut source = NotificationLaunchSource::new(trace.clone());
        let recipient = notification_launch_recipient_port(trace.clone());
        let mut notifications = WsfNotificationActorComposition::new(recipient);
        let mut delegate = NotificationLaunchDelegate {
            trace: trace.clone(),
        };
        let mut launch =
            WsfNotificationShortRefreshLaunch::new(&mut delegate, &mut source, &mut notifications);
        let ownership = active_scheduler(284);
        let mut inputs = lifecycle_inputs(284_000, 0x84);
        let mut database = LeaseDatabase::default();
        let run = acquire_exact_manual_short(&ownership, &mut inputs, &mut database);
        let WsfAdmittedManualRegistryDispatch::Short(ready) =
            dispatch_authorized_manual_wsf_run(run)
        else {
            panic!("manual fixture must reach non-notifying custody");
        };
        let WsfAdmittedManualAsyncShortStart::Started { controller, permit } =
            WsfScheduledForecasts::start_admitted_manual_short_async(ready, &ownership)
        else {
            panic!("manual fixture must retain controller and permit");
        };
        let mut effects = NotificationLaunchShortEffects {
            launch: &mut launch,
            trace: trace.clone(),
        };
        let mut forecasts = WsfScheduledForecasts::new();
        let completion = block_on_exact_short_ready(
            forecasts.run_admitted_manual_short_async_body(permit, &ownership, &mut effects),
        );
        let WsfAdmittedManualAsyncShortSettlement::Settled(mut body) =
            controller.settle(completion)
        else {
            panic!("manual completion must settle its controller");
        };
        assert!(matches!(
            body.outcome(),
            crate::wsf_admitted_short_body::WsfAdmittedShortBodyOutcome::Completed(report)
                if report.notifications_sent == 0
        ));
        body.finish(&mut inputs, &mut database)
            .expect("manual fixture lease finish");

        let fallback = block_on_exact_short_ready(forecasts.run_short_staged_async(
            &ownership,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        ));
        let Ok(Some(fallback)) = fallback else {
            panic!("fallback short must start successfully");
        };
        assert_eq!(fallback.notifications_sent, 0);
        assert_eq!(
            trace.borrow().as_slice(),
            [
                "vessel",
                "capacity",
                "tide-clock",
                "tide",
                "weather-clock",
                "weather",
                "vessel",
                "capacity",
                "tide-clock",
                "weather-clock",
            ]
        );
        let trace = trace.borrow();
        let projected = notification_launch_source_projection(&trace[..6]);
        println!(
            "\nTRACE [\"notification-launch-manual\",[\"{}\"]]",
            projected.join("\",\"")
        );
    }
}
