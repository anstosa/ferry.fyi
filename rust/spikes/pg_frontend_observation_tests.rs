use super::{FrontendCycle, FrontendObserver, FrontendProgress, wire};

/// build one frontend frame
fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 4).expect("test frame length");
    let mut bytes = Vec::with_capacity(body.len() + 5);
    bytes.push(tag);
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body);
    bytes
}

/// join frontend frames
fn stream(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.concat()
}

/// build one retained statement execution
fn bind_execute() -> Vec<u8> {
    stream(&[retained_bind(), frame(b'E', &[0; 5]), frame(b'S', b"")])
}

/// bind one named statement to the unnamed portal
fn retained_bind() -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0);
    body.extend_from_slice(b"statement\0");
    body.extend_from_slice(&0_i16.to_be_bytes());
    body.extend_from_slice(&0_i16.to_be_bytes());
    body.extend_from_slice(&0_i16.to_be_bytes());
    frame(b'B', &body)
}

/// build one statement preparation
fn prepare_describe() -> Vec<u8> {
    stream(&[
        frame(b'P', b"statement\0SELECT 1\0\0\0"),
        frame(b'D', b"Sstatement\0"),
        frame(b'S', b""),
    ])
}

/// build one statement close
fn statement_close() -> Vec<u8> {
    stream(&[frame(b'C', b"Sstatement\0"), frame(b'S', b"")])
}

/// observe one complete cycle
fn complete(bytes: &[u8]) -> (FrontendCycle, usize) {
    let mut observer = FrontendObserver::new();
    match observer
        .observe(bytes)
        .expect("ordinary frontend cycle accepted")
    {
        FrontendProgress::Complete { cycle, consumed } => (cycle, consumed),
        FrontendProgress::NeedMore => panic!("complete frontend cycle needs more bytes"),
    }
}

/// check every two-slice division
fn assert_every_split(bytes: &[u8], expected: FrontendCycle) {
    // divide before every byte
    for split in 0..bytes.len() {
        let mut observer = FrontendObserver::new();
        assert_eq!(
            observer.observe(&bytes[..split]),
            Ok(FrontendProgress::NeedMore),
            "first slice at {split}"
        );
        assert_eq!(
            observer.observe(&bytes[split..]),
            Ok(FrontendProgress::Complete {
                cycle: expected,
                consumed: bytes.len() - split,
            }),
            "second slice at {split}"
        );
    }
    assert_eq!(complete(bytes), (expected, bytes.len()));
}

/// accept every selected cycle
#[test]
fn selected_frontend_cycles_complete_at_their_exact_boundary() {
    let cases = [
        (bind_execute(), FrontendCycle::BindExecute),
        (prepare_describe(), FrontendCycle::PrepareDescribe),
        (statement_close(), FrontendCycle::StatementClose),
        (frame(b'S', b""), FrontendCycle::SyncProbe),
        (frame(b'Q', b"\0"), FrontendCycle::EmptyProbe),
    ];

    // check each cycle separately
    for (bytes, expected) in cases {
        assert_every_split(&bytes, expected);
    }
}

/// leave trailing cycle bytes unconsumed
#[test]
fn completion_leaves_trailing_cycle_bytes_for_their_owner() {
    let selected = bind_execute();
    let trailing = frame(b'Q', b"\0");
    let offered = stream(&[selected.clone(), trailing]);
    assert_eq!(
        complete(&offered),
        (FrontendCycle::BindExecute, selected.len())
    );
}

/// withhold incomplete cycles
#[test]
fn partial_selected_cycles_never_complete_early() {
    let prefixes = [
        retained_bind(),
        stream(&[retained_bind(), frame(b'E', &[0; 5])]),
        frame(b'P', b"\0SELECT 1\0\0\0"),
        stream(&[frame(b'P', b"\0SELECT 1\0\0\0"), frame(b'D', b"S\0")]),
        frame(b'C', b"Sstatement\0"),
    ];

    // require the final sync
    for bytes in prefixes {
        let mut observer = FrontendObserver::new();
        assert_eq!(observer.observe(&bytes), Ok(FrontendProgress::NeedMore));
    }
}

