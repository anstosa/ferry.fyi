//! Verify demand-event plans become exact PostgreSQL text-format parameters.

use super::*;

use crate::persistence::{
    demand_event_pg_params::{
        DemandEventPgParamError, DemandEventPgParameterFormat, DemandEventPgParameterKind,
        encode_demand_event_write, encode_school_cleanup,
    },
    demand_event_school_cleanup_sql::plan_school_break_cleanup,
    demand_event_write_sql::{DemandEventWriteSql, plan_demand_event_action},
};
use demand_event_persist::{Action, Event, EventType, Fields, Stored, Title};
use ospi_school_breaks::Source;
use ospi_school_job::Cleanup;

/// Own one parameter after the borrowed SQL handoff returns.
#[derive(Debug, Eq, PartialEq)]
struct Parameter {
    kind: DemandEventPgParameterKind,
    oid: u32,
    format: DemandEventPgParameterFormat,
    code: i16,
    text: String,
    bytes: Vec<u8>,
}

/// Own one statement and its complete ordered carrier list.
#[derive(Debug)]
struct Carrier {
    statement: String,
    parameters: Vec<Parameter>,
}

/// Capture encoded carriers inside the actual serial SQL port handoff.
struct PgPort {
    clock: i64,
    carriers: Vec<Carrier>,
    receipts: Vec<DemandEventSqlReceipt>,
}

impl PgPort {
    /// Construct one deterministic inert prepared-driver boundary.
    fn new(clock: i64) -> Self {
        Self {
            clock,
            carriers: Vec::new(),
            receipts: Vec::new(),
        }
    }

    /// Remove the oldest accepted SQL receipt.
    fn receipt(&mut self) -> DemandEventSqlReceipt {
        self.receipts.remove(0)
    }
}

impl DemandEventSerialSqlPort for PgPort {
    type Error = &'static str;

    /// Return one fixed application timestamp for write plans.
    fn now_millis(&mut self) -> i64 {
        self.clock
    }

    /// Encode the actual writer plan before retaining its deferred receipt.
    fn start_demand_event_sql(
        &mut self,
        plan: DemandEventWriteSql<'_>,
        receipt: DemandEventSqlReceipt,
    ) -> Result<(), Self::Error> {
        let encoded = encode_demand_event_write(&plan).expect("fixture plan must encode");
        let parameters = encoded
            .parameters
            .iter()
            .map(|parameter| Parameter {
                kind: parameter.kind(),
                oid: parameter.oid(),
                format: parameter.format(),
                code: parameter.format_code(),
                text: parameter.text().to_owned(),
                bytes: parameter.bytes().to_vec(),
            })
            .collect();
        self.carriers.push(Carrier {
            statement: encoded.statement.to_owned(),
            parameters,
        });
        self.receipts.push(receipt);
        Ok(())
    }
}

/// Assert one parameter's complete protocol-facing identity.
fn assert_parameter(parameter: &Parameter, kind: DemandEventPgParameterKind, oid: u32, text: &str) {
    assert_eq!(parameter.kind, kind);
    assert_eq!(parameter.oid, oid);
    assert_eq!(parameter.format, DemandEventPgParameterFormat::Text);
    assert_eq!(parameter.code, 0);
    assert_eq!(parameter.text, text);
    assert_eq!(parameter.bytes, text.as_bytes());
}

