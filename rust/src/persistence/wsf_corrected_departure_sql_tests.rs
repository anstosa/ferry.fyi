use std::{
    cell::RefCell,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;

const UPDATE_VESSELS_SOURCE: &str = include_str!("../../../server/lib/wsf/updateVessels.ts");
const CROSSING_MODEL_SOURCE: &str = include_str!("../../../server/models/Crossing.ts");
const SEQUELIZE_MODEL_SOURCE: &str = include_str!("../../../node_modules/sequelize/lib/model.js");

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Clock,
    Start(WsfCorrectedDepartureStatement),
    Poll,
}

struct UpdateTask {
    calls: Rc<RefCell<Vec<Call>>>,
    result: Option<Result<(), WsfCorrectedDepartureSqlError<&'static str>>>,
}

impl Future for UpdateTask {
    type Output = Result<(), WsfCorrectedDepartureSqlError<&'static str>>;

    /// Observe the already-started driver task exactly once in these ready fixtures.
    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        this.calls.borrow_mut().push(Call::Poll);
        Poll::Ready(this.result.take().expect("task polled once"))
    }
}

struct Transport {
    calls: Rc<RefCell<Vec<Call>>>,
    fail_next: bool,
    timestamp: WsfCorrectedDepartureTimestamp,
}

impl Transport {
    /// Construct one deterministic no-driver transport.
    fn new() -> Self {
        Self {
            calls: Rc::new(RefCell::new(Vec::new())),
            fail_next: false,
            timestamp: WsfCorrectedDepartureTimestamp {
                unix_micros: 1_800_000_500_123_000,
            },
        }
    }
}

impl WsfCorrectedDepartureSqlTransport for Transport {
    type Error = &'static str;
    type UpdateTask = UpdateTask;

    /// Record the changed-instance timestamp sample.
    fn timestamp_now(&mut self) -> WsfCorrectedDepartureTimestamp {
        self.calls.borrow_mut().push(Call::Clock);
        self.timestamp
    }

    /// Record synchronous initiation before returning owned unsettled custody.
    fn start_update(&mut self, statement: WsfCorrectedDepartureStatement) -> Self::UpdateTask {
        self.calls.borrow_mut().push(Call::Start(statement));
        let result = if std::mem::take(&mut self.fail_next) {
            Err(WsfCorrectedDepartureSqlError::Transport("driver"))
        } else {
            Ok(())
        };
        UpdateTask {
            calls: Rc::clone(&self.calls),
            result: Some(result),
        }
    }
}

/// Poll one ready synthetic driver task without selecting an async runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("ready SQL fixture cannot pend"),
    }
}

/// Require the started branch while preserving the concrete task type.
fn started<T>(start: WsfCorrectedDepartureSqlStart<T>) -> T {
    match start {
        WsfCorrectedDepartureSqlStart::Started(task) => task,
        WsfCorrectedDepartureSqlStart::Unchanged => panic!("expected changed update"),
    }
}

/// Bind the changed delta, timestamp, and exact physical row ID in Sequelize order.
#[test]
fn changed_nullable_row_starts_exact_bound_statement() {
    let mut transport = Transport::new();
    let row = WsfCorrectedDepartureRow::try_new(37, None).expect("physical row");
    let task =
        started(start_wsf_corrected_departure_sql(&mut transport, row, 60).expect("valid update"));
    assert_eq!(
        *transport.calls.borrow(),
        [
            Call::Clock,
            Call::Start(WsfCorrectedDepartureStatement {
                sql: r#"UPDATE "Crossings" SET "departureDelta"=$1,"updatedAt"=$2 WHERE "id" = $3"#,
                binds: [
                    WsfCorrectedDepartureSqlBind::Integer(60),
                    WsfCorrectedDepartureSqlBind::Timestamp(transport.timestamp),
                    WsfCorrectedDepartureSqlBind::Integer(37),
                ],
            }),
        ]
    );
    assert_eq!(block_on(task), Ok(()));
    assert_eq!(transport.calls.borrow().last(), Some(&Call::Poll));
}

/// Preserve Sequelize's no-query and no-clock behavior for an unchanged instance field.
#[test]
fn unchanged_delta_starts_no_task_or_timestamp() {
    let mut transport = Transport::new();
    let row = WsfCorrectedDepartureRow::try_new(37, Some(-45)).expect("physical row");
    assert!(matches!(
        start_wsf_corrected_departure_sql(&mut transport, row, -45),
        Ok(WsfCorrectedDepartureSqlStart::Unchanged)
    ));
    assert!(transport.calls.borrow().is_empty());
}

