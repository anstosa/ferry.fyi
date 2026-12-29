//! Full admitted short-refresh composition over the shared ordered schedule cache.

use crate::{
    leaderboard_vessel_snapshot_ingestion::LeaderboardVesselSnapshotPersistence,
    push_queue_submit::{AccountDevice, PushSendResult},
    wsf_admitted_registry_dispatch::{
        WsfAdmittedManualRegistryDispatch, WsfAdmittedSchedulerRegistryDispatch,
        dispatch_admitted_scheduler_wsf_operation, dispatch_authorized_manual_wsf_run,
    },
    wsf_admitted_short_body::{
        WsfAdmittedManualAsyncShortSettlement, WsfAdmittedManualAsyncShortStart,
        WsfAdmittedScheduledAsyncShortSettlement, WsfAdmittedScheduledAsyncShortStart,
        WsfAdmittedShortBodyOutcome,
    },
    wsf_capacity_async_cache::WsfCapacityAsyncCachePort,
    wsf_capacity_group_async::WsfCapacityGroupTransactionOwner,
    wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
    wsf_json_provider::WsfJsonTimeout,
    wsf_notification_actor_composition::WsfNotificationActorComposition,
    wsf_notification_cache_source::{
        WsfNotificationCacheClock, WsfNotificationCacheDirectory, WsfNotificationCacheSource,
        WsfNotificationCacheTerminal,
    },
    wsf_notification_recipients::{
        WsfNotificationRecipientsPort, WsfNotificationUserSettings, WsfRecipientPushMessage,
    },
    wsf_notification_short_refresh_launch::WsfNotificationShortRefreshLaunch,
    wsf_public_schedule_cache::WsfPublicScheduleCache,
    wsf_sailing_lifecycle_notifications::WsfSailingLifecycleBaseUrl,
    wsf_schedule_pair_refresh::{WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel},
    wsf_scheduled_forecast::WsfScheduledForecastAsyncEffects,
    wsf_short_refresh::WsfBackgroundRefresh,
    wsf_short_refresh_async_effects::{
        WsfShortRefreshAsyncComposition, WsfShortRefreshAsyncLaunchEffects,
    },
    wsf_vessel_status_async::{WsfVesselStatusAsync, WsfVesselStatusAsyncCache},
};

include!("wsf_short_refresh_async_effects_tests.rs");

type Trace = std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>;

