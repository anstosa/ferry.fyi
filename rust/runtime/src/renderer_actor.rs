//! Serialize one persistent renderer generation behind a nonwaiting synchronous port.

use super::renderer_process::Process;
use super::renderer_release::RendererRelease;
use ferry_application::ssr::supervisor::{RenderReply, SupervisorError, TimeoutPhase};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, mpsc as async_mpsc, oneshot},
    task::{JoinHandle, spawn_blocking},
    time::{Instant, timeout, timeout_at},
};

const COMMAND_CAPACITY: usize = 2;
const CALLER_WAIT: Duration = Duration::from_secs(7);
const CLOSE_WAIT: Duration = Duration::from_secs(10);
const RELEASE_VERIFY: Duration = Duration::from_secs(5);
const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// Retain one immutable released renderer identity across replacement generations.
#[derive(Clone)]
pub(super) struct RendererLaunch {
    node: PathBuf,
    wrapper: PathBuf,
    renderer: PathBuf,
    cwd: PathBuf,
    build: String,
    release: Option<Arc<RendererRelease>>,
}

impl RendererLaunch {
    /// Own every standalone path and the build identity before process admission.
    pub(super) fn new(
        node: PathBuf,
        wrapper: PathBuf,
        renderer: PathBuf,
        cwd: PathBuf,
        build: String,
    ) -> Self {
        Self {
            node,
            wrapper,
            renderer,
            cwd,
            build,
            release: None,
        }
    }

    /// Retain the exact held release directory for initial and replacement verification.
    pub(super) fn with_release(mut self, release: Arc<RendererRelease>) -> Self {
        self.release = Some(release);
        self
    }

    /// Lend the immutable release fields only to the process owner.
    fn fields(&self) -> (&Path, &Path, &Path, &Path, &str) {
        (
            &self.node,
            &self.wrapper,
            &self.renderer,
            &self.cwd,
            &self.build,
        )
    }
}

enum Command {
    Render {
        correlation: String,
        input: Vec<u8>,
        reply: mpsc::SyncSender<Result<RenderReply, SupervisorError>>,
    },
    Close(oneshot::Sender<Result<(), SupervisorError>>),
}

/// Share one actor with synchronous renderer callers and an explicit async closer.
pub(super) struct RendererActor {
    commands: async_mpsc::Sender<Command>,
    admitted: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    task: Mutex<Option<JoinHandle<Result<(), SupervisorError>>>>,
}

impl RendererActor {
    /// Require a successful initial handshake before publishing the synchronous handle.
    pub(super) async fn start(launch: RendererLaunch) -> Result<Self, SupervisorError> {
        let process = start_process(&launch).await?;
        let (commands, receiver) = async_mpsc::channel(COMMAND_CAPACITY);
        let admitted = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let task_admitted = Arc::clone(&admitted);
        let task_closed = Arc::clone(&closed);
        let task = tokio::spawn(run_actor(
            launch,
            process,
            receiver,
            task_admitted,
            task_closed,
        ));
        Ok(Self {
            commands,
            admitted,
            closed,
            task: Mutex::new(Some(task)),
        })
    }

