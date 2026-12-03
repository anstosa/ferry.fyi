//! Isolated lifecycle tests for one bounded original-asset chunk.

mod static_asset_source;

use static_asset_source::{
    AssetInputs, AvailableSidecars, BodyRecipe, Coding, OriginalPump, OriginalWindow,
    PositionalRead, Precompressed, Step, body_recipe, plan,
};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::rc::Rc;

#[derive(Default)]
struct Meter {
    asks: RefCell<Vec<(u64, usize)>>,
    pulled: Cell<usize>,
    drops: Cell<usize>,
}

struct Tracked<R> {
    inner: R,
    meter: Rc<Meter>,
}

impl<R: PositionalRead> PositionalRead for Tracked<R> {
    // track the requested offset and bound as well as successful bytes
    fn read_at(&mut self, bytes: &mut [u8], offset: u64) -> io::Result<usize> {
        self.meter.asks.borrow_mut().push((offset, bytes.len()));
        let count = self.inner.read_at(bytes, offset)?;
        self.meter.pulled.set(self.meter.pulled.get() + count);
        Ok(count)
    }
}

impl<R> Drop for Tracked<R> {
    // witness release of the only owned source wrapper
    fn drop(&mut self) {
        self.meter.drops.set(self.meter.drops.get() + 1);
    }
}

// retain counters while transferring the source into the pump
fn monitor<R>(inner: R) -> (Tracked<R>, Rc<Meter>) {
    let meter = Rc::new(Meter::default());
    (
        Tracked {
            inner,
            meter: Rc::clone(&meter),
        },
        meter,
    )
}

enum ReadEvent {
    Short(usize),
    Error(ErrorKind),
    Overreport,
}

struct MemorySource {
    bytes: Vec<u8>,
    events: VecDeque<ReadEvent>,
}

impl PositionalRead for MemorySource {
    // simulate explicit short reads without a hidden cursor
    fn read_at(&mut self, output: &mut [u8], offset: u64) -> io::Result<usize> {
        let limit = match self.events.pop_front() {
            None => output.len(),
            Some(ReadEvent::Short(limit)) => limit.min(output.len()),
            Some(ReadEvent::Error(kind)) => return Err(kind.into()),
            Some(ReadEvent::Overreport) => return Ok(output.len() + 1),
        };
        let start = (offset as usize).min(self.bytes.len());
        let end = (start + limit).min(self.bytes.len());
        output[..end - start].copy_from_slice(&self.bytes[start..end]);
        Ok(end - start)
    }
}

enum WriteEvent {
    Short(usize),
    Error(ErrorKind),
    Overreport,
}

#[derive(Default)]
struct Sink {
    events: VecDeque<WriteEvent>,
    bytes: Vec<u8>,
    calls: usize,
}

impl Write for Sink {
    // count attempted mutations separately from accepted bytes
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        let count = match self.events.pop_front() {
            None => bytes.len(),
            Some(WriteEvent::Short(count)) => count.min(bytes.len()),
            Some(WriteEvent::Error(kind)) => return Err(kind.into()),
            Some(WriteEvent::Overreport) => return Ok(bytes.len() + 1),
        };
        self.bytes.extend(&bytes[..count]);
        Ok(count)
    }

    // materializing source bytes never flushes the enclosing response
    fn flush(&mut self) -> io::Result<()> {
        panic!("source pump must not flush");
    }
}

// prepare the static sender's original metadata without touching a file
fn asset(size: u64, range: Option<&str>) -> AssetInputs<'_> {
    AssetInputs {
        source_length: size,
        range,
        if_range_fresh: true,
        not_modified: false,
        head: false,
        compressible: true,
        accept_encoding: None,
        cache_control: None,
        available_sidecars: AvailableSidecars::default(),
    }
}

// extract only a source-backed plan for a test reader
fn window(input: &AssetInputs<'_>) -> OriginalWindow {
    let BodyRecipe::Original(window) = body_recipe(plan(input)) else {
        panic!("expected original");
    };
    window
}

// use offset-sensitive bytes rather than a compressible constant fixture
fn sample(size: usize) -> Vec<u8> {
    let mut seed = 1_u32;
    (0..size)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect()
}

