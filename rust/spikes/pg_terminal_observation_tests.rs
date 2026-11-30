use super::*;

/// builds one ordinary typed backend frame.
fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 4).expect("test frame length");
    let mut bytes = Vec::with_capacity(body.len() + 5);
    bytes.push(tag);
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body);
    bytes
}

/// builds one ordinary CommandComplete frame.
fn command_complete(tag: &str) -> Vec<u8> {
    let mut body = tag.as_bytes().to_vec();
    body.push(0);
    frame(b'C', &body)
}

/// builds one ordinary ErrorResponse frame.
fn error_response() -> Vec<u8> {
    frame(b'E', b"SERROR\0C40001\0Mserialization failure\0\0")
}

/// builds one ordinary ReadyForQuery frame.
fn ready(status: u8) -> Vec<u8> {
    frame(b'Z', &[status])
}

/// joins backend frames without changing their contents.
fn stream(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.concat()
}

/// observes one complete stream in a single offered slice.
fn complete(bytes: &[u8]) -> (Terminal, usize) {
    let mut observer = Observer::new();
    match observer.observe(bytes).expect("ordinary stream accepted") {
        Progress::Complete { terminal, consumed } => (terminal, consumed),
        Progress::NeedMore => panic!("complete test stream needs more bytes"),
    }
}

/// distinguishes transaction-control completions and their exact ready states.
#[test]
fn observes_exact_command_and_ready_statuses() {
    let cases = [
        ("SELECT 12", b'I', Command::Statement, Ready::Idle),
        ("UPDATE 3", b'T', Command::Statement, Ready::Transaction),
        ("BEGIN", b'T', Command::Begin, Ready::Transaction),
        ("COMMIT", b'I', Command::Commit, Ready::Idle),
        ("ROLLBACK", b'I', Command::Rollback, Ready::Idle),
    ];

    // exercise each supported ordinary completion
    for (tag, status, expected_command, expected_ready) in cases {
        let bytes = stream(&[command_complete(tag), ready(status)]);
        assert_eq!(
            complete(&bytes),
            (
                Terminal {
                    command: expected_command,
                    ready: expected_ready,
                },
                bytes.len(),
            )
        );
    }
}

/// treats ErrorResponse as the command result once ReadyForQuery arrives.
#[test]
fn observes_error_then_ready() {
    let bytes = stream(&[error_response(), ready(b'E')]);
    assert_eq!(
        complete(&bytes),
        (
            Terminal {
                command: Command::Error,
                ready: Ready::FailedTransaction,
            },
            bytes.len(),
        )
    );
}

/// lets a deferred error supersede an earlier success before the sync boundary.
#[test]
fn deferred_error_supersedes_command_complete() {
    let bytes = stream(&[
        command_complete("INSERT 0 1"),
        error_response(),
        ready(b'I'),
    ]);
    assert_eq!(
        complete(&bytes),
        (
            Terminal {
                command: Command::Error,
                ready: Ready::Idle,
            },
            bytes.len(),
        )
    );
}

/// allows asynchronous notice metadata between result and ready
#[test]
fn notice_between_result_and_ready_is_allowed() {
    let bytes = stream(&[
        command_complete("SELECT 1"),
        frame(b'N', b"SNOTICE\0Mcache refreshed\0\0"),
        ready(b'I'),
    ]);
    assert_eq!(
        complete(&bytes),
        (
            Terminal {
                command: Command::Statement,
                ready: Ready::Idle,
            },
            bytes.len(),
        )
    );
}

/// holds when intermediate query metadata follows a completed result
#[test]
fn intermediate_metadata_after_result_holds() {
    let intermediates = [
        frame(b'2', b""),
        frame(b'n', b""),
        frame(b'T', &[0, 0]),
        frame(b'D', &[0, 1, 0, 0, 0, 1, b'x']),
    ];

    // cover each ordinary intermediate message class
    for intermediate in intermediates {
        let bytes = stream(&[command_complete("SELECT 1"), intermediate]);
        let mut observer = Observer::new();
        assert_eq!(observer.observe(&bytes), Err(Hold::ConflictingResults));
    }
}

