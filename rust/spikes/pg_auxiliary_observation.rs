//! Observe one already-attributed helper cycle, never an application response.

use super::Ready;
use super::framing::{self, Frame, Hold, Scanner, Shape, asynchronous, ready};

/// A helper kind must be established from the original egress separately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Auxiliary {
    Prepare,
    CloseStatement,
    SyncProbe,
    EmptyProbe,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuxiliaryOutcome {
    Succeeded,
    Rejected,
}

/// A helper receipt cannot be returned as an original command result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuxiliaryTerminal {
    kind: Auxiliary,
    ready: Ready,
    outcome: AuxiliaryOutcome,
}

impl AuxiliaryTerminal {
    // retain the externally correlated helper kind
    pub fn kind(self) -> Auxiliary {
        self.kind
    }

    // preserve the exact observed transaction state
    pub fn ready(self) -> Ready {
        self.ready
    }

    // report errors without carrying private diagnostic payloads
    pub fn outcome(self) -> AuxiliaryOutcome {
        self.outcome
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuxiliaryProgress {
    NeedMore,
    Complete {
        terminal: AuxiliaryTerminal,
        consumed: usize,
    },
}

#[derive(Clone, Copy)]
enum Stage {
    ParseComplete,
    Parameters,
    Description,
    Acknowledgement(u8),
    Ready,
    Rejected,
}

#[derive(Clone, Copy)]
enum Body {
    Skip,
    Advance(Stage),
    Parameters(u16),
    Error,
    Ready,
}

struct Helper {
    kind: Auxiliary,
    stage: Stage,
}

impl Shape for Helper {
    type Body = Body;
    type Proof = AuxiliaryTerminal;

    // accept one expected acknowledgement or a complete original error
    fn header(&self, tag: u8, payload: usize) -> Result<Frame<Body>, Hold> {
        let (kind, capture) = match tag {
            _ if asynchronous(tag) => (Body::Skip, 0),
            b'E' => {
                // an error must have a body and can only terminate once
                if payload == 0 {
                    return Err(Hold::FrameLength);
                }
                if matches!(self.stage, Stage::Rejected) {
                    return Err(Hold::ConflictingResults);
                }
                (Body::Error, 0)
            }
            b'Z' => {
                // a ready byte cannot fill in a missing helper acknowledgement
                if payload != 1 {
                    return Err(Hold::FrameLength);
                }
                if !matches!(self.stage, Stage::Ready | Stage::Rejected) {
                    return Err(Hold::MissingAuxiliaryEvidence);
                }
                (Body::Ready, 1)
            }
            _ => match (self.stage, tag) {
                (Stage::ParseComplete, b'1') => (empty_ack(payload, Stage::Parameters)?, 0),
                (Stage::Parameters, b't') => (Body::Parameters(parameter_count(payload)?), 2),
                (Stage::Description, b'T') if payload >= 2 => (Body::Advance(Stage::Ready), 0),
                (Stage::Description, b'T') => return Err(Hold::FrameLength),
                (Stage::Description, b'n') => (empty_ack(payload, Stage::Ready)?, 0),
                (Stage::Acknowledgement(expected), actual) if expected == actual => {
                    (empty_ack(payload, Stage::Ready)?, 0)
                }
                _ => return Err(Hold::UnexpectedAuxiliaryMessage),
            },
        };
        Ok(Frame { kind, capture })
    }

    // advance shape only after the complete frame, including skipped bytes
    fn body(&mut self, kind: Body, prefix: &[u8]) -> Result<Option<AuxiliaryTerminal>, Hold> {
        match kind {
            Body::Skip => {}
            Body::Advance(stage) => self.stage = stage,
            Body::Parameters(expected) => {
                let prefix: [u8; 2] = prefix.try_into().map_err(|_| Hold::FrameLength)?;
                // check the count without receiving any of the parameter OIDs
                if u16::from_be_bytes(prefix) != expected {
                    return Err(Hold::FrameLength);
                }
                self.stage = Stage::Description;
            }
            Body::Error => self.stage = Stage::Rejected,
            Body::Ready => {
                let outcome = match self.stage {
                    Stage::Ready => AuxiliaryOutcome::Succeeded,
                    Stage::Rejected => AuxiliaryOutcome::Rejected,
                    _ => return Err(Hold::MissingAuxiliaryEvidence),
                };
                return Ok(Some(AuxiliaryTerminal {
                    kind: self.kind,
                    ready: ready(prefix)?,
                    outcome,
                }));
            }
        }
        Ok(None)
    }
}

/// Observes only shape, not stock-driver payload validation or request ownership.
pub struct AuxiliaryObserver {
    scanner: Scanner<Body>,
    helper: Helper,
}

impl AuxiliaryObserver {
    // select the expected response grammar from known egress provenance
    pub fn new(kind: Auxiliary) -> Self {
        let stage = match kind {
            Auxiliary::Prepare => Stage::ParseComplete,
            Auxiliary::CloseStatement => Stage::Acknowledgement(b'3'),
            Auxiliary::SyncProbe => Stage::Ready,
            Auxiliary::EmptyProbe => Stage::Acknowledgement(b'I'),
        };
        Self {
            scanner: Scanner::new(),
            helper: Helper { kind, stage },
        }
    }

    // never emit a helper receipt until its own exact ready frame completes
    pub fn observe(&mut self, chunk: &[u8]) -> Result<AuxiliaryProgress, Hold> {
        match self.scanner.observe(&mut self.helper, chunk)? {
            framing::Progress::NeedMore => Ok(AuxiliaryProgress::NeedMore),
            framing::Progress::Complete { proof, consumed } => Ok(AuxiliaryProgress::Complete {
                terminal: proof,
                consumed,
            }),
        }
    }
}

// constrain a protocol acknowledgement to its exact empty body
fn empty_ack(payload: usize, next: Stage) -> Result<Body, Hold> {
    // reject a different message shape before inspecting subsequent bytes
    if payload != 0 {
        return Err(Hold::FrameLength);
    }
    Ok(Body::Advance(next))
}

// validate the fixed-width parameter description size without allocating
fn parameter_count(payload: usize) -> Result<u16, Hold> {
    let number_bytes = payload.checked_sub(2).ok_or(Hold::FrameLength)?;
    // only a complete sequence of four-byte identifiers can follow the count
    if !number_bytes.is_multiple_of(4) {
        return Err(Hold::FrameLength);
    }
    u16::try_from(number_bytes / 4).map_err(|_| Hold::FrameLength)
}
