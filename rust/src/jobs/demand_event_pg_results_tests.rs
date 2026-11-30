//! Verify raw PostgreSQL text results at the admitted serial writer boundary.

use super::*;

use crate::{
    demand_event_serial_writer::{
        DemandEventSerialWriter, DemandEventSerialWriterError, DemandEventSerialWriterStep,
    },
    persistence::{
        demand_event_pg_results::{
            DemandEventPgResultColumn, DemandEventPgResultCommand, DemandEventPgResultFormat,
            DemandEventPgResultRow, DemandEventPgTextResult, DemandEventPgWriteReply,
            decode_school_cleanup_result, decode_write_result,
        },
        demand_event_write_sql::DemandEventWriteRows,
    },
};

const INT4_OID: u32 = 23;
const VARCHAR_OID: u32 = 1_043;
const FLOAT8_OID: u32 = 701;
const TIMESTAMPTZ_OID: u32 = 1_184;

const SELECT_COLUMNS: [DemandEventPgResultColumn<'static>; 11] = [
    column("id", INT4_OID),
    column("eventType", VARCHAR_OID),
    column("title", VARCHAR_OID),
    column("location", VARCHAR_OID),
    column("startsAt", INT4_OID),
    column("endsAt", INT4_OID),
    column("pressure", FLOAT8_OID),
    column("source", VARCHAR_OID),
    column("sourceId", VARCHAR_OID),
    column("createdAt", TIMESTAMPTZ_OID),
    column("updatedAt", TIMESTAMPTZ_OID),
];

const INSERT_COLUMNS: [DemandEventPgResultColumn<'static>; 11] = [
    column("id", INT4_OID),
    column("endsAt", INT4_OID),
    column("eventType", VARCHAR_OID),
    column("location", VARCHAR_OID),
    column("pressure", FLOAT8_OID),
    column("source", VARCHAR_OID),
    column("sourceId", VARCHAR_OID),
    column("startsAt", INT4_OID),
    column("title", VARCHAR_OID),
    column("createdAt", TIMESTAMPTZ_OID),
    column("updatedAt", TIMESTAMPTZ_OID),
];

const VALID_SELECT_VALUES: [Option<&'static [u8]>; 11] = [
    Some(b"2147483647"),
    Some(b"school-break"),
    Some("Puget “Ferry” ⛴️".as_bytes()),
    Some(b"washington-state"),
    Some(b"-2147483648"),
    Some(b"2147483647"),
    Some(b"8e-2"),
    Some("航路".as_bytes()),
    Some("航路-一".as_bytes()),
    Some(b"2027-01-15 08:00:00.123 +00:00"),
    Some(b"2027-01-15 08:00:00.123 +00:00"),
];

const VALID_INSERT_VALUES: [Option<&'static [u8]>; 11] = [
    Some(b"81"),
    Some(b"1775797199"),
    Some(b"school-break"),
    Some(b"washington-state"),
    Some(b"0.08"),
    Some(b"ospi-school-breaks"),
    Some(b"2025:4/6/26-4/10/26"),
    Some(b"1775433600"),
    Some("Washington 春 school break".as_bytes()),
    Some(b"2027-01-15 08:00:00.123 +00:00"),
    Some(b"2027-01-15 08:00:00.123 +00:00"),
];

/// Construct one fixed text-format result column.
const fn column(name: &'static str, oid: u32) -> DemandEventPgResultColumn<'static> {
    DemandEventPgResultColumn {
        name,
        oid,
        format: DemandEventPgResultFormat::Text,
    }
}

/// Borrow one complete raw driver result without copying its cells.
fn raw_result<'a>(
    command: DemandEventPgResultCommand,
    affected: u64,
    columns: &'a [DemandEventPgResultColumn<'a>],
    rows: &'a [DemandEventPgResultRow<'a>],
) -> DemandEventPgTextResult<'a> {
    DemandEventPgTextResult {
        command,
        affected,
        columns,
        rows,
    }
}

/// Borrow an exact SELECT row for one staged school event.
fn staged_select_values<'a>(
    event: &'a OwnedEvent,
    starts_at: &'a str,
    ends_at: &'a str,
    pressure: &'a str,
) -> [Option<&'a [u8]>; 11] {
    [
        Some(b"71"),
        Some(b"school-break"),
        Some(event.title.as_bytes()),
        Some(b"washington-state"),
        Some(starts_at.as_bytes()),
        Some(ends_at.as_bytes()),
        Some(pressure.as_bytes()),
        Some(event.source.as_bytes()),
        Some(event.source_id.as_bytes()),
        Some(b"2027-01-15 08:00:00.123 +00:00"),
        Some(b"2027-01-15 08:00:00.123 +00:00"),
    ]
}

