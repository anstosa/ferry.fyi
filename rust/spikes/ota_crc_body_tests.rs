use super::{Checksum, Hold, read_verified};
use std::io::{self, ErrorKind, Read};

const CHECK: &[u8] = b"123456789";

#[derive(Clone, Copy)]
enum Terminal {
    Eof,
    Error(ErrorKind),
}

struct ObservedReader {
    bytes: Vec<u8>,
    offset: usize,
    max_chunk: usize,
    terminal: Terminal,
    requests: Vec<usize>,
    terminal_calls: usize,
}

impl ObservedReader {
    // build one finite reader with an observable terminal operation
    fn new(bytes: &[u8], max_chunk: usize, terminal: Terminal) -> Self {
        assert_ne!(max_chunk, 0);
        Self {
            bytes: bytes.to_vec(),
            offset: 0,
            max_chunk,
            terminal,
            requests: Vec::new(),
            terminal_calls: 0,
        }
    }
}

impl Read for ObservedReader {
    // return bounded positive fragments before one explicit eof or error
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        assert!(!output.is_empty());
        self.requests.push(output.len());

        // keep returning source bytes until the whole finite object is consumed
        if self.offset < self.bytes.len() {
            let count = self
                .max_chunk
                .min(output.len())
                .min(self.bytes.len() - self.offset);
            output[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
            self.offset += count;
            return Ok(count);
        }

        assert_eq!(self.terminal_calls, 0, "reader retried after its terminal");
        self.terminal_calls += 1;
        // expose the configured terminal without converting interruption into retry
        match self.terminal {
            Terminal::Eof => Ok(0),
            Terminal::Error(kind) => Err(kind.into()),
        }
    }
}

#[derive(Default)]
struct OverreportReader {
    calls: usize,
}

impl Read for OverreportReader {
    // violate the safe trait contract without writing outside the destination
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        Ok(output.len() + 1)
    }
}

// extract a held result without requiring the success type to implement debug
fn held<T>(result: Result<T, Hold>) -> Hold {
    // reject any accidental release of a body on a failure path
    match result {
        Err(reason) => reason,
        Ok(_) => panic!("body was released instead of held"),
    }
}

// calculate a reflected crc32 independently one bit at a time
fn reference_crc32(input: &[u8]) -> [u8; 4] {
    let mut crc = u32::MAX;

    // fold each generated source byte into the low end of the register
    for byte in input {
        crc ^= u32::from(*byte);

        // advance every reflected bit without using the implementation table
        for _ in 0..8 {
            let low_bit_mask = 0_u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & low_bit_mask);
        }
    }

    (!crc).to_be_bytes()
}

// generate stable offset-sensitive body bytes without an external fixture
fn sample(size: usize) -> Vec<u8> {
    let mut seed = 0x6d2b_79f5_u32;
    (0..size)
        .map(|index| {
            seed = seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223 ^ index as u32);
            (seed >> 24) as u8
        })
        .collect()
}

// admit every published primary checksum only after observed eof at the exact cap
#[test]
fn admits_aws_primary_vectors_at_exact_limit() {
    let cases = [
        Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26]),
        Checksum::Crc32c([0xe3, 0x06, 0x92, 0x83]),
        Checksum::Crc64Nvme([0xae, 0x8b, 0x14, 0x86, 0x0a, 0x79, 0x98, 0x88]),
    ];

    // preserve the published big-endian byte order for each algorithm tag
    for expected in cases {
        let mut reader = ObservedReader::new(CHECK, 3, Terminal::Eof);
        let body = read_verified(&mut reader, expected, CHECK.len())
            .expect("published vector should be admitted");
        assert_eq!(body.as_bytes(), CHECK);
        let staged_pointer = body.as_bytes().as_ptr();
        let released = body.into_bytes();
        assert_eq!(released, CHECK);
        assert_eq!(released.as_ptr(), staged_pointer);
        assert_eq!(reader.offset, CHECK.len());
        assert_eq!(reader.terminal_calls, 1);
        assert_eq!(reader.requests.last(), Some(&1));
    }
}

