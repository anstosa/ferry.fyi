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

/// joins backend frames without changing their contents.
fn stream(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.concat()
}

/// builds one ordinary ParameterDescription frame.
fn parameter_description(declared: u16, actual: usize) -> Vec<u8> {
    let mut body = Vec::with_capacity(2 + actual * 4);
    body.extend_from_slice(&declared.to_be_bytes());
    // represent each parameter with the ordinary PostgreSQL integer OID
    for _ in 0..actual {
        body.extend_from_slice(&23_u32.to_be_bytes());
    }
    frame(b't', &body)
}

/// builds one ordinary single-column RowDescription frame.
fn row_description() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&1_u16.to_be_bytes());
    body.extend_from_slice(b"value\0");
    body.extend_from_slice(&0_u32.to_be_bytes());
    body.extend_from_slice(&0_u16.to_be_bytes());
    body.extend_from_slice(&23_u32.to_be_bytes());
    body.extend_from_slice(&4_i16.to_be_bytes());
    body.extend_from_slice(&(-1_i32).to_be_bytes());
    body.extend_from_slice(&0_u16.to_be_bytes());
    frame(b'T', &body)
}

/// builds one ordinary ReadyForQuery frame.
fn ready(status: u8) -> Vec<u8> {
    frame(b'Z', &[status])
}

/// builds one normal prepare response that returns a description.
fn prepare_with_rows(status: u8) -> Vec<u8> {
    stream(&[
        frame(b'1', b""),
        parameter_description(1, 1),
        row_description(),
        ready(status),
    ])
}

/// builds one normal prepare response that returns no description.
fn prepare_without_rows(status: u8) -> Vec<u8> {
    stream(&[
        frame(b'1', b""),
        parameter_description(0, 0),
        frame(b'n', b""),
        ready(status),
    ])
}

/// builds one valid response for any helper kind.
fn valid_helper(kind: Auxiliary) -> Vec<u8> {
    match kind {
        Auxiliary::Prepare => prepare_without_rows(b'I'),
        Auxiliary::CloseStatement => stream(&[frame(b'3', b""), ready(b'I')]),
        Auxiliary::SyncProbe => ready(b'I'),
        Auxiliary::EmptyProbe => stream(&[frame(b'I', b""), ready(b'I')]),
    }
}

/// builds one ordinary diagnostic ErrorResponse frame.
fn error_response() -> Vec<u8> {
    frame(
        b'E',
        b"SERROR\0C0A000\0Mprepared statements unavailable\0\0",
    )
}

/// observes one complete auxiliary stream in a single offered slice.
fn complete(kind: Auxiliary, bytes: &[u8]) -> (AuxiliaryTerminal, usize) {
    let mut observer = AuxiliaryObserver::new(kind);
    match observer
        .observe(bytes)
        .expect("ordinary helper stream accepted")
    {
        AuxiliaryProgress::Complete { terminal, consumed } => (terminal, consumed),
        AuxiliaryProgress::NeedMore => panic!("complete helper stream needs more bytes"),
    }
}

/// checks one successful terminal without exposing its private representation.
fn assert_success(terminal: AuxiliaryTerminal, kind: Auxiliary, expected_ready: Ready) {
    assert_eq!(terminal.kind(), kind);
    assert_eq!(terminal.ready(), expected_ready);
    assert_eq!(terminal.outcome(), AuxiliaryOutcome::Succeeded);
}

/// checks every possible two-slice division of one normal prepare stream.
fn assert_every_prepare_split(bytes: &[u8], expected_ready: Ready) {
    // divide before and after every byte
    for split in 0..=bytes.len() {
        let mut observer = AuxiliaryObserver::new(Auxiliary::Prepare);
        match split.cmp(&bytes.len()) {
            std::cmp::Ordering::Less => {
                assert_eq!(
                    observer.observe(&bytes[..split]),
                    Ok(AuxiliaryProgress::NeedMore),
                    "first slice at {split}"
                );
                match observer
                    .observe(&bytes[split..])
                    .expect("second prepare slice accepted")
                {
                    AuxiliaryProgress::Complete { terminal, consumed } => {
                        assert_success(terminal, Auxiliary::Prepare, expected_ready);
                        assert_eq!(consumed, bytes.len() - split, "split at {split}");
                    }
                    AuxiliaryProgress::NeedMore => panic!("split at {split} must complete"),
                }
            }
            std::cmp::Ordering::Equal => {
                let (terminal, consumed) = complete(Auxiliary::Prepare, bytes);
                assert_success(terminal, Auxiliary::Prepare, expected_ready);
                assert_eq!(consumed, bytes.len());
            }
            std::cmp::Ordering::Greater => unreachable!("bounded split"),
        }
    }
}