/// Retain only the provider and recipient custody events used by the source trace.
fn projected_trace(events: &[&'static str]) -> Vec<&'static str> {
    events
        .iter()
        .filter(|event| {
            matches!(
                **event,
                "vessel-provider" | "capacity-provider" | "recipient-scan" | "push"
            )
        })
        .copied()
        .collect()
}

/// Encode a bounded trace row without adding a JSON dependency to the held fixture.
fn encoded_trace_row(events: &[&'static str]) -> String {
    format!("[\"{}\"]", events.join("\",\""))
}

/// Return typed falsey provider responses while sharing observable request order.
struct FullTransport {
    trace: Trace,
}

impl WsfJobJsonAsyncTransport for FullTransport {
    type Error = ();
    type BodyFuture = Ready<WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture = Ready<WsfJobJsonAsyncHeaderDelivery<Self::Error, Self::BodyFuture>>;

    /// Settle both source skips in physical request order through one shared client.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        let url = request.logged_url();
        // label the exact physical endpoint selected by each real actor
        let event = if url.contains("vessellocations") {
            "vessel-provider"
        } else {
            assert!(url.contains("terminalsailingspace"));
            "capacity-provider"
        };
        self.trace.borrow_mut().push(event);
        Ok(ready(WsfJobJsonAsyncHeaderDelivery::Response {
            status: 200,
            body: ready(WsfJobJsonAsyncBodyDelivery::Bytes(b"null".to_vec())),
        }))
    }
}

/// Supply current terminal rows while recording the first category cache read.
struct Directory {
    trace: Trace,
}

impl WsfNotificationCacheDirectory for Directory {
    /// Return either terminal used by the directed cancellation route.
    fn notification_terminal(&self, terminal_id: &str) -> Option<WsfNotificationCacheTerminal> {
        self.trace.borrow_mut().push("directory");
        let (name, slug, longitude) = match terminal_id {
            "14" => ("Mukilteo", "mukilteo", -122.3),
            "5" => ("Clinton", "clinton", -122.4),
            _ => return None,
        };
        Some(WsfNotificationCacheTerminal {
            has_overhead_loading: false,
            id: terminal_id.to_owned(),
            latitude: crate::jobs::wsf_terminal_refresh::WsfTerminalCoordinatePresence::Value(47.9),
            longitude: crate::jobs::wsf_terminal_refresh::WsfTerminalCoordinatePresence::Value(
                longitude,
            ),
            name: name.to_owned(),
            slug: Some(slug.to_owned()),
        })
    }

    /// Preserve the provider fallback because this fixture has no global vessel row.
    fn notification_vessel(
        &self,
        _vessel_id: &str,
    ) -> Option<crate::jobs::wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation> {
        self.trace.borrow_mut().push("vessel-directory");
        None
    }
}

/// Supply deterministic category authorities without replacing provider clocks.
#[derive(Default)]
struct NotificationClock;

impl WsfNotificationCacheClock for NotificationClock {
    type Error = &'static str;
    type PacificServiceDate = String;

    /// Return a stable delay-projection instant.
    fn projected_timing_local_now_seconds(&mut self) -> f64 {
        1_800_000_000.0
    }

    /// Return the fixture service date for delay recovery.
    fn projected_timing_pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        Ok("2026-07-05".to_owned())
    }

    /// Return the exact cancellation service date.
    fn cancellation_service_date(&mut self) -> Result<String, Self::Error> {
        Ok("2026-07-05".to_owned())
    }

    /// Format the sole fixture departure without system timezone access.
    fn cancellation_sailing_time_label(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<String, Self::Error> {
        Ok("12:00 AM".to_owned())
    }

    /// Return one cancellation message timestamp.
    fn cancellation_now_epoch_millis(&mut self) -> i64 {
        1_800_000_999_999
    }

    /// Return one delay message timestamp.
    fn delay_now_epoch_millis(&mut self) -> i64 {
        1_800_000_999_999
    }

    /// Keep lifecycle outside the active sailing window.
    fn lifecycle_local_now_seconds(&mut self) -> f64 {
        1_800_000_000.0
    }

    /// Return the fixture lifecycle service date per schedule.
    fn lifecycle_service_date(&mut self) -> String {
        "2026-07-05".to_owned()
    }

    /// Return one lifecycle message timestamp if a later fixture becomes active.
    fn lifecycle_date_now_millis(&mut self) -> i64 {
        1_800_000_999_999
    }
}

/// Scan one normalized synthetic subscription and record final queue custody.
struct RecipientPort {
    metadata: crate::alert_metadata_normalization::AlertMetadataJsonObject,
    route_groups: Vec<Vec<String>>,
    trace: Trace,
}

impl crate::alert_subscription_rules::AlertRulePacificClock for RecipientPort {
    type Error = &'static str;

    /// Project every explicit departure into the subscribed full-day window.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<crate::alert_subscription_rules::AlertRuleSourceTime>, Self::Error> {
        Ok(crate::alert_subscription_rules::AlertRuleSourceTime::new(
            "2026-07-05".to_owned(),
            7,
            0,
            0,
            0,
        ))
    }

    /// Category queries always supply a departure candidate.
    fn current_local_time(
        &mut self,
    ) -> Result<Option<crate::alert_subscription_rules::AlertRuleSourceTime>, Self::Error> {
        panic!("full short fixture unexpectedly requested local recipient time")
    }
}

impl WsfNotificationRecipientsPort for RecipientPort {
    type RuntimeError = &'static str;

    /// Return one synthetic settings row in deterministic source order.
    fn load_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>> + '_
    {
        self.trace.borrow_mut().push("recipient-scan");
        ready(Ok(vec![WsfNotificationUserSettings {
            subject: "fixture-user".to_owned(),
            app_metadata: Some(self.metadata.clone()),
        }]))
    }

    /// Keep any normalized metadata inside the synthetic recipient row.
    fn write_app_metadata(
        &mut self,
        _subject: &str,
        app_metadata: &crate::alert_metadata_normalization::AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        self.metadata = app_metadata.clone();
        ready(Ok(()))
    }

    /// Borrow the canonical fixture route group.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_groups
    }

    /// Preserve the already absolute synthetic link.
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

    /// A subscribed fixture must retain its token.
    fn warn_missing_fcm_token(&mut self, _subject: &str) {
        panic!("full short fixture unexpectedly lost its token")
    }

    /// Record one final-policy queue handoff without provider I/O.
    fn submit_recipient_push(
        &mut self,
        _message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_ {
        self.trace.borrow_mut().push("push");
        ready(Ok(PushSendResult::AcceptedByProvider))
    }
}

/// Build one recipient subscribed only to cancellation transitions.
fn recipient(trace: Trace) -> RecipientPort {
    let rule = crate::alert_subscription_rules::create_full_day_alert_rule(
        vec![crate::alert_subscription_rules::AlertSubscriptionChannel::Cancellations],
        "fixture-rule".to_owned(),
        "14:5".to_owned(),
        vec!["14".to_owned()],
    );
    RecipientPort {
        metadata: crate::alert_metadata_normalization::AlertMetadataJsonObject::new(vec![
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
        ]),
        route_groups: vec![vec!["14".to_owned(), "5".to_owned()]],
        trace,
    }
}

/// Build one clear or cancelled cache publication for the same sailing identity.
fn cancellation_schedule(
    cancelled: bool,
    revision: f64,
) -> WsfSchedulePairData<crate::contract::Crossing, crate::contract::Vessel> {
    WsfSchedulePairData {
        date: "2026-07-05".to_owned(),
        forecast_source_updated_at: None,
        key: "14-5-2026-07-05".to_owned(),
        mate_id: "5".to_owned(),
        slots: vec![WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: None,
            cancellation_reason: None,
            crossing: Some(crate::contract::Crossing {
                arrival_id: "5".to_owned(),
                departure_delta: None,
                departure_id: "14".to_owned(),
                departure_time: 1_000.0,
                drive_up_capacity: 10.0,
                capacity_report_updated_at: None,
                has_drive_up: true,
                has_reservations: false,
                is_cancelled: cancelled,
                reservable_capacity: 0.0,
                total_capacity: 100.0,
                vessel_id: None,
                vessel_name: None,
            }),
            has_passed: false,
            mate_id: "5".to_owned(),
            time: 1_000.0,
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
            wuid: "fixture-cancellation".to_owned(),
        }],
        source_updated_at: revision,
        terminal_id: "14".to_owned(),
        valid_range: None,
    }
}

