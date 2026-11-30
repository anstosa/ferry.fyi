use std::{collections::VecDeque, future::Future, task::Poll};

use super::*;

/// Drive one immediately ready injected transport future without a runtime dependency.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    // injected persistence futures must never require an executor wakeup
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Build one schema-valid normalized bulletin input.
fn accepted() -> WsfBulletinAcceptedModel<'static> {
    prepare_wsf_bulletin_model(WsfBulletinModelInput {
        body_html: "<p>Use alternate route.</p>",
        body_text: "Use alternate route.",
        date: 1_781_907_734.0,
        id: "5-1781907734-dock-work",
        ignore_all: false,
        level: WsfBulletinPersistenceLevel::High,
        raw_title: "Muk/Clin - Service Alert - Dock work",
        seen_at: 1_781_907_800.0,
        terminal_id: "5",
        title: "Service Alert - Dock work",
        url: Some("https://ferry.fyi/clinton/alerts"),
    })
    .expect("valid bulletin fixture")
}

/// Build one existing row with optional lifecycle differences.
fn existing(
    inactive_at: Option<i32>,
    last_seen_at: i32,
    title: &str,
    url: Option<&str>,
) -> WsfBulletinRow {
    let bulletin = accepted();
    WsfBulletinRow {
        body_html: bulletin.body_html.to_owned(),
        body_text: bulletin.body_text.to_owned(),
        date: bulletin.date,
        first_seen_at: 1_700_000_000,
        id: bulletin.id.to_owned(),
        ignore_all: bulletin.ignore_all,
        inactive_at,
        last_seen_at,
        level: bulletin.level.as_str().to_owned(),
        raw_title: bulletin.raw_title.to_owned(),
        terminal_id: bulletin.terminal_id.to_owned(),
        title: title.to_owned(),
        url: url.map(str::to_owned),
        created_at: WsfBulletinTimestamp { unix_micros: 1 },
        updated_at: WsfBulletinTimestamp { unix_micros: 2 },
    }
}

/// Own captured bind values after the borrowed statement returns.
enum OwnedBind {
    Text(String),
    Integer(i32),
    NullableInteger(Option<i32>),
    NullableText(Option<String>),
    Boolean(bool),
    Timestamp(WsfBulletinTimestamp),
}

/// Own one captured statement without requiring sensitive-value debug output.
struct ObservedStatement {
    sql: String,
    binds: Vec<OwnedBind>,
}

/// Copy one borrowed driver statement into the inert fixture.
fn observe(statement: &WsfBulletinStatement<'_>) -> ObservedStatement {
    ObservedStatement {
        sql: statement.sql.clone(),
        binds: statement
            .binds
            .iter()
            .map(|bind| match bind {
                WsfBulletinSqlBind::Text(value) => OwnedBind::Text((*value).to_owned()),
                WsfBulletinSqlBind::Integer(value) => OwnedBind::Integer(*value),
                WsfBulletinSqlBind::NullableInteger(value) => OwnedBind::NullableInteger(*value),
                WsfBulletinSqlBind::NullableText(value) => {
                    OwnedBind::NullableText(value.map(str::to_owned))
                }
                WsfBulletinSqlBind::Boolean(value) => OwnedBind::Boolean(*value),
                WsfBulletinSqlBind::Timestamp(value) => OwnedBind::Timestamp(*value),
            })
            .collect(),
    }
}

/// Inject typed lookup, insert, update, and clock outcomes.
struct Transport {
    find_result: Option<Result<Option<WsfBulletinRow>, &'static str>>,
    insert_results: VecDeque<Result<(), WsfBulletinInsertError<&'static str>>>,
    update_results: VecDeque<Result<(), &'static str>>,
    timestamps: VecDeque<WsfBulletinTimestamp>,
    events: Vec<&'static str>,
    finds: Vec<ObservedStatement>,
    inserts: Vec<ObservedStatement>,
    updates: Vec<ObservedStatement>,
}

