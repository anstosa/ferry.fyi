//! One bounded scanner for PostgreSQL frame evidence, not the driver's parser.

use super::Ready;

const HEADER: usize = 5;
pub(super) const CAPTURE_LIMIT: usize = 64;

/// Unsupported or incomplete observations never stand in for driver evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    FrameLength,
    UnsupportedMessage,
    UnsupportedCommand,
    UnsupportedStatus,
    ConflictingResults,
    MissingCommand,
    AlreadyComplete,
    UnexpectedAuxiliaryMessage,
    MissingAuxiliaryEvidence,
    StartupNotAuthenticated,
    StartupNotIdle,
    StartupRejected,
    StreamOffsetOverflow,
}

pub(super) struct Frame<B> {
    pub kind: B,
    pub capture: usize,
}

pub(super) trait Shape {
    type Body: Copy;
    type Proof;

    // decide how much of this body must be copied for shape evidence
    fn header(&self, tag: u8, payload: usize) -> Result<Frame<Self::Body>, Hold>;
    // finish a body only once even when it is empty or fragmented
    fn body(&mut self, kind: Self::Body, prefix: &[u8]) -> Result<Option<Self::Proof>, Hold>;
}

pub(super) enum Progress<P> {
    NeedMore,
    Complete { proof: P, consumed: usize },
}

#[derive(Clone, Copy)]
enum Phase<B> {
    Header(usize),
    Body {
        kind: B,
        left: usize,
        copied: usize,
        capture: usize,
    },
    Complete,
    Held(Hold),
}

pub(super) struct Scanner<B> {
    phase: Phase<B>,
    header: [u8; HEADER],
    scratch: [u8; CAPTURE_LIMIT],
}

impl<B: Copy> Scanner<B> {
    // begin at the header of a single externally aligned cycle
    pub fn new() -> Self {
        Self {
            phase: Phase::Header(0),
            header: [0; HEADER],
            scratch: [0; CAPTURE_LIMIT],
        }
    }

    // distinguish a clean frame boundary from a partial header or body
    pub fn at_frame_boundary(&self) -> bool {
        matches!(self.phase, Phase::Header(0))
    }

    // stop at the exact terminal byte and never seek a new header after a hold
    pub fn observe<S: Shape<Body = B>>(
        &mut self,
        shape: &mut S,
        chunk: &[u8],
    ) -> Result<Progress<S::Proof>, Hold> {
        match self.phase {
            Phase::Complete => return Err(Hold::AlreadyComplete),
            Phase::Held(reason) => return Err(reason),
            _ => {}
        }
        let progress = self.scan(shape, chunk);
        // a missing boundary cannot be repaired by scanning new input
        if let Err(reason) = progress {
            self.phase = Phase::Held(reason);
        }
        progress
    }

    // advance slices over all payload bytes but copy only the declared prefix
    fn scan<S: Shape<Body = B>>(
        &mut self,
        shape: &mut S,
        chunk: &[u8],
    ) -> Result<Progress<S::Proof>, Hold> {
        let mut used = 0;
        // finish each frame before interpreting the next one
        while used < chunk.len() {
            let proof = match self.phase {
                Phase::Header(filled) => {
                    let n = (HEADER - filled).min(chunk.len() - used);
                    self.header[filled..filled + n].copy_from_slice(&chunk[used..used + n]);
                    used += n;
                    // a partial header supplies no body length
                    if filled + n != HEADER {
                        self.phase = Phase::Header(filled + n);
                        continue;
                    }
                    let [tag, a, b, c, d] = self.header;
                    let length = u32::from_be_bytes([a, b, c, d]);
                    // the signed wire length includes its own four bytes
                    if !(4..=i32::MAX as u32).contains(&length) {
                        return Err(Hold::FrameLength);
                    }
                    let left = (length - 4) as usize;
                    let Frame { kind, capture } = shape.header(tag, left)?;
                    // never let a shape grow scratch or capture the next frame
                    if capture > left || capture > CAPTURE_LIMIT {
                        return Err(Hold::FrameLength);
                    }
                    // zero-body acknowledgements finish at the last header byte
                    if left == 0 {
                        shape.body(kind, &[])?
                    } else {
                        self.phase = Phase::Body {
                            kind,
                            left,
                            copied: 0,
                            capture,
                        };
                        continue;
                    }
                }
                Phase::Body {
                    kind,
                    left,
                    copied,
                    capture,
                } => {
                    let n = left.min(chunk.len() - used);
                    let take = n.min(capture - copied);
                    // skip everything outside the metadata prefix
                    if take != 0 {
                        self.scratch[copied..copied + take]
                            .copy_from_slice(&chunk[used..used + take]);
                    }
                    let copied = copied + take;
                    used += n;
                    // even skipped payloads must arrive before this frame completes
                    if left != n {
                        self.phase = Phase::Body {
                            kind,
                            left: left - n,
                            copied,
                            capture,
                        };
                        continue;
                    }
                    shape.body(kind, &self.scratch[..copied])?
                }
                Phase::Complete | Phase::Held(_) => unreachable!("scanner owns an active cycle"),
            };
            // leave already-read trailing bytes for their original owner
            if let Some(proof) = proof {
                self.phase = Phase::Complete;
                return Ok(Progress::Complete {
                    proof,
                    consumed: used,
                });
            }
            self.phase = Phase::Header(0);
        }
        Ok(Progress::NeedMore)
    }
}

// distinguish unsolicited metadata from request completion
pub(super) fn asynchronous(tag: u8) -> bool {
    matches!(tag, b'N' | b'A' | b'S')
}

// decode only the exact backend status values, without inventing idle
pub(super) fn ready(prefix: &[u8]) -> Result<Ready, Hold> {
    match prefix {
        b"I" => Ok(Ready::Idle),
        b"T" => Ok(Ready::Transaction),
        b"E" => Ok(Ready::FailedTransaction),
        _ => Err(Hold::UnsupportedStatus),
    }
}
