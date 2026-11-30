use super::*;

const OPERATIONS: [Operation; 5] = [
    Operation::Read,
    Operation::Write,
    Operation::Begin,
    Operation::Commit,
    Operation::Rollback,
];
const COMMANDS: [Command; 5] = [
    Command::Statement,
    Command::Begin,
    Command::Commit,
    Command::Rollback,
    Command::Error,
];
const READY_STATES: [Ready; 3] = [Ready::Idle, Ready::Transaction, Ready::FailedTransaction];

// establish a public transaction-state path
fn in_transaction() -> Lease {
    let mut lease = Lease::from_confirmed_idle();
    assert!(lease.start(Operation::Begin));
    assert_eq!(
        lease.original_boundary(Command::Begin, Ready::Transaction),
        Some(Outcome::Succeeded)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::RollbackFirst);
    lease
}

// establish a public failed-transaction path
fn in_failed_transaction() -> Lease {
    let mut lease = in_transaction();
    assert!(lease.start(Operation::Write));
    assert_eq!(
        lease.original_boundary(Command::Error, Ready::FailedTransaction),
        Some(Outcome::Rejected)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::RollbackFirst);
    lease
}

// create each confirmed starting state through observed boundaries
fn in_ready(state: Ready) -> Lease {
    match state {
        Ready::Idle => Lease::from_confirmed_idle(),
        Ready::Transaction => in_transaction(),
        Ready::FailedTransaction => in_failed_transaction(),
    }
}

// record the model's allowed operations from each confirmed state
fn operation_allowed(state: Ready, operation: Operation) -> bool {
    match state {
        Ready::Idle => matches!(
            operation,
            Operation::Read | Operation::Write | Operation::Begin
        ),
        Ready::Transaction => !matches!(operation, Operation::Begin),
        Ready::FailedTransaction => {
            matches!(operation, Operation::Commit | Operation::Rollback)
        }
    }
}

// identify the complete non-cancelled paths that prove reusable idle
fn is_reusable_boundary(
    state: Ready,
    operation: Operation,
    command: Command,
    ready: Ready,
) -> bool {
    matches!(
        (state, operation, command, ready),
        (
            Ready::Idle,
            Operation::Read | Operation::Write,
            Command::Statement,
            Ready::Idle
        ) | (
            Ready::Idle,
            Operation::Read | Operation::Write | Operation::Begin,
            Command::Error,
            Ready::Idle
        ) | (
            Ready::Transaction,
            Operation::Commit,
            Command::Commit,
            Ready::Idle
        ) | (
            Ready::Transaction | Ready::FailedTransaction,
            Operation::Commit | Operation::Rollback,
            Command::Rollback,
            Ready::Idle
        )
    )
}

// accept ordinary autocommit completion and rejection only at idle
#[test]
fn ordinary_statements_return_only_after_idle_boundary() {
    // cover both mutation and read completion without a transaction
    for operation in [Operation::Read, Operation::Write] {
        let mut success = Lease::from_confirmed_idle();
        assert!(success.start(operation));
        assert_eq!(success.return_decision(), ReturnDecision::DrainOriginal);
        assert_eq!(
            success.original_boundary(Command::Statement, Ready::Idle),
            Some(Outcome::Succeeded)
        );
        assert_eq!(success.return_decision(), ReturnDecision::Reuse);

        let mut rejected = Lease::from_confirmed_idle();
        assert!(rejected.start(operation));
        assert_eq!(
            rejected.original_boundary(Command::Error, Ready::Idle),
            Some(Outcome::Rejected)
        );
        assert_eq!(rejected.return_decision(), ReturnDecision::Reuse);
    }
}

