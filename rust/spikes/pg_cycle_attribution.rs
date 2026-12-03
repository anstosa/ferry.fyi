//! Offline FIFO proof for one owned PostgreSQL operation plus driver bookkeeping.

#[path = "pg_terminal_observation.rs"]
mod wire;
pub use wire::{
    Auxiliary, AuxiliaryObserver, AuxiliaryOutcome, AuxiliaryProgress, AuxiliaryTerminal, Command,
    FrontendCycle, FrontendObserver, FrontendProgress, Lease, Observer, Operation, Outcome, Ready,
    RetireReason, ReturnDecision, StartupAlignment, StartupIngress, Terminal,
};

const PENDING_CAP: usize = 4;

/// Evidence from accepted egress in wire order, with origin independently bound.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dispatch {
    Original { owner: u64 },
    Auxiliary(Auxiliary),
    Unattributed,
}

/// Evidence from one complete, independently validated backend cycle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reply {
    Original(Terminal),
    // only a validated successful helper may assert neutral completion
    Auxiliary { kind: Auxiliary, ready: Ready },
    AuxiliaryError(Auxiliary),
    Unclassified,
}

/// Driver validation of this same complete helper cycle, supplied by the adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuxiliaryValidation {
    DriverValidated,
    Unverified,
}

impl Reply {
    // pair shape evidence with independent validation of the original payloads
    pub fn checked_auxiliary(terminal: AuxiliaryTerminal, validation: AuxiliaryValidation) -> Self {
        match (terminal.outcome(), validation) {
            (AuxiliaryOutcome::Rejected, _) => Self::AuxiliaryError(terminal.kind()),
            (AuxiliaryOutcome::Succeeded, AuxiliaryValidation::DriverValidated) => {
                Self::Auxiliary {
                    kind: terminal.kind(),
                    ready: terminal.ready(),
                }
            }
            (AuxiliaryOutcome::Succeeded, AuxiliaryValidation::Unverified) => Self::Unclassified,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    UnattributedDispatch,
    DifferentOwner,
    DuplicateOriginal,
    PendingCapacity,
    DispatchAfterFence,
    MissingOriginal,
    UnexpectedReply,
    AuxiliaryFailed,
    NonNeutralAuxiliary,
    AlreadyComplete,
}

/// The original result is not interchangeable with the latest auxiliary status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    owner: u64,
    terminal: Terminal,
}

impl Receipt {
    // carry the independently supplied owner identity through handoff
    pub fn owner(self) -> u64 {
        self.owner
    }

    // expose only the original observed command, not a probe result
    pub fn terminal(self) -> Terminal {
        self.terminal
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Pending,
    Complete(Receipt),
}

/// One window starts after startup/probes have drained, on the exact connection
/// already owned by the caller. No packet, ordinal, read, or public future can
/// establish those prerequisites by itself. This type does not implement I/O.
pub struct Window {
    owner: u64,
    last_ready: Ready,
    queue: [Option<Dispatch>; PENDING_CAP],
    head: usize,
    len: usize,
    original_dispatched: bool,
    original_reply: Option<Terminal>,
    sealed: bool,
    completed: bool,
    held: Option<Hold>,
}

impl Window {
    // begin without carrying readiness or unrelated writes across the opening fence
    pub fn new(owner: u64, initial_ready: Ready) -> Self {
        Self {
            owner,
            last_ready: initial_ready,
            queue: [None; PENDING_CAP],
            head: 0,
            len: 0,
            original_dispatched: false,
            original_reply: None,
            sealed: false,
            completed: false,
            held: None,
        }
    }

    // keep a failure sticky so a later response cannot repair missing attribution
    fn fail<T>(&mut self, reason: Hold) -> Result<T, Hold> {
        self.held = Some(reason);
        Err(reason)
    }

    // reject any observation after the one accepted receipt or first hold
    fn active(&self) -> Result<(), Hold> {
        match self.held {
            Some(reason) => Err(reason),
            None if self.completed => Err(Hold::AlreadyComplete),
            None => Ok(()),
        }
    }

    // queue only complete accepted egress cycles, before correlating any reply
    pub fn dispatched(&mut self, event: Dispatch) -> Result<(), Hold> {
        self.active()?;
        // a sealed egress window must reject even known bookkeeping writes
        if self.sealed {
            return self.fail(Hold::DispatchAfterFence);
        }
        match event {
            Dispatch::Unattributed => return self.fail(Hold::UnattributedDispatch),
            Dispatch::Original { owner } if owner != self.owner => {
                return self.fail(Hold::DifferentOwner);
            }
            Dispatch::Original { .. } if self.original_dispatched => {
                return self.fail(Hold::DuplicateOriginal);
            }
            Dispatch::Original { .. } | Dispatch::Auxiliary(_) => {}
        }
        // overflow is loss of complete evidence, not a reason to drop an old slot
        if self.len == PENDING_CAP {
            return self.fail(Hold::PendingCapacity);
        }
        self.queue[(self.head + self.len) % PENDING_CAP] = Some(event);
        self.len += 1;
        self.original_dispatched |= matches!(event, Dispatch::Original { .. });
        Ok(())
    }

    // consume exactly the head cycle and never seek ahead for a more convenient match
    pub fn replied(&mut self, event: Reply) -> Result<(), Hold> {
        self.active()?;
        match (self.queue[self.head], event) {
            (Some(Dispatch::Original { .. }), Reply::Original(terminal)) => {
                self.original_reply = Some(terminal);
                self.last_ready = terminal.ready;
            }
            (Some(Dispatch::Auxiliary(expected)), Reply::Auxiliary { kind, ready })
                if expected == kind =>
            {
                // a helper that changes state cannot certify the original scope
                if ready != self.last_ready {
                    return self.fail(Hold::NonNeutralAuxiliary);
                }
            }
            (Some(Dispatch::Auxiliary(expected)), Reply::AuxiliaryError(kind))
                if expected == kind =>
            {
                return self.fail(Hold::AuxiliaryFailed);
            }
            _ => return self.fail(Hold::UnexpectedReply),
        }
        self.queue[self.head] = None;
        self.head = (self.head + 1) % PENDING_CAP;
        self.len -= 1;
        Ok(())
    }

    // record a closure already established by the exact external writer owner
    // calling this from a flush or result alone can release a premature receipt
    pub fn seal_egress(&mut self) -> Result<(), Hold> {
        self.active()?;
        // an empty query or probe by itself cannot seal a legitimate original
        if !self.original_dispatched {
            return self.fail(Hold::MissingOriginal);
        }
        self.sealed = true;
        Ok(())
    }

    // hand off once and only after both the proven write fence and receive drain
    pub fn finish(&mut self) -> Result<Progress, Hold> {
        self.active()?;
        // async ordering permits completion of the original before its helpers drain
        if !self.sealed || self.len != 0 {
            return Ok(Progress::Pending);
        }
        let Some(terminal) = self.original_reply.take() else {
            return self.fail(Hold::MissingOriginal);
        };
        self.completed = true;
        Ok(Progress::Complete(Receipt {
            owner: self.owner,
            terminal,
        }))
    }
}

#[cfg(test)]
#[path = "pg_cycle_attribution_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "pg_auxiliary_observation_tests.rs"]
mod auxiliary_tests;

#[cfg(test)]
#[path = "pg_frontend_observation_tests.rs"]
mod frontend_tests;