/// ignores ordinary extended-query and asynchronous metadata without retaining rows.
#[test]
fn ignores_metadata_without_retaining_row_bytes() {
    let data_row = [0, 1, 0, 0, 0, 3, b'a', b'b', b'c'];
    let notification = [0, 0, 0, 7, b'f', b'e', b'r', b'r', b'y', 0, b'o', b'k', 0];
    let mut metadata = stream(&[
        frame(b'2', b""),
        frame(b'T', &[0, 0]),
        frame(b'D', &data_row),
        frame(b'N', b"SNOTICE\0Mcache refreshed\0\0"),
        frame(b'S', b"application_name\0ferry\0"),
        frame(b'A', &notification),
        frame(b'n', b""),
    ]);
    let mut observer = Observer::new();
    assert_eq!(observer.observe(&metadata), Ok(Progress::NeedMore));

    // prove skipped source storage is no longer consulted
    metadata.fill(0xff);
    let terminal = stream(&[command_complete("SELECT 1"), ready(b'I')]);
    assert_eq!(
        observer.observe(&terminal),
        Ok(Progress::Complete {
            terminal: Terminal {
                command: Command::Statement,
                ready: Ready::Idle,
            },
            consumed: terminal.len(),
        })
    );
}

/// resumes correctly at every possible division of a normal stream.
#[test]
fn accepts_every_split_point() {
    let bytes = stream(&[
        frame(b'2', b""),
        frame(b'D', &[0, 1, 0, 0, 0, 1, b'x']),
        command_complete("SELECT 1"),
        ready(b'I'),
    ]);

    // divide before and after every byte
    for split in 0..=bytes.len() {
        let mut observer = Observer::new();
        match split.cmp(&bytes.len()) {
            std::cmp::Ordering::Less => {
                assert_eq!(observer.observe(&bytes[..split]), Ok(Progress::NeedMore));
                assert_eq!(
                    observer.observe(&bytes[split..]),
                    Ok(Progress::Complete {
                        terminal: Terminal {
                            command: Command::Statement,
                            ready: Ready::Idle,
                        },
                        consumed: bytes.len() - split,
                    }),
                    "split at {split}"
                );
            }
            std::cmp::Ordering::Equal => assert_eq!(
                observer.observe(&bytes),
                Ok(Progress::Complete {
                    terminal: Terminal {
                        command: Command::Statement,
                        ready: Ready::Idle,
                    },
                    consumed: bytes.len(),
                })
            ),
            std::cmp::Ordering::Greater => unreachable!("bounded split"),
        }
    }
}

/// resumes a normal stream when every offered slice is one byte.
#[test]
fn accepts_one_byte_chunks() {
    let bytes = stream(&[
        frame(b'N', b"SNOTICE\0Mhello\0\0"),
        command_complete("ROLLBACK"),
        ready(b'I'),
    ]);
    let mut observer = Observer::new();

    // offer the stream at its narrowest possible granularity
    for (index, byte) in bytes.iter().enumerate() {
        let progress = observer.observe(std::slice::from_ref(byte));
        match index + 1 == bytes.len() {
            false => assert_eq!(progress, Ok(Progress::NeedMore), "byte {index}"),
            true => assert_eq!(
                progress,
                Ok(Progress::Complete {
                    terminal: Terminal {
                        command: Command::Rollback,
                        ready: Ready::Idle,
                    },
                    consumed: 1,
                })
            ),
        }
    }
}

/// stops exactly at ReadyForQuery and leaves a trailing async frame to the caller.
#[test]
fn reports_consumed_offset_before_trailing_async_frame() {
    let terminal = stream(&[command_complete("SELECT 4"), ready(b'I')]);
    let trailing = frame(
        b'A',
        &[0, 0, 0, 7, b'f', b'e', b'r', b'r', b'y', 0, b'o', b'k', 0],
    );
    let offered = stream(&[terminal.clone(), trailing.clone()]);
    let (observed, consumed) = complete(&offered);

    assert_eq!(
        observed,
        Terminal {
            command: Command::Statement,
            ready: Ready::Idle,
        }
    );
    assert_eq!(consumed, terminal.len());
    assert_eq!(&offered[consumed..], trailing);
}

/// holds when an aligned ReadyForQuery lacks command evidence.
#[test]
fn ready_without_command_holds_permanently() {
    let mut observer = Observer::new();
    assert_eq!(observer.observe(&ready(b'I')), Err(Hold::MissingCommand));
    assert_eq!(
        observer.observe(&command_complete("SELECT 1")),
        Err(Hold::MissingCommand)
    );
}

/// holds on the legitimate but deliberately out-of-scope EmptyQueryResponse.
#[test]
fn empty_query_response_is_out_of_scope() {
    let mut observer = Observer::new();
    assert_eq!(
        observer.observe(&frame(b'I', b"")),
        Err(Hold::UnsupportedMessage)
    );
    assert_eq!(
        observer.observe(&ready(b'I')),
        Err(Hold::UnsupportedMessage)
    );
}

/// holds on a valid multi-result sequence outside the single-command contract.
#[test]
fn duplicate_command_complete_holds() {
    let bytes = stream(&[
        command_complete("SELECT 1"),
        command_complete("UPDATE 1"),
        ready(b'I'),
    ]);
    let mut observer = Observer::new();
    assert_eq!(observer.observe(&bytes), Err(Hold::ConflictingResults));
    assert_eq!(
        observer.observe(&ready(b'I')),
        Err(Hold::ConflictingResults)
    );
}

