//! offline terminal gate for one selected full-object checksum

use std::io::Read;

#[path = "ota_checksum_fields.rs"]
pub mod fields;
pub use fields::Declared;
pub use fields::body::{Hold, VerifiedBody};

/// an explicitly reported hash provider failure contains no provider data
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProviderFailure;

/// trusted provider state for one exact output width and one body
pub trait ShaState<const N: usize> {
    /// update with the next nonempty chunk of the original bytes
    fn update(&mut self, bytes: &[u8]) -> Result<(), ProviderFailure>;
    /// consume this state after a clean terminal read
    fn finish(self) -> Result<[u8; N], ProviderFailure>;
}

/// caller supplies a trusted implementation; sha1 is legacy integrity only
pub trait ShaProvider {
    type Sha1: ShaState<20>;
    type Sha256: ShaState<32>;

    /// start a fresh sha1 hash without weakening another algorithm
    fn sha1(&mut self) -> Result<Self::Sha1, ProviderFailure>;
    /// start a fresh sha256 hash without weakening another algorithm
    fn sha256(&mut self) -> Result<Self::Sha256, ProviderFailure>;
}

// map provider failure without exposing payload or provider state
fn provider_hold(_: ProviderFailure) -> Hold {
    Hold::DigestProvider
}

// route a fixed-width sha through the same terminal gate as crc
fn read_sha<const N: usize>(
    reader: impl Read,
    expected: [u8; N],
    max_bytes: usize,
    state: Result<impl ShaState<N>, ProviderFailure>,
) -> Result<VerifiedBody, Hold> {
    fields::body::read_checked(
        reader,
        max_bytes,
        state.map_err(provider_hold)?,
        expected,
        // keep digest errors terminal at the read that observed them
        |state, bytes| state.update(bytes).map_err(provider_hold),
        // obtain the exact output only at the terminal stage
        |state| state.finish().map_err(provider_hold),
    )
}

/// verify exactly the selected digest and return no bytes on hold.
/// the reader must report a real terminal eof; no transport or production
/// sha provider is supplied here. provider panics are not translated.
pub fn read_selected(
    reader: impl Read,
    declared: Declared,
    max_bytes: usize,
    provider: &mut impl ShaProvider,
) -> Result<VerifiedBody, Hold> {
    match declared {
        Declared::Absent => Err(Hold::NoChecksum),
        Declared::Crc(crc) => fields::body::read_verified(reader, crc, max_bytes),
        Declared::Sha1(expected) => read_sha(reader, expected, max_bytes, provider.sha1()),
        Declared::Sha256(expected) => read_sha(reader, expected, max_bytes, provider.sha256()),
    }
}

#[cfg(test)]
#[path = "ota_checksum_body_tests.rs"]
mod tests;
