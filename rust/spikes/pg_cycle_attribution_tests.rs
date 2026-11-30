use super::*;

// build one ordinary typed backend frame
fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 4).expect("test frame length");
    let mut bytes = Vec::with_capacity(body.len() + 5);
    bytes.push(tag);
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body);
    bytes
}

// observe one normal original command boundary
fn observed_original(tag: &str, status: u8) -> Terminal {
    let mut command_body = tag.as_bytes().to_vec();
    command_body.push(0);
    let bytes = [frame(b'C', &command_body), frame(b'Z', &[status])].concat();
    let mut observer = Observer::new();
    // require the existing observer to delimit the whole original cycle
    match observer.observe(&bytes).expect("normal original accepted") {
        wire::Progress::Complete { terminal, consumed } => {
            assert_eq!(consumed, bytes.len());
            terminal
        }
        wire::Progress::NeedMore => panic!("normal original must be complete"),
    }
}

// establish a lease that already owns an open transaction
fn transaction_lease() -> Lease {
    let mut lease = Lease::from_confirmed_idle();
    assert!(lease.start(Operation::Begin));
    assert_eq!(
        lease.original_boundary(Command::Begin, Ready::Transaction),
        Some(Outcome::Succeeded)
    );
    lease
}

// finish one attributed original after its egress fence
fn attributed(owner: u64, terminal: Terminal) -> Receipt {
    let mut window = Window::new(owner, Ready::Transaction);
    assert_eq!(window.dispatched(Dispatch::Original { owner }), Ok(()));
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(window.replied(Reply::Original(terminal)), Ok(()));
    // extract the only permitted receipt
    match window.finish().expect("attributed original completes") {
        Progress::Complete(receipt) => receipt,
        Progress::Pending => panic!("sealed and drained original must complete"),
    }
}

// keep a leading helper from supplying the original receipt
#[test]
fn auxiliary_ready_before_original_cannot_complete_original() {
    let owner = 17;
    let terminal = Terminal {
        command: Command::Statement,
        ready: Ready::Idle,
    };
    let mut window = Window::new(owner, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::Prepare)),
        Ok(())
    );
    assert_eq!(window.dispatched(Dispatch::Original { owner }), Ok(()));
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::Prepare,
            ready: Ready::Idle,
        }),
        Ok(())
    );
    assert_eq!(window.finish(), Ok(Progress::Pending));
    assert_eq!(window.replied(Reply::Original(terminal)), Ok(()));
    let Progress::Complete(receipt) = window.finish().expect("original completes") else {
        panic!("original reply must issue the receipt")
    };
    assert_eq!(receipt.owner(), owner);
    assert_eq!(receipt.terminal(), terminal);
}

// keep a trailing helper from replacing the original receipt
#[test]
fn auxiliary_ready_after_original_preserves_original_receipt() {
    let owner = 23;
    let terminal = Terminal {
        command: Command::Begin,
        ready: Ready::Transaction,
    };
    let mut window = Window::new(owner, Ready::Idle);
    assert_eq!(window.dispatched(Dispatch::Original { owner }), Ok(()));
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::CloseStatement)),
        Ok(())
    );
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(window.replied(Reply::Original(terminal)), Ok(()));
    assert_eq!(window.finish(), Ok(Progress::Pending));
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::CloseStatement,
            ready: Ready::Transaction,
        }),
        Ok(())
    );
    let Progress::Complete(receipt) = window.finish().expect("tail drains") else {
        panic!("drained tail must issue the receipt")
    };
    assert_eq!(receipt.owner(), owner);
    assert_eq!(receipt.terminal(), terminal);
}

