use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::jobs::{
    wsf_bulletin_terminal_adapter::{
        WsfBulletinTerminalPersistError, persist_wsf_terminal_bulletin,
        tests::terminal_bulletin_fixture_with_find_gate,
    },
    wsf_terminal_refresh::TerminalBulletinRecord,
};
use crate::persistence::wsf_bulletin_sql::{
    WsfBulletinMarkInactiveError, WsfBulletinSqlError, mark_inactive_wsf_bulletins_for_terminal,
};

struct Gate {
    open: Cell<bool>,
    attempts: RefCell<Vec<WsfBulletinSqlEffect>>,
}

impl WsfBulletinSqlAdmission for Gate {
    /// Observe the exact SQL stage while enforcing the current fixture operation gate.
    fn admit_bulletin_sql(
        &self,
        effect: WsfBulletinSqlEffect,
    ) -> Result<(), WsfJobJsonAdmissionError> {
        self.attempts.borrow_mut().push(effect);
        // later effects remain closed even after an old accepted lookup settles
        if self.open.get() {
            Ok(())
        } else {
            Err(WsfJobJsonAdmissionError::OperationClosed)
        }
    }
}

/// Actual bulletin persistence retains the accepted find but rejects a new write after authority loss.
#[test]
fn authority_loss_during_find_prevents_new_insert() {
    let find_ready = Rc::new(Cell::new(false));
    let (mut adapter, mut sql, physical) =
        terminal_bulletin_fixture_with_find_gate(find_ready.clone());
    let bulletin = adapter
        .get_or_update(&TerminalBulletinRecord {
            body_html: "<p>Original body</p>".to_owned(),
            date: 1_795_550_001.0,
            terminal_id: "14".to_owned(),
            title: "Service alert".to_owned(),
            url: "https://ferry.fyi/mukilteo/alerts".to_owned(),
        })
        .expect("cached bulletin")
        .bulletin;
    let gate = Gate {
        open: Cell::new(true),
        attempts: RefCell::new(Vec::new()),
    };
    let mut admitted = WsfAdmittedBulletinSqlTransport::new(&mut sql, &gate);
    let mut future = std::pin::pin!(persist_wsf_terminal_bulletin(
        &bulletin,
        1_795_550_420.0,
        &mut admitted
    ));
    let mut context = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut context).is_pending());
    assert_eq!(physical.borrow().events, ["find"]);
    gate.open.set(false);
    find_ready.set(true);
    assert!(matches!(
        future.as_mut().poll(&mut context),
        Poll::Ready(Err(WsfBulletinTerminalPersistError::Sql(
            WsfBulletinSqlError::Create(WsfAdmittedBulletinSqlError::Admission {
                effect: WsfBulletinSqlEffect::Insert,
                source: WsfJobJsonAdmissionError::OperationClosed
            })
        )))
    ));
    assert_eq!(
        gate.attempts.borrow().as_slice(),
        &[WsfBulletinSqlEffect::Find, WsfBulletinSqlEffect::Insert]
    );
    assert_eq!(physical.borrow().events, ["find", "clock"]);
    assert!(physical.borrow().inserted_body_text.is_empty());
}

/// Bulk inactive updates cannot bypass the same closed SQL authority.
#[test]
fn closed_gate_rejects_inactive_bulk_write() {
    let (_, mut sql, physical) = terminal_bulletin_fixture_with_find_gate(Rc::new(Cell::new(true)));
    let gate = Gate {
        open: Cell::new(false),
        attempts: RefCell::new(Vec::new()),
    };
    let mut admitted = WsfAdmittedBulletinSqlTransport::new(&mut sql, &gate);
    let mut future = std::pin::pin!(mark_inactive_wsf_bulletins_for_terminal(
        &mut admitted,
        "14",
        &[],
        1_795_550_420.0
    ));
    let mut context = Context::from_waker(Waker::noop());
    assert!(matches!(
        future.as_mut().poll(&mut context),
        Poll::Ready(Err(WsfBulletinMarkInactiveError::Update(
            WsfAdmittedBulletinSqlError::Admission {
                effect: WsfBulletinSqlEffect::Update,
                source: WsfJobJsonAdmissionError::OperationClosed
            }
        )))
    ));
    assert_eq!(
        gate.attempts.borrow().as_slice(),
        &[WsfBulletinSqlEffect::Update]
    );
    assert_eq!(physical.borrow().events, ["clock"]);
}