/// accepts both PostgreSQL prepare description alternatives and exact ready states.
#[test]
fn prepare_accepts_row_description_or_no_data() {
    let cases = [
        (prepare_with_rows(b'I'), Ready::Idle),
        (prepare_without_rows(b'T'), Ready::Transaction),
        (prepare_with_rows(b'E'), Ready::FailedTransaction),
    ];

    // cover both prepare branches and every supported ready state
    for (bytes, expected_ready) in cases {
        let (terminal, consumed) = complete(Auxiliary::Prepare, &bytes);
        assert_success(terminal, Auxiliary::Prepare, expected_ready);
        assert_eq!(consumed, bytes.len());
    }
}

/// enforces agreement between the parameter count, total body, and bounded count.
#[test]
fn parameter_description_count_agrees_with_total_and_is_bounded() {
    let largest = stream(&[
        frame(b'1', b""),
        parameter_description(u16::MAX, usize::from(u16::MAX)),
        frame(b'n', b""),
        ready(b'I'),
    ]);
    let (terminal, consumed) = complete(Auxiliary::Prepare, &largest);
    assert_success(terminal, Auxiliary::Prepare, Ready::Idle);
    assert_eq!(consumed, largest.len());

    let invalid = [
        parameter_description(0, 1),
        parameter_description(2, 1),
        frame(b't', &[0, 0, 0]),
        parameter_description(0, usize::from(u16::MAX) + 1),
    ];
    // reject every count or total-size disagreement at the parameter boundary
    for description in invalid {
        let bytes = stream(&[frame(b'1', b""), description]);
        let mut observer = AuxiliaryObserver::new(Auxiliary::Prepare);
        assert_eq!(observer.observe(&bytes), Err(wire::Hold::FrameLength));
        assert_eq!(
            observer.observe(&prepare_without_rows(b'I')),
            Err(wire::Hold::FrameLength)
        );
    }
}

/// accepts only the exact normal close, empty-probe, and sync response grammars.
#[test]
fn non_prepare_helpers_accept_their_exact_shapes() {
    let cases = [
        (
            Auxiliary::CloseStatement,
            stream(&[frame(b'3', b""), ready(b'T')]),
            Ready::Transaction,
        ),
        (
            Auxiliary::EmptyProbe,
            stream(&[frame(b'I', b""), ready(b'I')]),
            Ready::Idle,
        ),
        (Auxiliary::SyncProbe, ready(b'E'), Ready::FailedTransaction),
    ];

    // prove each non-prepare grammar independently
    for (kind, bytes, expected_ready) in cases {
        let (terminal, consumed) = complete(kind, &bytes);
        assert_success(terminal, kind, expected_ready);
        assert_eq!(consumed, bytes.len());
    }
}

/// rejects wrong, missing, duplicate, or nonempty evidence for non-prepare helpers.
#[test]
fn non_prepare_helper_shape_failures_hold_stickily() {
    let cases = [
        (
            Auxiliary::CloseStatement,
            ready(b'I'),
            wire::Hold::MissingAuxiliaryEvidence,
        ),
        (
            Auxiliary::CloseStatement,
            frame(b'I', b""),
            wire::Hold::UnexpectedAuxiliaryMessage,
        ),
        (
            Auxiliary::CloseStatement,
            stream(&[frame(b'3', b""), frame(b'3', b"")]),
            wire::Hold::UnexpectedAuxiliaryMessage,
        ),
        (
            Auxiliary::CloseStatement,
            frame(b'3', &[0]),
            wire::Hold::FrameLength,
        ),
        (
            Auxiliary::EmptyProbe,
            ready(b'I'),
            wire::Hold::MissingAuxiliaryEvidence,
        ),
        (
            Auxiliary::EmptyProbe,
            frame(b'3', b""),
            wire::Hold::UnexpectedAuxiliaryMessage,
        ),
        (
            Auxiliary::EmptyProbe,
            stream(&[frame(b'I', b""), frame(b'I', b"")]),
            wire::Hold::UnexpectedAuxiliaryMessage,
        ),
        (
            Auxiliary::EmptyProbe,
            frame(b'I', &[0]),
            wire::Hold::FrameLength,
        ),
        (
            Auxiliary::SyncProbe,
            frame(b'1', b""),
            wire::Hold::UnexpectedAuxiliaryMessage,
        ),
        (
            Auxiliary::SyncProbe,
            frame(b'Z', b""),
            wire::Hold::FrameLength,
        ),
        (
            Auxiliary::SyncProbe,
            frame(b'Z', b"II"),
            wire::Hold::FrameLength,
        ),
    ];

    // prove an exact valid response cannot repair the first shape failure
    for (kind, bytes, expected) in cases {
        let mut observer = AuxiliaryObserver::new(kind);
        assert_eq!(observer.observe(&bytes), Err(expected));
        assert_eq!(observer.observe(&valid_helper(kind)), Err(expected));
    }
}

