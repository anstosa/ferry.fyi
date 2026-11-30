//! Compose the held sports bridge with the serial writer and typed PostgreSQL plans.

use super::*;

use crate::{
    admitted_demand_event_refresh::CompletedAdmittedDemandEventRefresh,
    demand_event_serial_writer::{
        DemandEventSerialSqlPort, DemandEventSerialWriter, DemandEventSerialWriterError,
        DemandEventSerialWriterStep, DemandEventSqlReceipt, DemandEventSqlReply,
    },
    major_sports_refresh::{MajorSportsDeliveryError, MajorSportsError, MajorSportsStep},
    persistence::demand_event_write_sql::{
        DemandEventInputIntegerField, DemandEventTextField, DemandEventWriteBind,
        DemandEventWritePostgresType, DemandEventWriteRows, DemandEventWriteScope,
        DemandEventWriteSql, INSERT_DEMAND_EVENT_SQL, SELECT_DEMAND_EVENT_SQL,
    },
};
use demand_event_persist::{Event, EventType, Fields, Phase, Stored, Title};

/// Own one projected event after the sports port's synchronous row handoff returns.
struct OwnedDemandEvent {
    ends_at: f64,
    source: String,
    source_id: String,
    starts_at: f64,
    title: String,
}

impl OwnedDemandEvent {
    /// Lend the exact model values to the accepted serial writer.
    fn event(&self) -> Event<'_> {
        Event {
            ends_at: self.ends_at,
            event_type: EventType::Sports,
            location: "seattle-stadium",
            pressure: 0.1,
            source: &self.source,
            source_id: &self.source_id,
            starts_at: self.starts_at,
            title: Title::Text(&self.title),
        }
    }

    /// Represent the complete row returned by the identity lookup.
    fn stored<'a>(&'a self, id: i32, pressure: f64, title: &'a str) -> Stored<'a> {
        Stored {
            id,
            fields: Fields {
                ends_at: self.ends_at as i32,
                event_type: EventType::Sports.as_str(),
                location: "seattle-stadium",
                pressure,
                source: &self.source,
                source_id: &self.source_id,
                starts_at: self.starts_at as i32,
                title,
            },
        }
    }
}

/// Retain typed binds without extending a statement's borrowed input lifetime.
#[derive(Debug, PartialEq)]
enum CapturedBind {
    InputInteger {
        field: DemandEventInputIntegerField,
        value: f64,
    },
    Text {
        field: DemandEventTextField,
        value: String,
    },
    Pressure(f64),
    ModelCreatedAtMilliseconds(i64),
    ModelUpdatedAtMilliseconds(i64),
    RowId(i32),
}

impl CapturedBind {
    /// Copy one semantic bind before its borrowed event leaves the port call.
    fn from_bind(bind: DemandEventWriteBind<'_>) -> Self {
        match bind {
            DemandEventWriteBind::InputInteger { field, value } => {
                Self::InputInteger { field, value }
            }
            DemandEventWriteBind::Text { field, value } => Self::Text {
                field,
                value: value.to_owned(),
            },
            DemandEventWriteBind::Pressure(value) => Self::Pressure(value),
            DemandEventWriteBind::ModelCreatedAtMilliseconds(value) => {
                Self::ModelCreatedAtMilliseconds(value)
            }
            DemandEventWriteBind::ModelUpdatedAtMilliseconds(value) => {
                Self::ModelUpdatedAtMilliseconds(value)
            }
            DemandEventWriteBind::RowId(value) => Self::RowId(value),
        }
    }
}

/// Preserve the complete typed SQL contract observed at one physical dispatch.
#[derive(Debug)]
struct CapturedPlan {
    statement: String,
    binds: Vec<CapturedBind>,
    postgres_types: Vec<DemandEventWritePostgresType>,
    phase: Phase,
    rows: DemandEventWriteRows,
    scope: DemandEventWriteScope,
}

impl CapturedPlan {
    /// Copy one plan while keeping its bind order and physical type evidence adjacent.
    fn from_plan(plan: DemandEventWriteSql<'_>) -> Self {
        let postgres_types = plan.binds.iter().map(|bind| bind.postgres_type()).collect();
        let binds = plan
            .binds
            .into_iter()
            .map(CapturedBind::from_bind)
            .collect();
        Self {
            statement: plan.statement.into_owned(),
            binds,
            postgres_types,
            phase: plan.phase,
            rows: plan.rows,
            scope: plan.scope,
        }
    }
}