// cover every matched bounded ordering of prepare, original, and close
#[test]
fn matched_prepare_original_close_interleavings_drain_after_seal() {
    const DISPATCH: bool = false;
    const REPLY: bool = true;
    let schedules = [
        [DISPATCH, DISPATCH, DISPATCH, REPLY, REPLY, REPLY],
        [DISPATCH, DISPATCH, REPLY, DISPATCH, REPLY, REPLY],
        [DISPATCH, DISPATCH, REPLY, REPLY, DISPATCH, REPLY],
        [DISPATCH, REPLY, DISPATCH, DISPATCH, REPLY, REPLY],
        [DISPATCH, REPLY, DISPATCH, REPLY, DISPATCH, REPLY],
    ];
    let dispatches = [
        Dispatch::Auxiliary(Auxiliary::Prepare),
        Dispatch::Original { owner: 31 },
        Dispatch::Auxiliary(Auxiliary::CloseStatement),
    ];
    let terminal = Terminal {
        command: Command::Begin,
        ready: Ready::Transaction,
    };
    let replies = [
        Reply::Auxiliary {
            kind: Auxiliary::Prepare,
            ready: Ready::Idle,
        },
        Reply::Original(terminal),
        Reply::Auxiliary {
            kind: Auxiliary::CloseStatement,
            ready: Ready::Transaction,
        },
    ];

    // exhaust all five order-preserving interleavings
    for schedule in schedules {
        let mut window = Window::new(31, Ready::Idle);
        let mut sent = 0;
        let mut received = 0;
        // apply each bounded action in its declared order
        for (step, is_reply) in schedule.into_iter().enumerate() {
            // distinguish accepted writes from matched replies
            if is_reply {
                assert_eq!(window.replied(replies[received]), Ok(()));
                received += 1;
            } else {
                assert_eq!(window.dispatched(dispatches[sent]), Ok(()));
                sent += 1;
                // seal as soon as the complete egress shape exists
                if sent == dispatches.len() {
                    assert_eq!(window.seal_egress(), Ok(()));
                }
            }
            // no proper prefix may issue the original receipt
            if step + 1 < schedule.len() {
                assert_eq!(window.finish(), Ok(Progress::Pending));
            }
        }
        let Progress::Complete(receipt) = window.finish().expect("matched drain completes") else {
            panic!("complete interleaving must issue")
        };
        assert_eq!(receipt.owner(), 31);
        assert_eq!(receipt.terminal(), terminal);
    }
}

// reject a convenient later match instead of searching past the FIFO head
#[test]
fn out_of_order_reply_holds_strict_fifo_stickily() {
    let terminal = Terminal {
        command: Command::Statement,
        ready: Ready::Idle,
    };
    let mut window = Window::new(37, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::Prepare)),
        Ok(())
    );
    assert_eq!(window.dispatched(Dispatch::Original { owner: 37 }), Ok(()));
    assert_eq!(
        window.replied(Reply::Original(terminal)),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::Prepare,
            ready: Ready::Idle,
        }),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(window.finish(), Err(Hold::UnexpectedReply));
}

// require both the exact owner and one unique original dispatch
#[test]
fn original_dispatch_requires_exact_owner_and_uniqueness() {
    let mut wrong_owner = Window::new(41, Ready::Idle);
    assert_eq!(
        wrong_owner.dispatched(Dispatch::Original { owner: 42 }),
        Err(Hold::DifferentOwner)
    );
    assert_eq!(
        wrong_owner.dispatched(Dispatch::Original { owner: 41 }),
        Err(Hold::DifferentOwner)
    );

    let mut duplicate = Window::new(43, Ready::Idle);
    assert_eq!(
        duplicate.dispatched(Dispatch::Original { owner: 43 }),
        Ok(())
    );
    assert_eq!(
        duplicate.dispatched(Dispatch::Original { owner: 43 }),
        Err(Hold::DuplicateOriginal)
    );
    assert_eq!(duplicate.seal_egress(), Err(Hold::DuplicateOriginal));
}

// preserve missing dispatch attribution as the first permanent hold
#[test]
fn unattributed_dispatch_is_sticky() {
    let mut window = Window::new(47, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Unattributed),
        Err(Hold::UnattributedDispatch)
    );
    assert_eq!(
        window.dispatched(Dispatch::Original { owner: 47 }),
        Err(Hold::UnattributedDispatch)
    );
    assert_eq!(window.finish(), Err(Hold::UnattributedDispatch));
}