/// withholds a prepare receipt at returned description and every incomplete byte.
#[test]
fn prepare_does_not_complete_before_its_full_ready_frame() {
    let before_ready = stream(&[
        frame(b'1', b""),
        parameter_description(1, 1),
        row_description(),
    ]);
    let ready = ready(b'I');
    let mut observer = AuxiliaryObserver::new(Auxiliary::Prepare);
    assert_eq!(
        observer.observe(&before_ready),
        Ok(AuxiliaryProgress::NeedMore)
    );
    assert_eq!(
        observer.observe(&ready[..ready.len() - 1]),
        Ok(AuxiliaryProgress::NeedMore)
    );
    match observer
        .observe(&ready[ready.len() - 1..])
        .expect("last ready byte accepted")
    {
        AuxiliaryProgress::Complete { terminal, consumed } => {
            assert_success(terminal, Auxiliary::Prepare, Ready::Idle);
            assert_eq!(consumed, 1);
        }
        AuxiliaryProgress::NeedMore => panic!("last ready byte must complete"),
    }
}

/// resumes both normal prepare branches at every possible split point.
#[test]
fn prepares_accept_every_split_point() {
    assert_every_prepare_split(&prepare_with_rows(b'I'), Ready::Idle);
    assert_every_prepare_split(&prepare_without_rows(b'T'), Ready::Transaction);
}

/// resumes both normal prepare branches when each offered slice is one byte.
#[test]
fn prepares_accept_one_byte_chunks() {
    let cases = [
        (prepare_with_rows(b'I'), Ready::Idle),
        (prepare_without_rows(b'T'), Ready::Transaction),
    ];

    // exercise the scanner at its narrowest input granularity
    for (bytes, expected_ready) in cases {
        let mut observer = AuxiliaryObserver::new(Auxiliary::Prepare);
        // offer exactly one byte without changing the underlying stream
        for (index, byte) in bytes.iter().enumerate() {
            let progress = observer.observe(std::slice::from_ref(byte));
            match index + 1 == bytes.len() {
                false => assert_eq!(progress, Ok(AuxiliaryProgress::NeedMore), "byte {index}"),
                true => match progress.expect("last byte accepted") {
                    AuxiliaryProgress::Complete { terminal, consumed } => {
                        assert_success(terminal, Auxiliary::Prepare, expected_ready);
                        assert_eq!(consumed, 1);
                    }
                    AuxiliaryProgress::NeedMore => panic!("last byte must complete"),
                },
            }
        }
    }
}

/// ignores ordinary asynchronous frames and stops before trailing bytes exactly.
#[test]
fn asynchronous_frames_preserve_the_exact_terminal_offset() {
    let terminal = stream(&[
        frame(b'N', b"SNOTICE\0Mbefore parse\0\0"),
        frame(b'1', b""),
        frame(b'S', b"application_name\0ferry\0"),
        parameter_description(1, 1),
        frame(
            b'A',
            &[0, 0, 0, 7, b'f', b'e', b'r', b'r', b'y', 0, b'o', b'k', 0],
        ),
        row_description(),
        frame(b'N', b"SNOTICE\0Mbefore ready\0\0"),
        ready(b'I'),
    ]);
    let trailing = frame(b'S', b"TimeZone\0UTC\0");
    let offered = stream(&[terminal.clone(), trailing.clone()]);
    let (observed, consumed) = complete(Auxiliary::Prepare, &offered);

    assert_success(observed, Auxiliary::Prepare, Ready::Idle);
    assert_eq!(consumed, terminal.len());
    assert_eq!(&offered[consumed..], trailing);
}