/// Capture physical submissions while keeping every SQL reply explicitly scripted.
struct SerialSqlPort {
    clock_millis: i64,
    clock_reads: usize,
    plans: Vec<CapturedPlan>,
    receipts: Vec<DemandEventSqlReceipt>,
    reject_next: Option<&'static str>,
}

impl SerialSqlPort {
    /// Start one deterministic inert PostgreSQL boundary.
    fn new(clock_millis: i64) -> Self {
        Self {
            clock_millis,
            clock_reads: 0,
            plans: Vec::new(),
            receipts: Vec::new(),
            reject_next: None,
        }
    }

    /// Remove the oldest handed receipt in physical submission order.
    fn take_receipt(&mut self) -> DemandEventSqlReceipt {
        self.receipts.remove(0)
    }
}

impl DemandEventSerialSqlPort for SerialSqlPort {
    type Error = &'static str;

    /// Count every application-clock sample exposed to a write statement.
    fn now_millis(&mut self) -> i64 {
        self.clock_reads += 1;
        self.clock_millis
    }

    /// Copy the typed plan and retain only receipts for accepted handoffs.
    fn start_demand_event_sql(
        &mut self,
        plan: DemandEventWriteSql<'_>,
        receipt: DemandEventSqlReceipt,
    ) -> Result<(), Self::Error> {
        self.plans.push(CapturedPlan::from_plan(plan));
        // a synchronous rejection cannot leave a deliverable database receipt
        if let Some(source) = self.reject_next.take() {
            return Err(source);
        }
        self.receipts.push(receipt);
        Ok(())
    }
}

/// Construct the same provider fixture with only the serial persistence seam enabled.
fn serial_sports_bridge(trace: Rc<RefCell<SportsTrace>>) -> SportsBridge {
    let window = sports_schedule::Window {
        from_date: "2026-05-30",
        to_date: "2027-06-30",
        from_year: 2026,
        to_year: 2026,
        from_ms: 1_780_099_200_000,
        to_ms: 1_814_313_600_000,
    };
    MajorSportsRefresh::new_serial_persistence(
        window,
        SportsPort { trace },
        SportsDocuments,
        SportsPacific,
        sports_provider_wire::Limits {
            text: sports_provider_wire::DecodeLimits {
                received_bytes: 64,
                text_bytes: 64,
            },
            shape: sports_provider_shape::Limits {
                records: 16,
                coercion: js_json_text::Limits {
                    bytes: 512,
                    depth: 16,
                    visits: 256,
                },
            },
        },
        16,
    )
}

/// Build real provider rows through the bridge before replacing only its inert writer seam.
fn staged_sports(
    epoch: u64,
) -> (
    SchedulerOwnership,
    AdmittedDemandEventRefresh,
    SportsBridge,
    Rc<RefCell<SportsTrace>>,
    Vec<OwnedDemandEvent>,
) {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs(epoch as i64 * 1_000, epoch as u8);
    let mut lease_database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut lease_database);
    let trace = Rc::new(RefCell::new(SportsTrace::default()));
    let mut bridge = serial_sports_bridge(Rc::clone(&trace));
    start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    sports_drive_to_persist(&mut bridge, &mut actor, &ownership, &trace);
    let times = [
        (1_780_344_000.0, 1_780_358_400.0),
        (1_780_365_600.0, 1_780_380_000.0),
    ];
    let trace_ref = trace.borrow();
    assert_eq!(trace_ref.events.len(), times.len());
    let mut events = Vec::with_capacity(times.len());
    // preserve the coordinator's row order while attaching known fixture timestamps
    for (captured, (starts_at, ends_at)) in trace_ref.events.iter().zip(times) {
        events.push(OwnedDemandEvent {
            ends_at,
            source: captured.source.clone(),
            source_id: captured.source_id.clone(),
            starts_at,
            title: captured.title.clone(),
        });
    }
    drop(trace_ref);
    (ownership, actor, bridge, trace, events)
}

