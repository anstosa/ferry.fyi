use super::*;
use std::cell::Cell;
use std::io::{self, IoSlice};
use std::panic::{self, AssertUnwindSafe};
use std::task::Poll;

/// build one frontend frame
fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 4).expect("test frame length");
    let mut bytes = Vec::with_capacity(body.len() + 5);
    bytes.push(tag);
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body);
    bytes
}

/// build one boundary-only cycle
fn sync_probe() -> Vec<u8> {
    frame(b'S', b"")
}

/// build one empty-query cycle
fn empty_probe() -> Vec<u8> {
    frame(b'Q', b"\0")
}

/// accept one scalar prefix
fn accept(tap: &mut WriteTap, offered: &[u8], count: usize) -> Poll<io::Result<usize>> {
    tap.poll_write(offered, |actual| {
        assert_eq!(actual, offered);
        Poll::Ready(Ok(count))
    })
}

/// require the exact successful write result
fn assert_ready_ok(result: Poll<io::Result<usize>>, expected: usize) {
    assert!(matches!(result, Poll::Ready(Ok(count)) if count == expected));
}

/// require one queued completion
fn assert_cycle(tap: &mut WriteTap, cycle: FrontendCycle, accepted_end: u64) {
    assert_eq!(
        tap.pop_cycle(),
        Some(CycleEnd {
            cycle,
            accepted_end,
        })
    );
}

/// observe only bytes the wrapped scalar write accepted
#[test]
fn scalar_partial_writes_complete_only_at_the_accepted_boundary() {
    let bytes = empty_probe();

    // split at every interior boundary
    for split in 1..bytes.len() {
        let mut tap = WriteTap::new();
        assert!(matches!(accept(&mut tap, &bytes, split), Poll::Ready(Ok(n)) if n == split));
        assert_eq!(tap.state(), WriteState::Partial);
        assert_eq!(tap.pop_cycle(), None);
        assert!(
            matches!(accept(&mut tap, &bytes[split..], bytes.len() - split), Poll::Ready(Ok(n)) if n == bytes.len() - split)
        );
        assert_eq!(tap.state(), WriteState::AtBoundary);
        assert_cycle(&mut tap, FrontendCycle::EmptyProbe, bytes.len() as u64);
        assert_eq!(tap.pop_cycle(), None);
    }
}

/// ignore an offered suffix the wrapped write did not accept
#[test]
fn malformed_unaccepted_suffix_is_inert() {
    let selected = sync_probe();
    let malformed = frame(b'X', b"");
    let mut offered = selected.clone();
    offered.extend_from_slice(&malformed);
    let mut tap = WriteTap::new();

    assert_ready_ok(accept(&mut tap, &offered, selected.len()), selected.len());
    assert_eq!(tap.state(), WriteState::AtBoundary);
    assert_cycle(&mut tap, FrontendCycle::SyncProbe, selected.len() as u64);

    let next = empty_probe();
    assert_ready_ok(accept(&mut tap, &next, next.len()), next.len());
    assert_cycle(
        &mut tap,
        FrontendCycle::EmptyProbe,
        (selected.len() + next.len()) as u64,
    );
}

/// preserve order and absolute accepted offsets across writes
#[test]
fn multiple_cycles_are_queued_in_wire_order_with_exact_offsets() {
    let first = sync_probe();
    let second = empty_probe();
    let third = sync_probe();
    let offered = [first.as_slice(), second.as_slice(), third.as_slice()].concat();
    let mut tap = WriteTap::new();

    assert_ready_ok(accept(&mut tap, &offered, offered.len()), offered.len());
    assert_eq!(tap.state(), WriteState::AtBoundary);
    assert_cycle(&mut tap, FrontendCycle::SyncProbe, first.len() as u64);
    assert_cycle(
        &mut tap,
        FrontendCycle::EmptyProbe,
        (first.len() + second.len()) as u64,
    );
    assert_cycle(&mut tap, FrontendCycle::SyncProbe, offered.len() as u64);
    assert_eq!(tap.pop_cycle(), None);
}

