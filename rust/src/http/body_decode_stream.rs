//! Connect an admitted body to a streaming decoder without exposing partial output.

use super::{
    body_policy::ContentCoding,
    bounded_body_buffer::{AcceptedBodyRepresentation, BoundedBodyBuffer},
    ingress_body_handoff::{BodyErrorBoundary, IngressBodyBudget, IngressBodyRefusal},
};

/// Codec failure details are not part of the HTTP or logging boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeFailure;

/// The codec adapter must use bounded scratch and stop when the sink refuses output.
pub trait BodyDecoder {
    /// Decode one framed input fragment into bounded representation fragments.
    fn feed(&mut self, input: &[u8], sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure>;

    /// Validate codec end-of-stream integrity before emitting remaining bytes.
    fn finish(self, sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure>;
}

/// Preserve the selected error adapter without carrying decoder diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyStreamFailure {
    LimitOrLength(IngressBodyRefusal),
    InvalidEncoding(BodyErrorBoundary),
    DecoderUnavailable(BodyErrorBoundary),
}

/// The codec can submit bytes but cannot read or release the retained representation.
pub struct DecodedChunks<'a> {
    buffer: &'a mut BoundedBodyBuffer,
    refusal: Option<IngressBodyRefusal>,
}

impl DecodedChunks<'_> {
    /// Debit every decoded fragment before keeping it, including those from finalization.
    pub fn emit(&mut self, bytes: &[u8]) -> Result<(), DecodeFailure> {
        // keep the first sink refusal even if the codec conflates its errors
        if let Some(refusal) = self.buffer.append_representation(bytes).err() {
            self.refusal = Some(refusal);
            return Err(DecodeFailure);
        }
        Ok(())
    }
}

/// Retain the route budget and live codec only until the first failure.
pub struct BodyDecodeStream<D> {
    boundary: BodyErrorBoundary,
    state: Result<LiveStream<D>, BodyStreamFailure>,
}

struct LiveStream<D> {
    buffer: BoundedBodyBuffer,
    decoder: Option<D>,
}

impl<D: BodyDecoder> BodyDecodeStream<D> {
    /// Construct exactly the selected codec, never a codec for an identity body.
    pub fn new(
        budget: IngressBodyBudget,
        make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
    ) -> Result<Self, BodyStreamFailure> {
        let boundary = budget.error_boundary();
        let coding = budget.coding();
        // take the allocation-free codec path for identity and fail closed on setup failure
        let decoder = if coding == ContentCoding::Identity {
            None
        } else {
            Some(
                make_decoder(coding)
                    .map_err(|_| BodyStreamFailure::DecoderUnavailable(boundary))?,
            )
        };
        Ok(Self {
            boundary,
            state: Ok(LiveStream {
                buffer: BoundedBodyBuffer::new(budget),
                decoder,
            }),
        })
    }

    /// Accept only a fragment already delimited by the transport's framing layer.
    pub fn feed(&mut self, input: &[u8]) -> Result<(), BodyStreamFailure> {
        let live = self.state.as_mut().map_err(|failure| *failure)?;
        // identity input needs no decoder or second copy of its representation
        let result = match &mut live.decoder {
            Some(decoder) => decode(&mut live.buffer, self.boundary, |sink| {
                decoder.feed(input, sink)
            }),
            None => live
                .buffer
                .append_representation(input)
                .map_err(BodyStreamFailure::LimitOrLength),
        };
        // drop the codec and candidate bytes at the first failed fragment
        if let Err(failure) = result {
            self.state = Err(failure);
        }
        result
    }

    /// After the transport reaches its verified end, finish decoding and release complete bytes.
    pub fn finish(self) -> Result<AcceptedBodyRepresentation, BodyStreamFailure> {
        let mut live = self.state?;
        // no result may escape before codec integrity and tail output are checked
        if let Some(decoder) = live.decoder {
            decode(&mut live.buffer, self.boundary, |sink| decoder.finish(sink))?;
        }
        live.buffer
            .finish()
            .map_err(BodyStreamFailure::LimitOrLength)
    }
}

/// Prefer the budget refusal over a generic codec failure from the same call.
fn decode(
    buffer: &mut BoundedBodyBuffer,
    boundary: BodyErrorBoundary,
    call: impl FnOnce(&mut DecodedChunks<'_>) -> Result<(), DecodeFailure>,
) -> Result<(), BodyStreamFailure> {
    let mut sink = DecodedChunks {
        buffer,
        refusal: None,
    };
    let result = call(&mut sink);
    // a codec cannot hide a refusal by reporting success or a generic failure
    if let Some(refusal) = sink.refusal {
        return Err(BodyStreamFailure::LimitOrLength(refusal));
    }
    result.map_err(|_| BodyStreamFailure::InvalidEncoding(boundary))
}

#[cfg(test)]
#[path = "body_decode_stream_tests.rs"]
mod tests;
