//! Inert SQL adapter tests use only synthetic account and ticket identifiers.

use super::*;
use std::{
    future::ready,
    pin::pin,
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "fixture-subject";
const ID: &str = "fixture-ticket";
const SOURCE_MS: i64 = 1_795_608_000_456;
const MANAGED_MS: i64 = 1_795_610_096_789;

/// A synthetic contract value matches the source oracle fixture.
fn ticket() -> Ticket {
    Ticket {
        description: "fixture".into(),
        expiration_date: None,
        id: "synthetic-ticket".into(),
        name: "test".into(),
        plu: "sample".into(),
        price: "0".into(),
        status: "fixture".into(),
        uses_remaining: 1.0,
        source_updated_at: None,
    }
}

/// A fixture row retains exact source identity and millisecond precision.
fn row() -> UserTicketSqlRow {
    UserTicketSqlRow {
        subject: SUBJECT.into(),
        ticket_id: ID.into(),
        ticket_data: ticket(),
        source_updated_at_millis: SOURCE_MS,
    }
}

#[derive(Debug, PartialEq)]
enum RecordedBind {
    Text(String),
    TextArray(Vec<String>),
    Timestamp(i64),
    Ticket(Ticket),
}

/// Retain logical bind values rather than rendering interpolated SQL.
fn capture(binds: &[UserTicketBind<'_>]) -> Vec<RecordedBind> {
    binds
        .iter()
        .map(|bind| match bind {
            UserTicketBind::Text(value) => RecordedBind::Text((*value).into()),
            UserTicketBind::TextArray(values) => RecordedBind::TextArray(values.to_vec()),
            UserTicketBind::TimestampMillis(value) => RecordedBind::Timestamp(*value),
            UserTicketBind::TicketJson(value) => RecordedBind::Ticket((*value).clone()),
        })
        .collect()
}

struct Driver {
    now: i64,
    clock_reads: u32,
    selected: Option<UserTicketSqlRow>,
    fail: bool,
    calls: Vec<(&'static str, Vec<RecordedBind>)>,
}

impl Driver {
    /// Start an isolated fixture with no row and no effects.
    fn new(now: i64) -> Self {
        Self {
            now,
            clock_reads: 0,
            selected: None,
            fail: false,
            calls: Vec::new(),
        }
    }
}

impl UserTicketCacheSqlTransport for Driver {
    type Error = &'static str;

    /// Sample exactly one clock observation.
    fn now_millis(&mut self) -> i64 {
        self.clock_reads += 1;
        self.now
    }

    /// Record the selected identity and emulate the actual driver result.
    fn select<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        assert_eq!(self.clock_reads, 1);
        self.calls.push((sql, capture(binds)));
        let outcome = if self.fail {
            Err("driver")
        } else {
            Ok(self.selected.take())
        };
        // advancing the clock during SQL must not change the earlier read time
        self.now += 100_000;
        ready(outcome)
    }

    /// Record every mutation with owned typed logical bind values.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        self.calls.push((sql, capture(binds)));
        ready(if self.fail { Err("driver") } else { Ok(()) })
    }
}

/// Run only immediately settled synthetic effects.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected pending test effect"),
    }
}

/// Freshness is strict at expiry with a pre-query Date.now snapshot.
#[test]
fn read_has_strict_boundary_and_actual_json() {
    let mut driver = Driver::new(SOURCE_MS + 1_800_000 - 1);
    driver.selected = Some(row());
    let fresh = settle(read_user_ticket(&mut driver, SUBJECT, ID, 1800.0))
        .unwrap()
        .unwrap();
    assert!(fresh.fresh);
    assert_eq!(
        fresh.persisted,
        PersistedUserTicket {
            source_updated_at: 1_795_608_000.456,
            ticket: ticket()
        }
    );
    assert_eq!(
        driver.calls,
        vec![(
            USER_TICKET_READ_SQL,
            vec![
                RecordedBind::Text(SUBJECT.into()),
                RecordedBind::Text(ID.into())
            ]
        )]
    );
    let mut driver = Driver::new(SOURCE_MS + 1_800_000);
    driver.selected = Some(row());
    assert!(
        !settle(read_user_ticket(&mut driver, SUBJECT, ID, 1800.0))
            .unwrap()
            .unwrap()
            .fresh
    );
}