/// exercise every two-slice division and accepted prefix
#[test]
fn vectored_writes_observe_every_accepted_prefix_across_every_split() {
    let bytes = empty_probe();

    // divide the same cycle at every boundary
    for split in 0..=bytes.len() {
        // accept every nonempty prefix
        for count in 1..=bytes.len() {
            let mut tap = WriteTap::new();
            let calls = Cell::new(0);
            let offered = [
                IoSlice::new(&[]),
                IoSlice::new(&bytes[..split]),
                IoSlice::new(&bytes[split..]),
                IoSlice::new(&[]),
            ];
            let result = tap.poll_write_vectored(&offered, |actual| {
                calls.set(calls.get() + 1);
                let flattened: Vec<u8> = actual
                    .iter()
                    .flat_map(|slice| slice.iter().copied())
                    .collect();
                assert_eq!(flattened, bytes);
                Poll::Ready(Ok(count))
            });
            assert_eq!(calls.get(), 1);
            assert_ready_ok(result, count);

            // a proper prefix must not publish early
            if count < bytes.len() {
                assert_eq!(tap.state(), WriteState::Partial);
                assert_eq!(tap.pop_cycle(), None);
                assert_ready_ok(
                    accept(&mut tap, &bytes[count..], bytes.len() - count),
                    bytes.len() - count,
                );
            }
            assert_eq!(tap.state(), WriteState::AtBoundary);
            assert_cycle(&mut tap, FrontendCycle::EmptyProbe, bytes.len() as u64);
            assert_eq!(tap.pop_cycle(), None);
        }
    }
}

/// do not accept bytes from pending or retryable outcomes
#[test]
fn pending_interrupted_and_would_block_leave_the_stream_untouched() {
    let bytes = sync_probe();
    let mut tap = WriteTap::new();
    let pending_calls = Cell::new(0);

    assert!(matches!(
        tap.poll_write(&bytes, |actual| {
            pending_calls.set(pending_calls.get() + 1);
            assert_eq!(actual, bytes);
            Poll::Pending
        }),
        Poll::Pending
    ));
    assert_eq!(pending_calls.get(), 1);
    assert_eq!(tap.state(), WriteState::AtBoundary);
    assert_eq!(tap.pop_cycle(), None);

    // both retryable error kinds preserve the same boundary
    for kind in [io::ErrorKind::Interrupted, io::ErrorKind::WouldBlock] {
        let result = tap.poll_write(&bytes, |_| Poll::Ready(Err(io::Error::from(kind))));
        let Poll::Ready(Err(error)) = result else {
            panic!("retryable write returned a different result");
        };
        assert_eq!(error.kind(), kind);
        assert_eq!(tap.state(), WriteState::AtBoundary);
        assert_eq!(tap.pop_cycle(), None);
    }

    assert_ready_ok(accept(&mut tap, &bytes, bytes.len()), bytes.len());
    assert_cycle(&mut tap, FrontendCycle::SyncProbe, bytes.len() as u64);
}

/// treat an empty accepted write as a no-op but nonempty write-zero as terminal
#[test]
fn write_zero_is_held_only_when_nonempty_bytes_were_offered() {
    let mut tap = WriteTap::new();
    assert_ready_ok(accept(&mut tap, b"", 0), 0);
    assert_eq!(tap.state(), WriteState::AtBoundary);

    let bytes = sync_probe();
    assert_ready_ok(accept(&mut tap, &bytes, 0), 0);
    assert_eq!(tap.state(), WriteState::Held(WriteHold::WriteZero));
    assert_eq!(tap.pop_cycle(), None);
}

/// preserve the fatal transport error while suppressing stale evidence
#[test]
fn fatal_transport_error_clears_evidence_and_stays_held() {
    let bytes = sync_probe();
    let mut tap = WriteTap::new();
    assert_ready_ok(accept(&mut tap, &bytes, bytes.len()), bytes.len());

    let result = tap.poll_write(b"later", |_| {
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "synthetic transport failure",
        )))
    });
    let Poll::Ready(Err(error)) = result else {
        panic!("fatal write returned a different result");
    };
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(error.to_string(), "synthetic transport failure");
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Transport));
    assert_eq!(tap.pop_cycle(), None);

    let calls = Cell::new(0);
    assert_ready_ok(
        tap.poll_write(&bytes, |_| {
            calls.set(calls.get() + 1);
            Poll::Ready(Ok(2))
        }),
        2,
    );
    assert_eq!(calls.get(), 1);
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Transport));
    assert_eq!(tap.pop_cycle(), None);
}

/// propagate the original panic but make unknown write progress fail closed
#[test]
fn callback_unwind_holds_transport_and_preserves_the_original_panic() {
    let bytes = sync_probe();
    let mut tap = WriteTap::new();
    assert_ready_ok(accept(&mut tap, &bytes, bytes.len()), bytes.len());

    let panic = panic::catch_unwind(AssertUnwindSafe(|| {
        tap.poll_write(b"possibly written", |_| -> Poll<io::Result<usize>> {
            panic::panic_any(73_u64)
        })
    }))
    .expect_err("writer callback must unwind");
    assert_eq!(panic.downcast_ref::<u64>(), Some(&73));
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Transport));
    assert_eq!(tap.pop_cycle(), None);

    let calls = Cell::new(0);
    assert_ready_ok(
        tap.poll_write(&bytes, |_| {
            calls.set(calls.get() + 1);
            Poll::Ready(Ok(bytes.len()))
        }),
        bytes.len(),
    );
    assert_eq!(calls.get(), 1);
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Transport));
    assert_eq!(tap.pop_cycle(), None);
}

