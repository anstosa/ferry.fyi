use super::{
    Declared, Hold, ProviderFailure, ShaProvider, ShaState,
    fields::{Checksum, assess},
    read_selected,
};
use std::{
    cell::RefCell,
    io::{self, ErrorKind, Read},
    rc::Rc,
};

const CHECK: &[u8] = b"123456789";
const SHA1: [u8; 20] = [
    0xf7, 0xc3, 0xbc, 0x1d, 0x80, 0x8e, 0x04, 0x73, 0x2a, 0xdf, 0x67, 0x99, 0x65, 0xcc, 0xc3, 0x4c,
    0xa7, 0xae, 0x34, 0x41,
];
const SHA256: [u8; 32] = [
    0x15, 0xe2, 0xb0, 0xd3, 0xc3, 0x38, 0x91, 0xeb, 0xb0, 0xf1, 0xef, 0x60, 0x9e, 0xc4, 0x19, 0x42,
    0x0c, 0x20, 0xe3, 0x20, 0xce, 0x94, 0xc6, 0x5f, 0xbc, 0x8c, 0x33, 0x12, 0x44, 0x8e, 0xb2, 0x25,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Algorithm {
    Sha1,
    Sha256,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    Initialize(Algorithm),
    Update(Algorithm, Vec<u8>),
    Finish(Algorithm),
}

#[derive(Clone, Copy, Default)]
enum Failure {
    #[default]
    None,
    Initialize(Algorithm),
    Update(Algorithm),
    Finish(Algorithm),
}

struct TestState<const N: usize> {
    algorithm: Algorithm,
    expected_input: Vec<u8>,
    output: [u8; N],
    failure: Failure,
    events: Rc<RefCell<Vec<Event>>>,
}

impl<const N: usize> ShaState<N> for TestState<N> {
    // record each exact fragment before returning a scripted provider outcome
    fn update(&mut self, bytes: &[u8]) -> Result<(), ProviderFailure> {
        self.events
            .borrow_mut()
            .push(Event::Update(self.algorithm, bytes.to_vec()));
        // fail only at the configured provider boundary
        if matches!(self.failure, Failure::Update(algorithm) if algorithm == self.algorithm) {
            return Err(ProviderFailure);
        }
        Ok(())
    }

    // prove the provider observed the full body before returning a scripted digest
    fn finish(self) -> Result<[u8; N], ProviderFailure> {
        let observed = self
            .events
            .borrow()
            .iter()
            .filter_map(|event| {
                // gather only updates for this algorithm
                if let Event::Update(algorithm, bytes) = event
                    && *algorithm == self.algorithm
                {
                    return Some(bytes.as_slice());
                }
                None
            })
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(observed, self.expected_input);
        self.events.borrow_mut().push(Event::Finish(self.algorithm));
        // fail only after the complete input assertion
        if matches!(self.failure, Failure::Finish(algorithm) if algorithm == self.algorithm) {
            return Err(ProviderFailure);
        }
        Ok(self.output)
    }
}

struct TestProvider {
    expected_input: Vec<u8>,
    sha1: [u8; 20],
    sha256: [u8; 32],
    failure: Failure,
    events: Rc<RefCell<Vec<Event>>>,
}

impl TestProvider {
    // create a test-only scripted provider that never claims to hash input
    fn new(expected_input: &[u8]) -> Self {
        Self {
            expected_input: expected_input.to_vec(),
            sha1: SHA1,
            sha256: SHA256,
            failure: Failure::None,
            events: Rc::new(RefCell::new(Vec::new())),
        }
    }

    // return a stable copy of the observable provider transcript
    fn events(&self) -> Vec<Event> {
        self.events.borrow().clone()
    }

    // count one exact event kind without depending on error text
    fn count(&self, expected: &Event) -> usize {
        self.events()
            .iter()
            .filter(|event| *event == expected)
            .count()
    }

    // return exact positive chunks observed by one digest state
    fn updates(&self, expected: Algorithm) -> Vec<Vec<u8>> {
        self.events()
            .into_iter()
            .filter_map(|event| {
                // exclude lifecycle events and the other algorithm
                if let Event::Update(algorithm, bytes) = event
                    && algorithm == expected
                {
                    return Some(bytes);
                }
                None
            })
            .collect()
    }
}

impl ShaProvider for TestProvider {
    type Sha1 = TestState<20>;
    type Sha256 = TestState<32>;

    // return one instrumented legacy sha-1 state or one closed failure
    fn sha1(&mut self) -> Result<Self::Sha1, ProviderFailure> {
        self.events
            .borrow_mut()
            .push(Event::Initialize(Algorithm::Sha1));
        // reject a configured initialization exactly once
        if matches!(self.failure, Failure::Initialize(Algorithm::Sha1)) {
            return Err(ProviderFailure);
        }
        Ok(TestState {
            algorithm: Algorithm::Sha1,
            expected_input: self.expected_input.clone(),
            output: self.sha1,
            failure: self.failure,
            events: Rc::clone(&self.events),
        })
    }

    // return one instrumented sha-256 state or one closed failure
    fn sha256(&mut self) -> Result<Self::Sha256, ProviderFailure> {
        self.events
            .borrow_mut()
            .push(Event::Initialize(Algorithm::Sha256));
        // reject a configured initialization exactly once
        if matches!(self.failure, Failure::Initialize(Algorithm::Sha256)) {
            return Err(ProviderFailure);
        }
        Ok(TestState {
            algorithm: Algorithm::Sha256,
            expected_input: self.expected_input.clone(),
            output: self.sha256,
            failure: self.failure,
            events: Rc::clone(&self.events),
        })
    }
}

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
    // create one finite reader with an observable terminal operation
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
    // emit bounded positive fragments before one explicit terminal result
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        assert!(!output.is_empty());
        self.requests.push(output.len());
        // emit the next positive fragment while bytes remain
        if self.offset < self.bytes.len() {
            let count = self
                .max_chunk
                .min(output.len())
                .min(self.bytes.len() - self.offset);
            output[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
            self.offset += count;
            return Ok(count);
        }
        assert_eq!(self.terminal_calls, 0, "reader retried after terminal");
        self.terminal_calls += 1;
        // expose the configured terminal without retrying interruption
        match self.terminal {
            Terminal::Eof => Ok(0),
            Terminal::Error(kind) => Err(kind.into()),
        }
    }
}

