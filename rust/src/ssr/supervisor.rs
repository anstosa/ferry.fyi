//! Bounded fixture-only supervision for the retained Node SSR renderer.
//!
//! Production launch remains fail-closed until descendant process-group kill,
//! inherited descriptor closure, no-egress, and approved serde have proof. The
//! handwritten JSON syntax scanner in this module is never a production parser.

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::protocol::generated_renderer_contract::SSR_RENDERER_READY_JSON_FRAGMENTS;
use super::protocol::{
    FrameDecoder, ProtocolError, encode_frame, maximum_render_input_bytes, render_request_overhead,
    validate_correlation_id,
};
use crate::contract::generated_backend_operations::BACKEND_OPERATIONS_MANIFEST_VERSION;

#[cfg(ferry_renderer_linux_fixture)]
use ferry_renderer_fixture_kernel as fixture_kernel;

#[path = "supervisor_restart.rs"]
pub mod restart;

const CLEANUP_TIMEOUT: Duration = Duration::from_millis(500);
const DIRECT_EOF_GRACE: Duration = Duration::from_millis(100);
const MAX_JSON_DEPTH: usize = 128;
const MAX_BUILD_IDENTITY_BYTES: usize = 128;
const MAX_SEMI_SPACE_MIB: u16 = 8;
pub(crate) const EXPECTED_OPERATION_MANIFEST_VERSION: &str = BACKEND_OPERATIONS_MANIFEST_VERSION;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProvisionalRendererLaunch {
    argv: Vec<OsString>,
    build_identity: String,
    old_space_limit_mib: u16,
    image: PathBuf,
    request_timeout: Duration,
    startup_timeout: Duration,
    working_directory: PathBuf,
}