/// Return the bridge's exact outer persistence receipt without consuming trace evidence.
fn sports_persist_receipt(trace: &Rc<RefCell<SportsTrace>>) -> MajorSportsPersistReceipt {
    trace
        .borrow()
        .persist
        .as_ref()
        .expect("sports bridge must have handed off its ordered rows")
        .clone()
}

/// Assert the fixed source/sourceId lookup contract for one projected event.
fn assert_select(plan: &CapturedPlan, event: &OwnedDemandEvent) {
    assert_eq!(plan.statement, SELECT_DEMAND_EVENT_SQL);
    assert_eq!(plan.phase, Phase::Select);
    assert_eq!(plan.rows, DemandEventWriteRows::SelectAtMostOne);
    assert_eq!(
        plan.scope,
        DemandEventWriteScope::IndependentSerialStatement
    );
    assert_eq!(
        plan.binds,
        [
            CapturedBind::Text {
                field: DemandEventTextField::Source,
                value: event.source.clone(),
            },
            CapturedBind::Text {
                field: DemandEventTextField::SourceId,
                value: event.source_id.clone(),
            },
        ]
    );
    assert_eq!(
        plan.postgres_types,
        [
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::Text,
        ]
    );
}

/// Observe the successful sports callback and finish the unchanged school sibling.
fn finish_successful_outer(
    bridge: &mut SportsBridge,
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    trace: &Rc<RefCell<SportsTrace>>,
) {
    let callback = bridge
        .take_callback()
        .expect("serial writer must expose the sports callback exactly once");
    assert!(matches!(
        &callback,
        AdmittedDemandEventCallback::MajorSports {
            outcome: Ok(MajorSportsRefreshResult { events_written: 2 }),
            ..
        }
    ));
    assert!(matches!(
        actor.observe_callback(ownership, callback),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    let school = trace.borrow().school.expect("school branch token");
    assert!(matches!(
        actor.observe_callback(
            ownership,
            AdmittedDemandEventCallback::SchoolBreaks {
                token: school,
                outcome: Ok::<_, MajorSportsError<&'static str>>(SchoolBreakRefreshResult {
                    events_written: 0,
                    official_events: 0,
                }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
}

/// Reject the school sibling and transfer exact detached sports custody.
fn completed_after_school_rejection(
    mut actor: AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    trace: &Rc<RefCell<SportsTrace>>,
) -> CompletedAdmittedDemandEventRefresh {
    let school = trace.borrow().school.expect("school branch token");
    assert!(matches!(
        actor.observe_callback(
            ownership,
            AdmittedDemandEventCallback::SchoolBreaks {
                token: school,
                outcome: Err::<SchoolBreakRefreshResult, _>(
                    MajorSportsError::<&'static str>::Limit
                ),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(_))
    ));
    let AdmittedDemandEventTerminalTransition::Ready(completed) = actor.into_terminal() else {
        panic!("school rejection must transfer detached sports custody")
    };
    completed
}

/// Prove a lookup miss emits exact insert binds and settles through the sports callback.
#[test]
fn demand_event_serial_writer_select_miss_inserts_with_exact_clock_and_finishes_sports() {
    let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(161);
    let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
    let outer_receipt = sports_persist_receipt(&trace);
    let raw_before_begin = outer_receipt.clone();
    let raw_after_bind = outer_receipt.clone();
    let duplicate_receipt = outer_receipt.clone();
    let mut writer = DemandEventSerialWriter::new(&events, outer_receipt);
    let mut duplicate = DemandEventSerialWriter::new(&events, duplicate_receipt);
    let mut sql = SerialSqlPort::new(1_800_000_000_123);

    assert_eq!(
        bridge.deliver_persist(&mut actor, &ownership, raw_before_begin, Ok(())),
        Err(MajorSportsDeliveryError::WrongActor)
    );
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let mut duplicate_sql = SerialSqlPort::new(1_800_000_000_124);
    assert_eq!(
        duplicate.begin(&mut bridge, &mut actor, &ownership, &mut duplicate_sql,),
        Err(DemandEventSerialWriterError::ForeignReceipt)
    );
    assert!(duplicate_sql.plans.is_empty());
    assert_eq!(
        bridge.deliver_persist(&mut actor, &ownership, raw_after_bind, Ok(())),
        Err(MajorSportsDeliveryError::WrongActor)
    );
    assert_select(&sql.plans[0], &owned[0]);
    assert_eq!(sql.clock_reads, 0);

    let first_select = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &first_select,
            || DemandEventSqlReply::Selected { row: None, rows: 0 },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let first_insert = &sql.plans[1];
    assert_eq!(first_insert.statement, INSERT_DEMAND_EVENT_SQL);
    assert_eq!(first_insert.phase, Phase::Insert);
    assert_eq!(first_insert.rows, DemandEventWriteRows::InsertExactlyOne);
    assert_eq!(
        first_insert.binds,
        [
            CapturedBind::InputInteger {
                field: DemandEventInputIntegerField::EndsAt,
                value: owned[0].ends_at,
            },
            CapturedBind::Text {
                field: DemandEventTextField::EventType,
                value: "sports".to_owned(),
            },
            CapturedBind::Text {
                field: DemandEventTextField::Location,
                value: "seattle-stadium".to_owned(),
            },
            CapturedBind::Pressure(0.1),
            CapturedBind::Text {
                field: DemandEventTextField::Source,
                value: owned[0].source.clone(),
            },
            CapturedBind::Text {
                field: DemandEventTextField::SourceId,
                value: owned[0].source_id.clone(),
            },
            CapturedBind::InputInteger {
                field: DemandEventInputIntegerField::StartsAt,
                value: owned[0].starts_at,
            },
            CapturedBind::Text {
                field: DemandEventTextField::Title,
                value: owned[0].title.clone(),
            },
            CapturedBind::ModelCreatedAtMilliseconds(1_800_000_000_123),
            CapturedBind::ModelUpdatedAtMilliseconds(1_800_000_000_123),
        ]
    );
    assert_eq!(
        first_insert.postgres_types,
        [
            DemandEventWritePostgresType::Integer,
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::DoublePrecision,
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::Integer,
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::TimestampWithTimeZone,
            DemandEventWritePostgresType::TimestampWithTimeZone,
        ]
    );

    let first_write = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &first_write,
            || DemandEventSqlReply::Written { rows: 1 },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    assert_select(&sql.plans[2], &owned[1]);
    let second_select = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &second_select,
            || DemandEventSqlReply::Selected { row: None, rows: 0 },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let second_write = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &second_write,
            || DemandEventSqlReply::Written { rows: 1 },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            MajorSportsStep::CallbackReady
        ))
    );
    assert_eq!(sql.plans.len(), 4);
    assert_eq!(sql.clock_reads, 2);
    finish_successful_outer(&mut bridge, &mut actor, &ownership, &trace);
}

/// Prove unchanged rows skip writes while a changed row uses an ordered mask and primary key.
#[test]
fn demand_event_serial_writer_hit_skips_write_and_changed_row_updates_exact_mask() {
    let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(162);
    let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
    let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
    let mut sql = SerialSqlPort::new(1_800_000_000_456);
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
        Ok(DemandEventSerialWriterStep::Pending)
    );

    let first_select = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &first_select,
            || DemandEventSqlReply::Selected {
                row: Some(owned[0].stored(41, 0.1, &owned[0].title)),
                rows: 1,
            },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    assert_eq!(sql.plans.len(), 2);
    assert_select(&sql.plans[1], &owned[1]);
    assert_eq!(sql.clock_reads, 0);

    let second_select = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &second_select,
            || DemandEventSqlReply::Selected {
                row: Some(Stored {
                    id: 77,
                    fields: Fields {
                        ends_at: 0,
                        event_type: "school-break",
                        location: "different-stadium",
                        pressure: 0.9,
                        source: "different-source",
                        source_id: "different-id",
                        starts_at: 0,
                        title: "stale title",
                    },
                }),
                rows: 1,
            },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let update = &sql.plans[2];
    assert_eq!(
        update.statement,
        "UPDATE \"DemandEvents\" SET \"endsAt\" = $1, \"eventType\" = $2, \"location\" = $3, \"pressure\" = $4, \"source\" = $5, \"sourceId\" = $6, \"startsAt\" = $7, \"title\" = $8, \"updatedAt\" = $9 WHERE \"id\" = $10"
    );
    assert_eq!(update.phase, Phase::Update);
    assert_eq!(update.rows, DemandEventWriteRows::UpdateAtMostOne);
    assert_eq!(
        update.binds,
        [
            CapturedBind::InputInteger {
                field: DemandEventInputIntegerField::EndsAt,
                value: owned[1].ends_at,
            },
            CapturedBind::Text {
                field: DemandEventTextField::EventType,
                value: "sports".to_owned(),
            },
            CapturedBind::Text {
                field: DemandEventTextField::Location,
                value: "seattle-stadium".to_owned(),
            },
            CapturedBind::Pressure(0.1),
            CapturedBind::Text {
                field: DemandEventTextField::Source,
                value: owned[1].source.clone(),
            },
            CapturedBind::Text {
                field: DemandEventTextField::SourceId,
                value: owned[1].source_id.clone(),
            },
            CapturedBind::InputInteger {
                field: DemandEventInputIntegerField::StartsAt,
                value: owned[1].starts_at,
            },
            CapturedBind::Text {
                field: DemandEventTextField::Title,
                value: owned[1].title.clone(),
            },
            CapturedBind::ModelUpdatedAtMilliseconds(1_800_000_000_456),
            CapturedBind::RowId(77),
        ]
    );
    let update_receipt = sql.take_receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &update_receipt,
            || DemandEventSqlReply::Written { rows: 0 },
            &mut sql,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            MajorSportsStep::CallbackReady
        ))
    );
    assert_eq!(sql.plans.len(), 3);
    assert_eq!(sql.clock_reads, 1);
    finish_successful_outer(&mut bridge, &mut actor, &ownership, &trace);

    // an update count above the typed at-most-one contract fails without a follow-up
    {
        let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(167);
        let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
        let mut sql = SerialSqlPort::new(1_800_000_000_567);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.take_receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected {
                    row: Some(owned[0].stored(88, 0.9, &owned[0].title)),
                    rows: 1,
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        assert_eq!(sql.plans[1].rows, DemandEventWriteRows::UpdateAtMostOne);
        let update = sql.take_receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &update,
                || DemandEventSqlReply::Written { rows: 2 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                MajorSportsStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 2);
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::PersistProtocol),
                ..
            })
        ));
    }
}

