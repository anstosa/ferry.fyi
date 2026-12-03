use super::{
    Declared, Frame, FrameHold, ProviderFailure, ReplyFrames, ShaProvider, ShaState,
    checksum::{Hold, fields::Checksum},
    verify_frames,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::Future,
    pin::{Pin, pin},
    rc::Rc,
    task::{Context, Poll, Waker},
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
enum DigestEvent {
    Initialize(Algorithm),
    Update(Algorithm, Vec<u8>),
    Finish(Algorithm),
    DropState(Algorithm),
}

struct TestState<const N: usize> {
    algorithm: Algorithm,
    output: [u8; N],
    events: Rc<RefCell<Vec<DigestEvent>>>,
}

impl<const N: usize> ShaState<N> for TestState<N> {
    // record each exact data frame presented by the adapter
    fn update(&mut self, bytes: &[u8]) -> Result<(), ProviderFailure> {
        self.events
            .borrow_mut()
            .push(DigestEvent::Update(self.algorithm, bytes.to_vec()));
        Ok(())
    }

    // return only the scripted digest without claiming to hash the input
    fn finish(self) -> Result<[u8; N], ProviderFailure> {
        self.events
            .borrow_mut()
            .push(DigestEvent::Finish(self.algorithm));
        Ok(self.output)
    }
}

impl<const N: usize> Drop for TestState<N> {
    // expose state retirement on success, hold and cancellation
    fn drop(&mut self) {
        self.events
            .borrow_mut()
            .push(DigestEvent::DropState(self.algorithm));
    }
}

struct TestProvider {
    sha1: [u8; 20],
    sha256: [u8; 32],
    events: Rc<RefCell<Vec<DigestEvent>>>,
}

impl TestProvider {
    // create a provider whose output is independently selected by the test
    fn matching() -> Self {
        Self {
            sha1: SHA1,
            sha256: SHA256,
            events: Rc::new(RefCell::new(Vec::new())),
        }
    }

    // return a stable event transcript after the future releases its borrow
    fn events(&self) -> Vec<DigestEvent> {
        self.events.borrow().clone()
    }
}

impl ShaProvider for TestProvider {
    type Sha1 = TestState<20>;
    type Sha256 = TestState<32>;

    // construct one test-only sha-1 state
    fn sha1(&mut self) -> Result<Self::Sha1, ProviderFailure> {
        self.events
            .borrow_mut()
            .push(DigestEvent::Initialize(Algorithm::Sha1));
        Ok(TestState {
            algorithm: Algorithm::Sha1,
            output: self.sha1,
            events: Rc::clone(&self.events),
        })
    }

    // construct one test-only sha-256 state
    fn sha256(&mut self) -> Result<Self::Sha256, ProviderFailure> {
        self.events
            .borrow_mut()
            .push(DigestEvent::Initialize(Algorithm::Sha256));
        Ok(TestState {
            algorithm: Algorithm::Sha256,
            output: self.sha256,
            events: Rc::clone(&self.events),
        })
    }
}

enum Outcome {
    Data(Vec<u8>),
    Trailers,
    SupplementalTrailers,
    Error,
    Eof,
}

struct Action {
    pending_first: bool,
    outcome: Outcome,
}

impl Action {
    // emit one immediate scripted source result
    fn ready(outcome: Outcome) -> Self {
        Self {
            pending_first: false,
            outcome,
        }
    }

    // require one outer future repoll before the result
    fn pending(outcome: Outcome) -> Self {
        Self {
            pending_first: true,
            outcome,
        }
    }
}

#[derive(Default)]
struct FrameEvents {
    next_calls: usize,
    polls: usize,
    drops: usize,
}

struct TestFrames {
    actions: VecDeque<Action>,
    events: Rc<RefCell<FrameEvents>>,
}

impl TestFrames {
    // create a finite frame sequence with explicit terminal behavior
    fn new(actions: impl IntoIterator<Item = Action>) -> (Self, Rc<RefCell<FrameEvents>>) {
        let events = Rc::new(RefCell::new(FrameEvents::default()));
        (
            Self {
                actions: actions.into_iter().collect(),
                events: Rc::clone(&events),
            },
            events,
        )
    }
}

impl Drop for TestFrames {
    // expose ownership retirement when the verification future ends
    fn drop(&mut self) {
        self.events.borrow_mut().drops += 1;
    }
}

struct NextFrame<'a> {
    frames: &'a mut TestFrames,
    returned_pending: bool,
}

