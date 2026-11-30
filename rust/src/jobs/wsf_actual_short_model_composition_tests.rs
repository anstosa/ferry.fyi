/// Name the fixed decoded nodes supplied to the actual short provider projection.
#[derive(Clone, Copy)]
enum ActualShortNode {
    Root,
    Vessel,
    Null,
    AtDock,
    DepartingTerminalId,
    EtaBasis,
    Heading,
    InService,
    Latitude,
    Longitude,
    Mmsi,
    Speed,
    TimeStamp,
    VesselId,
}

/// Expose one vessel document or the capacity endpoint's null document.
struct ActualShortJson {
    vessel_document: bool,
}

impl Json for ActualShortJson {
    type Node = ActualShortNode;

    /// Return the exact decoded scalar or container kind for one fixture node.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            ActualShortNode::Root if self.vessel_document => Kind::Array,
            ActualShortNode::Root | ActualShortNode::Null => Kind::Null,
            ActualShortNode::Vessel => Kind::Object,
            ActualShortNode::AtDock | ActualShortNode::InService => {
                Kind::Bool(matches!(node, ActualShortNode::InService))
            }
            ActualShortNode::DepartingTerminalId => Kind::Number(5.0),
            ActualShortNode::EtaBasis => Kind::String("GPS"),
            ActualShortNode::Heading => Kind::Number(90.0),
            ActualShortNode::Latitude => Kind::Number(47.6),
            ActualShortNode::Longitude => Kind::Number(-122.3),
            ActualShortNode::Mmsi => Kind::Number(366_000_001.0),
            ActualShortNode::Speed => Kind::Number(21.5),
            ActualShortNode::TimeStamp => Kind::String("/Date(1800000000000-0800)/"),
            ActualShortNode::VesselId => Kind::Number(74.0),
        }
    }

    /// Return only fields declared by the synthetic provider vessel object.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        // only the vessel node owns provider fields
        if !matches!(node, ActualShortNode::Vessel) {
            return None;
        }
        match name {
            "ArrivingTerminalID" => Some(ActualShortNode::Null),
            "AtDock" => Some(ActualShortNode::AtDock),
            "DepartingTerminalID" => Some(ActualShortNode::DepartingTerminalId),
            "EtaBasis" => Some(ActualShortNode::EtaBasis),
            "Heading" => Some(ActualShortNode::Heading),
            "InService" => Some(ActualShortNode::InService),
            "Latitude" => Some(ActualShortNode::Latitude),
            "Longitude" => Some(ActualShortNode::Longitude),
            "Mmsi" => Some(ActualShortNode::Mmsi),
            "Speed" => Some(ActualShortNode::Speed),
            "TimeStamp" => Some(ActualShortNode::TimeStamp),
            "VesselID" => Some(ActualShortNode::VesselId),
            _ => None,
        }
    }

    /// Return one item only for the vessel endpoint's root array.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match (node, self.vessel_document) {
            (ActualShortNode::Root, true) => Some(1),
            _ => None,
        }
    }

    /// Return the single vessel in the provider response.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match (node, self.vessel_document, index) {
            (ActualShortNode::Root, true, 0) => Some(ActualShortNode::Vessel),
            _ => None,
        }
    }
}

/// Decode endpoint-labelled in-memory bodies without a network or JSON parser dependency.
#[derive(Default)]
struct ActualShortParser {
    calls: usize,
}

impl WsfJobJsonParser for ActualShortParser {
    type Error = &'static str;
    type Node = ActualShortNode;
    type View<'body> = ActualShortJson;

    /// Select the fixed decoded document matching the physical endpoint body label.
    fn decode<'body>(
        &mut self,
        bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        self.calls += 1;
        let vessel_document = match bytes {
            b"vessel" => true,
            b"capacity" => false,
            _ => return Err("unexpected actual short fixture body"),
        };
        Ok(WsfJobJsonDocument::new(
            ActualShortJson { vessel_document },
            ActualShortNode::Root,
        ))
    }
}

/// Settle both physical requests from inert memory while retaining their exact order.
struct ActualShortTransport {
    trace: Trace,
}

impl WsfJobJsonAsyncTransport for ActualShortTransport {
    type Error = ();
    type BodyFuture = Ready<WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture = Ready<WsfJobJsonAsyncHeaderDelivery<Self::Error, Self::BodyFuture>>;

