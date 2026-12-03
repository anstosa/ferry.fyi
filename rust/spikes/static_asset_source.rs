//! P3 bounded original-body source spike; not an async reactor or HTTP writer.

#[path = "static_asset_delivery.rs"]
mod static_asset_delivery;

pub use static_asset_delivery::{
    AssetInputs, AssetPlan, AvailableSidecars, Coding, Precompressed, plan,
};
use static_asset_delivery::{FullDelivery, SourceDelivery};
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;

const MAX_CHUNK: usize = 16 * 1024;

/// Original source bytes, before any optional encoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OriginalWindow {
    start: u64,
    end: u64,
    coding: Option<Coding>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyRecipe {
    NoBody,
    Original(OriginalWindow),
    NeedsVerifiedSidecar(Precompressed),
    OutsideSource,
}

// reduce the accepted static plan to just its body source
pub fn body_recipe(asset: AssetPlan) -> BodyRecipe {
    // errors and prepared bodyless responses never create an origin reader
    let (start, end, delivery) = match asset {
        AssetPlan::OutsideSafeLength | AssetPlan::Unsatisfiable { .. } => {
            return BodyRecipe::OutsideSource;
        }
        AssetPlan::NotModified => return BodyRecipe::NoBody,
        AssetPlan::Full {
            delivery,
            source_length,
            ..
        } => match delivery {
            FullDelivery::Source(source) => (0, source_length, source),
            FullDelivery::WholeSidecar(coding) => return BodyRecipe::NeedsVerifiedSidecar(coding),
        },
        AssetPlan::Partial { span, delivery, .. } => {
            let (start, end) = span.bounds();
            (start, end, delivery)
        }
    };
    let coding = match delivery {
        SourceDelivery::Head => return BodyRecipe::NoBody,
        SourceDelivery::Identity => None,
        SourceDelivery::Encode(coding) => Some(coding),
    };
    BodyRecipe::Original(OriginalWindow { start, end, coding })
}

impl OriginalWindow {
    // carry the encoder choice without implementing encoding here
    pub fn coding(self) -> Option<Coding> {
        self.coding
    }

    // expose only the canonical unencoded offsets
    pub fn bounds(self) -> (u64, u64) {
        (self.start, self.end)
    }
}

/// Supplies bytes at an original offset without sharing a mutable file cursor.
pub trait PositionalRead {
    fn read_at(&mut self, destination: &mut [u8], offset: u64) -> io::Result<usize>;
}

impl PositionalRead for File {
    // keep the selected offset independent of other readers of the same file
    fn read_at(&mut self, destination: &mut [u8], offset: u64) -> io::Result<usize> {
        FileExt::read_at(self, destination, offset)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Accepted(usize),
    Backpressured,
    Retry,
    Complete,
    Cancelled,
}

#[derive(Clone, Copy)]
enum Status {
    Open,
    Complete,
    Cancelled,
    Failed(io::ErrorKind),
}

/// Pumps original bytes into a nonblocking upstream consumer such as an encoder.
/// It does not prove nonblocking file I/O, encoder buffering, or wire completion.
pub struct OriginalPump<'a, R> {
    source: Option<R>,
    next: u64,
    end: u64,
    slab: &'a mut [u8],
    sent: usize,
    filled: usize,
    status: Status,
}

impl<'a, R: PositionalRead> OriginalPump<'a, R> {
    // take ownership of a known source and borrow one bounded caller slab
    pub fn new(source: R, window: OriginalWindow, slab: &'a mut [u8]) -> io::Result<Self> {
        // reject empty or oversized slabs before attempting any I/O
        if slab.is_empty() || slab.len() > MAX_CHUNK {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut pump = Self {
            source: Some(source),
            next: window.start,
            end: window.end,
            slab,
            sent: 0,
            filled: 0,
            status: Status::Open,
        };
        // a zero-span source requires no reads or writes
        if window.start == window.end {
            pump.retire(Status::Complete);
        }
        Ok(pump)
    }

    // release source custody when an outcome becomes terminal
    fn retire(&mut self, status: Status) {
        self.status = status;
        self.source = None;
        self.sent = 0;
        self.filled = 0;
    }

    // do not flush or turn client cancellation into a successful completion
    pub fn cancel(&mut self) {
        // completed or failed outcomes cannot change retroactively
        if matches!(self.status, Status::Open) {
            self.retire(Status::Cancelled);
        }
    }

    // distinguish a retryable step from permanent source retirement
    fn error(&mut self, error: io::Error) -> io::Result<Step> {
        match error.kind() {
            io::ErrorKind::WouldBlock => Ok(Step::Backpressured),
            io::ErrorKind::Interrupted => Ok(Step::Retry),
            kind => {
                self.retire(Status::Failed(kind));
                Err(error)
            }
        }
    }

    // read at most one bounded slice and make at most one write attempt
    pub fn step(&mut self, consumer: &mut impl Write) -> io::Result<Step> {
        match self.status {
            Status::Complete => return Ok(Step::Complete),
            Status::Cancelled => return Ok(Step::Cancelled),
            Status::Failed(kind) => return Err(kind.into()),
            Status::Open => {}
        }
        // never touch the source while an older chunk is still pending
        if self.sent == self.filled {
            let limit = (self.end - self.next).min(self.slab.len() as u64) as usize;
            let Some(source) = self.source.as_mut() else {
                return self.error(io::ErrorKind::InvalidData.into());
            };
            let read = source.read_at(&mut self.slab[..limit], self.next);
            match read {
                Ok(0) => return self.error(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) if n <= limit => {
                    self.next += n as u64;
                    self.sent = 0;
                    self.filled = n;
                }
                Ok(_) => return self.error(io::ErrorKind::InvalidData.into()),
                Err(error) => return self.error(error),
            }
        }

        let pending = self.filled - self.sent;
        match consumer.write(&self.slab[self.sent..self.filled]) {
            Ok(0) => self.error(io::ErrorKind::WriteZero.into()),
            Ok(n) if n <= pending => {
                self.sent += n;
                // retire only after the last original byte was accepted
                if self.sent == self.filled && self.next == self.end {
                    self.retire(Status::Complete);
                }
                Ok(Step::Accepted(n))
            }
            Ok(_) => self.error(io::ErrorKind::InvalidData.into()),
            Err(error) => self.error(error),
        }
    }
}