// use the already proven source decision before passing bytes to the consumer
#[test]
fn plans_keep_bodyless_sidecars_and_original_distinct() {
    let mut input = asset(4096, None);
    assert_eq!(window(&input).bounds(), (0, 4096));
    assert_eq!(window(&input).coding(), None);
    input.accept_encoding = Some("gzip");
    assert_eq!(window(&input).bounds(), (0, 4096));
    assert_eq!(window(&input).coding(), Some(Coding::Gzip));
    input.available_sidecars.gzip = true;
    assert_eq!(
        body_recipe(plan(&input)),
        BodyRecipe::NeedsVerifiedSidecar(Precompressed::Gzip)
    );
    input.range = Some("bytes=113-2160");
    assert_eq!(window(&input).bounds(), (113, 2161));
    assert_eq!(window(&input).coding(), Some(Coding::Gzip));
    input.head = true;
    assert_eq!(body_recipe(plan(&input)), BodyRecipe::NoBody);
    input.range = None;
    assert_eq!(body_recipe(plan(&input)), BodyRecipe::NoBody);
    input.not_modified = true;
    assert_eq!(body_recipe(plan(&input)), BodyRecipe::NoBody);
    input.not_modified = false;
    input.range = Some("bytes=-4097");
    assert_eq!(body_recipe(plan(&input)), BodyRecipe::OutsideSource);
    input.head = false;
    input.accept_encoding = None;
    input.range = Some("bytes=10-20");
    assert_eq!(window(&input).bounds(), (10, 21));
    assert_eq!(window(&input).coding(), None);
    input.source_length = 1 << 53;
    assert_eq!(body_recipe(plan(&input)), BodyRecipe::OutsideSource);
}

// keep one partially accepted chunk across a sink pause and interruption
#[test]
fn pending_chunk_blocks_prefetch_and_preserves_offsets() {
    let original = sample(64);
    let select = window(&asset(64, Some("bytes=7-23")));
    let memory = MemorySource {
        bytes: original.clone(),
        events: VecDeque::from([
            ReadEvent::Short(5),
            ReadEvent::Error(ErrorKind::Interrupted),
            ReadEvent::Error(ErrorKind::WouldBlock),
        ]),
    };
    let (source, meter) = monitor(memory);
    let mut slab = [0; 8];
    let mut pump = OriginalPump::new(source, select, &mut slab).unwrap();
    let mut consumer = Sink {
        events: VecDeque::from([
            WriteEvent::Short(2),
            WriteEvent::Error(ErrorKind::WouldBlock),
            WriteEvent::Error(ErrorKind::Interrupted),
        ]),
        ..Sink::default()
    };
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Accepted(2));
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Backpressured);
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Retry);
    assert_eq!(meter.asks.borrow().as_slice(), &[(7, 8)]);
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Accepted(3));
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Retry);
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Backpressured);
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Accepted(8));
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Accepted(4));
    assert_eq!(
        meter.asks.borrow().as_slice(),
        &[(7, 8), (12, 8), (12, 8), (12, 8), (20, 4)]
    );
    assert_eq!(meter.pulled.get(), 17);
    assert_eq!(meter.drops.get(), 1);
    assert_eq!(consumer.bytes, &original[7..24]);
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Complete);
    pump.cancel();
    assert_eq!(pump.step(&mut consumer).unwrap(), Step::Complete);
    assert_eq!(consumer.calls, 6);
}

// treat premature eof or bogus reported counts as permanent failures
#[test]
fn io_errors_release_without_reporting_completion() {
    let selected = window(&asset(8, None));
    let faults = [
        (vec![], vec![], ErrorKind::UnexpectedEof),
        (
            vec![ReadEvent::Error(ErrorKind::Other)],
            vec![],
            ErrorKind::Other,
        ),
        (
            vec![
                ReadEvent::Short(3),
                ReadEvent::Error(ErrorKind::PermissionDenied),
            ],
            vec![],
            ErrorKind::PermissionDenied,
        ),
        (vec![ReadEvent::Overreport], vec![], ErrorKind::InvalidData),
        (vec![], vec![WriteEvent::Short(0)], ErrorKind::WriteZero),
        (vec![], vec![WriteEvent::Overreport], ErrorKind::InvalidData),
        (
            vec![],
            vec![WriteEvent::Error(ErrorKind::BrokenPipe)],
            ErrorKind::BrokenPipe,
        ),
    ];
    // no failure may read or write again after retiring the source
    for (read, write, expected) in faults {
        let memory = MemorySource {
            bytes: vec![1, 2, 3],
            events: read.into(),
        };
        let (source, meter) = monitor(memory);
        let mut slab = [0; 4];
        let mut pump = OriginalPump::new(source, selected, &mut slab).unwrap();
        let mut consumer = Sink {
            events: write.into(),
            ..Sink::default()
        };
        let mut result = pump.step(&mut consumer);
        // source failures may occur after an already accepted prefix
        if matches!(result, Ok(Step::Accepted(3))) {
            assert_eq!(consumer.bytes, &[1, 2, 3]);
            result = pump.step(&mut consumer);
        } else {
            assert!(consumer.bytes.is_empty());
        }
        assert_eq!(result.unwrap_err().kind(), expected);
        assert_eq!(meter.drops.get(), 1);
        let asks = meter.asks.borrow().len();
        let calls = consumer.calls;
        pump.cancel();
        assert_eq!(pump.step(&mut consumer).unwrap_err().kind(), expected);
        assert_eq!((meter.asks.borrow().len(), consumer.calls), (asks, calls));
    }
}