/// holds on an ordinary completion tag outside the trusted command subset.
#[test]
fn unsupported_command_complete_fails_closed() {
    let mut observer = Observer::new();
    assert_eq!(
        observer.observe(&command_complete("CREATE TABLE")),
        Err(Hold::UnsupportedCommand)
    );
    assert_eq!(
        observer.observe(&ready(b'I')),
        Err(Hold::UnsupportedCommand)
    );
}

/// rejects any attempt to reuse a completed single-cycle observer.
#[test]
fn use_after_complete_holds() {
    let bytes = stream(&[command_complete("SELECT 1"), ready(b'I')]);
    let mut observer = Observer::new();
    assert!(matches!(
        observer.observe(&bytes),
        Ok(Progress::Complete { .. })
    ));
    assert_eq!(observer.observe(&[]), Err(Hold::AlreadyComplete));
}

/// requests more bytes for every proper prefix of a normal terminal stream.
#[test]
fn truncated_normal_input_needs_more() {
    let bytes = stream(&[frame(b'2', b""), command_complete("SELECT 19"), ready(b'I')]);

    // stop at every truncated position
    for end in 0..bytes.len() {
        let mut observer = Observer::new();
        assert_eq!(
            observer.observe(&bytes[..end]),
            Ok(Progress::NeedMore),
            "prefix ending at {end}"
        );
    }
}

/// keeps a transport-loss retirement despite a later syntactically valid reply.
#[test]
fn valid_reply_cannot_resolve_prior_uncertainty() {
    let bytes = stream(&[command_complete("UPDATE 1"), ready(b'I')]);
    let (terminal, _) = complete(&bytes);
    let mut lease = Lease::from_confirmed_idle();
    assert!(lease.start(Operation::Write));
    assert_eq!(lease.lose_transport(), Some(Outcome::MutationUnconfirmed));
    assert_eq!(
        lease.return_decision(),
        ReturnDecision::Retire(RetireReason::TransportLost)
    );

    assert_eq!(
        lease.original_boundary(terminal.command, terminal.ready),
        None
    );
    assert_eq!(
        lease.return_decision(),
        ReturnDecision::Retire(RetireReason::TransportLost)
    );
    assert!(!lease.start(Operation::Read));
}

/// prevents a valid reply from making a possibly cancelled lease reusable.
#[test]
fn valid_reply_does_not_enable_cancel_misreuse() {
    let bytes = stream(&[command_complete("UPDATE 1"), ready(b'I')]);
    let (terminal, _) = complete(&bytes);
    let mut lease = Lease::from_confirmed_idle();
    assert!(lease.start(Operation::Write));
    assert!(lease.mark_cancel_possible());
    assert_eq!(
        lease.original_boundary(terminal.command, terminal.ready),
        Some(Outcome::Succeeded)
    );
    assert_eq!(
        lease.return_decision(),
        ReturnDecision::Retire(RetireReason::PossiblyCancelled)
    );
    assert!(!lease.start(Operation::Read));
}

/// requires rollback before reusing a lease left in an open transaction.
#[test]
fn open_transaction_requires_observed_rollback() {
    let begin_bytes = stream(&[command_complete("BEGIN"), ready(b'T')]);
    let rollback_bytes = stream(&[command_complete("ROLLBACK"), ready(b'I')]);
    let (begin, _) = complete(&begin_bytes);
    let (rollback, _) = complete(&rollback_bytes);
    let mut lease = Lease::from_confirmed_idle();

    assert!(lease.start(Operation::Begin));
    assert_eq!(
        lease.original_boundary(begin.command, begin.ready),
        Some(Outcome::Succeeded)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::RollbackFirst);
    assert!(lease.start(Operation::Rollback));
    assert_eq!(
        lease.original_boundary(rollback.command, rollback.ready),
        Some(Outcome::RolledBack)
    );
    assert_eq!(lease.return_decision(), ReturnDecision::Reuse);
}

/// retires a lease when a valid frame is semantically wrong for its operation.
#[test]
fn valid_but_mismatched_reply_fails_closed() {
    let bytes = stream(&[command_complete("COMMIT"), ready(b'I')]);
    let (terminal, _) = complete(&bytes);
    let mut lease = Lease::from_confirmed_idle();
    assert!(lease.start(Operation::Read));
    assert_eq!(
        lease.original_boundary(terminal.command, terminal.ready),
        Some(Outcome::Unconfirmed)
    );
    assert_eq!(
        lease.return_decision(),
        ReturnDecision::Retire(RetireReason::MissingOrContradictoryBoundary)
    );
}