/// Prove a synchronous driver rejection becomes one typed sports failure with no retry.
#[test]
fn demand_event_serial_writer_first_driver_failure_starts_no_extra_statement() {
    let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(163);
    let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
    let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
    let mut sql = SerialSqlPort::new(1_800_000_000_789);
    sql.reject_next = Some("fixture SQL start rejected");
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
        Ok(DemandEventSerialWriterStep::Branch(
            MajorSportsStep::CallbackReady
        ))
    );
    assert_eq!(sql.plans.len(), 1);
    assert!(sql.receipts.is_empty());
    assert_eq!(sql.clock_reads, 0);
    let callback = bridge
        .take_callback()
        .expect("driver rejection must resolve the sports branch");
    assert!(matches!(
        callback,
        AdmittedDemandEventCallback::MajorSports {
            outcome: Err(MajorSportsError::PersistResult(
                "fixture SQL start rejected"
            )),
            ..
        }
    ));

    // a failure delivered for an accepted SELECT preserves its typed source and stops
    {
        let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(168);
        let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
        let mut sql = SerialSqlPort::new(1_800_000_000_890);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.take_receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Failed("fixture SQL read failed"),
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                MajorSportsStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        assert_eq!(sql.clock_reads, 0);
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::PersistResult("fixture SQL read failed")),
                ..
            })
        ));
    }

    // a terminal empty batch preserves its outer receipt after a wrong active actor
    {
        let (ownership, mut actor, mut bridge, trace, _owned) = staged_sports(172);
        let events: [Event<'static>; 0] = [];
        let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
        let mut sql = SerialSqlPort::new(1_800_000_000_910);
        let mut wrong_inputs = lifecycle_inputs(172_500, 0xac);
        let mut wrong_lease_database = LeaseDatabase::default();
        let mut wrong_actor =
            sports_actor(&ownership, &mut wrong_inputs, &mut wrong_lease_database);
        assert_eq!(
            writer.begin(&mut bridge, &mut wrong_actor, &ownership, &mut sql),
            Err(DemandEventSerialWriterError::WrongActor)
        );
        assert!(sql.plans.is_empty());
        assert!(bridge.take_callback().is_none());
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Branch(
                MajorSportsStep::CallbackReady
            ))
        );
        assert!(sql.plans.is_empty());
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::MajorSports { outcome: Ok(_), .. })
        ));
    }
}