impl Transport {
    /// Construct one successful transport around an optional existing row.
    fn new(existing: Option<WsfBulletinRow>) -> Self {
        Self {
            find_result: Some(Ok(existing)),
            insert_results: VecDeque::from([Ok(())]),
            update_results: VecDeque::from([Ok(())]),
            timestamps: VecDeque::from([
                WsfBulletinTimestamp { unix_micros: 100 },
                WsfBulletinTimestamp { unix_micros: 200 },
            ]),
            events: Vec::new(),
            finds: Vec::new(),
            inserts: Vec::new(),
            updates: Vec::new(),
        }
    }
}

impl WsfBulletinSqlTransport for Transport {
    type Error = &'static str;
    type FindFuture<'a> = std::future::Ready<Result<Option<WsfBulletinRow>, Self::Error>>;
    type InsertFuture<'a> = std::future::Ready<Result<(), WsfBulletinInsertError<Self::Error>>>;
    type UpdateFuture<'a> = std::future::Ready<Result<(), Self::Error>>;

    /// Remove one deterministic managed timestamp.
    fn timestamp_now(&mut self) -> WsfBulletinTimestamp {
        self.events.push("clock");
        self.timestamps.pop_front().expect("queued timestamp")
    }

    /// Capture the bound lookup before returning its one-shot result.
    fn find_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::FindFuture<'a> {
        self.events.push("find");
        self.finds.push(observe(statement));
        std::future::ready(self.find_result.take().expect("queued find"))
    }

    /// Capture one create attempt with its typed unique classification.
    fn insert_bulletin<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        self.events.push("insert");
        self.inserts.push(observe(statement));
        std::future::ready(self.insert_results.pop_front().expect("queued insert"))
    }

    /// Capture one instance or bulk update in source sequence.
    fn update_bulletins<'a>(
        &'a mut self,
        statement: &'a WsfBulletinStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        self.events.push("update");
        self.updates.push(observe(statement));
        std::future::ready(self.update_results.pop_front().expect("queued update"))
    }
}

/// Keep lookup settlement separate from the later current-model projection.
#[test]
fn split_find_then_persist_uses_post_find_model_without_repeating_lookup() {
    let mut transport = Transport::new(None);
    let existing = block_on_ready(find_active_wsf_bulletin(
        &mut transport,
        "5-1781907734-dock-work",
    ))
    .expect("lookup settles");
    let mut bulletin = accepted();
    bulletin.body_text = "Updated after find";

    let outcome = block_on_ready(persist_active_wsf_bulletin_after_find(
        &mut transport,
        existing,
        &bulletin,
    ))
    .expect("post-find create settles");

    assert_eq!(outcome, WsfBulletinPersistOutcome::Created);
    assert_eq!(transport.events, ["find", "clock", "insert"]);
    assert_eq!(transport.finds.len(), 1);
    assert!(matches!(
        &transport.inserts[0].binds[1],
        OwnedBind::Text(value) if value == "Updated after find"
    ));
}

/// Validate both model integer inputs before any persistence effect.
#[test]
fn integer_domain_rejects_fractional_nonfinite_and_out_of_range_values() {
    let base = WsfBulletinModelInput {
        body_html: "body",
        body_text: "body",
        date: 1.5,
        id: "id",
        ignore_all: false,
        level: WsfBulletinPersistenceLevel::Info,
        raw_title: "raw",
        seen_at: 1.0,
        terminal_id: "5",
        title: "title",
        url: None,
    };
    assert!(matches!(
        prepare_wsf_bulletin_model(base),
        Err(WsfBulletinIntegerError {
            field: WsfBulletinIntegerField::Date,
            value: 1.5,
        })
    ));
    assert!(matches!(
        prepare_wsf_bulletin_model(WsfBulletinModelInput {
            date: 1.0,
            seen_at: f64::INFINITY,
            ..base
        }),
        Err(WsfBulletinIntegerError {
            field: WsfBulletinIntegerField::SeenAt,
            value,
        }) if value == f64::INFINITY
    ));
    assert!(
        prepare_wsf_bulletin_model(WsfBulletinModelInput {
            date: f64::from(i32::MAX) + 1.0,
            ..base
        })
        .is_err()
    );
}

