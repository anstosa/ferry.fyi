//! offline admission of one bounded checked body after clean eof

use std::io::Read;

#[path = "ota_crc.rs"]
mod crc;
pub use crc::Checksum;
use crc::{Algorithm, Crc};

const READ_BLOCK: usize = 8 * 1024;

/// a held body never carries staged bytes or a reader error string
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Read,
    InvalidRead,
    TooLarge,
    Allocation,
    ChecksumMismatch,
    DigestProvider,
    NoChecksum,
}

/// own a complete checked body without copying it out of staging
pub struct VerifiedBody(Vec<u8>);

impl VerifiedBody {
    // borrow only the admitted length
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    // transfer the same allocation to the caller
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

// make exactly one attempt on a nonempty destination
fn read_once(reader: &mut impl Read, destination: &mut [u8]) -> Result<usize, Hold> {
    let count = reader.read(destination).map_err(|_| Hold::Read)?;
    // an out-of-contract count cannot reach a slice operation
    if count > destination.len() {
        return Err(Hold::InvalidRead);
    }
    Ok(count)
}

/// require a finite body reader that maps zero on a nonempty read to terminal
/// success and reports transport failures as errors; this does not parse headers,
/// authenticate the object, enforce an i/o deadline, or choose a production limit
pub fn read_verified(
    reader: impl Read,
    expected: Checksum,
    max_bytes: usize,
) -> Result<VerifiedBody, Hold> {
    read_checked(
        reader,
        max_bytes,
        start_crc(expected),
        expected,
        // update the non-fallible crc with exactly the staged bytes
        |crc, bytes| {
            crc.update(bytes);
            Ok(())
        },
        // finalize the same crc after clean eof
        |crc| Ok(crc.finish()),
    )
}

// initialize exactly the algorithm tagged by the selected crc
pub(crate) fn start_crc(expected: Checksum) -> Crc {
    Crc::new(match expected {
        Checksum::Crc32(_) => Algorithm::Crc32,
        Checksum::Crc32c(_) => Algorithm::Crc32c,
        Checksum::Crc64Nvme(_) => Algorithm::Crc64Nvme,
    })
}

// share the bounded read and terminal gate without boxing or changing ownership
pub(crate) fn read_checked<State, Digest: Eq>(
    mut reader: impl Read,
    max_bytes: usize,
    mut state: State,
    expected: Digest,
    mut update: impl FnMut(&mut State, &[u8]) -> Result<(), Hold>,
    finish: impl FnOnce(State) -> Result<Digest, Hold>,
) -> Result<VerifiedBody, Hold> {
    let mut staged = Vec::new();
    let mut used = 0;

    // read subsequent bytes directly into initialized private staging
    loop {
        // hitting the limit is not the same as reaching eof
        if used == max_bytes {
            let mut excess = [0; 1];
            // a single additional byte disproves the bound
            if read_once(&mut reader, &mut excess)? != 0 {
                return Err(Hold::TooLarge);
            }
            break;
        }
        // reserve a bounded geometric window without assuming allocator capacity
        if used == staged.len() {
            let target = used.saturating_mul(2).max(READ_BLOCK).min(max_bytes);
            staged
                .try_reserve_exact(target - used)
                .map_err(|_| Hold::Allocation)?;
            staged.resize(target, 0);
        }
        let stop = used + (staged.len() - used).min(READ_BLOCK);
        let count = read_once(&mut reader, &mut staged[used..stop])?;
        // a short positive read still leaves body completion pending
        if count == 0 {
            break;
        }
        update(&mut state, &staged[used..used + count])?;
        used += count;
    }

    staged.truncate(used);
    release_checked(staged, expected, finish(state)?)
}

// share the comparison and transfer of ownership after source-specific completion
pub(crate) fn release_checked<Digest: Eq>(
    staged: Vec<u8>,
    expected: Digest,
    actual: Digest,
) -> Result<VerifiedBody, Hold> {
    // never release staged bytes after a failed terminal comparison
    if actual != expected {
        return Err(Hold::ChecksumMismatch);
    }
    Ok(VerifiedBody(staged))
}

#[cfg(test)]
#[path = "ota_crc_body_tests.rs"]
mod tests;