/// records a normal helper error only when its ReadyForQuery frame arrives.
#[test]
fn prepare_error_before_or_after_acknowledgements_rejects_at_ready() {
    let prefixes = [
        error_response(),
        stream(&[
            frame(b'1', b""),
            parameter_description(0, 0),
            frame(b'n', b""),
            error_response(),
        ]),
    ];

    // cover rejection before and after otherwise successful acknowledgements
    for prefix in prefixes {
        let mut observer = AuxiliaryObserver::new(Auxiliary::Prepare);
        assert_eq!(observer.observe(&prefix), Ok(AuxiliaryProgress::NeedMore));
        match observer
            .observe(&ready(b'I'))
            .expect("error ready accepted")
        {
            AuxiliaryProgress::Complete { terminal, consumed } => {
                assert_eq!(terminal.kind(), Auxiliary::Prepare);
                assert_eq!(terminal.ready(), Ready::Idle);
                assert_eq!(terminal.outcome(), AuxiliaryOutcome::Rejected);
                assert_eq!(consumed, ready(b'I').len());
            }
            AuxiliaryProgress::NeedMore => panic!("error requires only ready"),
        }
    }
}

/// keeps wrong, missing, and duplicate normal helper frames as sticky holds.
#[test]
fn wrong_missing_and_duplicate_helper_sequences_hold_stickily() {
    let cases = [
        (frame(b'3', b""), wire::Hold::UnexpectedAuxiliaryMessage),
        (
            stream(&[frame(b'1', b""), parameter_description(0, 0), ready(b'I')]),
            wire::Hold::MissingAuxiliaryEvidence,
        ),
        (
            stream(&[frame(b'1', b""), frame(b'1', b"")]),
            wire::Hold::UnexpectedAuxiliaryMessage,
        ),
    ];

    // prove a later valid sequence cannot repair the first grammar failure
    for (bytes, expected) in cases {
        let mut observer = AuxiliaryObserver::new(Auxiliary::Prepare);
        assert_eq!(observer.observe(&bytes), Err(expected));
        assert_eq!(observer.observe(&prepare_without_rows(b'I')), Err(expected));
    }
}

/// prevents the original-cycle observer from accepting any helper result shape.
#[test]
fn original_observer_rejects_all_helper_shapes_stickily() {
    let cases = [
        (prepare_without_rows(b'I'), wire::Hold::UnsupportedMessage),
        (
            stream(&[frame(b'3', b""), ready(b'I')]),
            wire::Hold::UnsupportedMessage,
        ),
        (
            stream(&[frame(b'I', b""), ready(b'I')]),
            wire::Hold::UnsupportedMessage,
        ),
        (ready(b'I'), wire::Hold::MissingCommand),
    ];

    // keep helper acknowledgements outside the original result grammar
    for (bytes, expected) in cases {
        let mut observer = Observer::new();
        assert_eq!(observer.observe(&bytes), Err(expected));
        assert_eq!(
            observer.observe(&stream(&[frame(b'C', b"SELECT 1\0"), ready(b'I')])),
            Err(expected)
        );
    }
}

/// preserves the original terminal while a validated helper drains afterward.
#[test]
fn validated_auxiliary_preserves_the_original_receipt() {
    let owner = 101;
    let original = Terminal {
        command: Command::Statement,
        ready: Ready::Idle,
    };
    let helper_bytes = stream(&[frame(b'3', b""), ready(b'I')]);
    let (helper, _) = complete(Auxiliary::CloseStatement, &helper_bytes);
    let mut window = Window::new(owner, Ready::Idle);
    assert_eq!(window.dispatched(Dispatch::Original { owner }), Ok(()));
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::CloseStatement)),
        Ok(())
    );
    assert_eq!(window.seal_egress(), Ok(()));
    assert_eq!(window.replied(Reply::Original(original)), Ok(()));
    assert_eq!(window.finish(), Ok(Progress::Pending));
    assert_eq!(
        window.replied(Reply::checked_auxiliary(
            helper,
            AuxiliaryValidation::DriverValidated
        )),
        Ok(())
    );

    match window.finish().expect("validated helper drains") {
        Progress::Complete(receipt) => {
            assert_eq!(receipt.owner(), owner);
            assert_eq!(receipt.terminal(), original);
        }
        Progress::Pending => panic!("drained window must complete"),
    }
}