/// Encode actual OSPI projection through Writer SELECT and INSERT handoffs.
#[test]
fn demand_event_pg_params_actual_school_writer_select_and_insert_are_typed() {
    let (ownership, mut actor, mut bridge, trace) = staged(191);
    let borrowed = trace.borrow();
    let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
    let actual = &borrowed.events[0];
    let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
    let mut pg = PgPort::new(-1);
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut pg),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    assert_eq!(pg.carriers[0].statement, SELECT_DEMAND_EVENT_SQL);
    assert_parameter(
        &pg.carriers[0].parameters[0],
        DemandEventPgParameterKind::Text,
        25,
        "ospi-school-breaks",
    );
    assert_parameter(
        &pg.carriers[0].parameters[1],
        DemandEventPgParameterKind::Text,
        25,
        &actual.source_id,
    );
    let select = pg.receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &select,
            || DemandEventSqlReply::Selected { row: None, rows: 0 },
            &mut pg,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let insert = &pg.carriers[1];
    assert_eq!(insert.statement, INSERT_DEMAND_EVENT_SQL);
    assert_eq!(
        insert
            .parameters
            .iter()
            .map(|parameter| parameter.kind)
            .collect::<Vec<_>>(),
        [
            DemandEventPgParameterKind::Int4,
            DemandEventPgParameterKind::Text,
            DemandEventPgParameterKind::Text,
            DemandEventPgParameterKind::Float8,
            DemandEventPgParameterKind::Text,
            DemandEventPgParameterKind::Text,
            DemandEventPgParameterKind::Int4,
            DemandEventPgParameterKind::Text,
            DemandEventPgParameterKind::TimestampTz,
            DemandEventPgParameterKind::TimestampTz,
        ]
    );
    assert_parameter(
        &insert.parameters[0],
        DemandEventPgParameterKind::Int4,
        23,
        &actual.ends_at.to_string(),
    );
    assert_parameter(
        &insert.parameters[3],
        DemandEventPgParameterKind::Float8,
        701,
        "0.08",
    );
    assert_parameter(
        &insert.parameters[8],
        DemandEventPgParameterKind::TimestampTz,
        1_184,
        "1969-12-31 23:59:59.999 +00:00",
    );
    let insert_receipt = pg.receipt();
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &insert_receipt,
            || DemandEventSqlReply::Written { rows: 1 },
            &mut pg,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            SchoolBreakStep::CallbackReady
        ))
    );
    drop(borrowed);
    finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
}

