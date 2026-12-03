//! Offline shape evidence from the exact prefix accepted by a supplied writer.
//!
//! The caller must already own an aligned, post-startup plaintext stream. A
//! completion is not sender attribution, a write fence, or peer receipt.

#![forbid(unsafe_code)]

use std::io::{self, ErrorKind, IoSlice};
use std::task::Poll;

pub use pg_cycle_wire::{FrontendCycle, Hold as ShapeHold};
use pg_cycle_wire::{FrontendObserver, FrontendProgress};

// retain a bounded number of shapes without buffering the stream
pub const COMPLETION_CAP: usize = 4;

/// An observed cycle end, measured in accepted bytes from caller alignment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CycleEnd {
    pub cycle: FrontendCycle,
    pub accepted_end: u64,
}

/// A failed observation is sticky and cannot resynchronize this stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteHold {
    Count,
    WriteZero,
    Transport,
    OffsetOverflow,
    CompletionCapacity,
    Shape(ShapeHold),
}

/// The recorder's parse state only, not the writer or connection state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteState {
    AtBoundary,
    Partial,
    Held(WriteHold),
}

pub struct WriteTap {
    observer: FrontendObserver,
    accepted: u64,
    state: WriteState,
    queue: [Option<CycleEnd>; COMPLETION_CAP],
    head: usize,
    len: usize,
}

impl WriteTap {
    // begin at the cycle boundary already established by the caller
    pub fn new() -> Self {
        Self {
            observer: FrontendObserver::new(),
            accepted: 0,
            state: WriteState::AtBoundary,
            queue: [None; COMPLETION_CAP],
            head: 0,
            len: 0,
        }
    }

    // poll the original scalar write exactly once without rewriting the outcome
    pub fn poll_write(
        &mut self,
        offered: &[u8],
        poll: impl FnOnce(&[u8]) -> Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        let outcome = self.poll_once(offered, poll);
        self.record(std::iter::once(offered), &outcome);
        outcome
    }

    // preserve scatter-gather writing and split only the returned prefix
    pub fn poll_write_vectored(
        &mut self,
        offered: &[IoSlice<'_>],
        poll: impl FnOnce(&[IoSlice<'_>]) -> Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        let outcome = self.poll_once(offered, poll);
        self.record(offered.iter().map(|slice| &slice[..]), &outcome);
        outcome
    }

    // expose only side-band observation state, not an egress guarantee
    pub fn state(&self) -> WriteState {
        self.state
    }

    // take the oldest shape with no claim about its ownership
    pub fn pop_cycle(&mut self) -> Option<CycleEnd> {
        // an unwound writer may have accepted an unknown prefix
        if matches!(self.state, WriteState::Held(_)) {
            return None;
        }
        let item = self.queue[self.head].take()?;
        self.head = (self.head + 1) % COMPLETION_CAP;
        self.len -= 1;
        Some(item)
    }

    // restore observation only if the writer returns a definite outcome
    fn poll_once<B: ?Sized>(
        &mut self,
        offered: &B,
        poll: impl FnOnce(&B) -> Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        let prior = self.state;
        // never acquire another reason after the first hold
        if !matches!(prior, WriteState::Held(_)) {
            self.state = WriteState::Held(WriteHold::Transport);
        }
        let outcome = poll(offered);
        self.state = prior;
        outcome
    }

    // consume only accepted data and withhold all queued shapes on a hold
    fn record<'a>(
        &mut self,
        mut parts: impl Iterator<Item = &'a [u8]>,
        outcome: &Poll<io::Result<usize>>,
    ) {
        // keep forwarding writes but never observe past the first hold
        if matches!(self.state, WriteState::Held(_)) {
            return;
        }
        let evidence = match outcome {
            Poll::Pending => return,
            Poll::Ready(Err(err))
                if matches!(err.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) =>
            {
                return;
            }
            Poll::Ready(Err(_)) => Err(WriteHold::Transport),
            Poll::Ready(Ok(0)) => {
                // an empty offer cannot advance or invalidate a partial cycle
                if parts.any(|part| !part.is_empty()) {
                    Err(WriteHold::WriteZero)
                } else {
                    Ok(())
                }
            }
            Poll::Ready(Ok(n)) => self.accept(parts, *n),
        };
        // a failed accepted prefix must not release an earlier queued shape
        if let Err(reason) = evidence {
            self.queue = [None; COMPLETION_CAP];
            self.head = 0;
            self.len = 0;
            self.state = WriteState::Held(reason);
        }
    }

    // traverse only the accepted range, without joining the buffers
    fn accept<'a>(
        &mut self,
        parts: impl Iterator<Item = &'a [u8]>,
        mut remaining: usize,
    ) -> Result<(), WriteHold> {
        // preserve the writer's gathered prefix order across every slice
        for part in parts {
            // an unaccepted suffix, even an invalid one, is not evidence
            if remaining == 0 {
                break;
            }
            let count = remaining.min(part.len());
            self.scan(&part[..count])?;
            remaining -= count;
        }
        // reject any impossible writer count without clamping it to a success
        if remaining != 0 {
            return Err(WriteHold::Count);
        }
        Ok(())
    }

    // queue every complete shape and resume only at its exact terminal offset
    fn scan(&mut self, mut part: &[u8]) -> Result<(), WriteHold> {
        // a single accepted slice can end several cycles and begin another
        while !part.is_empty() {
            match self.observer.observe(part).map_err(WriteHold::Shape)? {
                FrontendProgress::NeedMore => {
                    self.advance(part.len())?;
                    self.state = WriteState::Partial;
                    return Ok(());
                }
                FrontendProgress::Complete { cycle, consumed } => {
                    self.advance(consumed)?;
                    // no unreported completions may be evicted or skipped
                    if self.len == COMPLETION_CAP {
                        return Err(WriteHold::CompletionCapacity);
                    }
                    let tail = (self.head + self.len) % COMPLETION_CAP;
                    self.queue[tail] = Some(CycleEnd {
                        cycle,
                        accepted_end: self.accepted,
                    });
                    self.len += 1;
                    self.observer = FrontendObserver::new();
                    self.state = WriteState::AtBoundary;
                    part = &part[consumed..];
                }
            }
        }
        Ok(())
    }

    // never wrap an absolute offset into the alignment window
    fn advance(&mut self, count: usize) -> Result<(), WriteHold> {
        let count = u64::try_from(count).map_err(|_| WriteHold::OffsetOverflow)?;
        self.accepted = self
            .accepted
            .checked_add(count)
            .ok_or(WriteHold::OffsetOverflow)?;
        Ok(())
    }
}

impl Default for WriteTap {
    // use the same fresh alignment contract as explicit construction
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "pg_frontend_write_tap_tests.rs"]
mod tests;