/// Prove foreign, wrong-phase, replayed and owner-lost replies cannot steal SQL custody.
#[test]
fn demand_event_serial_writer_receipt_fences_and_owner_loss_stop_follow_up() {
    // foreign and wrong-phase replies leave the rightful first lookup deliverable
    {
        let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(164);
        let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
        let mut sql = SerialSqlPort::new(1_800_000_001_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let rightful = sql.take_receipt();

        let mut wrong_inputs = lifecycle_inputs(164_500, 0xa4);
        let mut wrong_lease_database = LeaseDatabase::default();
        let mut wrong_actor =
            sports_actor(&ownership, &mut wrong_inputs, &mut wrong_lease_database);
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut wrong_actor,
                &ownership,
                &rightful,
                || -> DemandEventSqlReply<'static, &'static str> {
                    panic!("wrong actor must not read the SQL reply")
                },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::WrongActor)
        );

        let (
            foreign_ownership,
            mut foreign_actor,
            mut foreign_bridge,
            foreign_trace,
            foreign_owned,
        ) = staged_sports(165);
        let foreign_events: Vec<_> = foreign_owned.iter().map(OwnedDemandEvent::event).collect();
        let mut foreign_writer =
            DemandEventSerialWriter::new(&foreign_events, sports_persist_receipt(&foreign_trace));
        let mut foreign_sql = SerialSqlPort::new(1_800_000_002_000);
        let mut wrong_bridge_sql = SerialSqlPort::new(1_800_000_001_500);
        assert_eq!(
            foreign_writer.begin(&mut bridge, &mut actor, &ownership, &mut wrong_bridge_sql,),
            Err(DemandEventSerialWriterError::ForeignReceipt)
        );
        assert!(wrong_bridge_sql.plans.is_empty());
        assert_eq!(
            foreign_writer.begin(
                &mut foreign_bridge,
                &mut foreign_actor,
                &foreign_ownership,
                &mut foreign_sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let foreign = foreign_sql.take_receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &foreign,
                || DemandEventSqlReply::Selected { row: None, rows: 0 },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::ForeignReceipt)
        );
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &rightful,
                || DemandEventSqlReply::Written { rows: 1 },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::WrongReply)
        );
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &rightful,
                || DemandEventSqlReply::Selected {
                    row: Some(owned[0].stored(91, 0.1, &owned[0].title)),
                    rows: 1,
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &rightful,
                || DemandEventSqlReply::Selected { row: None, rows: 0 },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::MissingReceipt)
        );
        assert_eq!(sql.plans.len(), 2);
        assert_eq!(sql.receipts.len(), 1);
    }

    // owner loss retires the already-handed lookup before inspecting its result
    {
        let (mut ownership, mut actor, mut bridge, trace, owned) = staged_sports(166);
        let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, sports_persist_receipt(&trace));
        let mut sql = SerialSqlPort::new(1_800_000_003_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.take_receipt();
        ownership.lose_owner(OwnerEpoch::new(166)).unwrap();
        assert!(matches!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected { row: None, rows: 0 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::AuthorityClosed {
                branch: MajorSportsStep::CallbackReady,
                ..
            })
        ));
        assert_eq!(sql.plans.len(), 1);
        assert_eq!(sql.clock_reads, 0);
        let callback = bridge
            .take_callback()
            .expect("lost owner must resolve the serial writer as a controlled stop");
        assert!(matches!(
            &callback,
            AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::ControlledStop),
                ..
            }
        ));
        let AdmittedDemandEventTerminalTransition::Ready(mut completed) = actor.into_terminal()
        else {
            panic!("owner loss must transfer detached callback custody")
        };
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(_))
        ));
    }

    let (wrong_ownership, wrong_actor, _wrong_bridge, wrong_trace, _wrong_owned) =
        staged_sports(169);
    let wrong_completed =
        completed_after_school_rejection(wrong_actor, &wrong_ownership, &wrong_trace);

    // a handed SQL receipt retires only through its exact completed outer actor
    {
        let (ownership, mut actor, mut bridge, trace, owned) = staged_sports(170);
        let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
        let outer = sports_persist_receipt(&trace);
        let raw_terminal = outer.clone();
        let mut writer = DemandEventSerialWriter::new(&events, outer);
        let mut sql = SerialSqlPort::new(1_800_000_004_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.take_receipt();
        let mut completed = completed_after_school_rejection(actor, &ownership, &trace);
        assert_eq!(
            bridge.retire_terminal_persist(&completed, raw_terminal),
            Err(MajorSportsDeliveryError::WrongActor)
        );
        let (
            foreign_ownership,
            mut foreign_actor,
            mut foreign_bridge,
            foreign_trace,
            foreign_owned,
        ) = staged_sports(173);
        let foreign_events: Vec<_> = foreign_owned.iter().map(OwnedDemandEvent::event).collect();
        let mut foreign_writer =
            DemandEventSerialWriter::new(&foreign_events, sports_persist_receipt(&foreign_trace));
        let mut foreign_sql = SerialSqlPort::new(1_800_000_005_000);
        assert_eq!(
            foreign_writer.begin(
                &mut foreign_bridge,
                &mut foreign_actor,
                &foreign_ownership,
                &mut foreign_sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let foreign_select = foreign_sql.take_receipt();
        assert_eq!(
            writer.retire_terminal(&mut bridge, &completed, &foreign_select),
            Err(DemandEventSerialWriterError::ForeignReceipt)
        );
        assert_eq!(
            writer.retire_terminal(&mut bridge, &wrong_completed, &select),
            Err(DemandEventSerialWriterError::WrongActor)
        );
        assert_eq!(
            writer.retire_terminal(&mut bridge, &completed, &select),
            Ok(DemandEventSerialWriterStep::Branch(
                MajorSportsStep::CallbackReady
            ))
        );
        assert_eq!(
            writer.retire_terminal(&mut bridge, &completed, &select),
            Err(DemandEventSerialWriterError::Terminal)
        );
        let callback = bridge
            .take_callback()
            .expect("terminal SQL retirement must expose controlled-stop custody");
        assert!(matches!(
            &callback,
            AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::ControlledStop),
                ..
            }
        ));
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    remaining_branches: 0,
                    ..
                }
            )
        ));
        assert!(!completed.has_detached_callbacks());
    }

    // a staged writer can bind and retire after terminal transfer without starting SQL
    {
        let (ownership, actor, mut bridge, trace, owned) = staged_sports(171);
        let events: Vec<_> = owned.iter().map(OwnedDemandEvent::event).collect();
        let outer = sports_persist_receipt(&trace);
        let raw_terminal = outer.clone();
        let mut writer = DemandEventSerialWriter::new(&events, outer);
        let mut completed = completed_after_school_rejection(actor, &ownership, &trace);
        assert_eq!(
            bridge.retire_terminal_persist(&completed, raw_terminal),
            Err(MajorSportsDeliveryError::WrongActor)
        );
        assert_eq!(
            writer.retire_terminal_unstarted(&mut bridge, &wrong_completed),
            Err(DemandEventSerialWriterError::WrongActor)
        );
        assert_eq!(
            writer.retire_terminal_unstarted(&mut bridge, &completed),
            Ok(DemandEventSerialWriterStep::Branch(
                MajorSportsStep::CallbackReady
            ))
        );
        assert_eq!(
            writer.retire_terminal_unstarted(&mut bridge, &completed),
            Err(DemandEventSerialWriterError::Terminal)
        );
        let callback = bridge
            .take_callback()
            .expect("pre-begin terminal retirement must settle sports custody");
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    remaining_branches: 0,
                    ..
                }
            )
        ));
        assert!(!completed.has_detached_callbacks());
    }
}
