//! Verify typed SQL routing on one borrowed terminal-proof transaction.

use std::collections::VecDeque;

use super::*;
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
    native_terminal_proof_write_sql::{
        NativeTerminalProofWriteBind, NativeTerminalProofWriteScope,
    },
};

#[derive(Default)]
struct HeldReceiptTransaction {
    id: u64,
    executions: u64,
}

struct Driver {
    returned: VecDeque<Result<Vec<i32>, &'static str>>,
    plans: Vec<[Option<RecordedBind>; 6]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RecordedBind {
    Subject,
    TerminalId,
    Event(i64),
    NullableEvent(Option<i64>),
    ModelCreated(i64),
    ModelUpdated(i64),
}

impl NativeTerminalProofWriteSqlDriver for Driver {
    type Error = &'static str;
    type Transaction = HeldReceiptTransaction;

    /// Record every plan against the exact borrowed receipt transaction.
    fn execute(
        &mut self,
        transaction: &mut Self::Transaction,
        plan: NativeTerminalProofWritePlan<'_>,
    ) -> Result<Vec<i32>, Self::Error> {
        assert_eq!(transaction.id, 19);
        transaction.executions += 1;
        assert_eq!(
            plan.scope(),
            NativeTerminalProofWriteScope::CallerHeldReceiptTransaction
        );
        self.plans.push(static_fixture_binds(plan));
        self.returned.pop_front().expect("one fixture result")
    }
}

/// Rebuild binds whose exact fixture identities are string literals.
fn static_fixture_binds(plan: NativeTerminalProofWritePlan<'_>) -> [Option<RecordedBind>; 6] {
    // erase only fixture text lifetimes while retaining every typed value
    plan.binds().map(|bind| {
        bind.map(|bind| match bind {
            NativeTerminalProofWriteBind::Subject(value) => {
                assert_eq!(value, "subject");
                RecordedBind::Subject
            }
            NativeTerminalProofWriteBind::TerminalId(value) => {
                assert_eq!(value, "7");
                RecordedBind::TerminalId
            }
            NativeTerminalProofWriteBind::EventAtMilliseconds(value) => RecordedBind::Event(value),
            NativeTerminalProofWriteBind::NullableEventAtMilliseconds(value) => {
                RecordedBind::NullableEvent(value)
            }
            NativeTerminalProofWriteBind::ModelCreatedAtMilliseconds(value) => {
                RecordedBind::ModelCreated(value)
            }
            NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(value) => {
                RecordedBind::ModelUpdated(value)
            }
        })
    })
}

struct Clock {
    samples: VecDeque<Result<i64, &'static str>>,
}

impl NativeTerminalProofWriteModelClock for Clock {
    type Error = &'static str;

    /// Return one distinct application wall-clock sample per attempted model write.
    fn sample_model_clock(&mut self) -> Result<NativeEnrollmentModelClock, Self::Error> {
        self.samples
            .pop_front()
            .expect("one fixture clock result")
            .map(|value| NativeEnrollmentModelClock::new(time(value)))
    }
}

/// Wrap one fixture millisecond value in the persisted timestamp domain.
fn time(value: i64) -> Time {
    Time::new(value).unwrap()
}

/// Build one driver with source-ordered returned primary-key rows.
fn driver(returned: impl IntoIterator<Item = Result<Vec<i32>, &'static str>>) -> Driver {
    Driver {
        returned: returned.into_iter().collect(),
        plans: vec![],
    }
}

/// Exit uses one model timestamp and accepts any sole held-presence identifier.
#[test]
fn exit_routes_exact_fields_and_one_clock_sample_to_the_held_transaction() {
    let mut transaction = HeldReceiptTransaction {
        id: 19,
        executions: 0,
    };
    let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
        &mut transaction,
        driver([Ok(vec![0])]),
        Clock {
            samples: [Ok(1003)].into_iter().collect(),
        },
    );
    adapter
        .update_terminal_exit(
            "subject",
            "7",
            NativeTerminalExitChanges {
                exited_at: time(1001),
                last_observed_at: time(1002),
            },
        )
        .unwrap();
    let (transaction, driver, clock) = adapter.into_parts();
    assert_eq!(transaction.executions, 1);
    assert!(clock.samples.is_empty());
    assert_eq!(
        driver.plans[0],
        [
            Some(RecordedBind::Event(1001)),
            Some(RecordedBind::Event(1002)),
            Some(RecordedBind::ModelUpdated(1003)),
            Some(RecordedBind::Subject),
            Some(RecordedBind::TerminalId),
            None,
        ]
    );
}