// extract one held reason without requiring the admitted body to implement debug
fn held<T>(result: Result<T, Hold>) -> Hold {
    // reject accidental body release on a held path
    match result {
        Err(reason) => reason,
        Ok(_) => panic!("body was released instead of held"),
    }
}

// admit sha-1 only after every fragment and a clean terminal read
#[test]
fn sha1_releases_exact_body_after_fragmented_clean_eof() {
    let mut provider = TestProvider::new(CHECK);
    let mut reader = ObservedReader::new(CHECK, 2, Terminal::Eof);
    let body = read_selected(
        &mut reader,
        Declared::Sha1(SHA1),
        CHECK.len(),
        &mut provider,
    )
    .expect("scripted matching sha-1 should admit the complete body");
    assert_eq!(body.as_bytes(), CHECK);
    assert_eq!(reader.terminal_calls, 1);
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha1)), 1);
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha1)), 1);
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha256)), 0);
    assert_eq!(
        provider.updates(Algorithm::Sha1),
        vec![
            b"12".to_vec(),
            b"34".to_vec(),
            b"56".to_vec(),
            b"78".to_vec(),
            b"9".to_vec(),
        ]
    );
}

// admit sha-256 only after every fragment and a clean terminal read
#[test]
fn sha256_releases_exact_body_after_fragmented_clean_eof() {
    let mut provider = TestProvider::new(CHECK);
    let mut reader = ObservedReader::new(CHECK, 3, Terminal::Eof);
    let body = read_selected(&mut reader, Declared::Sha256(SHA256), 64, &mut provider)
        .expect("scripted matching sha-256 should admit the complete body");
    assert_eq!(body.as_bytes(), CHECK);
    assert_eq!(reader.terminal_calls, 1);
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha256)), 1);
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha256)), 1);
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha1)), 0);
    assert_eq!(
        provider.updates(Algorithm::Sha256),
        vec![b"123".to_vec(), b"456".to_vec(), b"789".to_vec()]
    );
}

// reject the selected sha-256 without constructing a weaker sha-1 state
#[test]
fn selected_sha256_mismatch_never_downshifts_to_sha1() {
    let mut provider = TestProvider::new(CHECK);
    let mut reader = ObservedReader::new(CHECK, 4, Terminal::Eof);
    let declared = assess(&[
        ("x-amz-checksum-sha1", "98O8HYCOBHMq32eZZczDTKeuNEE="),
        (
            "x-amz-checksum-sha256",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        ),
    ])
    .expect("reviewed canonical declarations should select sha-256");
    let result = read_selected(&mut reader, declared, CHECK.len(), &mut provider);
    assert_eq!(held(result), Hold::ChecksumMismatch);
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha256)), 1);
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha256)), 1);
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha1)), 0);
}