/// Return an unchanged existing instance without sampling a managed timestamp.
#[test]
fn existing_unchanged_row_skips_update_and_clock() {
    let bulletin = accepted();
    let mut transport = Transport::new(Some(existing(
        None,
        bulletin.seen_at,
        bulletin.title,
        bulletin.url,
    )));

    let outcome = block_on_ready(persist_active_wsf_bulletin(&mut transport, &bulletin))
        .expect("unchanged existing row");

    assert_eq!(outcome, WsfBulletinPersistOutcome::ExistingUnchanged);
    assert_eq!(transport.events, ["find"]);
    assert!(transport.updates.is_empty());
    assert_eq!(transport.finds[0].sql, WSF_BULLETIN_FIND_SQL);
    let OwnedBind::Text(id) = &transport.finds[0].binds[0] else {
        panic!("lookup must bind the bulletin ID");
    };
    assert_eq!(id, bulletin.id);
}

/// Update only changed source fields, clear inactivity, and leave firstSeenAt untouched.
#[test]
fn existing_instance_update_matches_changed_field_and_timestamp_behavior() {
    let bulletin = accepted();
    let mut transport = Transport::new(Some(existing(
        Some(1_700_000_100),
        bulletin.seen_at - 1,
        "old title",
        None,
    )));

    let outcome = block_on_ready(persist_active_wsf_bulletin(&mut transport, &bulletin))
        .expect("changed existing row");

    assert_eq!(outcome, WsfBulletinPersistOutcome::ExistingUpdated);
    assert_eq!(transport.events, ["find", "clock", "update"]);
    let update = &transport.updates[0];
    assert_eq!(
        update.sql,
        r#"UPDATE "Bulletins" SET "inactiveAt"=$1,"lastSeenAt"=$2,"title"=$3,"url"=$4,"updatedAt"=$5 WHERE "id" = $6"#
    );
    assert!(!update.sql.contains("firstSeenAt"));
    assert!(matches!(
        update.binds.as_slice(),
        [
            OwnedBind::NullableInteger(None),
            OwnedBind::Integer(1_781_907_800),
            OwnedBind::Text(title),
            OwnedBind::NullableText(Some(url)),
            OwnedBind::Timestamp(WsfBulletinTimestamp { unix_micros: 100 }),
            OwnedBind::Text(id),
        ] if title == bulletin.title
            && url == bulletin.url.expect("fixture URL")
            && id == bulletin.id
    ));
}

/// Create all model columns with firstSeenAt equal to lastSeenAt and shared timestamps.
#[test]
fn absent_row_creates_exact_model_projection() {
    let mut bulletin = accepted();
    bulletin.url = None;
    let mut transport = Transport::new(None);

    let outcome = block_on_ready(persist_active_wsf_bulletin(&mut transport, &bulletin))
        .expect("created bulletin");

    assert_eq!(outcome, WsfBulletinPersistOutcome::Created);
    assert_eq!(transport.events, ["find", "clock", "insert"]);
    let insert = &transport.inserts[0];
    assert_eq!(insert.sql, WSF_BULLETIN_CREATE_SQL);
    assert_eq!(insert.binds.len(), 15);
    assert!(matches!(insert.binds[3], OwnedBind::Integer(1_781_907_800)));
    assert!(matches!(insert.binds[5], OwnedBind::Boolean(false)));
    assert!(matches!(insert.binds[6], OwnedBind::NullableInteger(None)));
    assert!(matches!(insert.binds[7], OwnedBind::Integer(1_781_907_800)));
    assert!(matches!(insert.binds[12], OwnedBind::NullableText(None)));
    assert!(matches!(
        insert.binds[13..],
        [
            OwnedBind::Timestamp(WsfBulletinTimestamp { unix_micros: 100 }),
            OwnedBind::Timestamp(WsfBulletinTimestamp { unix_micros: 100 }),
        ]
    ));
}