/// reject an impossible scalar count without inventing accepted bytes
#[test]
fn invalid_write_count_holds_without_resynchronizing() {
    let bytes = sync_probe();
    let mut tap = WriteTap::new();
    assert_ready_ok(
        tap.poll_write(&bytes, |_| Poll::Ready(Ok(bytes.len() + 1))),
        bytes.len() + 1,
    );
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Count));
    assert_eq!(tap.pop_cycle(), None);

    assert_ready_ok(accept(&mut tap, &bytes, bytes.len()), bytes.len());
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Count));
    assert_eq!(tap.pop_cycle(), None);
}

/// reject an impossible vectored count using the aggregate offered length
#[test]
fn invalid_vectored_count_uses_the_total_offered_length() {
    let bytes = sync_probe();
    let offered = [IoSlice::new(&bytes[..2]), IoSlice::new(&bytes[2..])];
    let mut tap = WriteTap::new();

    assert_ready_ok(
        tap.poll_write_vectored(&offered, |_| Poll::Ready(Ok(bytes.len() + 1))),
        bytes.len() + 1,
    );
    assert_eq!(tap.state(), WriteState::Held(WriteHold::Count));
    assert_eq!(tap.pop_cycle(), None);
}

/// hold numeric offset overflow and discard prior evidence
#[test]
fn accepted_offset_overflow_suppresses_evidence() {
    let first = sync_probe();
    let mut tap = WriteTap::new();
    assert_ready_ok(accept(&mut tap, &first, first.len()), first.len());

    tap.accepted = u64::MAX - 1;
    let next = empty_probe();
    assert_ready_ok(accept(&mut tap, &next, next.len()), next.len());
    assert_eq!(tap.state(), WriteState::Held(WriteHold::OffsetOverflow));
    assert_eq!(tap.pop_cycle(), None);
}

/// make accepted malformed shape sticky and suppress earlier evidence
#[test]
fn accepted_shape_failure_suppresses_evidence_and_does_not_resynchronize() {
    let selected = sync_probe();
    let malformed = frame(b'X', b"");
    let mut tap = WriteTap::new();
    assert_ready_ok(accept(&mut tap, &selected, selected.len()), selected.len());
    assert_ready_ok(
        accept(&mut tap, &malformed, malformed.len()),
        malformed.len(),
    );
    assert_eq!(
        tap.state(),
        WriteState::Held(WriteHold::Shape(ShapeHold::UnsupportedMessage))
    );
    assert_eq!(tap.pop_cycle(), None);

    let valid = empty_probe();
    assert_ready_ok(accept(&mut tap, &valid, valid.len()), valid.len());
    assert_eq!(
        tap.state(),
        WriteState::Held(WriteHold::Shape(ShapeHold::UnsupportedMessage))
    );
    assert_eq!(tap.pop_cycle(), None);
}

/// fail closed rather than dropping a fifth undrained completion
#[test]
fn completion_capacity_overflow_suppresses_all_evidence() {
    let cycle = sync_probe();
    let offered = cycle.repeat(COMPLETION_CAP + 1);
    let mut tap = WriteTap::new();

    assert_ready_ok(accept(&mut tap, &offered, offered.len()), offered.len());
    assert_eq!(tap.state(), WriteState::Held(WriteHold::CompletionCapacity));
    assert_eq!(tap.pop_cycle(), None);
}

/// permit bounded FIFO reuse after consumers drain old completions
#[test]
fn drained_completion_slots_are_reused_in_fifo_order() {
    let sync = sync_probe();
    let empty = empty_probe();
    let first = [sync.as_slice(), empty.as_slice(), sync.as_slice()].concat();
    let mut tap = WriteTap::new();
    assert_ready_ok(accept(&mut tap, &first, first.len()), first.len());
    assert_cycle(&mut tap, FrontendCycle::SyncProbe, sync.len() as u64);
    assert_cycle(
        &mut tap,
        FrontendCycle::EmptyProbe,
        (sync.len() + empty.len()) as u64,
    );

    let second = [empty.as_slice(), sync.as_slice(), empty.as_slice()].concat();
    assert_ready_ok(accept(&mut tap, &second, second.len()), second.len());
    let first_end = first.len() as u64;
    assert_cycle(&mut tap, FrontendCycle::SyncProbe, first_end);
    assert_cycle(
        &mut tap,
        FrontendCycle::EmptyProbe,
        first_end + empty.len() as u64,
    );
    assert_cycle(
        &mut tap,
        FrontendCycle::SyncProbe,
        first_end + empty.len() as u64 + sync.len() as u64,
    );
    assert_cycle(
        &mut tap,
        FrontendCycle::EmptyProbe,
        (first.len() + second.len()) as u64,
    );
    assert_eq!(tap.pop_cycle(), None);
}