/// Reject invalid physical identity and integer values before clock or driver custody.
#[test]
fn integer_domains_fail_before_any_effect() {
    for value in [i64::MIN, -1, 0, i64::from(i32::MAX) + 1, i64::MAX] {
        assert_eq!(
            WsfCorrectedDepartureRowId::try_new(value),
            Err(WsfCorrectedDepartureIntegerError {
                field: WsfCorrectedDepartureIntegerField::PhysicalRowId,
                value,
            })
        );
    }
    for value in [i64::from(i32::MIN) - 1, i64::from(i32::MAX) + 1] {
        assert_eq!(
            WsfCorrectedDepartureRow::try_new(1, Some(value)),
            Err(WsfCorrectedDepartureIntegerError {
                field: WsfCorrectedDepartureIntegerField::CurrentDepartureDelta,
                value,
            })
        );
        let mut transport = Transport::new();
        let row = WsfCorrectedDepartureRow::try_new(1, None).expect("physical row");
        assert!(matches!(
            start_wsf_corrected_departure_sql(&mut transport, row, value),
            Err(WsfCorrectedDepartureIntegerError {
                field: WsfCorrectedDepartureIntegerField::DepartureDelta,
                value: actual,
            }) if actual == value
        ));
        assert!(transport.calls.borrow().is_empty());
    }
    assert_eq!(
        WsfCorrectedDepartureRow::try_new(1, Some(i64::from(i32::MIN)))
            .expect("minimum delta")
            .departure_delta,
        Some(i32::MIN)
    );
    assert_eq!(
        WsfCorrectedDepartureRow::try_new(1, Some(i64::from(i32::MAX)))
            .expect("maximum delta")
            .departure_delta,
        Some(i32::MAX)
    );
}

/// Return the original typed driver failure once without replaying the update.
#[test]
fn driver_failure_is_observed_once_without_retry() {
    let mut transport = Transport::new();
    transport.fail_next = true;
    let row = WsfCorrectedDepartureRow::try_new(91, Some(0)).expect("physical row");
    let task =
        started(start_wsf_corrected_departure_sql(&mut transport, row, -30).expect("valid update"));
    assert_eq!(
        block_on(task),
        Err(WsfCorrectedDepartureSqlError::Transport("driver"))
    );
    let calls = transport.calls.borrow();
    assert_eq!(
        calls
            .iter()
            .filter(|call| matches!(call, Call::Start(_)))
            .count(),
        1
    );
    assert_eq!(calls.iter().filter(|call| **call == Call::Poll).count(), 1);
}

/// Initiate multiple updates before either task is observed, matching Promise collection.
#[test]
fn independent_rows_start_before_their_tasks_are_joined() {
    let mut transport = Transport::new();
    let first = started(
        start_wsf_corrected_departure_sql(
            &mut transport,
            WsfCorrectedDepartureRow::try_new(10, None).expect("first row"),
            20,
        )
        .expect("first update"),
    );
    let second = started(
        start_wsf_corrected_departure_sql(
            &mut transport,
            WsfCorrectedDepartureRow::try_new(11, Some(20)).expect("second row"),
            30,
        )
        .expect("second update"),
    );
    assert_eq!(
        transport
            .calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, Call::Start(_)))
            .count(),
        2
    );
    assert_eq!(
        transport
            .calls
            .borrow()
            .iter()
            .filter(|call| **call == Call::Poll)
            .count(),
        0
    );
    assert_eq!(block_on(first), Ok(()));
    assert_eq!(block_on(second), Ok(()));
}

/// Anchor the adapter to the actual source update, model column, and timestamp owner.
#[test]
fn source_owners_keep_instance_update_and_timestamp_semantics() {
    assert!(UPDATE_VESSELS_SOURCE.contains("correctedCrossing.update({"));
    assert!(UPDATE_VESSELS_SOURCE.contains("departureDelta: departedTime - departureTime"));
    assert!(CROSSING_MODEL_SOURCE.contains("departureDelta: DataTypes.INTEGER"));
    assert!(CROSSING_MODEL_SOURCE.contains("modelName: \"Crossing\""));
    assert!(SEQUELIZE_MODEL_SOURCE.contains("if (!this.changed() && !this.isNewRecord)"));
    assert!(SEQUELIZE_MODEL_SOURCE.contains("this.dataValues[updatedAtAttr]"));
}
