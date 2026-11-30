//! Track plaintext receive framing before the first attributed operation.

use std::convert::Infallible;

use super::Ready;
use super::framing::{Frame, Hold, Progress, Scanner, Shape, ready};

#[derive(Clone, Copy)]
enum Stage {
    Authenticating,
    Starting,
    AsyncTail,
}

#[derive(Clone, Copy)]
enum Body {
    Skip,
    AuthCode { exact_width: bool },
    Ready,
}

struct BeforeOperation {
    stage: Stage,
}

impl Shape for BeforeOperation {
    type Body = Body;
    type Proof = Infallible;

    // admit only startup frames followed by unsolicited metadata
    fn header(&self, tag: u8, payload: usize) -> Result<Frame<Body>, Hold> {
        let (kind, capture) = match (self.stage, tag) {
            (Stage::Authenticating | Stage::Starting, b'E') => {
                return Err(Hold::StartupRejected);
            }
            (Stage::Authenticating, b'R') if payload >= 4 => (
                Body::AuthCode {
                    exact_width: payload == 4,
                },
                4,
            ),
            (Stage::Authenticating, b'Z') => return Err(Hold::StartupNotAuthenticated),
            (Stage::Starting, b'Z') if payload == 1 => (Body::Ready, 1),
            (Stage::Starting, b'K') if payload == 8 => (Body::Skip, 0),
            (Stage::Starting | Stage::AsyncTail, b'S') if payload >= 2 => (Body::Skip, 0),
            (Stage::Starting | Stage::AsyncTail, b'N') if payload >= 1 => (Body::Skip, 0),
            (Stage::AsyncTail, b'A') if payload >= 6 => (Body::Skip, 0),
            (Stage::Authenticating, b'R')
            | (Stage::Starting, b'Z' | b'K' | b'S' | b'N')
            | (Stage::AsyncTail, b'A' | b'S' | b'N') => return Err(Hold::FrameLength),
            _ => return Err(Hold::UnsupportedMessage),
        };
        Ok(Frame { kind, capture })
    }

    // inspect only the authentication code and the initial transaction status
    fn body(&mut self, kind: Body, prefix: &[u8]) -> Result<Option<Infallible>, Hold> {
        match kind {
            Body::AuthCode { exact_width } if prefix == [0; 4] => {
                // AuthenticationOk cannot carry challenge payload
                if !exact_width {
                    return Err(Hold::FrameLength);
                }
                self.stage = Stage::Starting;
            }
            Body::Ready => {
                // startup does not establish an owned open transaction
                if ready(prefix)? != Ready::Idle {
                    return Err(Hold::StartupNotIdle);
                }
                self.stage = Stage::AsyncTail;
            }
            Body::Skip | Body::AuthCode { .. } => {}
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
enum Status {
    Observing(u64),
    HandedOff,
    Held(Hold),
}

/// Position of the next plaintext byte, relative to the first tagged startup reply.
/// This is not a stock-driver drain, session lease, or proof of request ownership.
#[derive(Debug, Eq, PartialEq)]
pub struct StartupAlignment(u64);

impl StartupAlignment {
    // expose only the byte ordinal of the synchronized handoff
    pub fn offset(&self) -> u64 {
        self.0
    }
}

/// Side-band scanner for a contiguous stream from its first tagged backend byte.
/// Do not supply SSLRequest replies, ciphertext, frontend bytes or replayed reads.
pub struct StartupIngress {
    scanner: Scanner<Body>,
    shape: BeforeOperation,
    status: Status,
}

impl StartupIngress {
    // start before reading any tagged startup reply on this connection
    pub fn new() -> Self {
        Self {
            scanner: Scanner::new(),
            shape: BeforeOperation {
                stage: Stage::Authenticating,
            },
            status: Status::Observing(0),
        }
    }

    /// Feed the entire newly read plaintext slice in order, including startup read-ahead.
    pub fn observe(&mut self, bytes: &[u8]) -> Result<(), Hold> {
        let offset = self.position()?;
        let next = u64::try_from(bytes.len())
            .ok()
            .and_then(|count| offset.checked_add(count));
        let scanned = match next {
            Some(next) => match self.scanner.observe(&mut self.shape, bytes) {
                Ok(Progress::NeedMore) => Ok(next),
                Ok(Progress::Complete { proof, .. }) => match proof {},
                Err(reason) => Err(reason),
            },
            None => Err(Hold::StreamOffsetOverflow),
        };
        match scanned {
            Ok(next) => {
                self.status = Status::Observing(next);
                Ok(())
            }
            Err(reason) => {
                self.status = Status::Held(reason);
                Err(reason)
            }
        }
    }

    /// Hand off once after all offered bytes form complete frames and startup is idle.
    /// The caller must synchronize this with the same stream's reader and next observer.
    pub fn take_alignment(&mut self) -> Result<Option<StartupAlignment>, Hold> {
        let offset = self.position()?;
        // wait for both startup and any partly read asynchronous frame
        if !matches!(self.shape.stage, Stage::AsyncTail) || !self.scanner.at_frame_boundary() {
            return Ok(None);
        }
        self.status = Status::HandedOff;
        Ok(Some(StartupAlignment(offset)))
    }

    // preserve the first hold and forbid further use after handoff
    fn position(&self) -> Result<u64, Hold> {
        match self.status {
            Status::Observing(offset) => Ok(offset),
            Status::HandedOff => Err(Hold::AlreadyComplete),
            Status::Held(reason) => Err(reason),
        }
    }
}

impl Default for StartupIngress {
    // default to the first tagged reply without any inferred alignment
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "pg_startup_ingress_tests.rs"]
mod tests;
