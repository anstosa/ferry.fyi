//! P3 reuse decisions for one exclusive, non-pipelined PostgreSQL lease.

/// The matching backend ReadyForQuery transaction state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ready {
    Idle,
    Transaction,
    FailedTransaction,
}

/// One trusted, single-statement operation, not arbitrary multi-statement SQL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Read,
    Write,
    Begin,
    Commit,
    Rollback,
}

/// The adapter's effective original command evidence, never a local result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Statement,
    Begin,
    Commit,
    Rollback,
    Error,
}

/// Outcomes are evidence, never permission to retry a mutation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Succeeded,
    Rejected,
    Committed,
    RolledBack,
    CommitUnconfirmed,
    MutationUnconfirmed,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetireReason {
    PossiblyCancelled,
    MissingOrContradictoryBoundary,
    CommitOrRollbackFailed,
    TransportLost,
    CleanupExpired,
}

/// Pool handoff is independent of the original SQL outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReturnDecision {
    Reuse,
    DrainOriginal,
    RollbackFirst,
    Retire(RetireReason),
}

#[derive(Clone, Copy)]
struct Flight {
    started_in: Ready,
    operation: Operation,
    possibly_cancelled: bool,
}

impl Flight {
    // avoid inferring success or replayability from loss of observation
    fn unconfirmed(self) -> Outcome {
        match self.operation {
            Operation::Commit => Outcome::CommitUnconfirmed,
            Operation::Write => Outcome::MutationUnconfirmed,
            _ => Outcome::Unconfirmed,
        }
    }

    // accept only the original command evidence paired with its terminal boundary
    fn terminal(self, command: Command, ready: Ready) -> Option<Outcome> {
        use Command as C;
        use Operation as O;
        use Ready as R;
        match (self.started_in, self.operation, command, ready) {
            (R::Idle, O::Read | O::Write, C::Statement, R::Idle)
            | (R::Transaction, O::Read | O::Write, C::Statement, R::Transaction)
            | (R::Idle, O::Begin, C::Begin, R::Transaction) => Some(Outcome::Succeeded),
            (R::Idle, O::Read | O::Write | O::Begin, C::Error, R::Idle)
            | (R::Transaction, O::Read | O::Write, C::Error, R::FailedTransaction) => {
                Some(Outcome::Rejected)
            }
            (R::Transaction, O::Commit, C::Commit, R::Idle) => Some(Outcome::Committed),
            // PostgreSQL can resolve an attempted COMMIT as a rollback
            (_, O::Commit | O::Rollback, C::Rollback, R::Idle) => Some(Outcome::RolledBack),
            // failed transaction cleanup is terminal for this lease, even with a status byte
            (_, O::Commit | O::Rollback, C::Error, _) => Some(self.unconfirmed()),
            _ => None,
        }
    }
}

enum Phase {
    Ready(Ready),
    Active(Flight),
    Retired(RetireReason),
}

/// Requires one owner, no pipeline, and adapter evidence correlated to the original
/// request. It does not send SQL, cancel, measure time, or drive the wire.
pub struct Lease {
    phase: Phase,
}

impl Lease {
    // construct only from already confirmed idle startup or pool state
    pub fn from_confirmed_idle() -> Self {
        Self {
            phase: Phase::Ready(Ready::Idle),
        }
    }

    // hold exclusivity until the original request has washed through the protocol
    pub fn start(&mut self, operation: Operation) -> bool {
        let Phase::Ready(started_in) = self.phase else {
            return false;
        };
        let allowed = match started_in {
            Ready::Idle => matches!(
                operation,
                Operation::Read | Operation::Write | Operation::Begin
            ),
            Ready::Transaction => !matches!(operation, Operation::Begin),
            Ready::FailedTransaction => {
                matches!(operation, Operation::Commit | Operation::Rollback)
            }
        };
        // an invalid local operation must not create an in-flight command
        if !allowed {
            return false;
        }
        self.phase = Phase::Active(Flight {
            started_in,
            operation,
            possibly_cancelled: false,
        });
        true
    }

    // record possible external cancellation before handing work to its transport
    pub fn mark_cancel_possible(&mut self) -> bool {
        let Phase::Active(flight) = &mut self.phase else {
            return false;
        };
        // repeated or late local requests cannot issue a second cancel
        if flight.possibly_cancelled {
            return false;
        }
        flight.possibly_cancelled = true;
        true
    }

    // a promise deadline, socket state, or cancel send result never calls this method
    pub fn original_boundary(&mut self, command: Command, ready: Ready) -> Option<Outcome> {
        let Phase::Active(flight) = self.phase else {
            // an unexpected cycle on an owned usable connection is not evidence of idle
            if !matches!(self.phase, Phase::Retired(_)) {
                self.phase = Phase::Retired(RetireReason::MissingOrContradictoryBoundary);
            }
            return None;
        };
        let Some(outcome) = flight.terminal(command, ready) else {
            self.phase = Phase::Retired(RetireReason::MissingOrContradictoryBoundary);
            return Some(flight.unconfirmed());
        };
        self.phase = match outcome {
            Outcome::CommitUnconfirmed | Outcome::Unconfirmed => {
                Phase::Retired(RetireReason::CommitOrRollbackFailed)
            }
            _ if flight.possibly_cancelled => Phase::Retired(RetireReason::PossiblyCancelled),
            _ => Phase::Ready(ready),
        };
        Some(outcome)
    }

    // an unavailable terminal boundary permanently removes this session from reuse
    pub fn lose_transport(&mut self) -> Option<Outcome> {
        self.retire(RetireReason::TransportLost)
    }

    // accept an already established cleanup deadline, never add a query timeout here
    pub fn cleanup_expired(&mut self) -> Option<Outcome> {
        self.retire(RetireReason::CleanupExpired)
    }

    // preserve the first retirement reason and withhold any result never observed
    fn retire(&mut self, reason: RetireReason) -> Option<Outcome> {
        match self.phase {
            Phase::Ready(_) => {
                self.phase = Phase::Retired(reason);
                None
            }
            Phase::Active(flight) => {
                self.phase = Phase::Retired(reason);
                Some(flight.unconfirmed())
            }
            Phase::Retired(_) => None,
        }
    }

    // abandoning the waiter does not change ownership or create protocol evidence
    pub fn return_decision(&self) -> ReturnDecision {
        match self.phase {
            Phase::Ready(Ready::Idle) => ReturnDecision::Reuse,
            Phase::Ready(Ready::Transaction | Ready::FailedTransaction) => {
                ReturnDecision::RollbackFirst
            }
            Phase::Active(_) => ReturnDecision::DrainOriginal,
            Phase::Retired(reason) => ReturnDecision::Retire(reason),
        }
    }
}

#[cfg(test)]
#[path = "pg_session_return_tests.rs"]
mod tests;
