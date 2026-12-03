use super::*;

// build a source event with recognized job values
fn event(source_id: &str) -> Event<'_> {
    Event {
        ends_at: 400.0,
        event_type: EventType::Sports,
        location: "seattle-stadium",
        pressure: 0.1,
        source: "mlb-stats-api",
        source_id,
        starts_at: 100.0,
        title: Title::Text("Mariners home game"),
    }
}

// supply an independently decoded database row
fn stored(source_id: &str) -> Stored<'_> {
    Stored {
        id: 74,
        fields: Fields {
            ends_at: 400,
            event_type: "sports",
            location: "seattle-stadium",
            pressure: 0.1,
            source: "mlb-stats-api",
            source_id,
            starts_at: 100,
            title: "Mariners home game",
        },
    }
}

// inspect the next lookup and enforce serial lookup identity
fn expect_select(writer: &Writer<'_>, id: &str) {
    let Action::Select { source, source_id } = writer.action() else {
        panic!("expected a select")
    };
    assert_eq!(source, "mlb-stats-api");
    assert_eq!(source_id, id);
}

#[test]
// an unchanged row does not allocate a new timestamp write
fn noop_and_empty_finish_without_a_write() {
    assert!(matches!(Writer::new(&[]).action(), Action::Done));
    let events = [event("mlb-11")];
    let mut writer = Writer::new(&events);
    expect_select(&writer, "mlb-11");
    assert!(writer.action().timestamps(10).is_none());
    assert_eq!(
        writer.reply::<()>(Reply::Selected(Some(stored("mlb-11")))),
        Ok(())
    );
    assert!(matches!(writer.action(), Action::Done));
    assert!(writer.action().timestamps(15).is_none());
}

#[test]
// repeat keys do a fresh read and wait for the preceding write
fn create_then_repeat_key() {
    let events = [event("mlb-12"), event("mlb-12")];
    let mut writer = Writer::new(&events);
    expect_select(&writer, "mlb-12");
    writer.reply::<()>(Reply::Selected(None)).unwrap();
    assert!(matches!(writer.action(), Action::Insert(input) if std::ptr::eq(input, &events[0])));
    assert_eq!(
        writer.action().timestamps(1001),
        Some(Timestamps {
            created_at: Some(1001),
            updated_at: 1001,
        })
    );
    writer.reply::<()>(Reply::Written).unwrap();
    expect_select(&writer, "mlb-12");
    writer
        .reply::<()>(Reply::Selected(Some(stored("mlb-12"))))
        .unwrap();
    assert!(matches!(writer.action(), Action::Done));
}

#[test]
// update field projection excludes unchanged values and creation time
fn update_targets_decoded_primary_key() {
    let events = [Event {
        ends_at: 301.25,
        title: Title::Text("Mariners vs. the A’s"),
        ..event("mlb-13")
    }];
    let mut writer = Writer::new(&events);
    writer
        .reply::<()>(Reply::Selected(Some(stored("mlb-13"))))
        .unwrap();
    let Action::Update { id, changed, event } = writer.action() else {
        panic!("expected an update")
    };
    assert_eq!(id, 74);
    assert_eq!(changed.bits(), 129);
    assert!(changed.contains(Field::EndsAt));
    assert!(!changed.contains(Field::StartsAt));
    assert!(matches!(event.value(Field::EndsAt), Value::Number(301.25)));
    assert_eq!(
        writer.action().timestamps(-301),
        Some(Timestamps {
            created_at: None,
            updated_at: -301,
        })
    );
    writer.reply::<()>(Reply::Written).unwrap();
    assert!(matches!(writer.action(), Action::Done));
}

#[test]
// preserve js equality for nan and signed zero without coercing them
fn unchanged_js_numbers_do_not_write() {
    let events = [Event {
        starts_at: -0.0,
        pressure: f64::NAN,
        ..event("mlb-14")
    }];
    let mut row = stored("mlb-14");
    row.fields.starts_at = 0;
    row.fields.pressure = f64::from_bits(0x7ff8_0000_0000_0001);
    let mut writer = Writer::new(&events);
    writer.reply::<()>(Reply::Selected(Some(row))).unwrap();
    assert!(matches!(writer.action(), Action::Done));
    assert!(matches!(events[0].value(Field::StartsAt), Value::Number(n) if n.is_sign_negative()));
}

#[test]
// keep error identity without advancing the current batch
fn a_database_failure_stops_next_record() {
    let events = [event("mlb-15"), event("mlb-16")];
    let mut writer = Writer::new(&events);
    writer.reply::<&str>(Reply::Selected(None)).unwrap();
    assert_eq!(
        writer.reply(Reply::Failed("23505")),
        Err(Error::External {
            phase: Phase::Insert,
            cause: "23505",
        })
    );
    assert!(matches!(writer.action(), Action::Stopped));
    assert_eq!(
        writer.reply::<()>(Reply::Written),
        Err(Error::UnexpectedReply)
    );
    assert!(matches!(writer.action(), Action::Stopped));
}

#[test]
// refuse acknowledgments that cannot answer the outstanding intent
fn wrong_reply_does_not_advance() {
    let events = [event("mlb-17")];
    let mut writer = Writer::new(&events);
    assert_eq!(
        writer.reply::<()>(Reply::Written),
        Err(Error::UnexpectedReply)
    );
    expect_select(&writer, "mlb-17");
    writer.reply::<()>(Reply::Selected(None)).unwrap();
    assert_eq!(
        writer.reply::<()>(Reply::Selected(None)),
        Err(Error::UnexpectedReply)
    );
    assert!(matches!(writer.action(), Action::Insert(_)));
}

#[test]
// a boolean differs from stored varchar even when both bind as the same text
fn primitive_title_kind_remains_dirty() {
    let events = [Event {
        title: Title::Bool(true),
        ..event("mlb-18")
    }];
    let mut row = stored("mlb-18");
    row.fields.title = "true";
    let mut writer = Writer::new(&events);
    writer.reply::<()>(Reply::Selected(Some(row))).unwrap();
    let Action::Update { changed, event, .. } = writer.action() else {
        panic!("expected typed title update")
    };
    assert_eq!(changed.bits(), 128);
    assert_eq!(event.title.postgres_text(), Some("true"));
    assert!(matches!(
        event.value(Field::Title),
        Value::NonTextTitle(Title::Bool(true))
    ));
}

#[test]
// fail after lookup and before sql while leaving earlier effects acknowledged
fn composite_title_stops_before_selected_write() {
    let events = [
        event("saved"),
        Event {
            title: Title::Array,
            ..event("invalid")
        },
        event("never"),
    ];
    // cover both write branches from the same decoded invalid input
    for (row, phase) in [
        (None, Phase::Insert),
        (Some(stored("invalid")), Phase::Update),
    ] {
        let mut writer = Writer::new(&events);
        writer.reply::<()>(Reply::Selected(None)).unwrap();
        writer.reply::<()>(Reply::Written).unwrap();
        expect_select(&writer, "invalid");
        assert_eq!(
            writer.reply::<()>(Reply::Selected(row)),
            Err(Error::InvalidTitle { phase })
        );
        assert!(matches!(writer.action(), Action::Stopped));
    }
}