// test the memory bound independently of a socket's configured capacity
#[test]
fn slab_capacity_is_checked_before_source_io() {
    for (size, valid) in [(16 * 1024, true), (16 * 1024 + 1, false)] {
        let (source, meter) = monitor(MemorySource {
            bytes: vec![1],
            events: VecDeque::new(),
        });
        let mut slab = vec![0; size];
        let result = OriginalPump::new(source, window(&asset(1, None)), &mut slab);
        assert_eq!(result.is_ok(), valid);
        drop(result);
        assert_eq!(meter.drops.get(), 1);
        assert!(meter.asks.borrow().is_empty());
        assert_eq!(meter.pulled.get(), 0);
    }
}

// prove ownership close paths without depending on another poll
#[test]
fn zero_size_invalid_slab_and_plain_drop_do_not_leak_sources() {
    let mut slab = [0; 16];
    let mut consumer = Sink::default();
    let (source, zero) = monitor(MemorySource {
        bytes: vec![],
        events: VecDeque::new(),
    });
    let mut empty = OriginalPump::new(source, window(&asset(0, None)), &mut slab).unwrap();
    assert_eq!(empty.step(&mut consumer).unwrap(), Step::Complete);
    assert_eq!(zero.drops.get(), 1);
    assert!(zero.asks.borrow().is_empty());
    assert_eq!(consumer.calls, 0);
    let (source, invalid) = monitor(MemorySource {
        bytes: vec![1],
        events: VecDeque::new(),
    });
    assert!(
        matches!(OriginalPump::new(source, window(&asset(1, None)), &mut []),
        Err(error) if error.kind() == ErrorKind::InvalidInput)
    );
    assert_eq!(invalid.drops.get(), 1);
    assert!(invalid.asks.borrow().is_empty());
    let (source, cancelled) = monitor(MemorySource {
        bytes: vec![1; 16],
        events: VecDeque::new(),
    });
    let mut dropped = OriginalPump::new(source, window(&asset(16, None)), &mut slab).unwrap();
    consumer.events.push_back(WriteEvent::Short(1));
    assert_eq!(dropped.step(&mut consumer).unwrap(), Step::Accepted(1));
    drop(dropped);
    assert_eq!(cancelled.drops.get(), 1);
    assert_eq!(consumer.bytes, &[1]);
}

// create one generated private source with an independent cursor witness
fn file_fixture(name: &str, bytes: &[u8]) -> (File, File) {
    let scratch = std::env::var("FERRY_STATIC_SOURCE_SCRATCH").unwrap();
    assert!(scratch.starts_with("/dev/shm/ferry-p3-static-source-"));
    assert!(!scratch["/dev/shm/ferry-p3-static-source-".len()..].contains('/'));
    let mut writer = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(Path::new(&scratch).join(name))
        .unwrap();
    writer.write_all(bytes).unwrap();
    drop(writer);
    let mut file = File::open(Path::new(&scratch).join(name)).unwrap();
    file.seek(SeekFrom::Start(9)).unwrap();
    let cursor = file.try_clone().unwrap();
    (file, cursor)
}

// stop at a real kernel backpressure indication on the anonymous channel
fn block<R: PositionalRead>(
    pump: &mut OriginalPump<'_, R>,
    send: &mut UnixStream,
    meter: &Meter,
    length: usize,
    slab_bytes: usize,
) -> usize {
    let mut accepted = 0;
    for _ in 0..4096 {
        match pump.step(send).unwrap() {
            Step::Accepted(n) => accepted += n,
            Step::Retry => {}
            Step::Backpressured => {
                let asks = meter.asks.borrow().len();
                let bytes = meter.pulled.get();
                assert!(bytes < length);
                assert!(bytes >= accepted && bytes - accepted <= slab_bytes);
                assert!(accepted < length);
                // no pulls may occur during repeated blocked writes
                for _ in 0..16 {
                    assert_eq!(pump.step(send).unwrap(), Step::Backpressured);
                }
                assert_eq!(
                    (meter.asks.borrow().len(), meter.pulled.get()),
                    (asks, bytes)
                );
                assert_eq!(meter.drops.get(), 0);
                return accepted;
            }
            other => panic!("expected backpressure before terminal outcome: {other:?}"),
        }
    }
    panic!("never reached backpressure");
}

// first fill the test channel to real would-block without assuming its size
fn prefill(send: &mut UnixStream) -> usize {
    let bytes = [0xa5; 4096];
    let mut filled = 0;
    // cap test writes rather than relying on a particular kernel queue size
    for _ in 0..1024 {
        match send.write(&bytes) {
            Ok(n) if n > 0 => filled += n,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                assert!(filled > 0);
                return filled;
            }
            other => panic!("unexpected test prefill: {other:?}"),
        }
    }
    panic!("test channel did not fill within the bound");
}