// keep the connection exclusive when its caller stops waiting
#[test]
fn an_early_local_result_is_not_a_protocol_boundary() {
    let mut lease = Lease::from_confirmed_idle();
    assert!(lease.start(Operation::Read));
    assert_eq!(lease.return_decision(), ReturnDecision::DrainOriginal);
    assert!(!lease.start(Operation::Write));

    // ordinary completion proves no implicit cancellation was recorded
    assert_eq!(
        lease.original_boundary(Command::Statement, Ready::Idle),
        Some(Outcome::Succeeded)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
    assert!(!lease.mark_cancel_possible());
}

// preserve the exact begin and commit sequence before pool reuse
#[test]
fn begin_and_commit_require_their_matching_boundaries() {
    let mut lease = in_transaction();
    assert!(lease.start(Operation::Commit));
    assert_eq!(lease.return_decision(), ReturnDecision::DrainOriginal);
    assert_eq!(
        lease.original_boundary(Command::Commit, Ready::Idle),
        Some(Outcome::Committed)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
}

// require explicit rollback after a statement fails in a transaction
#[test]
fn failed_transaction_rolls_back_before_reuse() {
    let mut lease = in_failed_transaction();
    assert!(!lease.start(Operation::Read));
    assert!(!lease.start(Operation::Write));
    assert!(!lease.start(Operation::Begin));
    assert!(lease.start(Operation::Rollback));
    assert_eq!(
        lease.original_boundary(Command::Rollback, Ready::Idle),
        Some(Outcome::RolledBack)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
}

// accept a normal callback rollback only after its idle boundary
#[test]
fn normal_transaction_rollback_returns_idle() {
    let mut lease = in_transaction();
    assert!(lease.start(Operation::Rollback));
    assert_eq!(
        lease.original_boundary(Command::Rollback, Ready::Idle),
        Some(Outcome::RolledBack)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
}

// preserve an unconfirmed commit outcome and retire its session
#[test]
fn failed_or_unobserved_commit_is_never_reused() {
    let mut failed = in_transaction();
    assert!(failed.start(Operation::Commit));
    assert_eq!(
        failed.original_boundary(Command::Error, Ready::FailedTransaction),
        Some(Outcome::CommitUnconfirmed)
    );
    assert_eq!(
        failed.return_decision(),
        ReturnDecision::Retire(RetireReason::CommitOrRollbackFailed)
    );
    assert!(!failed.start(Operation::Read));

    let mut lost = in_transaction();
    assert!(lost.start(Operation::Commit));
    assert_eq!(lost.lose_transport(), Some(Outcome::CommitUnconfirmed));
    assert_eq!(
        lost.return_decision(),
        ReturnDecision::Retire(RetireReason::TransportLost)
    );
    assert!(!lost.start(Operation::Write));
}

// distinguish a server-reported rollback from a successful commit
#[test]
fn commit_can_finish_as_known_rollback() {
    // cover both an open and already failed transaction
    for mut lease in [in_transaction(), in_failed_transaction()] {
        assert!(lease.start(Operation::Commit));
        assert_eq!(
            lease.original_boundary(Command::Rollback, Ready::Idle),
            Some(Outcome::RolledBack)
        );
        assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
    }
}

// retire when transaction cleanup reports failure
#[test]
fn rollback_failure_retires_the_connection() {
    let mut lease = in_failed_transaction();
    assert!(lease.start(Operation::Rollback));
    assert_eq!(
        lease.original_boundary(Command::Error, Ready::FailedTransaction),
        Some(Outcome::Unconfirmed)
    );
    assert_eq!(
        lease.return_decision(),
        ReturnDecision::Retire(RetireReason::CommitOrRollbackFailed)
    );
}

// never lend a connection that may have received a late cancel
#[test]
fn possible_cancel_retires_after_success_or_error() {
    let mut success = Lease::from_confirmed_idle();
    assert!(success.start(Operation::Read));
    assert!(success.mark_cancel_possible());
    assert!(!success.mark_cancel_possible());
    assert_eq!(
        success.original_boundary(Command::Statement, Ready::Idle),
        Some(Outcome::Succeeded)
    );
    assert_eq!(
        success.return_decision(),
        ReturnDecision::Retire(RetireReason::PossiblyCancelled)
    );
    assert!(!success.start(Operation::Read));

    let mut rejected = Lease::from_confirmed_idle();
    assert!(rejected.start(Operation::Write));
    assert!(rejected.mark_cancel_possible());
    assert_eq!(
        rejected.original_boundary(Command::Error, Ready::Idle),
        Some(Outcome::Rejected)
    );
    assert_eq!(
        rejected.return_decision(),
        ReturnDecision::Retire(RetireReason::PossiblyCancelled)
    );
    assert!(!rejected.start(Operation::Read));
}

// retain typed unknown outcomes when observation cannot finish
#[test]
fn transport_loss_and_cleanup_expiry_withhold_retry_evidence() {
    let mut lost_write = Lease::from_confirmed_idle();
    assert!(lost_write.start(Operation::Write));
    assert_eq!(
        lost_write.lose_transport(),
        Some(Outcome::MutationUnconfirmed)
    );
    assert_eq!(
        lost_write.return_decision(),
        ReturnDecision::Retire(RetireReason::TransportLost)
    );
    assert!(!lost_write.start(Operation::Write));

    let mut expired_read = Lease::from_confirmed_idle();
    assert!(expired_read.start(Operation::Read));
    assert_eq!(expired_read.cleanup_expired(), Some(Outcome::Unconfirmed));
    assert_eq!(
        expired_read.return_decision(),
        ReturnDecision::Retire(RetireReason::CleanupExpired)
    );
    assert!(!expired_read.start(Operation::Read));
}

// reject unsolicited and contradictory boundaries without guessing idle
#[test]
fn contradictory_or_unsolicited_boundaries_retire() {
    let mut unsolicited = Lease::from_confirmed_idle();
    assert_eq!(
        unsolicited.original_boundary(Command::Statement, Ready::Idle),
        None
    );
    assert_eq!(
        unsolicited.return_decision(),
        ReturnDecision::Retire(RetireReason::MissingOrContradictoryBoundary)
    );

    let mut contradictory = Lease::from_confirmed_idle();
    assert!(contradictory.start(Operation::Write));
    assert_eq!(
        contradictory.original_boundary(Command::Commit, Ready::Idle),
        Some(Outcome::MutationUnconfirmed)
    );
    assert_eq!(
        contradictory.return_decision(),
        ReturnDecision::Retire(RetireReason::MissingOrContradictoryBoundary)
    );
    assert_eq!(
        contradictory.original_boundary(Command::Statement, Ready::Idle),
        None
    );
    assert_eq!(
        contradictory.return_decision(),
        ReturnDecision::Retire(RetireReason::MissingOrContradictoryBoundary)
    );
}

// sweep every enum combination for the reuse and cancellation invariants
#[test]
fn exhaustive_transitions_never_reuse_without_matching_idle() {
    let mut reuse_count = 0;
    let mut cancelled_count = 0;
    // exercise every confirmed starting state and local operation
    for state in READY_STATES {
        // test each operation independently from the same confirmed state
        for operation in OPERATIONS {
            // test each command and status pair on a fresh lease
            for command in COMMANDS {
                // include all three backend status bytes
                for ready in READY_STATES {
                    let mut lease = in_ready(state);
                    let started = lease.start(operation);
                    assert_eq!(started, operation_allowed(state, operation));
                    // invalid local operations must preserve the confirmed state
                    if !started {
                        assert_ne!(lease.return_decision(), ReturnDecision::DrainOriginal);
                        continue;
                    }
                    let outcome = lease.original_boundary(command, ready);
                    // reuse proves the supplied terminal boundary was idle and recognized
                    if lease.return_decision() == ReturnDecision::Reuse {
                        reuse_count += 1;
                        assert_eq!(ready, Ready::Idle);
                        assert!(outcome.is_some());
                        assert!(is_reusable_boundary(state, operation, command, ready));
                    } else {
                        assert!(!is_reusable_boundary(state, operation, command, ready));
                    }

                    let mut cancelled = in_ready(state);
                    assert_eq!(
                        cancelled.start(operation),
                        operation_allowed(state, operation)
                    );
                    assert!(cancelled.mark_cancel_possible());
                    let _ = cancelled.original_boundary(command, ready);
                    assert_ne!(cancelled.return_decision(), ReturnDecision::Reuse);
                    cancelled_count += 1;
                }
            }
        }
    }
    assert_eq!(reuse_count, 10);
    assert_eq!(cancelled_count, 135);
}
