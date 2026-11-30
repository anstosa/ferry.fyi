use super::super::{Command, Observer, Progress, Ready, Terminal};
use super::*;

/// builds one tagged backend frame without interpreting its body
fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 4).expect("test frame length");
    let mut bytes = Vec::with_capacity(body.len() + 5);
    bytes.push(tag);
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(body);
    bytes
}

/// joins complete backend frames in their original order
fn stream(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.concat()
}

/// builds one authentication exchange message with an exact code
fn authentication(code: u32, tail: &[u8]) -> Vec<u8> {
    let mut body = code.to_be_bytes().to_vec();
    body.extend_from_slice(tail);
    frame(b'R', &body)
}

/// builds one ordinary startup ReadyForQuery frame
fn ready(status: u8) -> Vec<u8> {
    frame(b'Z', &[status])
}

/// builds the smallest successful startup sequence
fn startup() -> Vec<u8> {
    stream(&[
        authentication(10, b"SCRAM-SHA-256\0\0"),
        authentication(11, b"r=server,s=c2FsdA==,i=4096"),
        authentication(12, b"v=c2lnbmF0dXJl"),
        authentication(0, b""),
        frame(b'S', b"client_encoding\0UTF8\0"),
        frame(b'K', &[0, 0, 0, 7, 0, 0, 0, 9]),
        ready(b'I'),
    ])
}

/// builds one valid asynchronous notice
fn notice() -> Vec<u8> {
    frame(b'N', b"SNOTICE\0Mcache refreshed\0\0")
}

/// extracts one available alignment after observing a complete input
fn aligned(bytes: &[u8]) -> StartupAlignment {
    let mut ingress = StartupIngress::new();
    ingress.observe(bytes).expect("startup stream accepted");
    ingress
        .take_alignment()
        .expect("alignment state remains valid")
        .expect("complete input is aligned")
}

/// accepts authentication, startup metadata and idle ReadyForQuery
#[test]
fn accepts_complete_startup_and_reports_absolute_offset() {
    let bytes = startup();
    assert_eq!(aligned(&bytes).offset(), bytes.len() as u64);
}

/// withholds alignment until authentication and startup both complete
#[test]
fn incomplete_startup_never_grants_alignment() {
    let cases = [
        authentication(10, b"SCRAM-SHA-256\0\0"),
        stream(&[authentication(0, b""), frame(b'S', b"DateStyle\0ISO\0")]),
    ];

    // exercise both authentication and post-authentication incompleteness
    for bytes in cases {
        let mut ingress = StartupIngress::new();
        assert_eq!(ingress.observe(&bytes), Ok(()));
        assert_eq!(ingress.take_alignment(), Ok(None));
    }
}

/// accepts every two-slice division without losing the absolute stream offset
#[test]
fn accepts_every_startup_split() {
    let bytes = startup();

    // divide before and after every byte
    for split in 0..=bytes.len() {
        let mut ingress = StartupIngress::new();
        assert_eq!(
            ingress.observe(&bytes[..split]),
            Ok(()),
            "first slice {split}"
        );
        assert_eq!(
            ingress.observe(&bytes[split..]),
            Ok(()),
            "second slice {split}"
        );
        assert_eq!(
            ingress
                .take_alignment()
                .expect("split startup remains valid")
                .expect("split startup completes")
                .offset(),
            bytes.len() as u64,
            "split {split}"
        );
    }
}

/// resumes startup when each accepted read contains exactly one byte
#[test]
fn accepts_one_byte_startup_reads() {
    let bytes = startup();
    let mut ingress = StartupIngress::new();

    // feed the narrowest possible reads
    for byte in &bytes {
        assert_eq!(ingress.observe(std::slice::from_ref(byte)), Ok(()));
    }
    assert_eq!(
        ingress
            .take_alignment()
            .expect("bytewise startup remains valid")
            .expect("bytewise startup completes")
            .offset(),
        bytes.len() as u64
    );
}

/// withholds a handoff while an asynchronous frame remains partial
#[test]
fn startup_ready_plus_partial_notice_waits_for_the_notice_tail() {
    let prefix = startup();
    let trailing = notice();

    // split inside every byte of the trailing frame
    for split in 1..trailing.len() {
        let mut ingress = StartupIngress::new();
        let first = stream(&[prefix.clone(), trailing[..split].to_vec()]);
        assert_eq!(ingress.observe(&first), Ok(()), "notice split {split}");
        assert_eq!(ingress.take_alignment(), Ok(None), "notice split {split}");
        assert_eq!(
            ingress.observe(&trailing[split..]),
            Ok(()),
            "notice split {split}"
        );
        assert_eq!(
            ingress
                .take_alignment()
                .expect("notice tail remains valid")
                .expect("notice tail restores alignment")
                .offset(),
            (prefix.len() + trailing.len()) as u64,
            "notice split {split}"
        );
    }
}

/// tracks a chain of allowed asynchronous frames after startup
#[test]
fn complete_async_tail_advances_the_alignment_offset() {
    let bytes = stream(&[
        startup(),
        notice(),
        frame(b'S', b"application_name\0ferry\0"),
        frame(b'A', &[0, 0, 0, 7, b'f', 0, b'o', b'k', 0]),
    ]);
    assert_eq!(aligned(&bytes).offset(), bytes.len() as u64);
}