    /// Admit no waiter: the bounded blocking caller either owns the sole exchange or fails now.
    pub(super) fn render(
        &self,
        correlation: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        // closed handles never touch admission state
        if self.closed.load(Ordering::Acquire) {
            return Err(SupervisorError::Closed);
        }
        // one atomic owner prevents a request from waiting behind another render
        if self
            .admitted
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(SupervisorError::RendererUnavailable);
        }
        // close may win between the first observation and admission
        if self.closed.load(Ordering::Acquire) {
            self.admitted.store(false, Ordering::Release);
            return Err(SupervisorError::Closed);
        }
        let (reply, response) = mpsc::sync_channel(1);
        let command = Command::Render {
            correlation: correlation.to_owned(),
            input: input.to_vec(),
            reply,
        };
        // try_send preserves the no-waiter guarantee even if actor state is inconsistent
        if self.commands.try_send(command).is_err() {
            self.admitted.store(false, Ordering::Release);
            return Err(if self.closed.load(Ordering::Acquire) {
                SupervisorError::Closed
            } else {
                SupervisorError::RendererUnavailable
            });
        }
        // only a spawn_blocking caller may wait here; actor work outlives this receiver
        match response.recv_timeout(CALLER_WAIT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err(SupervisorError::Timeout(TimeoutPhase::RequestRead))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(SupervisorError::WorkerStopped("renderer actor"))
            }
        }
    }

    /// Close admission, drain at most one detached exchange, and verify actor retirement.
    pub(super) async fn close(&self) -> Result<(), SupervisorError> {
        let mut task_slot = self.task.lock().await;
        let Some(mut task) = task_slot.take() else {
            return Ok(());
        };
        self.closed.store(true, Ordering::Release);
        let (reply, response) = oneshot::channel();
        // capacity includes the sole render plus this nonduplicated close command
        if self.commands.try_send(Command::Close(reply)).is_err() {
            task.abort();
            let _ = task.await;
            return Err(cleanup_failure());
        }
        let deadline = Instant::now() + CLOSE_WAIT;
        let retired = timeout_at(deadline, response).await;
        let joined = timeout_at(deadline, &mut task).await;
        let joined_finished = joined.is_ok();
        let retired_cleanly = matches!(retired, Ok(Ok(Ok(()))));
        let joined_cleanly = matches!(joined, Ok(Ok(Ok(()))));
        // both custody paths must certify the same retirement
        if retired_cleanly && joined_cleanly {
            return Ok(());
        }
        // an unresolved task may never publish a replacement generation
        if !joined_finished {
            task.abort();
            let _ = task.await;
        }
        Err(cleanup_failure())
    }
}

impl Drop for RendererActor {
    /// Suppress new calls while channel closure lets the actor retire its process.
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}

struct ActorState {
    process: Option<Process>,
    retry_at: Option<Instant>,
    failures: usize,
    held: bool,
}

impl ActorState {
    /// Start from the constructor's ready-handshaken generation.
    fn ready(process: Process) -> Self {
        Self {
            process: Some(process),
            retry_at: None,
            failures: 0,
            held: false,
        }
    }

    /// Schedule only a finite replacement sequence after confirmed retirement.
    fn delay_replacement(&mut self) {
        let Some(delay) = RETRY_DELAYS.get(self.failures) else {
            self.held = true;
            self.retry_at = None;
            return;
        };
        self.failures += 1;
        self.retry_at = Instant::now().checked_add(*delay);
        // a monotonic overflow cannot authorize an immediate launch
        if self.retry_at.is_none() {
            self.held = true;
        }
    }

    /// A complete document alone replenishes the replacement budget.
    fn observe_reply(&mut self, reply: &RenderReply) {
        // render failures are valid replies but do not prove a healthy document path
        if matches!(reply, RenderReply::ResultJson(_)) {
            self.failures = 0;
        }
    }

    /// Retain terminal launch and cleanup failures without another process start.
    fn hold_for(&mut self, error: &SupervisorError) {
        // invalid releases and unresolved retirement cannot become retry timers
        if matches!(
            error,
            SupervisorError::CleanupFailed(_)
                | SupervisorError::InvalidLaunch(_)
                | SupervisorError::ProductionBoundaryUnavailable
        ) {
            self.held = true;
            self.retry_at = None;
        } else {
            self.delay_replacement();
        }
    }
}