// continue across every positive short read until explicit eof
#[test]
fn one_byte_fragments_do_not_signal_completion() {
    let mut reader = ObservedReader::new(CHECK, 1, Terminal::Eof);
    let body = read_verified(&mut reader, Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26]), 64)
        .expect("short reads should remain in progress");
    assert_eq!(body.as_bytes(), CHECK);
    assert_eq!(reader.offset, CHECK.len());
    assert_eq!(reader.terminal_calls, 1);
    assert_eq!(reader.requests.len(), CHECK.len() + 1);
}

// cross several staging regions while preserving all generated fragments
#[test]
fn fragmented_large_body_survives_multiple_growth_regions() {
    let input = sample(20_003);
    let expected = Checksum::Crc32(reference_crc32(&input));
    let mut reader = ObservedReader::new(&input, 173, Terminal::Eof);
    let body = read_verified(&mut reader, expected, input.len())
        .expect("fragmented generated body should be admitted");
    assert_eq!(body.as_bytes(), input);
    assert!(reader.requests.len() > 100);
    assert_eq!(reader.terminal_calls, 1);
    assert_eq!(reader.requests.last(), Some(&1));
}

// require terminal evidence even after all matching bytes have arrived
#[test]
fn late_io_failure_holds_matching_prefix_without_retry() {
    // cover both ordinary capacity and the one-byte exact-limit probe
    for max_bytes in [64, CHECK.len()] {
        let mut reader =
            ObservedReader::new(CHECK, CHECK.len(), Terminal::Error(ErrorKind::Interrupted));
        let result = read_verified(
            &mut reader,
            Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26]),
            max_bytes,
        );
        assert_eq!(held(result), Hold::Read);
        assert_eq!(reader.offset, CHECK.len());
        assert_eq!(reader.terminal_calls, 1);
    }
}

// withhold bytes when the checksum disagrees after clean eof
#[test]
fn wrong_checksum_holds_after_complete_read() {
    let mut reader = ObservedReader::new(CHECK, 4, Terminal::Eof);
    let result = read_verified(&mut reader, Checksum::Crc32([0; 4]), CHECK.len());
    assert_eq!(held(result), Hold::ChecksumMismatch);
    assert_eq!(reader.offset, CHECK.len());
    assert_eq!(reader.terminal_calls, 1);
}

// read only the single excess byte needed to disprove the size bound
#[test]
fn max_plus_one_byte_holds_without_reading_to_terminal() {
    let input = b"123456789!ignored";
    let mut reader = ObservedReader::new(input, input.len(), Terminal::Eof);
    let result = read_verified(
        &mut reader,
        Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26]),
        CHECK.len(),
    );
    assert_eq!(held(result), Hold::TooLarge);
    assert_eq!(reader.offset, CHECK.len() + 1);
    assert_eq!(reader.terminal_calls, 0);
    assert_eq!(reader.requests.last(), Some(&1));
}

// distinguish an empty finite object from one byte at a zero-byte cap
#[test]
fn zero_limit_requires_eof_and_rejects_one_byte() {
    let mut empty = ObservedReader::new(&[], 1, Terminal::Eof);
    let body = read_verified(&mut empty, Checksum::Crc32([0; 4]), 0)
        .expect("empty object should fit an empty limit");
    assert!(body.as_bytes().is_empty());
    assert_eq!(empty.terminal_calls, 1);
    assert_eq!(empty.requests, [1]);

    let mut nonempty = ObservedReader::new(b"x", 1, Terminal::Eof);
    let result = read_verified(&mut nonempty, Checksum::Crc32([0; 4]), 0);
    assert_eq!(held(result), Hold::TooLarge);
    assert_eq!(nonempty.offset, 1);
    assert_eq!(nonempty.terminal_calls, 0);
    assert_eq!(nonempty.requests, [1]);
}

// reject a safe reader that reports more bytes than the offered destination
#[test]
fn overreported_read_count_holds_before_slicing() {
    let mut reader = OverreportReader::default();
    let result = read_verified(&mut reader, Checksum::Crc32([0; 4]), 8);
    assert_eq!(held(result), Hold::InvalidRead);
    assert_eq!(reader.calls, 1);
}