    /// Return one present vessel response and one falsey capacity response.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        let url = request.logged_url();
        // preserve endpoint selection before returning the corresponding in-memory body
        let (event, body) = if url.contains("vessellocations") {
            ("vessel-provider", b"vessel".to_vec())
        } else {
            assert!(url.contains("terminalsailingspace"));
            ("capacity-provider", b"capacity".to_vec())
        };
        self.trace.borrow_mut().push(event);
        Ok(ready(WsfJobJsonAsyncHeaderDelivery::Response {
            status: 200,
            body: ready(WsfJobJsonAsyncBodyDelivery::Bytes(body)),
        }))
    }
}

/// Record lifecycle Vessel lookups while delegating every read to the actual model directory.
struct ActualShortObservedDirectory<'a> {
    delegate: crate::jobs::wsf_notification_model_directory::WsfNotificationModelDirectory<
        'a,
        String,
        String,
        String,
    >,
    observed_dock_states: std::rc::Rc<
        std::cell::RefCell<Vec<crate::jobs::wsf_short_refresh_json::WsfOptionalNullable<bool>>>,
    >,
}

impl WsfNotificationCacheDirectory for ActualShortObservedDirectory<'_> {
    /// Delegate terminal projection without adding a second cache representation.
    fn notification_terminal(&self, terminal_id: &str) -> Option<WsfNotificationCacheTerminal> {
        self.delegate.notification_terminal(terminal_id)
    }

    /// Record the current dock-state publication returned by the actual Vessel directory.
    fn notification_vessel(
        &self,
        vessel_id: &str,
    ) -> Option<crate::jobs::wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation> {
        let observation = self.delegate.notification_vessel(vessel_id);
        // retain only the field proving the lookup happened after the provider mutation
        if let Some(observation) = &observation {
            self.observed_dock_states
                .borrow_mut()
                .push(observation.is_at_dock_state());
        }
        observation
    }
}

/// Accept forecast and environmental custody without starting background processes.
#[derive(Default)]
struct ActualShortLaunch {
    estimate_launches: usize,
}

impl ForecastWorkerPrivateCrossingPort for ActualShortLaunch {
    /// Return one inert private observation for the synthetic public crossing.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(0),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Absent,
            departure_id: ForecastWorkerRawRouteId::Int4(0),
        }
    }
}

impl WsfShortRefreshAsyncLaunchEffects for ActualShortLaunch {
    type Error = ();

    /// Return one stable guard clock for every accepted background category.
    fn now_ms(&mut self, _kind: WsfBackgroundRefresh) -> i64 {
        4_000_000
    }

    /// Reject notification dispatch outside the actual short launch wrapper.
    async fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        panic!("actual notification wrapper must own module linkage")
    }

    /// Reject cancellation dispatch outside the actual short launch wrapper.
    async fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        panic!("actual notification wrapper must own cancellation dispatch")
    }

    /// Reject delay dispatch outside the actual short launch wrapper.
    async fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        panic!("actual notification wrapper must own delay dispatch")
    }

    /// Reject lifecycle dispatch outside the actual short launch wrapper.
    async fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        panic!("actual notification wrapper must own lifecycle dispatch")
    }

    /// Retain detached forecast acceptance without starting a worker.
    fn launch_estimates(&mut self, _start: WsfScheduledForecastStart) {
        self.estimate_launches += 1;
    }

    /// Fail if the synthetic forecast input unexpectedly loses admission.
    fn reject_estimates(&mut self, _fault: &WsfScheduledForecastAdmissionFault) {
        panic!("actual short fixture unexpectedly rejected estimates")
    }

    /// Settle accepted tide initiation without a background process.
    fn start_tide(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        Ok(WsfBackgroundStart::Completed)
    }

    /// Settle accepted weather initiation without a background process.
    fn start_weather(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        Ok(WsfBackgroundStart::Completed)
    }
}

/// Supply no corrected departure because the fixture publishes no schedule rows.
struct ActualShortCorrections;

impl CorrectedDepartureEffects for ActualShortCorrections {
    type Crossing = ();
    type CrossingObjectIdentity = ();
    type Error = ();
    type Schedule = crate::jobs::wsf_vessel_status_cache_effects::WsfVesselStatusCachedSchedule;
    type UpdateTask = Ready<Result<(), ()>>;