impl Future for NextFrame<'_> {
    type Output = Result<Option<Frame<Vec<u8>>>, super::TransportFailure>;

    // emit at most one pending state before one scripted result
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.frames.events.borrow_mut().polls += 1;
        let pending_first = self
            .frames
            .actions
            .front()
            .expect("verification polled after scripted terminal")
            .pending_first;
        // preserve the action while exposing a real pending state
        if pending_first && !self.returned_pending {
            self.returned_pending = true;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        let action = self
            .frames
            .actions
            .pop_front()
            .expect("scripted action disappeared");
        Poll::Ready(match action.outcome {
            Outcome::Data(bytes) => Ok(Some(Frame::Data(bytes))),
            Outcome::Trailers => Ok(Some(Frame::Trailers)),
            Outcome::SupplementalTrailers => Ok(Some(Frame::SupplementalTrailers)),
            Outcome::Error => Err(super::TransportFailure),
            Outcome::Eof => Ok(None),
        })
    }
}

impl ReplyFrames for TestFrames {
    type Data = Vec<u8>;

    // create one future for the next distinct source observation
    fn next(
        &mut self,
    ) -> impl Future<Output = Result<Option<Frame<Self::Data>>, super::TransportFailure>> {
        self.events.borrow_mut().next_calls += 1;
        NextFrame {
            frames: self,
            returned_pending: false,
        }
    }
}

// poll one inert future step without installing an executor
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    future.poll(&mut context)
}

// settle a bounded scripted future without sleeps or retries
fn complete<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    // bound all fixture progress to the declared action count
    for _ in 0..64 {
        // return only when the finite source reaches one terminal outcome
        if let Poll::Ready(output) = poll_once(future.as_mut()) {
            return output;
        }
    }
    panic!("scripted verification did not settle within 64 polls");
}

// extract one held reason without requiring the body to implement debug
fn held(result: Result<super::VerifiedBody, FrameHold>) -> FrameHold {
    // reject accidental body release on a held path
    match result {
        Err(reason) => reason,
        Ok(_) => panic!("frame body was released instead of held"),
    }
}

