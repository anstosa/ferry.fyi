//! streaming crc primitives for the offline ota checksum comparison

const CRC32_POLY: u64 = 0xedb8_8320;
const CRC32C_POLY: u64 = 0x82f6_3b78;
const CRC64_NVME_POLY: u64 = 0x9a6c_9329_ac4b_c9b5;

// generate one reflected lookup table at compile time
const fn table(poly: u64) -> [u64; 256] {
    let mut rows = [0; 256];
    let mut index = 0;
    // fill all possible low bytes
    while index < rows.len() {
        let mut state = index as u64;
        let mut bit = 0;
        // advance one byte from this initial remainder
        while bit < 8 {
            state = (state >> 1) ^ (poly * (state & 1));
            bit += 1;
        }
        rows[index] = state;
        index += 1;
    }
    rows
}

static CRC32: [u64; 256] = table(CRC32_POLY);
static CRC32C: [u64; 256] = table(CRC32C_POLY);
static CRC64_NVME: [u64; 256] = table(CRC64_NVME_POLY);

/// the three noncryptographic checksum algorithms in the current comparison
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Algorithm {
    Crc32,
    Crc32c,
    Crc64Nvme,
}

/// a finalized checksum tagged with its algorithm and exact wire width
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Checksum {
    Crc32([u8; 4]),
    Crc32c([u8; 4]),
    Crc64Nvme([u8; 8]),
}

impl Checksum {
    // borrow only the big-endian checksum bytes
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Crc32(bytes) | Self::Crc32c(bytes) => bytes,
            Self::Crc64Nvme(bytes) => bytes,
        }
    }
}

/// incremental remainder only; the caller owns stream completion and policy
pub struct Crc {
    algorithm: Algorithm,
    state: u64,
}

impl Crc {
    // initialize all bits in the selected width
    pub fn new(algorithm: Algorithm) -> Self {
        let state = match algorithm {
            Algorithm::Crc32 | Algorithm::Crc32c => u64::from(u32::MAX),
            Algorithm::Crc64Nvme => u64::MAX,
        };
        Self { algorithm, state }
    }

    // update over the supplied bytes without allocating or buffering
    pub fn update(&mut self, chunk: &[u8]) {
        let lookup = match self.algorithm {
            Algorithm::Crc32 => &CRC32,
            Algorithm::Crc32c => &CRC32C,
            Algorithm::Crc64Nvme => &CRC64_NVME,
        };
        let mut state = self.state;
        // carry the remainder across arbitrary chunk cuts
        for &byte in chunk {
            state = (state >> 8) ^ lookup[usize::from(state as u8 ^ byte)];
        }
        self.state = state;
    }

    // apply the final complement in the selected width at the terminal call
    pub fn finish(self) -> Checksum {
        match self.algorithm {
            Algorithm::Crc32 => Checksum::Crc32((!(self.state as u32)).to_be_bytes()),
            Algorithm::Crc32c => Checksum::Crc32c((!(self.state as u32)).to_be_bytes()),
            Algorithm::Crc64Nvme => Checksum::Crc64Nvme((!self.state).to_be_bytes()),
        }
    }
}

#[cfg(test)]
#[path = "ota_crc_tests.rs"]
mod tests;