    /// Borrow the actual cached schedule terminal if a later fixture adds schedules.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
        schedule.terminal_id()
    }

    /// Keep the empty-schedule fixture outside correction discovery.
    fn corrected_slot(
        &mut self,
        _schedule: &Self::Schedule,
        _departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        None
    }

    /// Preserve the inert crossing identity if an empty correction list is joined.
    fn crossing_object_identity(
        &mut self,
        _crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
    }

    /// Return no prior delta for the inert crossing shape.
    fn crossing_departure_delta(&mut self, _crossing: &Self::Crossing) -> Option<i64> {
        None
    }

    /// Settle any impossible synthetic correction without external side effects.
    fn start_crossing_update(
        &mut self,
        _crossing: Self::Crossing,
        _departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        Ok(ready(Ok(())))
    }

    /// Require every inert correction task to have settled before returning.
    fn await_crossing_updates(&mut self, tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        assert!(tasks.is_empty());
        Ok(())
    }
}

/// Count the actual status actor's receive-time observations.
struct ActualShortStatusClock {
    calls: usize,
}

impl crate::jobs::wsf_vessel_status_cache_effects::WsfVesselStatusClock for ActualShortStatusClock {
    /// Return one stable receive instant without reading the system clock.
    fn now_ms(&mut self) -> i64 {
        self.calls += 1;
        1_800_000_500_000
    }
}

/// Retain aggregate inert persistence calls while accepting valid rows.
#[derive(Default)]
struct ActualShortPersistence {
    deployment_checks: usize,
    prunes: usize,
    upserts: usize,
}

impl LeaderboardVesselSnapshotPersistence for ActualShortPersistence {
    type Error = ();
    type DeploymentFuture<'a> = Ready<Result<bool, Self::Error>>;
    type UpsertFuture<'a> = Ready<Result<LeaderboardVesselSnapshotUpsertOutcome, Self::Error>>;
    type PruneFuture<'a> = Ready<Result<u64, Self::Error>>;
    type CoverageFuture<'a> = Ready<Result<LeaderboardVesselSnapshotCoverage, Self::Error>>;

    /// Report the held migration as deployed without touching a database.
    fn is_deployed(&mut self) -> Self::DeploymentFuture<'_> {
        self.deployment_checks += 1;
        ready(Ok(true))
    }

    /// Accept the newest in-memory row without retaining entity data.
    fn upsert_newest<'a>(
        &'a mut self,
        _row: &'a LeaderboardVesselSnapshotRow,
    ) -> Self::UpsertFuture<'a> {
        self.upserts += 1;
        ready(Ok(LeaderboardVesselSnapshotUpsertOutcome::Stored))
    }

    /// Record best-effort pruning without touching durable storage.
    fn prune(&mut self, _now_ms: i64) -> Self::PruneFuture<'_> {
        self.prunes += 1;
        ready(Ok(0))
    }

    /// Return empty aggregate coverage if a later fixture requests it.
    fn read_coverage(&mut self) -> Self::CoverageFuture<'_> {
        ready(Ok(LeaderboardVesselSnapshotCoverage {
            earliest_source_observed_at_ms: None,
            latest_source_observed_at_ms: None,
            max_gap_ms: None,
            max_source_lag_ms: None,
            sailings: Vec::new(),
            total_rows: 0,
        }))
    }

    /// Classify the inert error type without exposing fixture details.
    fn classify_error(
        &self,
        _error: &Self::Error,
    ) -> LeaderboardVesselSnapshotPersistenceErrorKind {
        LeaderboardVesselSnapshotPersistenceErrorKind::Other
    }
}