/// treats frame-like bytes inside opaque bodies only as body bytes
#[test]
fn embedded_ready_bytes_do_not_create_a_false_boundary() {
    let fake_ready = ready(b'I');
    let bytes = stream(&[
        authentication(10, &fake_ready),
        authentication(0, b""),
        frame(b'N', &fake_ready),
    ]);
    let mut ingress = StartupIngress::new();

    assert_eq!(ingress.observe(&bytes), Ok(()));
    assert_eq!(ingress.take_alignment(), Ok(None));
    assert_eq!(ingress.observe(&ready(b'I')), Ok(()));
    assert_eq!(
        ingress
            .take_alignment()
            .expect("real ready remains valid")
            .expect("real ready completes startup")
            .offset(),
        (bytes.len() + ready(b'I').len()) as u64
    );
}

/// distinguishes startup rejection from malformed or premature success
#[test]
fn rejects_errors_and_ready_before_authentication() {
    let rejected = frame(b'E', b"SERROR\0C28000\0Mlogin rejected\0\0");
    let cases = [
        (rejected.clone(), Hold::StartupRejected),
        (
            stream(&[authentication(0, b""), rejected]),
            Hold::StartupRejected,
        ),
        (ready(b'I'), Hold::StartupNotAuthenticated),
    ];

    // verify each terminal startup failure independently
    for (bytes, expected) in cases {
        let mut ingress = StartupIngress::new();
        assert_eq!(ingress.observe(&bytes), Err(expected));
        assert_eq!(ingress.observe(&startup()), Err(expected));
        assert_eq!(ingress.take_alignment(), Err(expected));
    }
}

/// accepts only exact successful authentication and metadata shapes
#[test]
fn invalid_startup_shapes_hold_stickily() {
    let invalid_length = [b'R', 0, 0, 0, 3].to_vec();
    let invalid = [
        (invalid_length, Hold::FrameLength),
        (frame(b'R', &[0, 0, 0]), Hold::FrameLength),
        (authentication(0, &[1]), Hold::FrameLength),
        (
            stream(&[authentication(0, b""), frame(b'K', &[0; 7])]),
            Hold::FrameLength,
        ),
        (
            stream(&[authentication(0, b""), frame(b'S', &[0])]),
            Hold::FrameLength,
        ),
        (
            stream(&[authentication(0, b""), frame(b'X', b"")]),
            Hold::UnsupportedMessage,
        ),
    ];

    // ensure malformed startup cannot be repaired by later valid bytes
    for (bytes, expected) in invalid {
        let mut ingress = StartupIngress::new();
        assert_eq!(ingress.observe(&bytes), Err(expected));
        assert_eq!(ingress.observe(&startup()), Err(expected));
        assert_eq!(ingress.take_alignment(), Err(expected));
    }
}

/// rejects non-idle and unknown startup ReadyForQuery status bytes
#[test]
fn startup_ready_must_be_exactly_idle() {
    let cases = [
        (b'T', Hold::StartupNotIdle),
        (b'E', Hold::StartupNotIdle),
        (b'?', Hold::UnsupportedStatus),
    ];

    // cover both recognized non-idle states and an unknown status
    for (status, expected) in cases {
        let bytes = stream(&[authentication(0, b""), ready(status)]);
        let mut ingress = StartupIngress::new();
        assert_eq!(ingress.observe(&bytes), Err(expected));
        assert_eq!(ingress.take_alignment(), Err(expected));
    }
}

/// permits only asynchronous traffic after the startup boundary
#[test]
fn regular_post_startup_traffic_cannot_be_mistaken_for_alignment() {
    let invalid = [
        frame(b'C', b"SELECT 1\0"),
        frame(b'D', &[0, 0]),
        frame(b'E', b"SERROR\0C57P01\0Mshutdown\0\0"),
        ready(b'I'),
        frame(b'N', b""),
        frame(b'A', &[0; 5]),
        frame(b'S', &[0]),
    ];

    // reject regular traffic and undersized asynchronous bodies
    for tail in invalid {
        let bytes = stream(&[startup(), tail]);
        let mut ingress = StartupIngress::new();
        assert!(matches!(
            ingress.observe(&bytes),
            Err(Hold::UnsupportedMessage | Hold::FrameLength)
        ));
    }
}

/// hands a later aligned operation to the unchanged terminal observer
#[test]
fn aligned_handoff_preserves_terminal_observation() {
    let startup_bytes = stream(&[startup(), notice()]);
    let alignment = aligned(&startup_bytes);
    let operation = stream(&[frame(b'C', b"UPDATE 1\0"), ready(b'I')]);
    let mut terminal = Observer::new();

    assert_eq!(alignment.offset(), startup_bytes.len() as u64);
    assert_eq!(
        terminal.observe(&operation),
        Ok(Progress::Complete {
            terminal: Terminal {
                command: Command::Statement,
                ready: Ready::Idle,
            },
            consumed: operation.len(),
        })
    );
}

/// grants a single alignment token and rejects any second claim
#[test]
fn alignment_is_single_use() {
    let bytes = startup();
    let mut ingress = StartupIngress::new();
    ingress.observe(&bytes).expect("startup accepted");

    assert_eq!(
        ingress
            .take_alignment()
            .expect("first alignment claim remains valid")
            .expect("first alignment exists")
            .offset(),
        bytes.len() as u64
    );
    assert_eq!(ingress.take_alignment(), Err(Hold::AlreadyComplete));
    assert_eq!(ingress.observe(&notice()), Err(Hold::AlreadyComplete));
}

/// holds rather than wrapping the absolute stream offset
#[test]
fn stream_offset_overflow_is_sticky() {
    let mut ingress = StartupIngress::new();
    ingress.status = Status::Observing(u64::MAX);

    assert_eq!(ingress.observe(&[0]), Err(Hold::StreamOffsetOverflow));
    assert_eq!(ingress.observe(&startup()), Err(Hold::StreamOffsetOverflow));
    assert_eq!(ingress.take_alignment(), Err(Hold::StreamOffsetOverflow));
}