/// withholds an unverified success and keeps the resulting hold sticky.
#[test]
fn unverified_auxiliary_success_cannot_enter_attribution() {
    let bytes = ready(b'I');
    let (helper, _) = complete(Auxiliary::SyncProbe, &bytes);
    assert_eq!(
        Reply::checked_auxiliary(helper, AuxiliaryValidation::Unverified),
        Reply::Unclassified
    );

    let mut window = Window::new(103, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::SyncProbe)),
        Ok(())
    );
    assert_eq!(window.dispatched(Dispatch::Original { owner: 103 }), Ok(()));
    assert_eq!(
        window.replied(Reply::checked_auxiliary(
            helper,
            AuxiliaryValidation::Unverified
        )),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(
        window.replied(Reply::checked_auxiliary(
            helper,
            AuxiliaryValidation::DriverValidated
        )),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(window.finish(), Err(Hold::UnexpectedReply));
}

/// rejects mismatched helper kinds and changed ready states without recovery.
#[test]
fn attribution_rejects_mismatched_kind_and_changed_ready_stickily() {
    let close_bytes = stream(&[frame(b'3', b""), ready(b'I')]);
    let (close, _) = complete(Auxiliary::CloseStatement, &close_bytes);
    let mut mismatched = Window::new(107, Ready::Idle);
    assert_eq!(
        mismatched.dispatched(Dispatch::Auxiliary(Auxiliary::Prepare)),
        Ok(())
    );
    assert_eq!(
        mismatched.replied(Reply::checked_auxiliary(
            close,
            AuxiliaryValidation::DriverValidated
        )),
        Err(Hold::UnexpectedReply)
    );
    assert_eq!(mismatched.finish(), Err(Hold::UnexpectedReply));

    let sync_bytes = ready(b'T');
    let (changed, _) = complete(Auxiliary::SyncProbe, &sync_bytes);
    let mut changed_ready = Window::new(109, Ready::Idle);
    assert_eq!(
        changed_ready.dispatched(Dispatch::Auxiliary(Auxiliary::SyncProbe)),
        Ok(())
    );
    assert_eq!(
        changed_ready.replied(Reply::checked_auxiliary(
            changed,
            AuxiliaryValidation::DriverValidated
        )),
        Err(Hold::NonNeutralAuxiliary)
    );
    assert_eq!(
        changed_ready.replied(Reply::Auxiliary {
            kind: Auxiliary::SyncProbe,
            ready: Ready::Idle,
        }),
        Err(Hold::NonNeutralAuxiliary)
    );
}

/// never turns a validated helper-only window into an original receipt.
#[test]
fn validated_helper_cannot_fake_an_original_receipt() {
    let bytes = stream(&[frame(b'I', b""), ready(b'I')]);
    let (helper, _) = complete(Auxiliary::EmptyProbe, &bytes);
    let mut window = Window::new(113, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::EmptyProbe)),
        Ok(())
    );
    assert_eq!(
        window.replied(Reply::checked_auxiliary(
            helper,
            AuxiliaryValidation::DriverValidated
        )),
        Ok(())
    );
    assert_eq!(window.finish(), Ok(Progress::Pending));
    assert_eq!(window.seal_egress(), Err(Hold::MissingOriginal));
    assert_eq!(window.finish(), Err(Hold::MissingOriginal));
}

/// keeps a rejected idle helper non-neutral under either validation disposition.
#[test]
fn rejected_idle_helper_remains_an_auxiliary_failure() {
    let bytes = stream(&[error_response(), ready(b'I')]);
    let (helper, consumed) = complete(Auxiliary::Prepare, &bytes);
    assert_eq!(consumed, bytes.len());
    assert_eq!(helper.ready(), Ready::Idle);
    assert_eq!(helper.outcome(), AuxiliaryOutcome::Rejected);
    assert_eq!(
        Reply::checked_auxiliary(helper, AuxiliaryValidation::DriverValidated),
        Reply::AuxiliaryError(Auxiliary::Prepare)
    );
    assert_eq!(
        Reply::checked_auxiliary(helper, AuxiliaryValidation::Unverified),
        Reply::AuxiliaryError(Auxiliary::Prepare)
    );

    let mut window = Window::new(127, Ready::Idle);
    assert_eq!(
        window.dispatched(Dispatch::Auxiliary(Auxiliary::Prepare)),
        Ok(())
    );
    assert_eq!(
        window.replied(Reply::checked_auxiliary(
            helper,
            AuxiliaryValidation::DriverValidated
        )),
        Err(Hold::AuxiliaryFailed)
    );
    assert_eq!(
        window.replied(Reply::Auxiliary {
            kind: Auxiliary::Prepare,
            ready: Ready::Idle,
        }),
        Err(Hold::AuxiliaryFailed)
    );
}
