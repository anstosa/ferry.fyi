//! Verify the bounded clock and independently owned two-read barrier.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    future::ready,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Waker},
};

use super::*;
use crate::native_config_task_receipt::{
    NativeConfigOwnedTask, NativeConfigReceiptFailure, NativeConfigTaskOwner,
    issue_native_config_read,
};

/// Admit only unsigned times that both the wire contract and Date can carry.
#[test]
fn database_clock_does_not_admit_negative_or_unrepresentable_times() {
    const TIME_LIMIT: i64 = 8_640_000_000_000_000;
    assert!(NativeConfigClock::from_epoch_ms(-1).is_none());
    assert_eq!(NativeConfigClock::from_epoch_ms(0).unwrap().time().get(), 0);
    assert_eq!(
        NativeConfigClock::from_epoch_ms(TIME_LIMIT)
            .unwrap()
            .time()
            .get(),
        TIME_LIMIT
    );
    assert!(NativeConfigClock::from_epoch_ms(TIME_LIMIT + 1).is_none());
}

/// A pending read must not hide a sibling's already-rejected response.
#[test]
fn polls_both_started_receipts_before_any_early_error() {
    let polled_policy = Cell::new(0);
    let mut pending_policy = pin!(join_config_receipts(
        ready(Err::<(), ()>(())),
        poll_fn(|_| {
            polled_policy.set(polled_policy.get() + 1);
            Poll::<Result<(), ()>>::Pending
        }),
    ));
    assert_eq!(
        pending_policy
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Err(NativeConfigServiceReadFailure::TerminalConfig))
    );
    assert_eq!(polled_policy.get(), 1);

    let polled_config = Cell::new(0);
    let mut pending_config = pin!(join_config_receipts(
        poll_fn(|_| {
            polled_config.set(polled_config.get() + 1);
            Poll::<Result<(), ()>>::Pending
        }),
        ready(Err::<(), ()>(())),
    ));
    assert_eq!(
        pending_config
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Err(NativeConfigServiceReadFailure::BootstrapPolicy))
    );
    assert_eq!(polled_config.get(), 1);
}

/// Preserve result assignment without repolling the earlier settled future.
#[test]
fn success_requires_both_reads_and_preserves_order() {
    let terminal_polls = Cell::new(0);
    let policy_polls = Cell::new(0);
    let mut receipts = pin!(join_config_receipts(
        poll_fn(|_| {
            terminal_polls.set(terminal_polls.get() + 1);
            assert_eq!(terminal_polls.get(), 1);
            Poll::Ready(Ok::<_, ()>(7))
        }),
        poll_fn(|_| {
            policy_polls.set(policy_polls.get() + 1);
            // the first poll leaves the immutable config result privately held
            match policy_polls.get() {
                1 => Poll::Pending,
                2 => Poll::Ready(Ok::<_, ()>(10)),
                _ => panic!("ready policy repolled"),
            }
        }),
    ));
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(receipts.as_mut().poll(&mut context), Poll::Pending);
    assert_eq!(
        receipts.as_mut().poll(&mut context),
        Poll::Ready(Ok((7, 10)))
    );
    assert_eq!(terminal_polls.get(), 1);
    assert_eq!(policy_polls.get(), 2);
}

#[derive(Default)]
struct TestOwner(RefCell<VecDeque<NativeConfigOwnedTask>>);

impl NativeConfigTaskOwner for TestOwner {
    type Error = ();

    /// Keep accepted tasks owned even when their request receipts disappear.
    fn issue_native_config_task(&self, task: NativeConfigOwnedTask) -> Result<(), ()> {
        self.0.borrow_mut().push_back(task);
        Ok(())
    }
}

/// Dropping the request after a config failure cannot cancel pending policy work.
#[test]
fn rejected_waiter_leaves_the_policy_operation_owned_until_settlement() {
    let owner = TestOwner::default();
    let committed = Arc::new(AtomicBool::new(false));
    let terminal = issue_native_config_read(&owner, || Err::<(), ()>(())).unwrap();
    let policy = issue_native_config_read(&owner, {
        let committed = Arc::clone(&committed);
        move || {
            committed.store(true, Ordering::Release);
            Ok::<(), ()>(())
        }
    })
    .unwrap();
    assert_eq!(owner.0.borrow().len(), 2);
    let fail_terminal = owner.0.borrow_mut().pop_front().unwrap();
    fail_terminal();
    {
        let mut rejected_waiter = pin!(join_config_receipts(terminal, policy));
        assert_eq!(
            rejected_waiter
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Err(NativeConfigServiceReadFailure::TerminalConfig))
        );
    }
    assert!(!committed.load(Ordering::Acquire));
    let settle_policy = owner.0.borrow_mut().pop_front().unwrap();
    settle_policy();
    assert!(committed.load(Ordering::Acquire));
}

/// A discarded executor task cannot leave a still-live receipt pending.
#[test]
fn owner_loss_settles_the_receipt_without_running_the_effect() {
    let owner = TestOwner::default();
    let receipt = issue_native_config_read(&owner, || -> Result<(), ()> {
        panic!("discarded operation must not run")
    })
    .unwrap();
    let mut receipt = pin!(receipt);
    let mut context = Context::from_waker(Waker::noop());
    assert_eq!(receipt.as_mut().poll(&mut context), Poll::Pending);
    drop(owner.0.borrow_mut().pop_front().unwrap());
    assert_eq!(
        receipt.as_mut().poll(&mut context),
        Poll::Ready(Err(NativeConfigReceiptFailure::OwnerLost))
    );
}