/// Drive official HTML to one pending cleanup receipt.
fn cleanup_pending(
    epoch: u64,
) -> (
    SchedulerOwnership,
    AdmittedDemandEventRefresh,
    Bridge,
    Rc<RefCell<Trace>>,
    SchoolBreakReceipt,
) {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs(epoch as i64 * 1_000, epoch as u8);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(Trace::default()));
    let mut bridge = bridge(&YEARS, Rc::clone(&trace));
    start(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    let request = trace
        .borrow()
        .request
        .as_ref()
        .expect("official GET")
        .clone();
    assert_eq!(
        bridge
            .deliver_http(&mut actor, &ownership, &request, || {
                Ok(SchoolBreakHttpResponse {
                    status: 200,
                    body: |limit| {
                        assert_eq!(limit, 256);
                        Ok::<_, &'static str>(b"<p>4/6/26-4/10/26</p>".as_slice())
                    },
                })
            })
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_cleanup(trace.borrow().cleanup_plan.expect("cleanup plan"));
    let cleanup = trace
        .borrow()
        .cleanup
        .as_ref()
        .expect("cleanup receipt")
        .clone();
    (ownership, actor, bridge, trace, cleanup)
}

/// Drive one raw DELETE acknowledgement into staged persistence.
fn staged_pg(
    epoch: u64,
) -> (
    SchedulerOwnership,
    AdmittedDemandEventRefresh,
    Bridge,
    Rc<RefCell<Trace>>,
) {
    let (ownership, mut actor, mut bridge, trace, cleanup) = cleanup_pending(epoch);
    let no_columns = [];
    let no_rows = [];
    assert_eq!(
        bridge
            .deliver_cleanup_pg(&mut actor, &ownership, &cleanup, || {
                Ok(raw_result(
                    DemandEventPgResultCommand::Delete,
                    47,
                    &no_columns,
                    &no_rows,
                ))
            })
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_eq!(trace.borrow().events.len(), 1);
    assert_eq!(
        trace.borrow().calls,
        [Call::Sports, Call::Html, Call::Cleanup, Call::Persist]
    );
    (ownership, actor, bridge, trace)
}

/// Prove the staged Writer accepts exact raw SELECT, INSERT, UPDATE, and noop replies.
#[test]
fn demand_event_pg_results_actual_school_writer_accepts_insert_update_and_noop() {
    // a raw lookup miss advances the actual staged writer to one validated insert
    {
        let (ownership, mut actor, mut bridge, trace) = staged_pg(201);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new_school_break(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_021_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        let no_rows = [];
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Select,
                        0,
                        &SELECT_COLUMNS,
                        &no_rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        assert_eq!(sql.plans.len(), 2);
        let insert = sql.receipt();
        let insert_rows = [DemandEventPgResultRow {
            values: &VALID_INSERT_VALUES,
        }];
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &insert,
                || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Insert,
                        1,
                        &INSERT_COLUMNS,
                        &insert_rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        drop(borrowed);
        finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
    }

    // a changed raw row admits an empty-field UPDATE result and its allowed zero count
    {
        let (ownership, mut actor, mut bridge, trace) = staged(202);
        let borrowed = trace.borrow();
        let event = &borrowed.events[0];
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let starts_at = event.starts_at.to_string();
        let ends_at = event.ends_at.to_string();
        let values = staged_select_values(event, &starts_at, &ends_at, "0.9");
        let rows = [DemandEventPgResultRow { values: &values }];
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_022_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Select,
                        1,
                        &SELECT_COLUMNS,
                        &rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        assert_eq!(sql.plans.len(), 2);
        let update = sql.receipt();
        let no_columns = [];
        let no_rows = [];
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &update,
                || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Update,
                        0,
                        &no_columns,
                        &no_rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        drop(borrowed);
        finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
    }

    // an equivalent exponent decodes to the existing value and remains a no-op
    {
        let (ownership, mut actor, mut bridge, trace) = staged(203);
        let borrowed = trace.borrow();
        let event = &borrowed.events[0];
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let starts_at = event.starts_at.to_string();
        let ends_at = event.ends_at.to_string();
        let values = staged_select_values(event, &starts_at, &ends_at, "8e-2");
        let rows = [DemandEventPgResultRow { values: &values }];
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_023_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Select,
                        1,
                        &SELECT_COLUMNS,
                        &rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        assert_eq!(sql.reads, 0);
        drop(borrowed);
        finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
    }
}

/// Prove text scalar bounds, special floats, borrowed UTF-8, and cleanup shape.
#[test]
fn demand_event_pg_results_decode_scalar_envelope_without_copying_text() {
    let float_cases = ["NaN", "Infinity", "-Infinity", "-0", "1e+21", "5e-324"];
    // each physical float spelling remains distinguishable after strict text decoding
    for (index, spelling) in float_cases.into_iter().enumerate() {
        let mut values = VALID_SELECT_VALUES;
        values[6] = Some(spelling.as_bytes());
        let rows = [DemandEventPgResultRow { values: &values }];
        let decoded = decode_write_result(
            DemandEventWriteRows::SelectAtMostOne,
            raw_result(
                DemandEventPgResultCommand::Select,
                1,
                &SELECT_COLUMNS,
                &rows,
            ),
        )
        .expect("valid PostgreSQL scalar text");
        let DemandEventPgWriteReply::Selected {
            row: Some(row),
            rows: 1,
        } = decoded
        else {
            panic!("one selected row expected")
        };
        assert_eq!(row.id, i32::MAX);
        assert_eq!(row.fields.starts_at, i32::MIN);
        assert_eq!(row.fields.ends_at, i32::MAX);
        assert!(std::ptr::eq(
            row.fields.title.as_ptr(),
            values[2].expect("title bytes").as_ptr()
        ));
        // compare each special value without normalizing its IEEE representation
        match index {
            0 => assert!(row.fields.pressure.is_nan()),
            1 => assert_eq!(row.fields.pressure, f64::INFINITY),
            2 => assert_eq!(row.fields.pressure, f64::NEG_INFINITY),
            3 => assert_eq!(row.fields.pressure.to_bits(), (-0.0_f64).to_bits()),
            4 => assert_eq!(row.fields.pressure, 1e21),
            5 => assert_eq!(row.fields.pressure.to_bits(), 1),
            _ => unreachable!("fixed float fixture count"),
        }
    }

    let no_columns = [];
    let no_rows = [];
    assert_eq!(
        decode_school_cleanup_result(raw_result(
            DemandEventPgResultCommand::Delete,
            47,
            &no_columns,
            &no_rows,
        )),
        Ok(47)
    );
    assert!(
        decode_write_result(
            DemandEventWriteRows::InsertExactlyOne,
            raw_result(
                DemandEventPgResultCommand::Insert,
                0,
                &INSERT_COLUMNS,
                &no_rows,
            ),
        )
        .is_err()
    );
}

/// Prove malformed SELECT results become one local failure and cannot start SQL.
#[test]
fn demand_event_pg_results_malformed_reply_fails_closed_without_followup_sql() {
    #[derive(Clone, Copy)]
    enum Malformation {
        Command,
        Affected,
        MissingColumn,
        ColumnName,
        Type,
        Format,
        RowWidth,
        Null,
        Utf8,
        TextNul,
        TimestampNul,
        Int4,
        Float8,
        Float8TooLong,
        Float8Underflow,
    }

    let cases = [
        Malformation::Command,
        Malformation::Affected,
        Malformation::MissingColumn,
        Malformation::ColumnName,
        Malformation::Type,
        Malformation::Format,
        Malformation::RowWidth,
        Malformation::Null,
        Malformation::Utf8,
        Malformation::TextNul,
        Malformation::TimestampNul,
        Malformation::Int4,
        Malformation::Float8,
        Malformation::Float8TooLong,
        Malformation::Float8Underflow,
    ];

    // a malformed raw DELETE stops before the staged persistence effect
    {
        let (ownership, mut actor, mut bridge, trace, cleanup) = cleanup_pending(219);
        let no_columns = [];
        let no_rows = [];
        assert_eq!(
            bridge
                .deliver_cleanup_pg(&mut actor, &ownership, &cleanup, || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Update,
                        0,
                        &no_columns,
                        &no_rows,
                    ))
                })
                .unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert_eq!(
            trace.borrow().calls,
            [Call::Sports, Call::Html, Call::Cleanup]
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::CleanupReplyShape(_)),
                ..
            })
        ));
    }

    // every malformed physical result consumes its receipt into the same local boundary
    for (offset, case) in cases.into_iter().enumerate() {
        let epoch = 220 + u64::try_from(offset).expect("bounded case index");
        let (ownership, mut actor, mut bridge, trace) = staged(epoch);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_030_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let receipt = sql.receipt();
        let mut command = DemandEventPgResultCommand::Select;
        let mut affected = 1;
        let mut columns = SELECT_COLUMNS;
        let mut column_count = columns.len();
        let mut values = VALID_SELECT_VALUES;
        let mut value_count = values.len();
        match case {
            Malformation::Command => command = DemandEventPgResultCommand::Update,
            Malformation::Affected => affected = 2,
            Malformation::MissingColumn => column_count -= 1,
            Malformation::ColumnName => columns[2].name = "location",
            Malformation::Type => columns[0].oid = VARCHAR_OID,
            Malformation::Format => columns[0].format = DemandEventPgResultFormat::Binary,
            Malformation::RowWidth => value_count -= 1,
            Malformation::Null => values[0] = None,
            Malformation::Utf8 => values[2] = Some(&[0xff]),
            Malformation::TextNul => values[2] = Some(b"title\0suffix"),
            Malformation::TimestampNul => {
                values[9] = Some(b"2027-01-15 08:00:00.123 +00:00\0suffix")
            }
            Malformation::Int4 => values[0] = Some(b"2147483648"),
            Malformation::Float8 => values[6] = Some(b"1e+"),
            Malformation::Float8TooLong => values[6] = Some(b"0.00000000000000000000000000000001"),
            Malformation::Float8Underflow => values[6] = Some(b"1e-9999"),
        }
        let rows = [DemandEventPgResultRow {
            values: &values[..value_count],
        }];
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &receipt,
                || {
                    Ok(raw_result(
                        command,
                        affected,
                        &columns[..column_count],
                        &rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::PersistProtocol),
                ..
            })
        ));
        drop(borrowed);
    }

    // a physical driver error remains distinct from the local decoder boundary
    {
        let (ownership, mut actor, mut bridge, trace) = staged(239);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_039_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let receipt = sql.receipt();
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &receipt,
                || Err("database thrown"),
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::PersistResult("database thrown")),
                ..
            })
        ));
        drop(borrowed);
    }
}