// preserve an unclassified backend cycle as the first permanent hold
#[test]
fn unclassified_reply_is_sticky() {
    let mut window = Window::new(53, Ready::Idle);
    assert_eq!(window.dispatched(Dispatch::Original { owner: 53 }), Ok(()));
    assert_eq!(
        window.replied(Reply::Unclassified),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(
        window.replied(Reply::Original(Terminal {
            command: Command::Statement,
            ready: Ready::Idle,
        })),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(window.finish(), Err(Hold::UnexpectedReply));
}

// reject a helper status change without adopting it as latest state
#[test]
fn helper_status_mismatch_holds_without_substitution() {
    let terminal = Terminal {
        command: Command::Begin,
        ready: Ready::Transaction,
    };
    let mut window = Window::new(59, Ready::Idle);
    assert_eq!(window.dispatched(Dispatch::Original { owner: 59 }), Ok(()));
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::SyncProbe)),
        Ok(())
    );
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(window.replied(Reply::Original(terminal)), Ok(()));
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::SyncProbe,
            ready: Ready::Idle,
        }),
        Err(Hold::NonNeutralAuxiliary)
    );
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::SyncProbe,
            ready: Ready::Transaction,
        }),
        Err(Hold::NonNeutralAuxiliary)
    );
    assert_eq!(window.finish(), Err(Hold::NonNeutralAuxiliary));
}

// keep a failed helper from supplying original proof even at idle
#[test]
fn auxiliary_error_is_sticky_without_original_proof() {
    let mut window = Window::new(60, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::Prepare)),
        Ok(())
    );
    assert_eq!(window.dispatched(Dispatch::Original { owner: 60 }), Ok(()));
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(
        window.replied(Reply::AuxiliaryError(Auxiliary::Prepare)),
        Err(Hold::AuxiliaryFailed)
    );
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::Prepare,
            ready: Ready::Idle,
        }),
        Err(Hold::AuxiliaryFailed)
    );
    assert_eq!(window.finish(), Err(Hold::AuxiliaryFailed));
}

// reject every late write once the exact egress shape is fenced
#[test]
fn write_after_fence_is_sticky() {
    let mut window = Window::new(61, Ready::Idle);
    assert_eq!(window.dispatched(Dispatch::Original { owner: 61 }), Ok(()));
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::EmptyProbe)),
        Err(Hold::DispatchAfterFence)
    );
    assert_eq!(
        window.replied(Reply::Original(Terminal {
            command: Command::Statement,
            ready: Ready::Idle,
        })),
        Err(Hold::DispatchAfterFence)
    );
}

// prove four bounded slots wrap without changing FIFO ownership
#[test]
fn four_slot_ring_wraps_and_drains_in_order() {
    let owner = 67;
    let terminal = Terminal {
        command: Command::Statement,
        ready: Ready::Idle,
    };
    let mut window = Window::new(owner, Ready::Idle);
    let first = [Auxiliary::Prepare, Auxiliary::SyncProbe];
    // fill and drain the first two physical slots
    for kind in first {
        assert_eq!(window.dispatched(Dispatch::Auxiliary(kind)), Ok(()));
    }
    // consume the same two classes in FIFO order
    for kind in first {
        assert_eq!(
            window.replied(Reply::Auxiliary {
                kind,
                ready: Ready::Idle,
            }),
            Ok(())
        );
    }
    let tail = [
        Dispatch::Original { owner },
        Dispatch::Auxiliary(Auxiliary::CloseStatement),
        Dispatch::Auxiliary(Auxiliary::EmptyProbe),
        Dispatch::Auxiliary(Auxiliary::Prepare),
    ];
    // refill exactly four outstanding slots across the wrap boundary
    for event in tail {
        assert_eq!(window.dispatched(event), Ok(()));
    }
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(window.replied(Reply::Original(terminal)), Ok(()));
    let tail_kinds = [
        Auxiliary::CloseStatement,
        Auxiliary::EmptyProbe,
        Auxiliary::Prepare,
    ];
    // drain the wrapped tail without searching ahead
    for kind in tail_kinds {
        assert_eq!(
            window.replied(Reply::Auxiliary {
                kind,
                ready: Ready::Idle,
            }),
            Ok(())
        );
    }
    let Progress::Complete(receipt) = window.finish().expect("wrapped ring drains") else {
        panic!("wrapped ring must issue")
    };
    assert_eq!(receipt.owner(), owner);
    assert_eq!(receipt.terminal(), terminal);
}