// keep pending and empty frames distinct from terminal eof
#[test]
fn pending_and_empty_frames_do_not_finish_the_digest() {
    let (frames, observations) = TestFrames::new([
        Action::pending(Outcome::Data(Vec::new())),
        Action::pending(Outcome::Data(b"123".to_vec())),
        Action::pending(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let digest_events = Rc::clone(&provider.events);
    let future = verify_frames(frames, Declared::Sha256(SHA256), 3, Some(3), &mut provider);
    let mut future = pin!(future);

    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    assert_eq!(observations.borrow().next_calls, 1);
    assert!(
        !digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    assert_eq!(observations.borrow().next_calls, 2);
    assert!(
        !digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::Update(_, _)))
    );
    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    assert_eq!(observations.borrow().next_calls, 3);
    assert_eq!(
        digest_events
            .borrow()
            .iter()
            .filter(|event| matches!(event, DigestEvent::Update(_, _)))
            .count(),
        1
    );
    assert!(
        !digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
    let Poll::Ready(result) = poll_once(future.as_mut()) else {
        panic!("explicit eof did not settle verification");
    };
    assert_eq!(
        result.expect("matching digest should pass").as_bytes(),
        b"123"
    );
}

// require explicit eof even at both exact byte bounds
#[test]
fn exact_cap_and_known_length_still_wait_for_terminal_none() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(CHECK.to_vec())),
        Action::pending(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let digest_events = Rc::clone(&provider.events);
    let future = verify_frames(
        frames,
        Declared::Sha256(SHA256),
        CHECK.len(),
        Some(CHECK.len()),
        &mut provider,
    );
    let mut future = pin!(future);

    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    assert_eq!(observations.borrow().next_calls, 2);
    assert!(
        !digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
    let Poll::Ready(result) = poll_once(future.as_mut()) else {
        panic!("terminal none did not settle exact-length verification");
    };
    assert_eq!(
        result.expect("exact bounded body should pass").as_bytes(),
        CHECK
    );
}

// admit fragmented crc data without constructing a sha provider
#[test]
fn fragmented_crc_frames_release_the_original_bytes() {
    let (frames, _) = TestFrames::new([
        Action::ready(Outcome::Data(b"12".to_vec())),
        Action::ready(Outcome::Data(Vec::new())),
        Action::ready(Outcome::Data(b"345".to_vec())),
        Action::ready(Outcome::Data(b"6789".to_vec())),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let result = complete(verify_frames(
        frames,
        Declared::Crc(Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26])),
        CHECK.len(),
        Some(CHECK.len()),
        &mut provider,
    ));

    assert_eq!(
        result
            .expect("matching crc frames should pass")
            .into_bytes(),
        CHECK
    );
    assert!(provider.events().is_empty());
}

// reject eof before the declared body length without finishing the digest
#[test]
fn short_known_length_holds_before_digest_finish() {
    let (frames, _) = TestFrames::new([
        Action::ready(Outcome::Data(b"123".to_vec())),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        9,
        Some(4),
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::LengthMismatch));
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// reject bytes beyond the declared body length before reading another frame
#[test]
fn long_known_length_holds_without_waiting_for_eof() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(b"1234".to_vec())),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        9,
        Some(3),
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::LengthMismatch));
    assert_eq!(observations.borrow().next_calls, 1);
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// reject an impossible declared length before touching the frame source
#[test]
fn known_length_above_cap_holds_before_polling() {
    let (frames, observations) = TestFrames::new([Action::ready(Outcome::Eof)]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        8,
        Some(9),
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::Checksum(Hold::TooLarge)));
    assert_eq!(observations.borrow().next_calls, 0);
    assert!(provider.events().is_empty());
}

// enforce the caller cap even when no response length is known
#[test]
fn actual_body_above_cap_holds_without_digest_finish() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(b"1234".to_vec())),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        3,
        None,
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::Checksum(Hold::TooLarge)));
    assert_eq!(observations.borrow().next_calls, 1);
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// hold unreviewed trailers without consuming later data or eof
#[test]
fn trailers_hold_the_body_and_stop_frame_consumption() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(b"123".to_vec())),
        Action::ready(Outcome::Trailers),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        3,
        None,
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::TrailersUnreviewed));
    assert_eq!(observations.borrow().next_calls, 2);
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// require a terminal after a classified representation-neutral trailer section
#[test]
fn supplemental_trailers_wait_for_terminal_before_releasing_the_body() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(CHECK.to_vec())),
        Action::ready(Outcome::SupplementalTrailers),
        Action::pending(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let digest_events = Rc::clone(&provider.events);
    let future = verify_frames(
        frames,
        Declared::Sha256(SHA256),
        CHECK.len(),
        Some(CHECK.len()),
        &mut provider,
    );
    let mut future = pin!(future);

    assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
    assert_eq!(observations.borrow().next_calls, 3);
    assert!(
        !digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
    let Poll::Ready(result) = poll_once(future.as_mut()) else {
        panic!("terminal after supplemental trailers did not settle verification");
    };
    assert_eq!(
        result
            .expect("classified trailers and matching digest should pass")
            .as_bytes(),
        CHECK
    );
}

// keep a late source failure terminal after classified supplemental metadata
#[test]
fn transport_failure_after_supplemental_trailers_holds_without_digest_finish() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(CHECK.to_vec())),
        Action::ready(Outcome::SupplementalTrailers),
        Action::ready(Outcome::Error),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        CHECK.len(),
        Some(CHECK.len()),
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::Transport));
    assert_eq!(observations.borrow().next_calls, 3);
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// reject every nonterminal frame after the complete supplemental section
#[test]
fn frames_after_supplemental_trailers_hold_as_unexpected_order() {
    let later_frames = [
        Outcome::Data(Vec::new()),
        Outcome::Data(b"extra".to_vec()),
        Outcome::SupplementalTrailers,
    ];

    // cover empty data, nonempty data, and a duplicate trailer section
    for later in later_frames {
        let (frames, observations) = TestFrames::new([
            Action::ready(Outcome::Data(CHECK.to_vec())),
            Action::ready(Outcome::SupplementalTrailers),
            Action::ready(later),
            Action::ready(Outcome::Eof),
        ]);
        let mut provider = TestProvider::matching();
        let reason = held(complete(verify_frames(
            frames,
            Declared::Sha256(SHA256),
            CHECK.len() + 5,
            None,
            &mut provider,
        )));

        assert!(matches!(reason, FrameHold::UnexpectedFrameOrder));
        assert_eq!(observations.borrow().next_calls, 3);
        assert!(
            !provider
                .events()
                .iter()
                .any(|event| matches!(event, DigestEvent::Finish(_)))
        );
    }
}