/// Build one complete long-cache vessel before the short provider update.
fn actual_short_metadata() -> crate::jobs::wsf_vessel_metadata_refresh::VesselMetadataRecord {
    use crate::jobs::wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber};

    VesselMetadataRecord {
        abbreviation: "CHI".to_owned(),
        beam: "78 feet".to_owned(),
        class_id: "6".to_owned(),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wifi: true,
        horsepower: WsfVesselMetadataNumber::Value(5_000.0),
        id: "74".to_owned(),
        in_maintenance: false,
        in_service: true,
        info_ada: Some("metadata ADA".to_owned()),
        is_ada_accessible: true,
        length: "300 feet".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Value(15.5),
        name: "Chimacum".to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Value(1_200.0),
        speed: WsfVesselMetadataNumber::Value(18.0),
        tall_vehicle_capacity: WsfVesselMetadataNumber::Value(30.0),
        vessel_watch_url: "https://vessel.test/Chimacum".to_owned(),
        vehicle_capacity: 144.0,
        weight: WsfVesselMetadataNumber::Value(2_500.0),
        year_built: WsfVesselMetadataNumber::Value(1998.0),
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// Build one real non-cancelled schedule that forces lifecycle lookup of Vessel 74.
fn actual_short_schedule() -> WsfSchedulePairData<crate::contract::Crossing, crate::contract::Vessel>
{
    let mut schedule = cancellation_schedule(false, 1.0);
    schedule.key = "14-5-2026-07-05-actual-vessel".to_owned();
    schedule.slots[0].vessel = WsfScheduleSlotVessel::Fallback {
        abbreviation: "CHI".to_owned(),
        id: "74".to_owned(),
        name: "Chimacum".to_owned(),
        speed: 18.0,
        tall_vehicle_capacity: 30.0,
        vehicle_capacity: 144.0,
        vessel_watch_url: "https://vessel.test/Chimacum".to_owned(),
    };
    // retain the same provider vessel identity in the physical crossing projection
    if let Some(crossing) = &mut schedule.slots[0].crossing {
        crossing.vessel_id = Some(Some("74".to_owned()));
        crossing.vessel_name = Some(Some("Chimacum".to_owned()));
    }
    schedule
}

/// Prove the actual short writer and notification readers share one current Vessel index.
#[test]
fn actual_short_composition_shares_mutated_vessel_with_notifications() {
    use crate::jobs::{
        wsf_notification_model_directory::WsfNotificationModelDirectory,
        wsf_sailing_lifecycle_notifications::WsfSailingLifecycleCache,
        wsf_terminal_model_cache::WsfTerminalModelCache,
        wsf_vessel_model_cache::WsfVesselModelCache,
        wsf_vessel_status_cache_effects::WsfVesselStatusCacheEffects,
    };

    let trace = Trace::default();
    let mut vessels = WsfVesselModelCache::new();
    let retained = vessels
        .get_or_create_metadata(actual_short_metadata())
        .expect("actual metadata Vessel")
        .vessel;
    let before = retained.publication();
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let schedule_cache = WsfPublicScheduleCache::default();
    schedule_cache.publish(actual_short_schedule());
    let model_directory = WsfNotificationModelDirectory::new(&terminals, vessels.read_view());
    let stale_observation = model_directory
        .notification_vessel("74")
        .expect("metadata-only notification observation");
    assert_eq!(
        stale_observation.is_at_dock_state(),
        crate::jobs::wsf_short_refresh_json::WsfOptionalNullable::Absent
    );
    let observed_dock_states = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let directory = ActualShortObservedDirectory {
        delegate: model_directory,
        observed_dock_states: std::rc::Rc::clone(&observed_dock_states),
    };

    let mut provider = WsfJobJsonProvider::new();
    let mut transport = ActualShortTransport {
        trace: trace.clone(),
    };
    let mut parser = ActualShortParser::default();
    let mut vessel_status = WsfVesselStatusAsync::new();
    let mut persistence = ActualShortPersistence::default();
    let mut capacity_cache = CapacityPort;
    let mut capacity_persistence = CapacityPersistence;
    let mut delegate = ActualShortLaunch::default();
    let mut notifications = WsfNotificationActorComposition::new(recipient(trace.clone()));
    let mut notification_clock = NotificationClock;
    let mut status_clock = ActualShortStatusClock { calls: 0 };
    let mut corrections = ActualShortCorrections;
    let ownership = super::active_scheduler(994);
    let mut database = LeaseDatabase::default();
    let mut forecasts = WsfScheduledForecasts::new();

    let mut scheduled_inputs = lifecycle_inputs(994_000, 0x94);
    let scheduled = {
        let mut status_effects = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedule_cache,
            &terminals,
            &mut corrections,
            &mut status_clock,
        );
        let mut source = WsfNotificationCacheSource::new(
            &schedule_cache,
            &directory,
            &mut notification_clock,
            WsfSailingLifecycleBaseUrl::new("https://ferry.test").expect("fixture origin"),
        );
        let report = {
            let mut launch = WsfNotificationShortRefreshLaunch::new(
                &mut delegate,
                &mut source,
                &mut notifications,
            );
            let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
            let mut effects = WsfShortRefreshAsyncComposition::new(
                &client,
                "fixture key",
                WsfJsonTimeout::from_number(2_500.0),
                &mut vessel_status,
                &mut status_effects,
                &mut persistence,
                &schedule_cache,
                &mut capacity_cache,
                &mut capacity_persistence,
                &mut launch,
            );
            run_admitted(
                &ownership,
                &mut scheduled_inputs,
                &mut database,
                &mut forecasts,
                &mut effects,
            )
        };
        assert_eq!(
            observed_dock_states.borrow().as_slice(),
            [crate::jobs::wsf_short_refresh_json::WsfOptionalNullable::Value(false)]
        );
        let snapshot = crate::jobs::wsf_notification_actor_composition::WsfNotificationCategorySource::lifecycle_snapshot(&mut source)
            .expect("actual lifecycle snapshot");
        let current = snapshot
            .vessel("74")
            .expect("updated current lifecycle Vessel");
        assert_eq!(current.id(), "74");
        assert_eq!(current.is_at_dock(), Some(false));
        assert_eq!(current.departing_terminal_id(), Some(5.0));
        let location = current.location().expect("updated current location");
        assert_eq!(location.latitude, 47.6);
        assert_eq!(location.longitude, -122.3);
        assert_eq!(stale_observation.is_at_dock(), None);
        report
    };
    assert_eq!(scheduled.notifications_sent, 3);
    assert_eq!(delegate.estimate_launches, 0);
    assert_eq!(status_clock.calls, 1);
    let current = vessels
        .get("74")
        .expect("same indexed Vessel after scheduled run");
    assert!(current.same_object(&retained));
    let after_scheduled = current.publication();
    assert!(std::rc::Rc::ptr_eq(
        &before.metadata,
        &after_scheduled.metadata
    ));
    assert!(!std::rc::Rc::ptr_eq(
        &before.status,
        &after_scheduled.status
    ));
    assert_eq!(
        after_scheduled.status.speed,
        crate::jobs::wsf_short_refresh_json::WsfOptionalNullable::Value(21.5)
    );

    let manual_start = trace.borrow().len();
    let mut manual_inputs = lifecycle_inputs(995_000, 0x95);
    let run = acquire_exact_manual_short(&ownership, &mut manual_inputs, &mut database);
    let WsfAdmittedManualRegistryDispatch::Short(ready) = dispatch_authorized_manual_wsf_run(run)
    else {
        panic!("actual manual fixture must retain short custody");
    };
    let WsfAdmittedManualAsyncShortStart::Started { controller, permit } =
        WsfScheduledForecasts::start_admitted_manual_short_async(ready, &ownership)
    else {
        panic!("actual manual fixture must retain its controller");
    };
    let completion = {
        let mut status_effects = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedule_cache,
            &terminals,
            &mut corrections,
            &mut status_clock,
        );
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
            &mut status_effects,
            &mut persistence,
            &schedule_cache,
            &mut capacity_cache,
            &mut capacity_persistence,
            &mut launch,
        );
        block_on(forecasts.run_admitted_manual_short_async_body(permit, &ownership, &mut effects))
    };
    let WsfAdmittedManualAsyncShortSettlement::Settled(mut body) = controller.settle(completion)
    else {
        panic!("actual manual fixture must settle its controller");
    };
    assert!(matches!(
        body.outcome(),
        WsfAdmittedShortBodyOutcome::Completed(report) if report.notifications_sent == 0
    ));
    body.finish(&mut manual_inputs, &mut database)
        .expect("actual manual lease finish");
    let manual_trace = trace.borrow()[manual_start..].to_vec();
    assert_eq!(manual_trace, ["vessel-provider", "capacity-provider"]);
    assert_eq!(observed_dock_states.borrow().len(), 2);
    assert_eq!(status_clock.calls, 2);
    assert_eq!(persistence.deployment_checks, 2);
    assert_eq!(persistence.prunes, 2);
    assert_eq!(parser.calls, 4);
    assert_eq!(provider.pending_requests(), 0);
}

