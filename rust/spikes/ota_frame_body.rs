//! offline verification of one response with explicit async frame completion

use std::future::Future;

#[path = "ota_checksum_body.rs"]
pub mod checksum;
pub use checksum::{Declared, ProviderFailure, ShaProvider, ShaState, VerifiedBody};
use checksum::{Hold, fields::body};

const STAGING_BLOCK: usize = 8 * 1024;

/// only data belongs to the object representation in this fixture
pub enum Frame<T> {
    Data(T),
    /// the source has not established the effect of every trailer field
    Trailers,
    /// the bound decoder has classified the complete trailer section as metadata only
    SupplementalTrailers,
}

/// carry no underlying transport error or endpoint data
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TransportFailure;

/// decoded protocol frames from a trusted source for exactly one object;
/// only the bound decoder can assess the full trailer section, without
/// merging it into header or digest selection. none marks successful terminal.
pub trait ReplyFrames {
    type Data: AsRef<[u8]>;

    /// wait for the next frame, an error, or completion
    fn next(&mut self)
    -> impl Future<Output = Result<Option<Frame<Self::Data>>, TransportFailure>>;
}

/// a held response exposes neither staged bytes nor source/provider details
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameHold {
    Checksum(Hold),
    Transport,
    TrailersUnreviewed,
    UnexpectedFrameOrder,
    LengthMismatch,
}

impl From<Hold> for FrameHold {
    // preserve the closed digest and size reasons
    fn from(reason: Hold) -> Self {
        Self::Checksum(reason)
    }
}

// map an explicit hash provider failure without provider data
fn provider_hold(_: ProviderFailure) -> Hold {
    Hold::DigestProvider
}

// stage and hash each reviewed frame once, then consume the digest at terminal
async fn collect<S, Digest: Eq>(
    mut frames: impl ReplyFrames,
    max_bytes: usize,
    known_length: Option<usize>,
    mut state: S,
    expected: Digest,
    mut update: impl FnMut(&mut S, &[u8]) -> Result<(), Hold>,
    finish: impl FnOnce(S) -> Result<Digest, Hold>,
) -> Result<VerifiedBody, FrameHold> {
    let ceiling = known_length.unwrap_or(max_bytes);
    let mut staged = Vec::<u8>::new();
    let mut saw_supplemental = false;
    // await a trusted terminal even when the byte count is already exact
    while let Some(frame) = frames.next().await.map_err(|_| FrameHold::Transport)? {
        // keep reviewed metadata separate from the data and require a later terminal
        let chunk = match (saw_supplemental, frame) {
            (false, Frame::Data(chunk)) => chunk,
            (false, Frame::SupplementalTrailers) => {
                saw_supplemental = true;
                continue;
            }
            (_, Frame::Trailers) => return Err(FrameHold::TrailersUnreviewed),
            (true, _) => return Err(FrameHold::UnexpectedFrameOrder),
        };
        let bytes = chunk.as_ref();
        // an empty data frame is neither a digest update nor completion
        if bytes.is_empty() {
            continue;
        }
        let used = staged.len();
        let next = used.checked_add(bytes.len()).ok_or(Hold::TooLarge)?;
        // reject the overflowing frame before allocating or hashing it
        if next > max_bytes {
            return Err(Hold::TooLarge.into());
        }
        // a trusted message length is checked separately from our limit
        if next > ceiling {
            return Err(FrameHold::LengthMismatch);
        }
        // grow private staging geometrically without asking beyond the ceiling
        if next > staged.capacity() {
            let capacity = staged
                .capacity()
                .saturating_mul(2)
                .max(STAGING_BLOCK)
                .max(next)
                .min(ceiling);
            staged
                .try_reserve_exact(capacity - used)
                .map_err(|_| Hold::Allocation)?;
        }
        staged.extend_from_slice(bytes);
        update(&mut state, &staged[used..])?;
    }
    // a short response cannot become valid by matching the digest of its prefix
    if known_length.is_some_and(|length| staged.len() != length) {
        return Err(FrameHold::LengthMismatch);
    }
    body::release_checked(staged, expected, finish(state)?).map_err(FrameHold::from)
}

// route either fixed-width sha through the same frame and ownership logic
async fn verify_sha<const N: usize>(
    frames: impl ReplyFrames,
    max_bytes: usize,
    known_length: Option<usize>,
    expected: [u8; N],
    state: Result<impl ShaState<N>, ProviderFailure>,
) -> Result<VerifiedBody, FrameHold> {
    collect(
        frames,
        max_bytes,
        known_length,
        state.map_err(provider_hold)?,
        expected,
        // record only the presented body data
        |hash, bytes| hash.update(bytes).map_err(provider_hold),
        // consume the selected sha provider only after successful terminal
        |hash| hash.finish().map_err(provider_hold),
    )
    .await
}

/// verify one chosen digest over already-decoded data frames.
/// known_length describes the exact same representation, not a size hint.
/// the caller owns protocol/framing, deadlines, and the trusted provider.
pub async fn verify_frames(
    frames: impl ReplyFrames,
    declared: Declared,
    max_bytes: usize,
    known_length: Option<usize>,
    provider: &mut impl ShaProvider,
) -> Result<VerifiedBody, FrameHold> {
    // stop before any source or provider operation if length already exceeds the allowance
    if known_length.is_some_and(|length| length > max_bytes) {
        return Err(Hold::TooLarge.into());
    }
    match declared {
        Declared::Absent => Err(Hold::NoChecksum.into()),
        Declared::Crc(expected) => {
            collect(
                frames,
                max_bytes,
                known_length,
                body::start_crc(expected),
                expected,
                // propagate the crc through the common staging loop
                |crc, bytes| {
                    crc.update(bytes);
                    Ok(())
                },
                // finalize the same state at the terminal
                |crc| Ok(crc.finish()),
            )
            .await
        }
        Declared::Sha1(expected) => {
            verify_sha(frames, max_bytes, known_length, expected, provider.sha1()).await
        }
        Declared::Sha256(expected) => {
            verify_sha(frames, max_bytes, known_length, expected, provider.sha256()).await
        }
    }
}

#[cfg(test)]
#[path = "ota_frame_body_tests.rs"]
mod tests;