// keep an unclassified trailer held even after classified supplemental metadata
#[test]
fn raw_trailer_after_supplemental_trailers_remains_unreviewed() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(CHECK.to_vec())),
        Action::ready(Outcome::SupplementalTrailers),
        Action::ready(Outcome::Trailers),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        CHECK.len(),
        Some(CHECK.len()),
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::TrailersUnreviewed));
    assert_eq!(observations.borrow().next_calls, 3);
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// preserve no-checksum as metadata rather than verification
#[test]
fn absent_checksum_holds_before_polling_or_provider_construction() {
    let (frames, observations) = TestFrames::new([Action::ready(Outcome::Eof)]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Absent,
        CHECK.len(),
        None,
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::Checksum(Hold::NoChecksum)));
    assert_eq!(observations.borrow().next_calls, 0);
    assert!(provider.events().is_empty());
}

// redact a late transport error and never finalize partial bytes
#[test]
fn late_transport_failure_holds_without_digest_finish() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(b"123".to_vec())),
        Action::ready(Outcome::Error),
    ]);
    let mut provider = TestProvider::matching();
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        3,
        None,
        &mut provider,
    )));

    assert!(matches!(reason, FrameHold::Transport));
    assert_eq!(observations.borrow().next_calls, 2);
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}

// never retry a matching lower digest after the selected sha-256 mismatch
#[test]
fn selected_sha256_mismatch_never_constructs_sha1() {
    let (frames, _) = TestFrames::new([
        Action::ready(Outcome::Data(CHECK.to_vec())),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    provider.sha256[0] ^= 1;
    let reason = held(complete(verify_frames(
        frames,
        Declared::Sha256(SHA256),
        CHECK.len(),
        Some(CHECK.len()),
        &mut provider,
    )));

    assert!(matches!(
        reason,
        FrameHold::Checksum(Hold::ChecksumMismatch)
    ));
    assert!(
        provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Initialize(Algorithm::Sha256)))
    );
    assert!(
        !provider
            .events()
            .iter()
            .any(|event| matches!(event, DigestEvent::Initialize(Algorithm::Sha1)))
    );
}

// dropping a pending verification retires both source and selected sha state
#[test]
fn cancellation_drops_frame_source_and_digest_state_without_finish() {
    let (frames, observations) = TestFrames::new([
        Action::ready(Outcome::Data(b"123".to_vec())),
        Action::pending(Outcome::Data(b"456".to_vec())),
        Action::ready(Outcome::Eof),
    ]);
    let mut provider = TestProvider::matching();
    let digest_events = Rc::clone(&provider.events);
    // end the pinned future's scope to model cancellation
    {
        let future = verify_frames(frames, Declared::Sha256(SHA256), 6, Some(6), &mut provider);
        let mut future = pin!(future);

        assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
        assert_eq!(observations.borrow().next_calls, 2);
        assert!(digest_events.borrow().iter().any(|event| matches!(event, DigestEvent::Update(Algorithm::Sha256, bytes) if bytes == b"123")));
        assert!(
            !digest_events
                .borrow()
                .iter()
                .any(|event| matches!(event, DigestEvent::Finish(_)))
        );
    }
    assert_eq!(observations.borrow().drops, 1);
    assert!(
        digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::DropState(Algorithm::Sha256)))
    );
    assert!(
        !digest_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DigestEvent::Finish(_)))
    );
}