/// Check-in and entry sample independently and preserve execution order on one borrow.
#[test]
fn credited_entry_uses_two_distinct_model_clocks_and_returns_integer_checkin_id() {
    let mut transaction = HeldReceiptTransaction {
        id: 19,
        executions: 0,
    };
    let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
        &mut transaction,
        driver([Ok(vec![73]), Ok(vec![-9])]),
        Clock {
            samples: [Ok(2002), Ok(2003)].into_iter().collect(),
        },
    );
    assert_eq!(
        adapter
            .insert_terminal_checkin(NewNativeTerminalCheckin {
                terminal_id: "7",
                subject: "subject",
                occurred_at: time(2001),
            })
            .unwrap(),
        73.0
    );
    adapter
        .update_terminal_entry(
            "subject",
            "7",
            NativeTerminalEntryChanges {
                exited_at: None,
                last_credited_at: time(2001),
                last_observed_at: time(2001),
            },
        )
        .unwrap();
    let (transaction, driver, clock) = adapter.into_parts();
    assert_eq!(transaction.executions, 2);
    assert!(clock.samples.is_empty());
    assert_eq!(driver.plans[0][3], Some(RecordedBind::ModelCreated(2002)));
    assert_eq!(driver.plans[1][3], Some(RecordedBind::ModelUpdated(2003)));
}

/// Zero and ambiguous row sets fail for all writes while check-in identities must be positive.
#[test]
fn returned_row_contract_fails_closed_for_every_invalid_checkin_shape() {
    // exercise every source-relevant invalid check-in return shape independently
    for (rows, expected) in [
        (
            vec![],
            NativeTerminalProofWriteSqlAdapterError::UnexpectedRowCount(0),
        ),
        (
            vec![1, 2],
            NativeTerminalProofWriteSqlAdapterError::UnexpectedRowCount(2),
        ),
        (
            vec![0],
            NativeTerminalProofWriteSqlAdapterError::InvalidReturnedId(0),
        ),
        (
            vec![-1],
            NativeTerminalProofWriteSqlAdapterError::InvalidReturnedId(-1),
        ),
    ] {
        let mut transaction = HeldReceiptTransaction {
            id: 19,
            executions: 0,
        };
        let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
            &mut transaction,
            driver([Ok(rows)]),
            Clock {
                samples: [Ok(3002)].into_iter().collect(),
            },
        );
        assert_eq!(
            adapter.insert_terminal_checkin(NewNativeTerminalCheckin {
                terminal_id: "7",
                subject: "subject",
                occurred_at: time(3001),
            }),
            Err(expected)
        );
        assert_eq!(adapter.into_parts().0.executions, 1);
    }
}

/// Clock and driver faults remain distinct and never trigger a fallback write.
#[test]
fn clock_failure_precedes_execution_and_driver_failure_is_not_retried() {
    let mut transaction = HeldReceiptTransaction {
        id: 19,
        executions: 0,
    };
    let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
        &mut transaction,
        driver([Ok(vec![1])]),
        Clock {
            samples: [Err("clock")].into_iter().collect(),
        },
    );
    assert_eq!(
        adapter.insert_terminal_checkin(NewNativeTerminalCheckin {
            terminal_id: "7",
            subject: "subject",
            occurred_at: time(4001),
        }),
        Err(NativeTerminalProofWriteSqlAdapterError::Clock("clock"))
    );
    let (transaction, prior_driver, _) = adapter.into_parts();
    assert_eq!(transaction.executions, 0);
    assert!(prior_driver.plans.is_empty());

    let mut adapter = NativeTerminalProofWriteSqlAdapter::new(
        transaction,
        driver([Err("storage")]),
        Clock {
            samples: [Ok(4002)].into_iter().collect(),
        },
    );
    assert_eq!(
        adapter.insert_terminal_checkin(NewNativeTerminalCheckin {
            terminal_id: "7",
            subject: "subject",
            occurred_at: time(4001),
        }),
        Err(NativeTerminalProofWriteSqlAdapterError::Driver("storage"))
    );
    assert_eq!(adapter.into_parts().0.executions, 1);
}