/// Retry only a typed unique insert race and resample the bulk-update timestamp.
#[test]
fn unique_insert_race_runs_one_full_data_update_without_retrying_insert() {
    let bulletin = accepted();
    let mut transport = Transport::new(None);
    transport.insert_results =
        VecDeque::from([Err(WsfBulletinInsertError::UniqueConstraint("unique race"))]);

    let outcome = block_on_ready(persist_active_wsf_bulletin(&mut transport, &bulletin))
        .expect("unique race fallback");

    assert_eq!(outcome, WsfBulletinPersistOutcome::RaceUpdated);
    assert_eq!(
        transport.events,
        ["find", "clock", "insert", "clock", "update"]
    );
    assert_eq!(transport.inserts.len(), 1);
    assert_eq!(transport.updates[0].sql, WSF_BULLETIN_RACE_UPDATE_SQL);
    assert_eq!(transport.updates[0].binds.len(), 13);
    assert!(matches!(
        transport.updates[0].binds[11],
        OwnedBind::Timestamp(WsfBulletinTimestamp { unix_micros: 200 })
    ));
}

/// Propagate a nonunique create rejection without a bulk update or retry.
#[test]
fn nonunique_insert_failure_stops_without_fallback() {
    let bulletin = accepted();
    let mut transport = Transport::new(None);
    transport.insert_results =
        VecDeque::from([Err(WsfBulletinInsertError::Other("insert rejected"))]);

    let error = block_on_ready(persist_active_wsf_bulletin(&mut transport, &bulletin));

    assert_eq!(error, Err(WsfBulletinSqlError::Create("insert rejected")));
    assert_eq!(transport.events, ["find", "clock", "insert"]);
    assert!(transport.updates.is_empty());
}

/// Bind active IDs in source order and retain both NULL and terminal predicates.
#[test]
fn mark_inactive_uses_bound_not_in_only_for_nonempty_active_ids() {
    let mut transport = Transport::new(None);
    let active_ids = vec!["id-a".to_owned(), "id-b".to_owned()];

    block_on_ready(mark_inactive_wsf_bulletins_for_terminal(
        &mut transport,
        "5",
        &active_ids,
        1_781_907_900.0,
    ))
    .expect("mark inactive");

    assert_eq!(transport.events, ["clock", "update"]);
    let update = &transport.updates[0];
    assert_eq!(
        update.sql,
        r#"UPDATE "Bulletins" SET "inactiveAt"=$1,"updatedAt"=$2 WHERE "id" NOT IN ($3,$4) AND "inactiveAt" IS NULL AND "terminalId" = $5"#
    );
    assert!(matches!(
        update.binds.as_slice(),
        [
            OwnedBind::Integer(1_781_907_900),
            OwnedBind::Timestamp(WsfBulletinTimestamp { unix_micros: 100 }),
            OwnedBind::Text(first),
            OwnedBind::Text(second),
            OwnedBind::Text(terminal),
        ] if first == "id-a" && second == "id-b" && terminal == "5"
    ));

    let mut empty_transport = Transport::new(None);
    block_on_ready(mark_inactive_wsf_bulletins_for_terminal(
        &mut empty_transport,
        "5",
        &[],
        1_781_907_900.0,
    ))
    .expect("empty active set");
    assert_eq!(
        empty_transport.updates[0].sql,
        r#"UPDATE "Bulletins" SET "inactiveAt"=$1,"updatedAt"=$2 WHERE "inactiveAt" IS NULL AND "terminalId" = $3"#
    );
    assert!(!empty_transport.updates[0].sql.contains("NOT IN"));
}

/// Reject an invalid inactive timestamp before sampling a clock or issuing SQL.
#[test]
fn mark_inactive_rejects_invalid_integer_before_effects() {
    let mut transport = Transport::new(None);

    let error = block_on_ready(mark_inactive_wsf_bulletins_for_terminal(
        &mut transport,
        "5",
        &[],
        f64::NAN,
    ));

    assert!(matches!(
        error,
        Err(WsfBulletinMarkInactiveError::Integer(
            WsfBulletinIntegerError {
                field: WsfBulletinIntegerField::InactiveAt,
                value,
            }
        )) if value.is_nan()
    ));
    assert!(transport.events.is_empty());
}