// verify the known channel prefill separately from any pumped source bytes
fn without_prefill(received: &[u8], amount: usize) -> &[u8] {
    assert!(received[..amount].iter().all(|&item| item == 0xa5));
    &received[amount..]
}

// accept only immediately available bytes without ever blocking the test
fn drain(peer: &mut UnixStream, delivered: &mut Vec<u8>) -> bool {
    let mut buf = [0; 8192];
    loop {
        match peer.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) => delivered.extend(&buf[..n]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => return false,
            Err(error) => panic!("unexpected peer read: {error}"),
        }
    }
}

// prove real socket backpressure then byte-exact resumed consumption
#[test]
fn real_file_original_span_resumes_without_overread() {
    const BYTES: usize = 64 * 1024;
    const CHUNK: usize = 4096;
    let original = sample(BYTES);
    let (file, mut cursor) = file_fixture("resume.bin", &original);
    let select = window(&asset(BYTES as u64, Some("bytes=19-65479")));
    let (start, end) = select.bounds();
    let (source, meter) = monitor(file);
    let (mut send, mut peer) = UnixStream::pair().unwrap();
    send.set_nonblocking(true).unwrap();
    peer.set_nonblocking(true).unwrap();
    let initial = prefill(&mut send);
    let mut slab = [0; CHUNK];
    let mut pump = OriginalPump::new(source, select, &mut slab).unwrap();
    let mut accepted = block(&mut pump, &mut send, &meter, (end - start) as usize, CHUNK);
    let mut delivered = Vec::new();
    let mut complete = false;
    // continue only when the consumer is draining again
    for _ in 0..4096 {
        assert!(!drain(&mut peer, &mut delivered));
        match pump.step(&mut send).unwrap() {
            Step::Accepted(n) => accepted += n,
            Step::Complete => {
                complete = true;
                break;
            }
            Step::Retry | Step::Backpressured => {}
            other => panic!("unexpected resume result: {other:?}"),
        }
    }
    assert!(complete);
    assert_eq!(accepted as u64, end - start);
    assert_eq!(meter.drops.get(), 1);
    drop(send);
    assert!(drain(&mut peer, &mut delivered));
    assert_eq!(
        without_prefill(&delivered, initial),
        &original[start as usize..end as usize]
    );
    assert_eq!(meter.pulled.get() as u64, end - start);
    assert_eq!(cursor.stream_position().unwrap(), 9);
    // every request remains inside the selected original and slab
    assert!(meter.asks.borrow().iter().all(|&(offset, requested)| {
        offset >= start && requested > 0 && requested <= CHUNK && offset + requested as u64 <= end
    }));
}

// prove both explicit cancellation and observed disconnect before source eof
#[test]
fn real_backpressure_cancel_and_disconnect_retire_incomplete_sources() {
    let original = sample(64 * 1024);
    // each branch gets one independently owned original source and channel
    for (explicit, name) in [(true, "cancel.bin"), (false, "disconnect.bin")] {
        let (file, cursor) = file_fixture(name, &original);
        drop(cursor);
        let select = window(&asset(original.len() as u64, None));
        let (source, meter) = monitor(file);
        let (mut send, mut peer) = UnixStream::pair().unwrap();
        send.set_nonblocking(true).unwrap();
        peer.set_nonblocking(true).unwrap();
        let initial = prefill(&mut send);
        let mut slab = [0; 4096];
        let mut pump = OriginalPump::new(source, select, &mut slab).unwrap();
        let accepted = block(&mut pump, &mut send, &meter, original.len(), 4096);
        let read = meter.pulled.get();
        let asks = meter.asks.borrow().len();
        // distinguish an explicit abort from the sink's terminal error
        if explicit {
            pump.cancel();
            assert_eq!(pump.step(&mut send).unwrap(), Step::Cancelled);
            pump.cancel();
            assert_eq!(pump.step(&mut send).unwrap(), Step::Cancelled);
            let mut prefix = Vec::new();
            assert!(!drain(&mut peer, &mut prefix));
            assert_eq!(without_prefill(&prefix, initial), &original[..accepted]);
            drop(peer);
        } else {
            drop(peer);
            let kind = pump.step(&mut send).unwrap_err().kind();
            assert!(matches!(
                kind,
                ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
            ));
            assert_eq!(pump.step(&mut send).unwrap_err().kind(), kind);
        }
        assert_eq!(meter.drops.get(), 1);
        assert_eq!(
            (meter.pulled.get(), meter.asks.borrow().len()),
            (read, asks)
        );
        assert!(read < original.len());
    }
}