/// Preserve valid UTF-8 through actual Writer SELECT and UPDATE carriers.
#[test]
fn demand_event_pg_params_utf8_update_preserves_bytes_and_timestamp() {
    let (ownership, mut actor, mut bridge, trace) = staged(192);
    let events = [Event {
        ends_at: 124.0,
        event_type: EventType::SchoolBreak,
        location: "washington-state",
        pressure: 0.08,
        source: "Puget “Ferry” ⛴️",
        source_id: "航路-一",
        starts_at: 123.0,
        title: Title::Text("Washington 春 school break"),
    }];
    let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
    let mut pg = PgPort::new(1_800_000_000_123);
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut pg),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    assert_parameter(
        &pg.carriers[0].parameters[0],
        DemandEventPgParameterKind::Text,
        25,
        "Puget “Ferry” ⛴️",
    );
    assert_parameter(
        &pg.carriers[0].parameters[1],
        DemandEventPgParameterKind::Text,
        25,
        "航路-一",
    );
    let select = pg.receipt();
    let stale = Stored {
        id: 77,
        fields: Fields {
            ends_at: 124,
            event_type: "school-break",
            location: "washington-state",
            pressure: 0.9,
            source: "Puget “Ferry” ⛴️",
            source_id: "航路-一",
            starts_at: 123,
            title: "stale",
        },
    };
    assert_eq!(
        writer.deliver(
            &mut bridge,
            &mut actor,
            &ownership,
            &select,
            || DemandEventSqlReply::Selected {
                row: Some(stale),
                rows: 1,
            },
            &mut pg,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let update = &pg.carriers[1];
    assert_eq!(
        update.statement,
        "UPDATE \"DemandEvents\" SET \"pressure\" = $1, \"title\" = $2, \"updatedAt\" = $3 WHERE \"id\" = $4"
    );
    assert_parameter(
        &update.parameters[1],
        DemandEventPgParameterKind::Text,
        25,
        "Washington 春 school break",
    );
    assert_parameter(
        &update.parameters[2],
        DemandEventPgParameterKind::TimestampTz,
        1_184,
        "2027-01-15 08:00:00.123 +00:00",
    );
    assert_parameter(
        &update.parameters[3],
        DemandEventPgParameterKind::Int4,
        23,
        "77",
    );
}

/// Preserve JavaScript numeric spellings without rounding INTEGER-targeted values.
#[test]
fn demand_event_pg_params_numeric_text_never_rounds_or_hides_nonfinite_values() {
    let cases = [
        (-0.0, "0"),
        (1.25, "1.25"),
        (1e-7, "1e-7"),
        (1e21, "1e+21"),
        (2_147_483_648.0, "2147483648"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
    ];
    // every source number reaches PostgreSQL text input unchanged by local coercion
    for (value, expected) in cases {
        let event = Event {
            ends_at: value,
            event_type: EventType::SchoolBreak,
            location: "washington-state",
            pressure: value,
            source: "fixture",
            source_id: "fixture-id",
            starts_at: value,
            title: Title::Text("fixture"),
        };
        let plan = plan_demand_event_action(Action::Insert(&event), Some(0))
            .expect("number plan")
            .expect("insert plan");
        let encoded = encode_demand_event_write(&plan).expect("number carrier");
        for index in [0, 6] {
            let parameter = &encoded.parameters[index];
            assert_eq!(parameter.kind(), DemandEventPgParameterKind::Int4);
            assert_eq!(parameter.oid(), 23);
            assert_eq!(parameter.text(), expected);
        }
        assert_eq!(
            encoded.parameters[3].kind(),
            DemandEventPgParameterKind::Float8
        );
        assert_eq!(encoded.parameters[3].oid(), 701);
        assert_eq!(encoded.parameters[3].text(), expected);
    }
}

/// Select cleanup integer width and preserve Sequelize's full UTC Date envelope.
#[test]
fn demand_event_pg_params_cleanup_width_and_timestamps_match_installed_reference() {
    let cleanup = |starts_at, ends_before| {
        plan_school_break_cleanup(Cleanup {
            year: 2025,
            starts_at,
            ends_before,
            event_type: "school-break",
            sources: [Source::Generated.as_str(), Source::Ospi.as_str()],
        })
        .expect("cleanup plan")
    };
    let int4_plan = cleanup(i64::from(i32::MIN), i64::from(i32::MAX));
    let int4 = encode_school_cleanup(&int4_plan).expect("int4 cleanup");
    assert_eq!(int4.parameters[3].kind(), DemandEventPgParameterKind::Int4);
    assert_eq!(int4.parameters[3].text(), "-2147483648");
    assert_eq!(int4.parameters[4].kind(), DemandEventPgParameterKind::Int4);
    assert_eq!(int4.parameters[4].text(), "2147483647");
    let int8_plan = cleanup(i64::from(i32::MIN) - 1, i64::from(i32::MAX) + 1);
    let int8 = encode_school_cleanup(&int8_plan).expect("int8 cleanup");
    assert_eq!(int8.parameters[3].kind(), DemandEventPgParameterKind::Int8);
    assert_eq!(int8.parameters[3].oid(), 20);
    assert_eq!(int8.parameters[3].text(), "-2147483649");
    assert_eq!(int8.parameters[4].kind(), DemandEventPgParameterKind::Int8);
    assert_eq!(int8.parameters[4].text(), "2147483648");

    let dates = [
        (-1, "1969-12-31 23:59:59.999 +00:00"),
        (-62_167_219_200_000, "0000-01-01 00:00:00.000 +00:00"),
        (-62_198_755_200_000, "-0001-01-01 00:00:00.000 +00:00"),
        (253_402_300_800_000, "10000-01-01 00:00:00.000 +00:00"),
        (8_640_000_000_000_000, "275760-09-13 00:00:00.000 +00:00"),
        (-8_640_000_000_000_000, "-271821-04-20 00:00:00.000 +00:00"),
    ];
    // both createdAt and updatedAt use the installed Sequelize UTC spelling
    for (milliseconds, expected) in dates {
        let event = Event {
            ends_at: 1.0,
            event_type: EventType::SchoolBreak,
            location: "washington-state",
            pressure: 0.08,
            source: "fixture",
            source_id: "fixture-id",
            starts_at: 0.0,
            title: Title::Text("fixture"),
        };
        let plan = plan_demand_event_action(Action::Insert(&event), Some(milliseconds))
            .expect("date plan")
            .expect("insert plan");
        let encoded = encode_demand_event_write(&plan).expect("date carrier");
        for index in [8, 9] {
            assert_eq!(
                encoded.parameters[index].kind(),
                DemandEventPgParameterKind::TimestampTz
            );
            assert_eq!(encoded.parameters[index].oid(), 1_184);
            assert_eq!(encoded.parameters[index].text(), expected);
        }
    }
    let event = Event {
        ends_at: 1.0,
        event_type: EventType::SchoolBreak,
        location: "washington-state",
        pressure: 0.08,
        source: "fixture",
        source_id: "fixture-id",
        starts_at: 0.0,
        title: Title::Text("fixture"),
    };
    let plan = plan_demand_event_action(Action::Insert(&event), Some(8_640_000_000_000_001))
        .expect("outside date plan")
        .expect("insert plan");
    assert_eq!(
        encode_demand_event_write(&plan),
        Err(DemandEventPgParamError::TimestampOutOfDateClip)
    );
}