// reject absent checksum metadata without touching body or provider
#[test]
fn absent_checksum_holds_before_read_or_provider_construction() {
    let mut provider = TestProvider::new(&[]);
    let mut reader = ObservedReader::new(CHECK, 9, Terminal::Eof);
    let result = read_selected(&mut reader, Declared::Absent, CHECK.len(), &mut provider);
    assert_eq!(held(result), Hold::NoChecksum);
    assert_eq!(reader.offset, 0);
    assert!(reader.requests.is_empty());
    assert!(provider.events().is_empty());
}

// keep crc verification independent from every sha provider state
#[test]
fn crc_body_path_never_constructs_a_sha_state() {
    let mut provider = TestProvider::new(&[]);
    provider.failure = Failure::Initialize(Algorithm::Sha1);
    let mut reader = ObservedReader::new(CHECK, 2, Terminal::Eof);
    let body = read_selected(
        &mut reader,
        Declared::Crc(Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26])),
        CHECK.len(),
        &mut provider,
    )
    .expect("matching crc should use the frozen crc verifier");
    assert_eq!(body.as_bytes(), CHECK);
    assert!(provider.events().is_empty());
}

// map initialization failure before reading and without retry or detail leakage
#[test]
fn sha_initialization_failure_holds_before_read_without_retry() {
    let mut provider = TestProvider::new(CHECK);
    provider.failure = Failure::Initialize(Algorithm::Sha256);
    let mut reader = ObservedReader::new(CHECK, 9, Terminal::Eof);
    let result = read_selected(
        &mut reader,
        Declared::Sha256(SHA256),
        CHECK.len(),
        &mut provider,
    );
    assert_eq!(held(result), Hold::DigestProvider);
    assert_eq!(format!("{:?}", Hold::DigestProvider), "DigestProvider");
    assert_eq!(reader.offset, 0);
    assert!(reader.requests.is_empty());
    assert_eq!(provider.count(&Event::Initialize(Algorithm::Sha256)), 1);
}

// map update failure after one fragment without finishing or retrying
#[test]
fn sha_update_failure_holds_without_finish_or_retry() {
    let mut provider = TestProvider::new(CHECK);
    provider.failure = Failure::Update(Algorithm::Sha1);
    let mut reader = ObservedReader::new(CHECK, 2, Terminal::Eof);
    let result = read_selected(
        &mut reader,
        Declared::Sha1(SHA1),
        CHECK.len(),
        &mut provider,
    );
    assert_eq!(held(result), Hold::DigestProvider);
    assert_eq!(reader.offset, 2);
    assert_eq!(reader.terminal_calls, 0);
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha1)), 0);
    assert_eq!(
        provider.events(),
        [
            Event::Initialize(Algorithm::Sha1),
            Event::Update(Algorithm::Sha1, CHECK[..2].to_vec()),
        ]
    );
}

// map finish failure only after a complete body and clean eof
#[test]
fn sha_finish_failure_holds_after_clean_eof_without_retry() {
    let mut provider = TestProvider::new(CHECK);
    provider.failure = Failure::Finish(Algorithm::Sha1);
    let mut reader = ObservedReader::new(CHECK, 3, Terminal::Eof);
    let result = read_selected(
        &mut reader,
        Declared::Sha1(SHA1),
        CHECK.len(),
        &mut provider,
    );
    assert_eq!(held(result), Hold::DigestProvider);
    assert_eq!(reader.offset, CHECK.len());
    assert_eq!(reader.terminal_calls, 1);
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha1)), 1);
}

// prefer late transport failure over any digest finalization
#[test]
fn late_read_failure_holds_without_finishing_sha() {
    let mut provider = TestProvider::new(CHECK);
    let mut reader = ObservedReader::new(CHECK, 3, Terminal::Error(ErrorKind::Interrupted));
    let result = read_selected(
        &mut reader,
        Declared::Sha256(SHA256),
        CHECK.len(),
        &mut provider,
    );
    assert_eq!(held(result), Hold::Read);
    assert_eq!(reader.offset, CHECK.len());
    assert_eq!(reader.terminal_calls, 1);
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha256)), 0);
}

// prefer the byte cap over digest finalization after one excess byte
#[test]
fn excess_byte_holds_without_finishing_sha() {
    let input = b"123456789!ignored";
    let mut provider = TestProvider::new(CHECK);
    let mut reader = ObservedReader::new(input, input.len(), Terminal::Eof);
    let result = read_selected(
        &mut reader,
        Declared::Sha256(SHA256),
        CHECK.len(),
        &mut provider,
    );
    assert_eq!(held(result), Hold::TooLarge);
    assert_eq!(reader.offset, CHECK.len() + 1);
    assert_eq!(reader.terminal_calls, 0);
    assert_eq!(reader.requests.last(), Some(&1));
    assert_eq!(provider.count(&Event::Finish(Algorithm::Sha256)), 0);
}