// treat a fifth outstanding cycle as permanently lost attribution evidence
#[test]
fn four_slot_overflow_is_sticky() {
    let mut window = Window::new(71, Ready::Idle);
    let bounded = [
        Dispatch::Auxiliary(Auxiliary::Prepare),
        Dispatch::Original { owner: 71 },
        Dispatch::Auxiliary(Auxiliary::SyncProbe),
        Dispatch::Auxiliary(Auxiliary::CloseStatement),
    ];
    // fill only the model's four bounded outstanding slots
    for event in bounded {
        assert_eq!(window.dispatched(event), Ok(()));
    }
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::EmptyProbe)),
        Err(Hold::PendingCapacity)
    );
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::Prepare,
            ready: Ready::Idle,
        }),
        Err(Hold::PendingCapacity)
    );
    assert_eq!(window.finish(), Err(Hold::PendingCapacity));
}

// refuse to fence a helper-only shape without an original dispatch
#[test]
fn cannot_seal_before_original_dispatch() {
    let mut window = Window::new(73, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::EmptyProbe)),
        Ok(())
    );
    assert_eq!(window.seal_egress(), Err(Hold::MissingOriginal));
    assert_eq!(
        window.dispatched(Dispatch::Original { owner: 73 }),
        Err(Hold::MissingOriginal)
    );
    assert_eq!(window.finish(), Err(Hold::MissingOriginal));
}

// issue exactly one receipt and reject every later observation
#[test]
fn completed_window_is_one_shot() {
    let owner = 79;
    let terminal = Terminal {
        command: Command::Statement,
        ready: Ready::Idle,
    };
    let mut window = Window::new(owner, Ready::Idle);
    assert_eq!(window.dispatched(Dispatch::Original { owner }), Ok(()));
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(window.replied(Reply::Original(terminal)), Ok(()));
    assert!(matches!(window.finish(), Ok(Progress::Complete(_))));
    assert_eq!(window.finish(), Err(Hold::AlreadyComplete));
    assert_eq!(window.seal_egress(), Err(Hold::AlreadyComplete));
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::Prepare)),
        Err(Hold::AlreadyComplete)
    );
    assert_eq!(
        window.replied(Reply::Original(terminal)),
        Err(Hold::AlreadyComplete)
    );
}

// apply observer-proven commit and rollback receipts to preexisting leases
#[test]
fn normal_commit_and_rollback_receipts_drive_lease_boundaries() {
    let cases = [
        (
            Operation::Commit,
            "COMMIT",
            Command::Commit,
            Outcome::Committed,
        ),
        (
            Operation::Rollback,
            "ROLLBACK",
            Command::Rollback,
            Outcome::RolledBack,
        ),
    ];
    // connect each normal wire boundary through attribution into the lease
    for (operation, tag, command, outcome) in cases {
        let mut lease = transaction_lease();
        assert!(lease.start(operation));
        let terminal = observed_original(tag, b'I');
        assert_eq!(terminal.command, command);
        let receipt = attributed(83, terminal);
        assert_eq!(
            lease.original_boundary(receipt.terminal().command, receipt.terminal().ready),
            Some(outcome)
        );
        assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
    }
}

// never reuse a lease after possible cancellation despite a valid terminal
#[test]
fn cancellation_stress_never_reuses_completed_lease() {
    // repeat both normal transaction endings through fresh owned windows
    for iteration in 0..64 {
        // alternate the two ordinary terminal classes
        let (operation, tag, outcome) = match iteration % 2 {
            0 => (Operation::Commit, "COMMIT", Outcome::Committed),
            _ => (Operation::Rollback, "ROLLBACK", Outcome::RolledBack),
        };
        let mut lease = transaction_lease();
        assert!(lease.start(operation));
        assert!(lease.mark_cancel_possible());
        let terminal = observed_original(tag, b'I');
        let receipt = attributed(89 + iteration, terminal);
        assert_eq!(
            lease.original_boundary(receipt.terminal().command, receipt.terminal().ready),
            Some(outcome)
        );
        assert_eq!(
            lease.return_decision(),
            ReturnDecision::Retire(RetireReason::PossiblyCancelled)
        );
        assert!(!lease.start(Operation::Read));
    }
}