/// Run one already-admitted recurring short body through the concrete full composition.
fn run_admitted<E: WsfScheduledForecastAsyncEffects>(
    ownership: &crate::ownership::SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
    forecasts: &mut WsfScheduledForecasts,
    effects: &mut E,
) -> crate::wsf_short_refresh::WsfShortRefreshReport {
    let admitted = acquire_owner_operation(
        recurring_owner_operation(ownership, "short WSF refresh"),
        ownership,
        inputs,
        database,
    );
    let WsfAdmittedSchedulerRegistryDispatch::RecurringNotifyingShort(ready) =
        dispatch_admitted_scheduler_wsf_operation(admitted)
    else {
        panic!("full composition fixture must reach recurring short custody");
    };
    let WsfAdmittedScheduledAsyncShortStart::Started { controller, permit } =
        WsfScheduledForecasts::start_admitted_scheduler_short_async(ready, ownership)
    else {
        panic!("full composition fixture must retain admitted controller custody");
    };
    let completion =
        block_on(forecasts.run_admitted_scheduler_short_async_body(permit, ownership, effects));
    let WsfAdmittedScheduledAsyncShortSettlement::Settled(body) = controller.settle(completion)
    else {
        panic!("full composition result must settle its original controller");
    };
    let WsfAdmittedShortBodyOutcome::Completed(report) = body.outcome() else {
        panic!("full composition short body must complete");
    };
    let report = *report;
    let (run, _, outcome) = body.into_parts();
    finish_run(run, outcome.lease_outcome(), inputs, database);
    report
}

