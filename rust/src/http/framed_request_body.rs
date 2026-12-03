//! Join transport frame completion to decoded-body custody without owning a socket.

use super::{
    body_decode_stream::{BodyDecodeStream, BodyDecoder, BodyStreamFailure, DecodeFailure},
    body_policy::{ContentCoding, DeclaredLength},
    bounded_body_buffer::AcceptedBodyRepresentation,
    ingress_body_handoff::{BodyErrorBoundary, IngressBodyBudget},
};

/// Only data packets reach the codec; trailer contents are not request headers.
pub enum RequestBodyFrame<'a> {
    Data(&'a [u8]),
    Trailers,
}

/// keep the transport's drain and output ownership separate from parser completion
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyOutputReadiness {
    /// the body is drained and the transport still owns an uncommitted response
    Drained,
    /// the transport must finish discarding raw request data before writing
    DrainRequired,
    /// a route-local reply can write while transport drains or closes before reuse
    WritableBeforeDrain,
    /// the response is already committed or no longer writable
    TransportUnowned,
}

/// attest that the request is drained and the response is writable
pub struct DrainedBodyOutput {
    _private: (),
}

impl BodyOutputReadiness {
    /// produce a proof only for the transport's drained state
    pub const fn drained(self) -> Option<DrainedBodyOutput> {
        match self {
            Self::Drained => Some(DrainedBodyOutput { _private: () }),
            Self::DrainRequired | Self::WritableBeforeDrain | Self::TransportUnowned => None,
        }
    }
}

/// settle once or return the original unresolved owner
pub enum BodyErrorOutput<P, H = P> {
    Written,
    AwaitDrain(P),
    TransportUnowned,
    Handoff(H),
}

/// Describe an incomplete or inconsistent message without retaining request bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramingFailure {
    InvalidDeclaration,
    Interrupted,
    LengthExceeded,
    LengthShort,
    UnexpectedFrame,
}

/// Distinguish incomplete transport from a codec or representation failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestBodyFailure {
    Framing {
        boundary: BodyErrorBoundary,
        reason: FramingFailure,
    },
    Decode(BodyStreamFailure),
}

/// A framed body releases bytes only after both transport EOF and codec completion.
pub struct FramedRequestBody<D> {
    boundary: BodyErrorBoundary,
    state: Result<LiveBody<D>, RequestBodyFailure>,
}

struct LiveBody<D> {
    remaining: Option<u64>,
    saw_trailers: bool,
    decoder: BodyDecodeStream<D>,
}

impl<D: BodyDecoder> FramedRequestBody<D> {
    /// Start a reader for an already selected parser and validated transport mode.
    pub fn new(
        budget: IngressBodyBudget,
        make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
    ) -> Result<Self, RequestBodyFailure> {
        let boundary = budget.error_boundary();
        let remaining = match budget.wire_length() {
            DeclaredLength::Decimal(length) => Some(length),
            // a selected HTTP/1 body with no declared length is chunked
            DeclaredLength::Absent => None,
            DeclaredLength::Malformed | DeclaredLength::IntegerTooLarge => {
                return Err(framing_failure(
                    boundary,
                    FramingFailure::InvalidDeclaration,
                ));
            }
        };
        Ok(Self {
            boundary,
            state: Ok(LiveBody {
                remaining,
                saw_trailers: false,
                decoder: BodyDecodeStream::new(budget, make_decoder)
                    .map_err(RequestBodyFailure::Decode)?,
            }),
        })
    }

    /// Charge wire length before decoding and discard every candidate on failure.
    pub fn frame(&mut self, frame: RequestBodyFrame<'_>) -> Result<(), RequestBodyFailure> {
        let live = self.state.as_mut().map_err(|failure| *failure)?;
        let observed = live.frame(frame, self.boundary);
        // release all body state after the first refusal regardless of later frames
        if let Err(failure) = observed {
            self.state = Err(failure);
        }
        observed
    }

    /// Discard all bytes on transport interruption and preserve an earlier failure.
    pub fn interrupted(self) -> RequestBodyFailure {
        match self.state {
            Err(failure) => failure,
            Ok(_) => framing_failure(self.boundary, FramingFailure::Interrupted),
        }
    }

    /// Accept clean transport EOF before finalizing the codec or releasing bytes.
    pub fn end(self) -> Result<AcceptedBodyRepresentation, RequestBodyFailure> {
        let live = self.state?;
        // a compressed transport length is independent of the decoded representation size
        if live.remaining.is_some_and(|bytes| bytes != 0) {
            return Err(framing_failure(self.boundary, FramingFailure::LengthShort));
        }
        live.decoder.finish().map_err(RequestBodyFailure::Decode)
    }
}

impl<D: BodyDecoder> LiveBody<D> {
    /// Maintain exact fixed wire length and allow at most one terminal trailer frame.
    fn frame(
        &mut self,
        frame: RequestBodyFrame<'_>,
        boundary: BodyErrorBoundary,
    ) -> Result<(), RequestBodyFailure> {
        // trailers terminate the data phase and can neither repeat nor affect admission
        if self.saw_trailers {
            return Err(framing_failure(boundary, FramingFailure::UnexpectedFrame));
        }
        match frame {
            RequestBodyFrame::Data(bytes) => {
                // reject excess fixed wire bytes before invoking a decoder
                if let Some(remaining) = &mut self.remaining {
                    *remaining = remaining
                        .checked_sub(bytes.len() as u64)
                        .ok_or_else(|| framing_failure(boundary, FramingFailure::LengthExceeded))?;
                }
                self.decoder.feed(bytes).map_err(RequestBodyFailure::Decode)
            }
            RequestBodyFrame::Trailers => {
                // only chunked HTTP/1 traffic can finish with a trailer frame
                if self.remaining.is_some() {
                    return Err(framing_failure(boundary, FramingFailure::UnexpectedFrame));
                }
                self.saw_trailers = true;
                Ok(())
            }
        }
    }
}

/// Construct a data-free framing failure carrying the existing route error owner.
const fn framing_failure(
    boundary: BodyErrorBoundary,
    reason: FramingFailure,
) -> RequestBodyFailure {
    RequestBodyFailure::Framing { boundary, reason }
}

#[cfg(test)]
#[path = "framed_request_body_tests.rs"]
mod tests;
