use super::{Algorithm, Checksum, Crc};

const CHECK: &[u8] = b"123456789";
const ZEROS: [u8; 32] = [0; 32];
const ASCENDING: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31,
];

struct Vector {
    name: &'static str,
    input: &'static [u8],
    crc32: [u8; 4],
    crc32c: [u8; 4],
    crc64_nvme: [u8; 8],
}

const VECTORS: [Vector; 3] = [
    Vector {
        name: "check",
        input: CHECK,
        crc32: [0xcb, 0xf4, 0x39, 0x26],
        crc32c: [0xe3, 0x06, 0x92, 0x83],
        crc64_nvme: [0xae, 0x8b, 0x14, 0x86, 0x0a, 0x79, 0x98, 0x88],
    },
    Vector {
        name: "zeros",
        input: &ZEROS,
        crc32: [0x19, 0x0a, 0x55, 0xad],
        crc32c: [0x8a, 0x91, 0x36, 0xaa],
        crc64_nvme: [0xcf, 0x34, 0x73, 0x43, 0x4d, 0x4e, 0xcf, 0x3b],
    },
    Vector {
        name: "ascending",
        input: &ASCENDING,
        crc32: [0x91, 0x26, 0x7e, 0x8a],
        crc32c: [0x46, 0xdd, 0x79, 0x4e],
        crc64_nvme: [0xb9, 0xd9, 0xd4, 0xa8, 0x49, 0x2c, 0xbd, 0x7f],
    },
];

// provide a fresh value for each ownership-taking constructor
fn algorithms() -> [Algorithm; 3] {
    [Algorithm::Crc32, Algorithm::Crc32c, Algorithm::Crc64Nvme]
}

// select the published checksum without changing its wire order
fn expected<'a>(vector: &'a Vector, algorithm: &Algorithm) -> &'a [u8] {
    match algorithm {
        Algorithm::Crc32 => &vector.crc32,
        Algorithm::Crc32c => &vector.crc32c,
        Algorithm::Crc64Nvme => &vector.crc64_nvme,
    }
}

// calculate one checksum from the offered stream slices
fn streamed(algorithm: Algorithm, chunks: &[&[u8]]) -> Checksum {
    let mut crc = Crc::new(algorithm);

    // preserve the caller's exact chunk sequence
    for chunk in chunks {
        crc.update(chunk);
    }

    crc.finish()
}

// calculate a reflected 32-bit crc independently one bit at a time
fn reference_crc32(input: &[u8], polynomial: u32) -> [u8; 4] {
    let mut crc = u32::MAX;

    // fold every source byte into the low end of the register
    for byte in input {
        crc ^= u32::from(*byte);

        // advance each reflected input bit without a lookup table
        for _ in 0..8 {
            let low_bit_mask = 0_u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (polynomial & low_bit_mask);
        }
    }

    (!crc).to_be_bytes()
}

// calculate reflected crc64-nvme independently one bit at a time
fn reference_crc64_nvme(input: &[u8]) -> [u8; 8] {
    let mut crc = u64::MAX;

    // fold every source byte into the low end of the register
    for byte in input {
        crc ^= u64::from(*byte);

        // advance each reflected input bit without a lookup table
        for _ in 0..8 {
            let low_bit_mask = 0_u64.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0x9a6c_9329_ac4b_c9b5 & low_bit_mask);
        }
    }

    (!crc).to_be_bytes()
}

// match the aws primary vectors for every supported checksum
#[test]
fn matches_published_primary_vectors() {
    // cover each published fixture and algorithm pairing
    for vector in &VECTORS {
        // construct each algorithm independently because finish consumes it
        for algorithm in algorithms() {
            let wanted = expected(vector, &algorithm);
            let checksum = streamed(algorithm, &[vector.input]);
            assert_eq!(checksum.as_bytes(), wanted, "{}", vector.name);
        }
    }
}

// preserve algorithm tags, widths, and network byte order
#[test]
fn exposes_exact_tag_width_and_byte_order() {
    let crc32 = streamed(Algorithm::Crc32, &[CHECK]);
    assert_eq!(crc32.as_bytes(), [0xcb, 0xf4, 0x39, 0x26]);
    match crc32 {
        Checksum::Crc32(bytes) => assert_eq!(bytes, [0xcb, 0xf4, 0x39, 0x26]),
        _ => panic!("crc32 tag changed"),
    }

    let crc32c = streamed(Algorithm::Crc32c, &[CHECK]);
    assert_eq!(crc32c.as_bytes(), [0xe3, 0x06, 0x92, 0x83]);
    match crc32c {
        Checksum::Crc32c(bytes) => assert_eq!(bytes, [0xe3, 0x06, 0x92, 0x83]),
        _ => panic!("crc32c tag changed"),
    }

    let crc64 = streamed(Algorithm::Crc64Nvme, &[CHECK]);
    assert_eq!(
        crc64.as_bytes(),
        [0xae, 0x8b, 0x14, 0x86, 0x0a, 0x79, 0x98, 0x88]
    );
    match crc64 {
        Checksum::Crc64Nvme(bytes) => {
            assert_eq!(bytes, [0xae, 0x8b, 0x14, 0x86, 0x0a, 0x79, 0x98, 0x88]);
        }
        _ => panic!("crc64-nvme tag changed"),
    }
}

// produce the same checksum across every possible two-slice division
#[test]
fn accepts_every_split_point() {
    // divide before and after every byte
    for split in 0..=ASCENDING.len() {
        // exercise each supported checksum at the same boundary
        for algorithm in algorithms() {
            let wanted = expected(&VECTORS[2], &algorithm);
            let checksum = streamed(algorithm, &[&ASCENDING[..split], &ASCENDING[split..]]);
            assert_eq!(checksum.as_bytes(), wanted, "split at {split}");
        }
    }
}

// ignore empty updates while accepting the narrowest nonempty chunks
#[test]
fn accepts_single_byte_and_empty_chunks() {
    // exercise each checksum with empty slices around every byte
    for algorithm in algorithms() {
        let wanted = expected(&VECTORS[2], &algorithm);
        let mut crc = Crc::new(algorithm);
        crc.update(&[]);

        // offer every byte separately with an interleaved no-op update
        for byte in &ASCENDING {
            crc.update(std::slice::from_ref(byte));
            crc.update(&[]);
        }

        assert_eq!(crc.finish().as_bytes(), wanted);
    }
}

// agree with bitwise references over a larger regular fixture
#[test]
fn matches_independent_references_for_larger_stream() {
    // create stable offset-sensitive bytes without external fixtures
    let input: Vec<u8> = (0_u32..4097)
        .map(|index| index.wrapping_mul(73).wrapping_add(index >> 3) as u8)
        .collect();
    let mut crc32 = Crc::new(Algorithm::Crc32);
    let mut crc32c = Crc::new(Algorithm::Crc32c);
    let mut crc64 = Crc::new(Algorithm::Crc64Nvme);

    // cross internal update boundaries with a non-power-of-two chunk size
    for chunk in input.chunks(257) {
        crc32.update(chunk);
        crc32c.update(chunk);
        crc64.update(chunk);
    }

    assert_eq!(
        crc32.finish().as_bytes(),
        reference_crc32(&input, 0xedb8_8320)
    );
    assert_eq!(
        crc32c.finish().as_bytes(),
        reference_crc32(&input, 0x82f6_3b78)
    );
    assert_eq!(crc64.finish().as_bytes(), reference_crc64_nvme(&input));
}