/// keep bind values and parse sql opaque
#[test]
fn bind_and_parse_payloads_do_not_create_nested_frame_boundaries() {
    let mut bind_body = Vec::new();
    bind_body.push(0);
    bind_body.extend_from_slice(b"statement\0");
    bind_body.extend_from_slice(&1_i16.to_be_bytes());
    bind_body.extend_from_slice(&1_i16.to_be_bytes());
    bind_body.extend_from_slice(&1_i16.to_be_bytes());
    bind_body.extend_from_slice(&5_i32.to_be_bytes());
    bind_body.extend_from_slice(b"S\0\0\0\x04");
    bind_body.extend_from_slice(&0_i16.to_be_bytes());
    let bind = stream(&[
        frame(b'B', &bind_body),
        frame(b'E', &[0; 5]),
        frame(b'S', b""),
    ]);
    let mut parse_body = Vec::new();
    parse_body.extend_from_slice(b"statement\0SELECT $1::bytea\0");
    parse_body.extend_from_slice(&1_i16.to_be_bytes());
    parse_body.extend_from_slice(&17_u32.to_be_bytes());
    let parse = stream(&[
        frame(b'P', &parse_body),
        frame(b'D', b"Sstatement\0"),
        frame(b'S', b""),
    ]);

    assert_eq!(complete(&bind), (FrontendCycle::BindExecute, bind.len()));
    assert_eq!(
        complete(&parse),
        (FrontendCycle::PrepareDescribe, parse.len())
    );
}

/// hold invalid frontend lengths
#[test]
fn invalid_frontend_lengths_hold_stickily() {
    let invalid = [
        frame(b'B', &[0; 7]),
        stream(&[frame(b'B', &[0; 8]), frame(b'E', &[0; 4])]),
        stream(&[frame(b'B', &[0; 8]), frame(b'E', b"p\0\0\0\0\0")]),
        frame(b'P', &[0; 3]),
        stream(&[frame(b'P', &[0; 4]), frame(b'D', b"S")]),
        frame(b'C', b"S"),
        frame(b'S', &[0]),
        frame(b'Q', b""),
    ];

    // keep the first length failure
    for bytes in invalid {
        let mut observer = FrontendObserver::new();
        assert_eq!(observer.observe(&bytes), Err(wire::Hold::FrameLength));
        assert_eq!(
            observer.observe(&frame(b'S', b"")),
            Err(wire::Hold::FrameLength)
        );
    }
}

/// hold unsupported content and order
#[test]
fn unsupported_frontend_content_and_order_hold_stickily() {
    let invalid = [
        frame(b'E', &[0; 5]),
        stream(&[frame(b'B', &[0; 8]), frame(b'D', b"S\0")]),
        stream(&[frame(b'B', &[0; 8]), frame(b'E', &[0, 0, 0, 0, 1])]),
        stream(&[frame(b'P', b"\0SELECT 1\0\0\0"), frame(b'D', b"P\0")]),
        frame(b'C', b"P\0"),
        frame(b'Q', b"x"),
        frame(b'Q', b"SELECT 1\0"),
    ];

    // keep the unsupported boundary
    for bytes in invalid {
        let mut observer = FrontendObserver::new();
        assert_eq!(
            observer.observe(&bytes),
            Err(wire::Hold::UnsupportedMessage)
        );
        assert_eq!(
            observer.observe(&frame(b'S', b"")),
            Err(wire::Hold::UnsupportedMessage)
        );
    }
}

/// reject observer reuse
#[test]
fn completed_frontend_observer_rejects_reuse() {
    let mut observer = FrontendObserver::new();
    assert_eq!(
        observer.observe(&frame(b'S', b"")),
        Ok(FrontendProgress::Complete {
            cycle: FrontendCycle::SyncProbe,
            consumed: 5,
        })
    );
    assert_eq!(
        observer.observe(&frame(b'Q', b"\0")),
        Err(wire::Hold::AlreadyComplete)
    );
}
