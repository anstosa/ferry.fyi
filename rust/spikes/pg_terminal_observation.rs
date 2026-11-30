//! Shared wire framing and offline observation of PostgreSQL command cycles.

#[path = "pg_session_return.rs"]
mod session;
pub use session::{Command, Lease, Operation, Outcome, Ready, RetireReason, ReturnDecision};

#[path = "pg_cycle_framing.rs"]
mod framing;
pub use framing::Hold;
use framing::{CAPTURE_LIMIT, Frame, Scanner, Shape, asynchronous, ready};

#[path = "pg_auxiliary_observation.rs"]
mod auxiliary;
pub use auxiliary::{
    Auxiliary, AuxiliaryObserver, AuxiliaryOutcome, AuxiliaryProgress, AuxiliaryTerminal,
};

#[path = "pg_frontend_observation.rs"]
mod frontend;
pub use frontend::{FrontendCycle, FrontendObserver, FrontendProgress};

#[path = "pg_startup_ingress.rs"]
mod startup;
pub use startup::{StartupAlignment, StartupIngress};

/// Effective command evidence and its original ReadyForQuery status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Terminal {
    pub command: Command,
    pub ready: Ready,
}

/// A complete receipt marks where the current cycle ends in this offered slice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    NeedMore,
    Complete { terminal: Terminal, consumed: usize },
}

#[derive(Clone, Copy)]
enum Body {
    Skip,
    Command,
    Error,
    Ready,
}

struct Original {
    result: Option<Command>,
}

impl Shape for Original {
    type Body = Body;
    type Proof = Terminal;

    // keep the original-cycle grammar distinct from auxiliary acknowledgements
    fn header(&self, tag: u8, payload: usize) -> Result<Frame<Body>, Hold> {
        let (kind, capture) = match tag {
            b'C' if (1..=CAPTURE_LIMIT).contains(&payload) => (Body::Command, payload),
            b'E' if payload != 0 => (Body::Error, 0),
            b'Z' if payload == 1 => (Body::Ready, 1),
            b'D' | b'T' => (Body::Skip, 0),
            b'2' | b'n' if payload == 0 => (Body::Skip, 0),
            b'C' | b'E' | b'Z' | b'2' | b'n' => return Err(Hold::FrameLength),
            _ if asynchronous(tag) => (Body::Skip, 0),
            _ => return Err(Hold::UnsupportedMessage),
        };
        // only unsolicited metadata may follow the result before the terminal state
        if matches!(kind, Body::Skip) && !asynchronous(tag) && self.result.is_some() {
            return Err(Hold::ConflictingResults);
        }
        Ok(Frame { kind, capture })
    }

    // track the effective result without turning early success into a receipt
    fn body(&mut self, kind: Body, prefix: &[u8]) -> Result<Option<Terminal>, Hold> {
        match kind {
            Body::Skip => {}
            Body::Command => {
                // a second completion is outside the one-command scope
                if self.result.is_some() {
                    return Err(Hold::ConflictingResults);
                }
                self.result = Some(command(prefix)?);
            }
            Body::Error => {
                // a deferred execution error can supersede a command tag before Ready
                if self.result == Some(Command::Error) {
                    return Err(Hold::ConflictingResults);
                }
                self.result = Some(Command::Error);
            }
            Body::Ready => {
                let command = self.result.ok_or(Hold::MissingCommand)?;
                return Ok(Some(Terminal {
                    command,
                    ready: ready(prefix)?,
                }));
            }
        }
        Ok(None)
    }
}

/// The caller must already own one aligned, original, non-pipelined command cycle.
/// This observer does not validate unrelated message payloads or associate bytes
/// with a request. The stock driver's separate parser still decides wire validity.
pub struct Observer {
    scanner: Scanner<Body>,
    original: Original,
}

impl Observer {
    // start after startup, at the header of the selected original cycle
    pub fn new() -> Self {
        Self {
            scanner: Scanner::new(),
            original: Original { result: None },
        }
    }

    // inspect plaintext without modifying it or advancing the driver's buffer
    pub fn observe(&mut self, chunk: &[u8]) -> Result<Progress, Hold> {
        match self.scanner.observe(&mut self.original, chunk)? {
            framing::Progress::NeedMore => Ok(Progress::NeedMore),
            framing::Progress::Complete { proof, consumed } => Ok(Progress::Complete {
                terminal: proof,
                consumed,
            }),
        }
    }
}

impl Default for Observer {
    // every observer is intentionally single-use
    fn default() -> Self {
        Self::new()
    }
}

// classify the exact control tags and a small set of trusted DML result forms
fn command(body: &[u8]) -> Result<Command, Hold> {
    let tag = body.strip_suffix(&[0]).ok_or(Hold::UnsupportedCommand)?;
    match tag {
        b"BEGIN" => Ok(Command::Begin),
        b"COMMIT" => Ok(Command::Commit),
        b"ROLLBACK" => Ok(Command::Rollback),
        _ => {
            let counts = [
                b"SELECT ".as_slice(),
                b"INSERT 0 ",
                b"UPDATE ",
                b"DELETE ",
                b"MERGE ",
            ];
            // the row count is not copied out or used as completion proof
            if counts.iter().any(|prefix| {
                tag.strip_prefix(*prefix)
                    .is_some_and(|rows| !rows.is_empty() && rows.iter().all(u8::is_ascii_digit))
            }) {
                Ok(Command::Statement)
            } else {
                Err(Hold::UnsupportedCommand)
            }
        }
    }
}

#[cfg(test)]
#[path = "pg_terminal_observation_tests.rs"]
mod tests;
