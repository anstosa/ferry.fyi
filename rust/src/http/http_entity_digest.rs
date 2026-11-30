//! Legacy SHA-1 for Express-compatible HTTP entity validators only.
//!
//! This digest preserves the public wire format. It is not an authentication,
//! signature, integrity, credential, or timing-safety primitive.

/// Hash the exact bytes selected for the legacy buffered entity-tag format.
pub fn legacy_entity_tag_digest(body: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    let (blocks, tail) = body.as_chunks::<64>();
    // no copying is needed for complete representation blocks
    for block in blocks {
        compress(&mut state, block);
    }
    let mut block = [0; 64];
    block[..tail.len()].copy_from_slice(tail);
    block[tail.len()] = 0x80;
    // leave the final eight bytes for the big-endian length even at a block boundary
    if tail.len() >= 56 {
        compress(&mut state, &block);
        block.fill(0);
    }
    block[56..].copy_from_slice(&(body.len() as u64).wrapping_mul(8).to_be_bytes());
    compress(&mut state, &block);
    let mut digest = [0; 20];
    for (destination, state) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *destination = state.to_be_bytes();
    }
    digest
}

/// Apply the standard legacy 80-round block function with stack-only state.
fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut words = [0; 80];
    // expand network-order input words over the one stack schedule
    for (destination, source) in words.iter_mut().zip(block.as_chunks::<4>().0) {
        *destination = u32::from_be_bytes(*source);
    }
    for index in 16..80 {
        words[index] =
            (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                .rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *state;
    // use the standard round functions and reduce every sum modulo 2^32
    for (index, word) in words.into_iter().enumerate() {
        let (term, constant) = match index {
            0..=19 => ((b & c) | (!b & d), 0x5a827999),
            20..=39 => (b ^ c ^ d, 0x6ed9eba1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
            _ => (b ^ c ^ d, 0xca62c1d6),
        };
        let next = a
            .rotate_left(5)
            .wrapping_add(term)
            .wrapping_add(e)
            .wrapping_add(constant)
            .wrapping_add(word);
        [a, b, c, d, e] = [next, a, b.rotate_left(30), c, d];
    }
    for (accumulator, value) in state.iter_mut().zip([a, b, c, d, e]) {
        *accumulator = accumulator.wrapping_add(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check the standard short-message digest without a provider or allocation.
    #[test]
    fn preserves_the_legacy_byte_digest() {
        assert_eq!(
            legacy_entity_tag_digest(b"abc"),
            [
                0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50,
                0xc2, 0x6c, 0x9c, 0xd0, 0xd8, 0x9d,
            ]
        );
    }
}