/// Prove foreign, replayed, and authority-closed deliveries never read raw results.
#[test]
fn demand_event_pg_results_denied_delivery_never_invokes_receive_closure() {
    // cleanup replay and owner loss both close before invoking the raw DELETE thunk
    {
        let (ownership, mut actor, mut bridge, trace, cleanup) = cleanup_pending(244);
        let replay = trace
            .borrow()
            .request
            .as_ref()
            .expect("retired request")
            .clone();
        let received = Cell::new(false);
        assert_eq!(
            bridge.deliver_cleanup_pg(&mut actor, &ownership, &replay, || {
                received.set(true);
                Err("must remain unread")
            }),
            Err(SchoolBreakDeliveryError::MissingReceipt)
        );
        assert!(!received.get());
        let no_columns = [];
        let no_rows = [];
        assert_eq!(
            bridge
                .deliver_cleanup_pg(&mut actor, &ownership, &cleanup, || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Delete,
                        0,
                        &no_columns,
                        &no_rows,
                    ))
                })
                .unwrap(),
            SchoolBreakStep::Pending
        );
    }

    {
        let (mut ownership, mut actor, mut bridge, _trace, cleanup) = cleanup_pending(245);
        ownership.lose_owner(OwnerEpoch::new(245)).unwrap();
        let received = Cell::new(false);
        assert_eq!(
            bridge
                .deliver_cleanup_pg(&mut actor, &ownership, &cleanup, || {
                    received.set(true);
                    Err("must remain unread")
                })
                .unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert!(!received.get());
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::ControlledStop),
                ..
            })
        ));
    }

    // a receipt opened by another admitted writer cannot expose this writer's reply
    {
        let (ownership, mut actor, mut bridge, trace) = staged(240);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_040_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );

        let (other_ownership, mut other_actor, mut other_bridge, other_trace) = staged(241);
        let other_borrowed = other_trace.borrow();
        let other_events: Vec<_> = other_borrowed
            .events
            .iter()
            .map(OwnedEvent::event)
            .collect();
        let mut other_writer = DemandEventSerialWriter::new(&other_events, outer(&other_trace));
        let mut other_sql = Sql::new(1_800_000_041_000);
        assert_eq!(
            other_writer.begin(
                &mut other_bridge,
                &mut other_actor,
                &other_ownership,
                &mut other_sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let foreign = other_sql.receipt();
        let received = Cell::new(false);
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &foreign,
                || {
                    received.set(true);
                    Err("must remain unread")
                },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::ForeignReceipt)
        );
        assert!(!received.get());
        drop(other_borrowed);
        drop(borrowed);
    }

    // replaying an admitted SELECT receipt cannot inspect a result for the pending INSERT
    {
        let (ownership, mut actor, mut bridge, trace) = staged(242);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_042_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        let no_rows = [];
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    Ok(raw_result(
                        DemandEventPgResultCommand::Select,
                        0,
                        &SELECT_COLUMNS,
                        &no_rows,
                    ))
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let received = Cell::new(false);
        assert_eq!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    received.set(true);
                    Err("must remain unread")
                },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::MissingReceipt)
        );
        assert!(!received.get());
        drop(borrowed);
    }

    // owner loss closes custody before the raw driver thunk can run
    {
        let (mut ownership, mut actor, mut bridge, trace) = staged(243);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_043_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        ownership.lose_owner(OwnerEpoch::new(243)).unwrap();
        let received = Cell::new(false);
        assert!(matches!(
            writer.deliver_pg(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    received.set(true);
                    Err("must remain unread")
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::AuthorityClosed { .. })
        ));
        assert!(!received.get());
        assert_eq!(sql.plans.len(), 1);
        drop(borrowed);
    }
}