/// The public update flight shares the real status owner but each waiter reads a live fleet.
#[test]
fn actual_public_vessel_refresh_reads_each_waiter_live_snapshot() {
    use crate::api::{
        vessel_refresh::{VesselRefreshAdmission, VesselRefreshGate},
        wsf_vessel_refresh_actual::{WsfVesselRefreshActor, read_wsf_vessel_refresh_wire},
    };
    use crate::jobs::{
        wsf_terminal_model_cache::WsfTerminalModelCache,
        wsf_vessel_metadata_refresh::WsfVesselMetadataNumber,
        wsf_vessel_model_cache::WsfVesselModelCache,
        wsf_vessel_status_cache_effects::WsfVesselStatusCacheEffects,
        wsf_vessel_status_provider::WsfVesselLocationsProvider,
    };

    let trace = Trace::default();
    let mut vessels = WsfVesselModelCache::new();
    let retained = vessels
        .get_or_create_metadata(actual_short_metadata())
        .unwrap()
        .vessel;
    let view = vessels.read_view();
    let terminals = WsfTerminalModelCache::<String, String, String>::new();
    let schedule_cache = WsfPublicScheduleCache::default();
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = ActualShortTransport {
        trace: trace.clone(),
    };
    let mut parser = ActualShortParser::default();
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut endpoint = WsfVesselLocationsProvider::new(
        &client,
        "fixture key",
        WsfJsonTimeout::from_number(2_500.0),
    );
    let mut state = WsfVesselStatusAsync::new();
    let mut persistence = ActualShortPersistence::default();
    let mut corrections = ActualShortCorrections;
    let mut clock = ActualShortStatusClock { calls: 0 };
    let gate = VesselRefreshGate::default();
    let VesselRefreshAdmission::Start { task, wait } = gate.admit() else {
        panic!("first request starts the actual update");
    };
    let VesselRefreshAdmission::Join(first) = gate.admit() else {
        panic!("first live waiter joins");
    };
    let VesselRefreshAdmission::Join(second) = gate.admit() else {
        panic!("second live waiter joins");
    };
    // the disconnected requester cannot cancel the shared provider work
    drop(wait);
    let first_json = {
        let mut cache = WsfVesselStatusCacheEffects::new(
            &mut vessels,
            &schedule_cache,
            &terminals,
            &mut corrections,
            &mut clock,
        );
        let mut actor =
            WsfVesselRefreshActor::new(&mut state, &mut endpoint, &mut cache, &mut persistence);
        block_on(task.run_local(&mut actor));
        // read through the actual view while the writer still owns the cache
        String::from_utf8(block_on(read_wsf_vessel_refresh_wire(first, &view)).unwrap()).unwrap()
    };
    let first_observation = retained.publication();
    assert!(first_json.contains("\"sourceUpdatedAt\":1800000500"));
    assert!(first_json.contains("\"name\":\"Chimacum\""));
    assert!(first_json.contains("\"speed\":21.5"));

    // the next waiter must not reuse the response bytes from the first waiter
    let mut updated = actual_short_metadata();
    updated.name = "Chimacum updated".to_owned();
    updated.speed = WsfVesselMetadataNumber::Value(19.0);
    vessels.update_metadata(&retained, updated).unwrap();
    vessels.save(&retained).unwrap();
    let second_json =
        String::from_utf8(block_on(read_wsf_vessel_refresh_wire(second, &view)).unwrap()).unwrap();
    let second_observation = view.get("74").unwrap().publication();
    assert!(second_json.contains("\"sourceUpdatedAt\":1800000500"));
    assert!(second_json.contains("\"name\":\"Chimacum updated\""));
    assert!(second_json.contains("\"speed\":19"));
    assert_ne!(first_json, second_json);
    assert_eq!(&*trace.borrow(), &["vessel-provider"]);
    assert_eq!(clock.calls, 1);
    assert_eq!(parser.calls, 1);
    let marker = first_observation
        .status
        .status_updated_at
        .as_option()
        .unwrap();
    let first_speed = first_observation.status.speed.as_option().unwrap();
    let second_speed = second_observation.status.speed.as_option().unwrap();
    println!(
        "TRACE [\"vessel-actual-bridge\",{{\"updates\":{},\"first\":[{:?},{},{}],\"second\":[{:?},{},{}]}}]",
        trace.borrow().len(),
        first_observation.metadata.name,
        first_speed,
        *marker as f64 / 1000.0,
        second_observation.metadata.name,
        second_speed,
        *second_observation
            .status
            .status_updated_at
            .as_option()
            .unwrap() as f64
            / 1000.0
    );
}