/// Preserve find, existing-update, race-update, and inactive-update failure phases.
#[test]
fn transport_failures_remain_typed_by_phase() {
    let bulletin = accepted();
    let mut find = Transport::new(None);
    find.find_result = Some(Err("find rejected"));
    assert_eq!(
        block_on_ready(persist_active_wsf_bulletin(&mut find, &bulletin)),
        Err(WsfBulletinSqlError::Find("find rejected"))
    );

    let mut existing_update = Transport::new(Some(existing(
        Some(1),
        bulletin.seen_at,
        bulletin.title,
        bulletin.url,
    )));
    existing_update.update_results = VecDeque::from([Err("existing update rejected")]);
    assert_eq!(
        block_on_ready(persist_active_wsf_bulletin(&mut existing_update, &bulletin)),
        Err(WsfBulletinSqlError::ExistingUpdate(
            "existing update rejected"
        ))
    );

    let mut race = Transport::new(None);
    race.insert_results =
        VecDeque::from([Err(WsfBulletinInsertError::UniqueConstraint("unique race"))]);
    race.update_results = VecDeque::from([Err("race update rejected")]);
    assert_eq!(
        block_on_ready(persist_active_wsf_bulletin(&mut race, &bulletin)),
        Err(WsfBulletinSqlError::RaceUpdate("race update rejected"))
    );

    let mut inactive = Transport::new(None);
    inactive.update_results = VecDeque::from([Err("inactive update rejected")]);
    assert_eq!(
        block_on_ready(mark_inactive_wsf_bulletins_for_terminal(
            &mut inactive,
            "5",
            &[],
            1.0,
        )),
        Err(WsfBulletinMarkInactiveError::Update(
            "inactive update rejected"
        ))
    );
}

/// Emit actual adapter SQL shapes and bind cardinalities for the Sequelize oracle.
#[test]
fn source_wsf_bulletin_sql_trace() {
    let bulletin = accepted();
    let mut existing_transport = Transport::new(Some(existing(
        None,
        bulletin.seen_at - 1,
        "old title",
        bulletin.url,
    )));
    block_on_ready(persist_active_wsf_bulletin(
        &mut existing_transport,
        &bulletin,
    ))
    .expect("trace existing update");
    let existing_sql = &existing_transport.updates[0].sql;

    let mut create_transport = Transport::new(None);
    block_on_ready(persist_active_wsf_bulletin(
        &mut create_transport,
        &bulletin,
    ))
    .expect("trace create");
    let mut race_transport = Transport::new(None);
    race_transport.insert_results = VecDeque::from([Err(
        WsfBulletinInsertError::UniqueConstraint("trace unique race"),
    )]);
    block_on_ready(persist_active_wsf_bulletin(&mut race_transport, &bulletin))
        .expect("trace race update");

    let some_ids = vec!["id-a".to_owned(), "id-b".to_owned()];
    let mut inactive_some = Transport::new(None);
    block_on_ready(mark_inactive_wsf_bulletins_for_terminal(
        &mut inactive_some,
        "5",
        &some_ids,
        1.0,
    ))
    .expect("trace inactive some");
    let mut inactive_empty = Transport::new(None);
    block_on_ready(mark_inactive_wsf_bulletins_for_terminal(
        &mut inactive_empty,
        "5",
        &[],
        1.0,
    ))
    .expect("trace inactive empty");

    println!(
        "TRACE [\"wsf-bulletin-sql\",{{\"find\":{:?},\"existing\":{:?},\"create\":{:?},\"race\":{:?},\"inactiveSome\":{:?},\"inactiveEmpty\":{:?},\"bindCounts\":[{},{},{},{},{},{}]}}]",
        WSF_BULLETIN_FIND_SQL,
        existing_sql,
        WSF_BULLETIN_CREATE_SQL,
        WSF_BULLETIN_RACE_UPDATE_SQL,
        inactive_some.updates[0].sql,
        inactive_empty.updates[0].sql,
        existing_transport.finds[0].binds.len(),
        existing_transport.updates[0].binds.len(),
        create_transport.inserts[0].binds.len(),
        race_transport.updates[0].binds.len(),
        inactive_some.updates[0].binds.len(),
        inactive_empty.updates[0].binds.len(),
    );
}