/// Absence, driver failure and foreign account rows are distinct outcomes.
#[test]
fn read_miss_failure_and_identity() {
    let mut driver = Driver::new(0);
    assert_eq!(
        settle(read_user_ticket(&mut driver, SUBJECT, ID, 1800.0)),
        Ok(None)
    );
    let mut driver = Driver::new(0);
    driver.fail = true;
    assert_eq!(
        settle(read_user_ticket(&mut driver, SUBJECT, ID, 1800.0)),
        Err(UserTicketCacheSqlError::Driver("driver"))
    );
    let mut driver = Driver::new(0);
    let mut other = row();
    other.subject = "foreign-fixture".into();
    driver.selected = Some(other);
    assert_eq!(
        settle(read_user_ticket(&mut driver, SUBJECT, ID, 1800.0)),
        Err(UserTicketCacheSqlError::IncoherentRow)
    );
}

/// Upsert retains exact source time and shares one managed timestamp.
#[test]
fn write_binds_canonical_json_and_timestamp() {
    let mut driver = Driver::new(MANAGED_MS);
    let result = PersistedUserTicket {
        source_updated_at: 1_795_608_000.456,
        ticket: ticket(),
    };
    settle(write_user_ticket(&mut driver, SUBJECT, ID, &result)).unwrap();
    assert_eq!(driver.clock_reads, 1);
    assert_eq!(
        driver.calls,
        vec![(
            USER_TICKET_WRITE_SQL,
            vec![
                RecordedBind::Timestamp(SOURCE_MS),
                RecordedBind::Text(SUBJECT.into()),
                RecordedBind::Ticket(ticket()),
                RecordedBind::Text(ID.into()),
                RecordedBind::Timestamp(MANAGED_MS),
                RecordedBind::Timestamp(MANAGED_MS)
            ]
        )]
    );
}

/// Date clipping matches the source and invalid dates produce no write.
#[test]
fn source_date_clip_and_opaque_failure() {
    assert_eq!(source_date_millis(-0.0019), Some(-1));
    assert_eq!(source_date_millis(0.0019), Some(1));
    assert_eq!(source_date_millis(f64::NAN), None);
    assert_eq!(source_date_millis(f64::INFINITY), None);
    assert_eq!(source_date_millis(8_640_000_000_001.0), None);
    let mut driver = Driver::new(MANAGED_MS);
    let invalid = PersistedUserTicket {
        source_updated_at: f64::NAN,
        ticket: ticket(),
    };
    assert_eq!(
        settle(write_user_ticket(&mut driver, SUBJECT, ID, &invalid)),
        Err(UserTicketCacheSqlError::InvalidSourceTimestamp)
    );
    assert!(driver.calls.is_empty());
    assert_eq!(driver.clock_reads, 0);
}

/// The two prune branches never lose their subject predicate or interpolate IDs.
#[test]
fn deletes_are_subject_scoped() {
    let mut driver = Driver::new(0);
    let ids = vec![ID.into(), "fixture-other".into()];
    settle(delete_user_ticket(&mut driver, SUBJECT, ID)).unwrap();
    settle(delete_unsaved_user_tickets(&mut driver, SUBJECT, &[])).unwrap();
    settle(delete_unsaved_user_tickets(&mut driver, SUBJECT, &ids)).unwrap();
    assert_eq!(
        driver.calls,
        vec![
            (
                USER_TICKET_DELETE_SQL,
                vec![
                    RecordedBind::Text(SUBJECT.into()),
                    RecordedBind::Text(ID.into())
                ]
            ),
            (
                USER_TICKET_PRUNE_EMPTY_SQL,
                vec![RecordedBind::Text(SUBJECT.into())]
            ),
            (
                USER_TICKET_PRUNE_SQL,
                vec![
                    RecordedBind::Text(SUBJECT.into()),
                    RecordedBind::TextArray(ids)
                ]
            )
        ]
    );
    assert_eq!(driver.clock_reads, 0);
    driver.fail = true;
    assert_eq!(
        settle(delete_unsaved_user_tickets(&mut driver, SUBJECT, &[])),
        Err(UserTicketCacheSqlError::Driver("driver"))
    );
}