/// Own every renderer generation and its restart clock in one serial async lane.
async fn run_actor(
    launch: RendererLaunch,
    process: Process,
    mut commands: async_mpsc::Receiver<Command>,
    admitted: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
) -> Result<(), SupervisorError> {
    let mut state = ActorState::ready(process);
    loop {
        // drive replacement independently of any disconnected request waiter
        if let Some(retry_at) = state.retry_at {
            match timeout_at(retry_at, commands.recv()).await {
                Ok(command) => {
                    if handle_command(command, &mut state, &admitted).await? {
                        return Ok(());
                    }
                }
                Err(_) => restart(&launch, &mut state, &closed).await,
            }
            continue;
        }
        let Some(command) = commands.recv().await else {
            return retire_current(&mut state, true).await;
        };
        // close is terminal only after its reply carries verified retirement
        if handle_command(Some(command), &mut state, &admitted).await? {
            return Ok(());
        }
    }
}

/// Complete one owned command; return true only after an acknowledged close.
async fn handle_command(
    command: Option<Command>,
    state: &mut ActorState,
    admitted: &AtomicBool,
) -> Result<bool, SupervisorError> {
    let Some(command) = command else {
        retire_current(state, true).await?;
        return Ok(true);
    };
    match command {
        Command::Render {
            correlation,
            input,
            reply,
        } => {
            let result = render_one(state, &correlation, &input).await;
            // completion, not waiter survival, releases the only admission credit
            admitted.store(false, Ordering::Release);
            let _ = reply.send(result);
            Ok(false)
        }
        Command::Close(reply) => {
            let result = retire_current(state, true).await;
            let returned = result.clone();
            let _ = reply.send(returned);
            result.map(|()| true)
        }
    }
}

/// Render once and fully resolve failed-process custody before releasing admission.
async fn render_one(
    state: &mut ActorState,
    correlation: &str,
    input: &[u8],
) -> Result<RenderReply, SupervisorError> {
    // held and backoff states never start a process from a request
    let Some(process) = state.process.as_mut() else {
        return Err(SupervisorError::RendererUnavailable);
    };
    let original = match process.render(correlation, input).await {
        Ok(reply) => {
            state.observe_reply(&reply);
            return Ok(reply);
        }
        Err(error) => error,
    };
    let process = state
        .process
        .take()
        .expect("rendered process remains owned");
    // unknown retirement suppresses every future replacement
    if let Err(cleanup) = process.retire(false).await {
        state.held = true;
        state.retry_at = None;
        return Err(cleanup);
    }
    state.hold_for(&original);
    Err(original)
}

/// Attempt one scheduled ready-handshaken replacement outside the request path.
async fn restart(launch: &RendererLaunch, state: &mut ActorState, closed: &AtomicBool) {
    state.retry_at = None;
    // terminal holds, close and existing custody never launch
    if closed.load(Ordering::Acquire) || state.held || state.process.is_some() {
        state.held = true;
        return;
    }
    match start_process(launch).await {
        Ok(process) => state.process = Some(process),
        Err(error) => state.hold_for(&error),
    }
}

/// Revalidate the held release away from the reactor before every process generation.
async fn start_process(launch: &RendererLaunch) -> Result<Process, SupervisorError> {
    if let Some(release) = &launch.release {
        let release = Arc::clone(release);
        let verified = timeout(
            RELEASE_VERIFY,
            spawn_blocking(move || release.verify_unchanged()),
        )
        .await;
        // timeout, worker loss and changed bytes all suppress this generation
        if !matches!(verified, Ok(Ok(Ok(())))) {
            return Err(SupervisorError::InvalidLaunch(
                "renderer release identity changed",
            ));
        }
    }
    let (node, wrapper, renderer, cwd, build) = launch.fields();
    Process::start(node, wrapper, renderer, cwd, build).await
}

/// Retire the sole remaining process and hold on any unconfirmed cleanup.
async fn retire_current(state: &mut ActorState, graceful: bool) -> Result<(), SupervisorError> {
    state.retry_at = None;
    state.held = true;
    let Some(process) = state.process.take() else {
        return Ok(());
    };
    process.retire(graceful).await
}

/// Keep cleanup diagnostics free of command lines, paths and renderer output.
fn cleanup_failure() -> SupervisorError {
    SupervisorError::CleanupFailed(String::from("renderer actor retirement unconfirmed"))
}