impl ProvisionalRendererLaunch {
    /// Creates an explicit launch with an absolute script first and a bounded V8 old space.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        image: PathBuf,
        argv: Vec<OsString>,
        build_identity: String,
        working_directory: PathBuf,
        old_space_limit_mib: u16,
        startup_timeout: Duration,
        request_timeout: Duration,
    ) -> Self {
        Self {
            argv,
            build_identity,
            old_space_limit_mib,
            image,
            request_timeout,
            startup_timeout,
            working_directory,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeoutPhase {
    RequestRead,
    RequestWrite,
    Startup,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupervisorError {
    ChildExited,
    CleanupFailed(String),
    Closed,
    CorrelationMismatch,
    InvalidLaunch(&'static str),
    InvalidRenderInput,
    Io {
        operation: &'static str,
        reason: String,
    },
    Protocol(ProtocolError),
    ProductionBoundaryUnavailable,
    RendererProtocol,
    RendererUnavailable,
    StdoutOverflow,
    Timeout(TimeoutPhase),
    WorkerStopped(&'static str),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RenderReply {
    RenderFailed,
    ResultJson(Vec<u8>),
}

enum ReaderEvent {
    Eof,
    Frame(Vec<u8>),
    IoFailure(String),
    ProtocolFailure(ProtocolError),
    StdoutOverflow,
}

struct WriterCommand {
    acknowledgement: Sender<Result<(), String>>,
    frame: Vec<u8>,
}

enum FixtureCleanup {
    Abort,
    PlannedShutdown,
}

enum FixtureRetirement {
    DirectChild,
    #[cfg(all(test, ferry_renderer_linux_fixture, ferry_renderer_group_fixture))]
    Pid1Group(fixture_kernel::GroupRetirement),
}

impl FixtureRetirement {
    /// Selects the launch boundary before the fixture child is created.
    fn configure(&self, command: &mut Command) {
        match self {
            Self::DirectChild => {
                command.process_group(0);
            }
            #[cfg(all(test, ferry_renderer_linux_fixture, ferry_renderer_group_fixture))]
            Self::Pid1Group(group) => group.configure(command),
        }
    }

    /// Retires only the scope authorized by the fixture at launch.
    fn finish(
        &mut self,
        child: &mut Child,
        deadline: Instant,
        direct_eof_deadline: Option<Instant>,
    ) -> Result<ExitStatus, SupervisorError> {
        match self {
            Self::DirectChild => {
                // accept an exact graceful exit before escalating the same child
                if let Some(eof_deadline) = direct_eof_deadline
                    && let Some(status) = poll_direct_child_until(child, eof_deadline)?
                {
                    return Ok(status);
                }
                kill_and_reap_direct_child(child, deadline)
            }
            #[cfg(all(test, ferry_renderer_linux_fixture, ferry_renderer_group_fixture))]
            Self::Pid1Group(group) => {
                group
                    .escalate(child, deadline)
                    .map_err(|error| SupervisorError::CleanupFailed(error.to_string()))?;
                reap_direct_child_until(child, deadline)
            }
        }
    }
}

pub struct ProvisionalFixtureRendererSupervisor {
    child: Option<Child>,
    frame_credits: Arc<AtomicUsize>,
    reader: Option<JoinHandle<()>>,
    reader_events: Receiver<ReaderEvent>,
    reaped: bool,
    request_timeout: Duration,
    retirement: FixtureRetirement,
    stderr_reader: Option<JoinHandle<()>>,
    stdout_overflow: Arc<AtomicBool>,
    writer: Option<JoinHandle<()>>,
    writer_commands: Option<Sender<WriterCommand>>,
}

struct FixtureStartFailure {
    error: SupervisorError,
    unresolved: Option<Box<ProvisionalFixtureRendererSupervisor>>,
}

impl From<SupervisorError> for FixtureStartFailure {
    /// Records failure before child custody is acquired or after verified retirement.
    fn from(error: SupervisorError) -> Self {
        Self {
            error,
            unresolved: None,
        }
    }
}

/// Rejects production without spawning or probing any candidate target.
pub const fn reject_unproven_production_launch() -> Result<(), SupervisorError> {
    Err(SupervisorError::ProductionBoundaryUnavailable)
}

impl ProvisionalFixtureRendererSupervisor {
    /// Spawns one direct-child fixture with only stdio inherited and bounded deadlines.
    pub fn spawn(launch: ProvisionalRendererLaunch) -> Result<Self, SupervisorError> {
        Self::start_direct(launch).map_err(|failure| failure.error)
    }

    /// Transfers unresolved startup custody to the recovering fixture supervisor.
    fn start_direct(launch: ProvisionalRendererLaunch) -> Result<Self, FixtureStartFailure> {
        Self::spawn_with_retirement(launch, FixtureRetirement::DirectChild)
    }

    /// Enables group signals only in a dedicated Linux PID1 test runner.
    #[cfg(all(test, ferry_renderer_linux_fixture, ferry_renderer_group_fixture))]
    pub(super) fn spawn_pid1_group(
        launch: ProvisionalRendererLaunch,
    ) -> Result<Self, SupervisorError> {
        Self::spawn_with_retirement(
            launch,
            FixtureRetirement::Pid1Group(fixture_kernel::GroupRetirement::for_test_pid1().ok_or(
                SupervisorError::InvalidLaunch(
                    "renderer group fixture requires a standalone PID1 runner",
                ),
            )?),
        )
        .map_err(|failure| failure.error)
    }

    /// Starts the fixture with custody already configured for failure cleanup.
    fn spawn_with_retirement(
        launch: ProvisionalRendererLaunch,
        retirement: FixtureRetirement,
    ) -> Result<Self, FixtureStartFailure> {
        validate_launch(&launch)?;
        let expected_ready = build_ready_frame(&launch.build_identity);
        let mut command = Command::new(&launch.image);
        // cap both v8 generations and keep caller arguments out of node's option parser
        command
            .arg(format!(
                "--max-old-space-size={}",
                launch.old_space_limit_mib
            ))
            .arg(format!("--max-semi-space-size={MAX_SEMI_SPACE_MIB}"))
            .arg("--")
            .args(&launch.argv)
            .current_dir(&launch.working_directory)
            .env_clear()
            .env("LANG", "C.UTF-8")
            .env("NODE_ENV", "test")
            .env("TZ", "UTC")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        retirement.configure(&mut command);
        require_exec_descriptor_closure(&mut command)?;
        let child = command.spawn().map_err(|error| SupervisorError::Io {
            operation: "spawn renderer",
            reason: error.to_string(),
        })?;
        // acquire exact child custody before any pipe or worker installation can fail
        let (reader_sender, reader_events) = mpsc::sync_channel(1);
        let mut supervisor = Self {
            child: Some(child),
            frame_credits: Arc::new(AtomicUsize::new(1)),
            reader: None,
            reader_events,
            reaped: false,
            request_timeout: launch.request_timeout,
            retirement,
            stderr_reader: None,
            stdout_overflow: Arc::new(AtomicBool::new(false)),
            writer: None,
            writer_commands: None,
        };
        // preserve the exact child and any already installed workers on failure
        if let Err(error) = supervisor.install_pipe_workers(reader_sender) {
            return Err(supervisor.fail_startup(error));
        }
        let startup_deadline = Instant::now() + launch.startup_timeout;
        let ready = supervisor.receive_frame(startup_deadline, TimeoutPhase::Startup);
        match ready {
            Ok(frame) if frame == expected_ready => Ok(supervisor),
            Ok(_) => Err(supervisor.fail_startup(SupervisorError::RendererProtocol)),
            Err(error) => Err(supervisor.fail_startup(error)),
        }
    }

    /// Installs each owned pipe worker without panicking on a failed thread start.
    fn install_pipe_workers(
        &mut self,
        reader_sender: SyncSender<ReaderEvent>,
    ) -> Result<(), SupervisorError> {
        let child = self
            .child
            .as_mut()
            .ok_or(SupervisorError::InvalidLaunch("missing renderer child"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or(SupervisorError::InvalidLaunch("missing renderer stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or(SupervisorError::InvalidLaunch("missing renderer stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or(SupervisorError::InvalidLaunch("missing renderer stderr"))?;
        let reader_credits = Arc::clone(&self.frame_credits);
        let reader_overflow = Arc::clone(&self.stdout_overflow);
        self.reader = Some(
            thread::Builder::new()
                .spawn(move || read_stdout(stdout, reader_sender, reader_overflow, reader_credits))
                .map_err(|error| worker_spawn_error("start renderer reader", error))?,
        );
        let (writer_commands, writer_receiver) = mpsc::channel();
        self.writer = Some(
            thread::Builder::new()
                .spawn(move || write_stdin(stdin, writer_receiver))
                .map_err(|error| worker_spawn_error("start renderer writer", error))?,
        );
        self.writer_commands = Some(writer_commands);
        self.stderr_reader = Some(
            thread::Builder::new()
                .spawn(move || drain_stderr(stderr))
                .map_err(|error| worker_spawn_error("start renderer stderr reader", error))?,
        );
        Ok(())
    }

    /// Returns unresolved startup custody rather than dropping it before recovery.
    fn fail_startup(mut self, trigger: SupervisorError) -> FixtureStartFailure {
        match self.cleanup(FixtureCleanup::Abort) {
            Ok(_) => trigger.into(),
            Err(cleanup) => FixtureStartFailure {
                error: failed_retirement(trigger, cleanup),
                unresolved: Some(Box::new(self)),
            },
        }
    }

    /// Exchanges one correlated render request; mutable access enforces serial use.
    pub fn render(
        &mut self,
        correlation_id: &str,
        render_input_json: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        // starting cleanup irreversibly closes admission even if reap has not finished
        if !self.accepts_requests() {
            return Err(SupervisorError::Closed);
        }
        validate_correlation_id(correlation_id).map_err(SupervisorError::Protocol)?;
        let maximum_input = maximum_render_input_bytes(correlation_id.len());
        // reject the full envelope size before scanning or copying input bytes
        if render_input_json.len() > maximum_input {
            return Err(SupervisorError::Protocol(ProtocolError::FrameTooLarge));
        }
        // accept only one complete JSON object from the future validated serializer
        if !is_complete_json_object(render_input_json) {
            return Err(SupervisorError::InvalidRenderInput);
        }
        // issue exactly one response credit before the child can observe this request
        if let Err(error) = self.grant_frame_credit() {
            return Err(self.fail(error));
        }
        let request = build_render_request(correlation_id, render_input_json);
        let frame = encode_frame(&request).map_err(SupervisorError::Protocol)?;
        let deadline = Instant::now() + self.request_timeout;
        // a failed or timed-out write poisons the child because framing is uncertain
        if let Err(error) = self.write_frame(frame, deadline) {
            return Err(self.fail(error));
        }
        let response = match self.receive_frame(deadline, TimeoutPhase::RequestRead) {
            Ok(response) => response,
            Err(error) => return Err(self.fail(error)),
        };
        match parse_render_reply(correlation_id, response) {
            Ok(reply) => Ok(reply),
            Err(error) => Err(self.fail(error)),
        }
    }

    /// Retires the configured fixture scope and joins its pipe workers.
    pub fn shutdown(&mut self) -> Result<Option<ExitStatus>, SupervisorError> {
        self.cleanup(FixtureCleanup::PlannedShutdown)
    }

    /// Reports only whether this supervisor has reaped its exact direct child.
    pub const fn is_reaped(&self) -> bool {
        self.reaped
    }

    /// Reports whether the child still admits framed requests.
    fn accepts_requests(&self) -> bool {
        self.writer_commands.is_some()
    }

    /// Proves direct-child reap and closure of every retained pipe worker.
    fn retirement_complete(&self) -> bool {
        self.reaped
            && self.child.is_none()
            && self.writer.is_none()
            && self.reader.is_none()
            && self.stderr_reader.is_none()
    }

    /// Sends one frame to the dedicated writer and waits within the request budget.
    fn write_frame(&mut self, frame: Vec<u8>, deadline: Instant) -> Result<(), SupervisorError> {
        let sender = self
            .writer_commands
            .as_ref()
            .ok_or(SupervisorError::Closed)?;
        let (acknowledgement, acknowledgement_receiver) = mpsc::channel();
        sender
            .send(WriterCommand {
                acknowledgement,
                frame,
            })
            .map_err(|_| SupervisorError::WorkerStopped("renderer writer"))?;
        let remaining = remaining(deadline, TimeoutPhase::RequestWrite)?;
        match acknowledgement_receiver.recv_timeout(remaining) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(reason)) => Err(SupervisorError::Io {
                operation: "write renderer frame",
                reason,
            }),
            Err(RecvTimeoutError::Timeout) => {
                Err(SupervisorError::Timeout(TimeoutPhase::RequestWrite))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(SupervisorError::WorkerStopped("renderer writer"))
            }
        }
    }

    /// Grants exactly one stdout frame for the next correlated request.
    fn grant_frame_credit(&self) -> Result<(), SupervisorError> {
        // overflow permanently poisons stdout before any new request write
        if self.stdout_overflow.load(Ordering::Acquire) {
            return Err(SupervisorError::StdoutOverflow);
        }
        self.frame_credits
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| SupervisorError::StdoutOverflow)?;
        // close the race where an uncredited frame failed while credit was granted
        if self.stdout_overflow.load(Ordering::Acquire) {
            return Err(SupervisorError::StdoutOverflow);
        }
        Ok(())
    }

    /// Receives one stdout frame or a terminal reader event before a deadline.
    fn receive_frame(
        &mut self,
        deadline: Instant,
        timeout_phase: TimeoutPhase,
    ) -> Result<Vec<u8>, SupervisorError> {
        // a prior queue overflow permanently poisons stdout correlation
        if self.stdout_overflow.load(Ordering::Acquire) {
            return Err(SupervisorError::StdoutOverflow);
        }
        let remaining = remaining(deadline, timeout_phase)?;
        let event = self.reader_events.recv_timeout(remaining);
        // detect overflow that raced with receipt of the first queued frame
        if self.stdout_overflow.load(Ordering::Acquire) {
            return Err(SupervisorError::StdoutOverflow);
        }
        match event {
            Ok(ReaderEvent::Frame(frame)) => Ok(frame),
            Ok(ReaderEvent::Eof) => Err(SupervisorError::ChildExited),
            Ok(ReaderEvent::IoFailure(reason)) => Err(SupervisorError::Io {
                operation: "read renderer frame",
                reason,
            }),
            Ok(ReaderEvent::ProtocolFailure(error)) => Err(SupervisorError::Protocol(error)),
            Ok(ReaderEvent::StdoutOverflow) => Err(SupervisorError::StdoutOverflow),
            Err(RecvTimeoutError::Timeout) => Err(SupervisorError::Timeout(timeout_phase)),
            Err(RecvTimeoutError::Disconnected) => {
                Err(SupervisorError::WorkerStopped("renderer reader"))
            }
        }
    }

    /// Preserves the trigger unless exact-child cleanup itself cannot be proven.
    fn fail(&mut self, trigger: SupervisorError) -> SupervisorError {
        match self.cleanup(FixtureCleanup::Abort) {
            Ok(_) => trigger,
            Err(cleanup) => failed_retirement(trigger, cleanup),
        }
    }

    /// Stops admission and shares one deadline across retirement and pipe closure.
    fn cleanup(&mut self, intent: FixtureCleanup) -> Result<Option<ExitStatus>, SupervisorError> {
        let started = Instant::now();
        let deadline = started + CLEANUP_TIMEOUT;
        // close stdin through its writer and consume the one-time grace before polling
        let was_open = self.writer_commands.take().is_some();
        let direct_eof_deadline = (was_open && matches!(intent, FixtureCleanup::PlannedShutdown))
            .then_some((started + DIRECT_EOF_GRACE).min(deadline));
        // a retry after reap may join workers but never signals a numeric group again
        let status = if self.reaped {
            None
        } else {
            let status = match self.child.as_mut() {
                Some(child) => Some(self.retirement.finish(
                    child,
                    deadline,
                    direct_eof_deadline,
                )?),
                None => None,
            };
            self.child.take();
            self.reaped = true;
            status
        };
        join_worker_bounded(&mut self.writer, "renderer writer", deadline)?;
        join_worker_bounded(&mut self.reader, "renderer reader", deadline)?;
        join_worker_bounded(&mut self.stderr_reader, "renderer stderr reader", deadline)?;
        Ok(status)
    }
}

impl Drop for ProvisionalFixtureRendererSupervisor {
    /// Best-effort exact-child cleanup; explicit callers can observe shutdown errors.
    fn drop(&mut self) {
        let _ = self.cleanup(FixtureCleanup::Abort);
    }
}

/// Installs Linux child-local descriptor closure before a fixture can exec.
#[cfg(ferry_renderer_linux_fixture)]
fn require_exec_descriptor_closure(command: &mut Command) -> Result<(), SupervisorError> {
    fixture_kernel::configure_descriptor_closure(command);
    Ok(())
}

/// Refuses fixture launch where the descriptor closure mechanism is unavailable.
#[cfg(not(ferry_renderer_linux_fixture))]
fn require_exec_descriptor_closure(_command: &mut Command) -> Result<(), SupervisorError> {
    Err(SupervisorError::InvalidLaunch(
        "renderer fixture kernel is not linked",
    ))
}

/// Validates only local, explicit launch inputs without searching for alternatives.
fn validate_launch(launch: &ProvisionalRendererLaunch) -> Result<(), SupervisorError> {
    // executable resolution through PATH is forbidden
    if !launch.image.is_absolute() {
        return Err(SupervisorError::InvalidLaunch(
            "renderer image must be absolute",
        ));
    }
    // require an explicit script instead of a node flag, stdin selector, or relative name
    if !launch
        .argv
        .first()
        .is_some_and(|script| Path::new(script).is_absolute())
    {
        return Err(SupervisorError::InvalidLaunch(
            "renderer script must be absolute",
        ));
    }
    // current directory is explicit so the child cannot inherit the caller's cwd
    if !launch.working_directory.is_absolute() {
        return Err(SupervisorError::InvalidLaunch(
            "renderer working directory must be absolute",
        ));
    }
    // build identity must stay bounded and directly comparable in generated JSON
    if !is_valid_build_identity(&launch.build_identity) {
        return Err(SupervisorError::InvalidLaunch(
            "renderer build identity is invalid",
        ));
    }
    let image = fs::symlink_metadata(&launch.image).map_err(|error| SupervisorError::Io {
        operation: "inspect renderer image",
        reason: error.to_string(),
    })?;
    // symlink executable identity requires a separate immutable-image proof
    if !image.file_type().is_file() {
        return Err(SupervisorError::InvalidLaunch(
            "renderer image must be a regular file",
        ));
    }
    let working_directory =
        fs::symlink_metadata(&launch.working_directory).map_err(|error| SupervisorError::Io {
            operation: "inspect renderer working directory",
            reason: error.to_string(),
        })?;
    // a symlink or non-directory working root is outside this provisional proof
    if !working_directory.file_type().is_dir() {
        return Err(SupervisorError::InvalidLaunch(
            "renderer working directory must be a directory",
        ));
    }
    // fixed bounds prevent an omitted or implausible old-space ceiling
    if !(16..=4096).contains(&launch.old_space_limit_mib) {
        return Err(SupervisorError::InvalidLaunch(
            "renderer old space limit is out of range",
        ));
    }
    // timeouts must be real and bounded for fixture evidence
    if launch.startup_timeout.is_zero()
        || launch.request_timeout.is_zero()
        || launch.startup_timeout > Duration::from_secs(60)
        || launch.request_timeout > Duration::from_secs(60)
    {
        return Err(SupervisorError::InvalidLaunch(
            "renderer timeout is out of range",
        ));
    }
    Ok(())
}

/// Builds the exact generated ready envelope around both expected identities.
fn build_ready_frame(build_identity: &str) -> Vec<u8> {
    let mut ready = Vec::with_capacity(
        SSR_RENDERER_READY_JSON_FRAGMENTS
            .iter()
            .map(|value| value.len())
            .sum::<usize>()
            + build_identity.len()
            + EXPECTED_OPERATION_MANIFEST_VERSION.len(),
    );
    ready.extend_from_slice(SSR_RENDERER_READY_JSON_FRAGMENTS[0]);
    ready.extend_from_slice(build_identity.as_bytes());
    ready.extend_from_slice(SSR_RENDERER_READY_JSON_FRAGMENTS[1]);
    ready.extend_from_slice(EXPECTED_OPERATION_MANIFEST_VERSION.as_bytes());
    ready.extend_from_slice(SSR_RENDERER_READY_JSON_FRAGMENTS[2]);
    ready
}

/// Validates one bounded unescaped release/build identity.
fn is_valid_build_identity(value: &str) -> bool {
    let bytes = value.as_bytes();
    // an empty value cannot identify a release or build
    let Some(first) = bytes.first() else {
        return false;
    };
    // the first byte distinguishes a real identity from punctuation-only input
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    // remaining bytes match the TypeScript startup validator exactly
    bytes.len() <= MAX_BUILD_IDENTITY_BYTES
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
}

/// Preserves the fixed worker start stage without bypassing retirement.
fn worker_spawn_error(operation: &'static str, error: std::io::Error) -> SupervisorError {
    SupervisorError::Io {
        operation,
        reason: error.to_string(),
    }
}

/// Keeps an unsuccessful retirement distinct from its initiating error.
fn failed_retirement(trigger: SupervisorError, cleanup: SupervisorError) -> SupervisorError {
    SupervisorError::CleanupFailed(format!("trigger={trigger:?}; cleanup={cleanup:?}"))
}

/// Reads and strictly decodes stdout until EOF or the first terminal failure.
fn read_stdout(
    mut stdout: impl Read,
    events: SyncSender<ReaderEvent>,
    overflow: Arc<AtomicBool>,
    frame_credits: Arc<AtomicUsize>,
) {
    let mut decoder = FrameDecoder::new();
    let mut buffer = [0_u8; 8192];
    // each blocking read is isolated from deadline ownership on this thread
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => {
                let event = match decoder.finish() {
                    Ok(()) => ReaderEvent::Eof,
                    Err(error) => ReaderEvent::ProtocolFailure(error),
                };
                let _ = events.try_send(event);
                return;
            }
            Ok(read) => match decoder.push(&buffer[..read]) {
                Ok(frames) => {
                    let available = frame_credits.load(Ordering::Acquire);
                    // classify a same-read burst before publishing its first frame
                    if frames.len() > available {
                        overflow.store(true, Ordering::Release);
                        let _ = events.try_send(ReaderEvent::StdoutOverflow);
                        return;
                    }
                    // preserve wire order for the one-in-flight supervisor
                    for frame in frames {
                        // every decoded frame consumes one startup or request credit
                        if frame_credits
                            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |credits| {
                                credits.checked_sub(1)
                            })
                            .is_err()
                        {
                            overflow.store(true, Ordering::Release);
                            let _ = events.try_send(ReaderEvent::StdoutOverflow);
                            return;
                        }
                        match events.try_send(ReaderEvent::Frame(frame)) {
                            Ok(()) => {}
                            // one queued frame is the complete in-flight allowance
                            Err(TrySendError::Full(_)) => {
                                overflow.store(true, Ordering::Release);
                                return;
                            }
                            Err(TrySendError::Disconnected(_)) => return,
                        }
                    }
                }
                Err(error) => {
                    let _ = events.try_send(ReaderEvent::ProtocolFailure(error));
                    return;
                }
            },
            Err(error) => {
                let _ = events.try_send(ReaderEvent::IoFailure(error.to_string()));
                return;
            }
        }
    }
}

/// Serializes complete frames onto stdin and acknowledges the exact write result.
fn write_stdin(mut stdin: ChildStdin, commands: Receiver<WriterCommand>) {
    // one writer owns the pipe so request bytes cannot interleave
    while let Ok(command) = commands.recv() {
        let result = stdin
            .write_all(&command.frame)
            .and_then(|()| stdin.flush())
            .map_err(|error| error.to_string());
        let failed = result.is_err();
        let _ = command.acknowledgement.send(result);
        // after a partial write, no later frame is admissible
        if failed {
            return;
        }
    }
}

/// Continuously drains stderr without retaining request or renderer output bytes.
fn drain_stderr(mut stderr: impl Read) {
    let mut buffer = [0_u8; 4096];
    // discard bounded chunks until child exit closes the pipe
    loop {
        match stderr.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

/// Kills and bounded-polls the exact direct child until wait status reaps it.
fn kill_and_reap_direct_child(
    child: &mut Child,
    deadline: Instant,
) -> Result<ExitStatus, SupervisorError> {
    // an already-exited direct child still needs an exact wait status
    if let Some(status) = child.try_wait().map_err(|error| SupervisorError::Io {
        operation: "inspect renderer direct child",
        reason: error.to_string(),
    })? {
        return Ok(status);
    }
    child.kill().map_err(|error| SupervisorError::Io {
        operation: "kill renderer direct child",
        reason: error.to_string(),
    })?;
    reap_direct_child_until(child, deadline)
}

/// Reaps the exact direct child after the final signal or known exit.
fn reap_direct_child_until(
    child: &mut Child,
    deadline: Instant,
) -> Result<ExitStatus, SupervisorError> {
    poll_direct_child_until(child, deadline)?.ok_or_else(|| {
        SupervisorError::CleanupFailed(
            "renderer direct child did not exit within cleanup budget".to_owned(),
        )
    })
}

/// Waits for the exact child without treating a grace-window expiry as a fault.
fn poll_direct_child_until(
    child: &mut Child,
    deadline: Instant,
) -> Result<Option<ExitStatus>, SupervisorError> {
    // try_wait reaps only this owned PID and never scans arbitrary processes
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                // leave the caller enough budget to escalate or retain custody
                if remaining.is_zero() {
                    return Ok(None);
                }
                thread::sleep(remaining.min(Duration::from_millis(1)));
            }
            Err(error) => {
                return Err(SupervisorError::Io {
                    operation: "reap renderer direct child",
                    reason: error.to_string(),
                });
            }
        }
    }
}

/// Bounded-polls one exact worker and joins only after observed completion.
fn join_worker_bounded(
    worker: &mut Option<JoinHandle<()>>,
    label: &'static str,
    deadline: Instant,
) -> Result<(), SupervisorError> {
    // absent handles have already been joined or never existed
    let Some(handle) = worker.as_ref() else {
        return Ok(());
    };
    // descendants retaining pipe FDs cannot block the caller indefinitely
    while !handle.is_finished() {
        // preserve the unresolved handle for a later bounded cleanup attempt
        if Instant::now() >= deadline {
            return Err(SupervisorError::CleanupFailed(format!(
                "{label} did not stop within cleanup budget"
            )));
        }
        thread::sleep(Duration::from_millis(1));
    }
    worker
        .take()
        .expect("finished worker handle exists")
        .join()
        .map_err(|_| SupervisorError::WorkerStopped(label))
}

/// Returns remaining budget or a phase-specific real deadline failure.
fn remaining(deadline: Instant, phase: TimeoutPhase) -> Result<Duration, SupervisorError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
        .ok_or(SupervisorError::Timeout(phase))
}

/// Builds the sole canonical request envelope ordering used by the Node child.
fn build_render_request(correlation_id: &str, render_input_json: &[u8]) -> Vec<u8> {
    let mut request =
        Vec::with_capacity(render_request_overhead(correlation_id.len()) + render_input_json.len());
    request.extend_from_slice(br#"{"correlationId":""#);
    request.extend_from_slice(correlation_id.as_bytes());
    request.extend_from_slice(br#"","input":"#);
    request.extend_from_slice(render_input_json);
    request.extend_from_slice(br#","kind":"render","protocolVersion":1}"#);
    request
}

/// Parses the exact current response ordering and verifies correlation/version.
fn parse_render_reply(
    correlation_id: &str,
    response: Vec<u8>,
) -> Result<RenderReply, SupervisorError> {
    // reject malformed JSON before inspecting protocol prefixes
    if !is_complete_json_object(&response) {
        return Err(SupervisorError::RendererProtocol);
    }
    let mut result_prefix = Vec::with_capacity(correlation_id.len() + 64);
    result_prefix.extend_from_slice(br#"{"correlationId":""#);
    result_prefix.extend_from_slice(correlation_id.as_bytes());
    result_prefix.extend_from_slice(br#"","kind":"result","protocolVersion":1,"result":"#);
    // accept one complete result object and no envelope extensions
    if response.starts_with(&result_prefix) && response.ends_with(b"}") {
        let result = &response[result_prefix.len()..response.len() - 1];
        // the Node boundary has already narrowed this to html plus snapshot mode
        if is_complete_json_object(result) {
            return Ok(RenderReply::ResultJson(result.to_vec()));
        }
    }
    let mut error = Vec::with_capacity(correlation_id.len() + 120);
    error.extend_from_slice(br#"{"code":"RENDER_FAILED","correlationId":""#);
    error.extend_from_slice(correlation_id.as_bytes());
    error.extend_from_slice(
        br#"","kind":"error","message":"SSR render failed","protocolVersion":1}"#,
    );
    // accept only the one sanitized renderer failure envelope
    if response == error {
        return Ok(RenderReply::RenderFailed);
    }
    let correlation_prefix = br#"{"correlationId":""#;
    let mut expected_correlation =
        Vec::with_capacity(correlation_prefix.len() + correlation_id.len());
    expected_correlation.extend_from_slice(correlation_prefix);
    expected_correlation.extend_from_slice(correlation_id.as_bytes());
    // a result-shaped response with another correlation gets a precise error
    if response.starts_with(correlation_prefix) && !response.starts_with(&expected_correlation) {
        return Err(SupervisorError::CorrelationMismatch);
    }
    Err(SupervisorError::RendererProtocol)
}

/// Validates one complete JSON object with bounded nesting and strict UTF-8.
fn is_complete_json_object(input: &[u8]) -> bool {
    // JSON strings must be valid UTF-8 before byte-oriented syntax parsing
    if std::str::from_utf8(input).is_err() {
        return false;
    }
    let mut cursor = JsonCursor::new(input);
    cursor.skip_whitespace();
    // renderer inputs and results are objects, never scalar or array values
    if cursor.peek() != Some(b'{') || !cursor.parse_value(0) {
        return false;
    }
    cursor.skip_whitespace();
    cursor.is_finished()
}

struct JsonCursor<'a> {
    input: &'a [u8],
    offset: usize,
}

impl<'a> JsonCursor<'a> {
    /// Starts a bounded syntax cursor at byte zero.
    const fn new(input: &'a [u8]) -> Self {
        Self { input, offset: 0 }
    }

    /// Reports whether the cursor consumed the entire input.
    fn is_finished(&self) -> bool {
        self.offset == self.input.len()
    }

    /// Returns the current byte without advancing.
    fn peek(&self) -> Option<u8> {
        self.input.get(self.offset).copied()
    }

    /// Consumes insignificant JSON whitespace.
    fn skip_whitespace(&mut self) {
        // JSON permits exactly these four ASCII whitespace bytes
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.offset += 1;
        }
    }

    /// Parses one JSON value while enforcing a fixed nesting ceiling.
    fn parse_value(&mut self, depth: usize) -> bool {
        // nesting beyond the reviewed ceiling is never admitted
        if depth > MAX_JSON_DEPTH {
            return false;
        }
        self.skip_whitespace();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string(),
            Some(b't') => self.parse_literal(b"true"),
            Some(b'f') => self.parse_literal(b"false"),
            Some(b'n') => self.parse_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            _ => false,
        }
    }

    /// Parses one JSON object including every key and value.
    fn parse_object(&mut self, depth: usize) -> bool {
        self.offset += 1;
        self.skip_whitespace();
        // an immediate closing brace is the empty object
        if self.peek() == Some(b'}') {
            self.offset += 1;
            return true;
        }
        // each iteration consumes one member and its separator
        loop {
            if !self.parse_string() {
                return false;
            }
            self.skip_whitespace();
            // object keys must be followed by exactly one colon token
            if self.peek() != Some(b':') {
                return false;
            }
            self.offset += 1;
            if !self.parse_value(depth) {
                return false;
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.offset += 1;
                    self.skip_whitespace();
                }
                Some(b'}') => {
                    self.offset += 1;
                    return true;
                }
                _ => return false,
            }
        }
    }

    /// Parses one JSON array including each nested value.
    fn parse_array(&mut self, depth: usize) -> bool {
        self.offset += 1;
        self.skip_whitespace();
        // an immediate closing bracket is the empty array
        if self.peek() == Some(b']') {
            self.offset += 1;
            return true;
        }
        // each iteration consumes one value and its separator
        loop {
            if !self.parse_value(depth) {
                return false;
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.offset += 1;
                    self.skip_whitespace();
                }
                Some(b']') => {
                    self.offset += 1;
                    return true;
                }
                _ => return false,
            }
        }
    }

    /// Parses one JSON string and every permitted escape form.
    fn parse_string(&mut self) -> bool {
        // every string begins with a quote
        if self.peek() != Some(b'"') {
            return false;
        }
        self.offset += 1;
        // scan until the matching unescaped quote
        while let Some(byte) = self.peek() {
            match byte {
                b'"' => {
                    self.offset += 1;
                    return true;
                }
                b'\\' => {
                    self.offset += 1;
                    let escaped = match self.peek() {
                        Some(escaped) => escaped,
                        None => return false,
                    };
                    // unicode escapes carry exactly four hexadecimal digits
                    if escaped == b'u' {
                        self.offset += 1;
                        // consume and validate all four digits
                        for _ in 0..4 {
                            match self.peek() {
                                Some(digit) if digit.is_ascii_hexdigit() => self.offset += 1,
                                _ => return false,
                            }
                        }
                    } else if matches!(
                        escaped,
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't'
                    ) {
                        self.offset += 1;
                    } else {
                        return false;
                    }
                }
                0..=0x1f => return false,
                _ => self.offset += 1,
            }
        }
        false
    }

    /// Parses the RFC 8259 finite decimal grammar without numeric conversion.
    fn parse_number(&mut self) -> bool {
        // consume an optional sign
        if self.peek() == Some(b'-') {
            self.offset += 1;
        }
        match self.peek() {
            Some(b'0') => self.offset += 1,
            Some(b'1'..=b'9') => {
                self.offset += 1;
                // consume the remaining integer digits
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.offset += 1;
                }
            }
            _ => return false,
        }
        // consume an optional nonempty fraction
        if self.peek() == Some(b'.') {
            self.offset += 1;
            if !self.consume_digits() {
                return false;
            }
        }
        // consume an optional nonempty exponent
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.offset += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            if !self.consume_digits() {
                return false;
            }
        }
        true
    }

    /// Consumes one exact literal at the current offset.
    fn parse_literal(&mut self, literal: &[u8]) -> bool {
        // reject a truncated or different literal without advancing
        if !self.input[self.offset..].starts_with(literal) {
            return false;
        }
        self.offset += literal.len();
        true
    }

    /// Consumes one or more decimal digits.
    fn consume_digits(&mut self) -> bool {
        let start = self.offset;
        // consume the maximal digit run
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.offset += 1;
        }
        self.offset > start
    }
}