/// Bind one concrete provider, notification source, launch, and short effect invocation.
#[expect(
    clippy::too_many_arguments,
    reason = "the fixture keeps each accepted authority real"
)]
fn run_scheduled_once(
    ownership: &crate::ownership::SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
    forecasts: &mut WsfScheduledForecasts,
    provider: &mut WsfJobJsonProvider,
    transport: &mut FullTransport,
    parser: &mut Parser,
    vessel_status: &mut WsfVesselStatusAsync,
    vessel_cache: &mut VesselCache,
    vessel_persistence: &mut SnapshotPersistence,
    schedule_cache: &WsfPublicScheduleCache,
    capacity_cache: &mut CapacityPort,
    capacity_persistence: &mut CapacityPersistence,
    delegate: &mut Launch,
    notifications: &mut WsfNotificationActorComposition<RecipientPort>,
    directory: &Directory,
    notification_clock: &mut NotificationClock,
) -> crate::wsf_short_refresh::WsfShortRefreshReport {
    let mut source = WsfNotificationCacheSource::new(
        schedule_cache,
        directory,
        notification_clock,
        WsfSailingLifecycleBaseUrl::new("https://ferry.test").expect("fixture origin"),
    );
    let mut launch = WsfNotificationShortRefreshLaunch::new(delegate, &mut source, notifications);
    let client = WsfJobJsonAsyncClient::new(provider, transport, parser);
    let mut effects = WsfShortRefreshAsyncComposition::new(
        &client,
        "fixture key",
        WsfJsonTimeout::from_number(2_500.0),
        vessel_status,
        vessel_cache,
        vessel_persistence,
        schedule_cache,
        capacity_cache,
        capacity_persistence,
        &mut launch,
    );
    run_admitted(ownership, inputs, database, forecasts, &mut effects)
}

