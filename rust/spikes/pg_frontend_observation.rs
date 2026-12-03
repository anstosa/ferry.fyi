//! offline shape evidence for one aligned frontend cycle

use super::framing::{self, Frame, Hold, Scanner, Shape};

/// wire shape without sender or fence authority
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrontendCycle {
    BindExecute,
    PrepareDescribe,
    StatementClose,
    SyncProbe,
    EmptyProbe,
}

/// completion leaves trailing bytes with the caller
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrontendProgress {
    NeedMore,
    Complete {
        cycle: FrontendCycle,
        consumed: usize,
    },
}

#[derive(Clone, Copy)]
enum Next {
    Start,
    Execute,
    Describe,
    Sync(FrontendCycle),
}

#[derive(Clone, Copy)]
enum Body {
    Bind,
    Execute,
    Parse,
    Describe,
    Close,
    EmptyQuery,
    Complete(FrontendCycle),
}

impl Shape for Next {
    type Body = Body;
    type Proof = FrontendCycle;

    // bound capture to control fields and keep bind values and SQL opaque
    fn header(&self, tag: u8, payload: usize) -> Result<Frame<Body>, Hold> {
        let (kind, capture) = match (*self, tag, payload) {
            (Self::Start, b'B', 8..) => (Body::Bind, 0),
            (Self::Start, b'P', 4..) => (Body::Parse, 0),
            (Self::Start, b'C', 2..) => (Body::Close, 1),
            (Self::Start, b'S', 0) => (Body::Complete(FrontendCycle::SyncProbe), 0),
            (Self::Start, b'Q', 1) => (Body::EmptyQuery, 1),
            (Self::Execute, b'E', 5) => (Body::Execute, 5),
            (Self::Describe, b'D', 2..) => (Body::Describe, 1),
            (Self::Sync(cycle), b'S', 0) => (Body::Complete(cycle), 0),
            (Self::Start, b'B' | b'P' | b'C' | b'S', _)
            | (Self::Start, b'Q', 0)
            | (Self::Execute, b'E', _)
            | (Self::Describe, b'D', _)
            | (Self::Sync(_), b'S', _) => return Err(Hold::FrameLength),
            _ => return Err(Hold::UnsupportedMessage),
        };
        Ok(Frame { kind, capture })
    }

    // require the complete ordered cycle without retaining names, SQL, or parameters
    fn body(&mut self, kind: Body, prefix: &[u8]) -> Result<Option<FrontendCycle>, Hold> {
        *self = match kind {
            Body::Bind => Self::Execute,
            Body::Parse => Self::Describe,
            Body::Execute if prefix == [0; 5] => Self::Sync(FrontendCycle::BindExecute),
            Body::Describe if prefix == b"S" => Self::Sync(FrontendCycle::PrepareDescribe),
            Body::Close if prefix == b"S" => Self::Sync(FrontendCycle::StatementClose),
            Body::EmptyQuery if prefix == b"\0" => return Ok(Some(FrontendCycle::EmptyProbe)),
            Body::Complete(cycle) => return Ok(Some(cycle)),
            _ => return Err(Hold::UnsupportedMessage),
        };
        Ok(None)
    }
}

/// observe accepted plaintext at an aligned post-startup boundary without
/// validating full payloads, matching names or proving dispatch ownership
pub struct FrontendObserver {
    scanner: Scanner<Body>,
    next: Next,
}

impl FrontendObserver {
    // start at a cycle boundary established by the caller
    pub fn new() -> Self {
        Self {
            scanner: Scanner::new(),
            next: Next::Start,
        }
    }

    // describe only the first complete shape in bytes accepted by the writer
    pub fn observe(&mut self, chunk: &[u8]) -> Result<FrontendProgress, Hold> {
        match self.scanner.observe(&mut self.next, chunk)? {
            framing::Progress::NeedMore => Ok(FrontendProgress::NeedMore),
            framing::Progress::Complete { proof, consumed } => Ok(FrontendProgress::Complete {
                cycle: proof,
                consumed,
            }),
        }
    }
}

impl Default for FrontendObserver {
    // default to a fresh single-use observer
    fn default() -> Self {
        Self::new()
    }
}