/// Prove admitted providers precede fresh cache scans and manual work stays non-notifying.
#[test]
fn admitted_full_composition_preserves_transition_state_and_manual_policy() {
    let trace = Trace::default();
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = FullTransport {
        trace: trace.clone(),
    };
    let mut parser = Parser::default();
    let mut vessel_status = WsfVesselStatusAsync::new();
    let mut vessel_cache = VesselCache { events: Vec::new() };
    let mut vessel_persistence = SnapshotPersistence { events: Vec::new() };
    let schedule_cache = WsfPublicScheduleCache::default();
    schedule_cache.publish(cancellation_schedule(false, 1.0));
    let mut capacity_cache = CapacityPort;
    let mut capacity_persistence = CapacityPersistence;
    let mut delegate = Launch { events: Vec::new() };
    let mut notifications = WsfNotificationActorComposition::new(recipient(trace.clone()));
    let directory = Directory {
        trace: trace.clone(),
    };
    let mut notification_clock = NotificationClock;
    let ownership = super::active_scheduler(991);
    let mut database = LeaseDatabase::default();
    let mut forecasts = WsfScheduledForecasts::new();

    let first_start = trace.borrow().len();
    let mut first_inputs = lifecycle_inputs(991_000, 0x91);
    let first = run_scheduled_once(
        &ownership,
        &mut first_inputs,
        &mut database,
        &mut forecasts,
        &mut provider,
        &mut transport,
        &mut parser,
        &mut vessel_status,
        &mut vessel_cache,
        &mut vessel_persistence,
        &schedule_cache,
        &mut capacity_cache,
        &mut capacity_persistence,
        &mut delegate,
        &mut notifications,
        &directory,
        &mut notification_clock,
    );
    assert_eq!(first.notifications_sent, 3);
    let first_trace = trace.borrow()[first_start..].to_vec();
    assert_eq!(&first_trace[..2], ["vessel-provider", "capacity-provider"]);
    assert!(!first_trace.contains(&"recipient-scan"));
    let first_projected = projected_trace(&first_trace);
    assert_eq!(first_projected, ["vessel-provider", "capacity-provider"]);

    schedule_cache.publish(cancellation_schedule(true, 2.0));
    let second_start = trace.borrow().len();
    let mut second_inputs = lifecycle_inputs(992_000, 0x92);
    let second = run_scheduled_once(
        &ownership,
        &mut second_inputs,
        &mut database,
        &mut forecasts,
        &mut provider,
        &mut transport,
        &mut parser,
        &mut vessel_status,
        &mut vessel_cache,
        &mut vessel_persistence,
        &schedule_cache,
        &mut capacity_cache,
        &mut capacity_persistence,
        &mut delegate,
        &mut notifications,
        &directory,
        &mut notification_clock,
    );
    assert_eq!(second.notifications_sent, 3);
    let second_trace = trace.borrow()[second_start..].to_vec();
    assert_eq!(&second_trace[..2], ["vessel-provider", "capacity-provider"]);
    let recipient_index = second_trace
        .iter()
        .position(|event| *event == "recipient-scan")
        .expect("cancellation transition recipient scan");
    assert!(recipient_index > 1);
    assert_eq!(
        second_trace
            .iter()
            .filter(|event| **event == "push")
            .count(),
        1
    );
    let second_projected = projected_trace(&second_trace);
    assert_eq!(
        second_projected,
        [
            "vessel-provider",
            "capacity-provider",
            "recipient-scan",
            "push"
        ]
    );

    let manual_start = trace.borrow().len();
    let mut manual_inputs = lifecycle_inputs(993_000, 0x93);
    let run = acquire_exact_manual_short(&ownership, &mut manual_inputs, &mut database);
    let WsfAdmittedManualRegistryDispatch::Short(ready) = dispatch_authorized_manual_wsf_run(run)
    else {
        panic!("manual full composition fixture must retain short custody");
    };
    let WsfAdmittedManualAsyncShortStart::Started { controller, permit } =
        WsfScheduledForecasts::start_admitted_manual_short_async(ready, &ownership)
    else {
        panic!("manual full composition fixture must retain its controller");
    };
    let mut source = WsfNotificationCacheSource::new(
        &schedule_cache,
        &directory,
        &mut notification_clock,
        WsfSailingLifecycleBaseUrl::new("https://ferry.test").expect("fixture origin"),
    );
    let mut launch =
        WsfNotificationShortRefreshLaunch::new(&mut delegate, &mut source, &mut notifications);
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut effects = WsfShortRefreshAsyncComposition::new(
        &client,
        "fixture key",
        WsfJsonTimeout::from_number(2_500.0),
        &mut vessel_status,
        &mut vessel_cache,
        &mut vessel_persistence,
        &schedule_cache,
        &mut capacity_cache,
        &mut capacity_persistence,
        &mut launch,
    );
    let completion =
        block_on(forecasts.run_admitted_manual_short_async_body(permit, &ownership, &mut effects));
    let WsfAdmittedManualAsyncShortSettlement::Settled(mut body) = controller.settle(completion)
    else {
        panic!("manual full composition result must settle its controller");
    };
    assert!(matches!(
        body.outcome(),
        WsfAdmittedShortBodyOutcome::Completed(report) if report.notifications_sent == 0
    ));
    body.finish(&mut manual_inputs, &mut database)
        .expect("manual full composition lease finish");
    let manual_trace = trace.borrow()[manual_start..].to_vec();
    assert_eq!(&manual_trace[..2], ["vessel-provider", "capacity-provider"]);
    assert!(!manual_trace.contains(&"recipient-scan"));
    assert!(!manual_trace.contains(&"directory"));
    let manual_projected = projected_trace(&manual_trace);
    assert_eq!(manual_projected, ["vessel-provider", "capacity-provider"]);
    assert_eq!(parser.calls, 6);
    assert_eq!(provider.pending_requests(), 0);
    println!(
        "TRACE [\"notification-full-short\",[{},{},{}]]",
        encoded_trace_row(&first_projected),
        encoded_trace_row(&second_projected),
        encoded_trace_row(&manual_projected)
    );
}
