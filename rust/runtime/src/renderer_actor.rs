//! Serialize one persistent renderer generation behind a nonwaiting synchronous port.

use super::renderer_process::Process;
use super::renderer_release::RendererRelease;
use ferry_application::ssr::supervisor::{RenderReply, SupervisorError, TimeoutPhase};
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    task::Poll,
    time::Duration,
};
use tokio::{
    sync::{Mutex, mpsc as async_mpsc, oneshot},
    task::{JoinHandle, spawn_blocking},
    time::{Instant, timeout, timeout_at},
};

const RENDER_CAPACITY: usize = 8;
const CLOSE_CAPACITY: usize = 1;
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

struct RenderCommand {
    correlation: String,
    input: Vec<u8>,
    actor_deadline: Instant,
    cancelled: Arc<AtomicBool>,
    reply: mpsc::SyncSender<Result<RenderReply, SupervisorError>>,
    _lease: RendererLease,
}

impl RenderCommand {
    /// Reject work that lost its caller, deadline, or open actor before child custody.
    fn preflight(&self, closed: bool, now: Instant) -> Option<SupervisorError> {
        // closure wins so queued callers observe the explicit terminal fence
        if closed {
            return Some(SupervisorError::Closed);
        }
        // cancelled and expired commands never touch the renderer process
        if self.cancelled.load(Ordering::Acquire) || now >= self.actor_deadline {
            return Some(SupervisorError::Timeout(TimeoutPhase::RequestRead));
        }
        None
    }

    /// Publish only to a caller that still owns the actor result.
    fn finish(self, result: Result<RenderReply, SupervisorError>) {
        // timeout or unwind transfers only cleanup custody to the actor
        if !self.cancelled.load(Ordering::Acquire) {
            let _ = self.reply.send(result);
        }
    }
}

struct CloseCommand {
    reply: oneshot::Sender<Result<(), SupervisorError>>,
}

#[derive(Default)]
struct RendererLeases {
    outstanding: AtomicUsize,
    #[cfg(test)]
    outstanding_max: AtomicUsize,
}

impl RendererLeases {
    /// Acquire one of exactly eight active-or-queued credits without waiting.
    fn try_acquire(self: &Arc<Self>) -> Option<RendererLease> {
        let acquired = self
            .outstanding
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |outstanding| {
                // refuse a ninth owner without creating a capacity waiter
                (outstanding < RENDER_CAPACITY).then_some(outstanding + 1)
            })
            .is_ok();
        // failed acquisition never creates an owned lease
        if !acquired {
            return None;
        }
        #[cfg(test)]
        self.outstanding_max
            .fetch_max(self.outstanding.load(Ordering::Acquire), Ordering::Relaxed);
        Some(RendererLease {
            owner: Arc::clone(self),
        })
    }
}

struct RendererLease {
    owner: Arc<RendererLeases>,
}

impl Drop for RendererLease {
    /// Release exactly one active-or-queued actor credit.
    fn drop(&mut self) {
        let previous = self.owner.outstanding.fetch_sub(1, Ordering::AcqRel);
        debug_assert!(previous > 0, "renderer lease underflow");
    }
}

struct CancelOnDrop {
    cancelled: Arc<AtomicBool>,
    armed: bool,
}

impl CancelOnDrop {
    /// Mark the actor command if its synchronous caller exits without a reply.
    fn new(cancelled: Arc<AtomicBool>) -> Self {
        Self {
            cancelled,
            armed: true,
        }
    }

    /// Preserve a completed result after the actor settles custody.
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelOnDrop {
    /// Expose caller timeout or unwind to the serial actor lane.
    fn drop(&mut self) {
        // completed replies must not be retroactively cancelled
        if self.armed {
            self.cancelled.store(true, Ordering::Release);
        }
    }
}

/// Share one actor with synchronous renderer callers and an explicit async closer.
pub(super) struct RendererActor {
    renders: async_mpsc::Sender<RenderCommand>,
    closes: async_mpsc::Sender<CloseCommand>,
    leases: Arc<RendererLeases>,
    closed: Arc<AtomicBool>,
    task: Mutex<Option<JoinHandle<Result<(), SupervisorError>>>>,
}

impl RendererActor {
    /// Require a successful initial handshake before publishing the synchronous handle.
    pub(super) async fn start(launch: RendererLaunch) -> Result<Self, SupervisorError> {
        let process = start_process(&launch).await?;
        let (renders, render_receiver) = async_mpsc::channel(RENDER_CAPACITY);
        let (closes, close_receiver) = async_mpsc::channel(CLOSE_CAPACITY);
        let leases = Arc::new(RendererLeases::default());
        let closed = Arc::new(AtomicBool::new(false));
        let task_closed = Arc::clone(&closed);
        let task = tokio::spawn(run_actor(
            launch,
            process,
            render_receiver,
            close_receiver,
            task_closed,
        ));
        Ok(Self {
            renders,
            closes,
            leases,
            closed,
            task: Mutex::new(Some(task)),
        })
    }

    /// Admit at most eight active-or-queued exchanges without waiting for capacity.
    pub(super) fn render(
        &self,
        correlation: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        let admitted_at = Instant::now();
        let actor_deadline = admitted_at + CALLER_WAIT;
        // closed handles never touch admission state
        if self.closed.load(Ordering::Acquire) {
            return Err(SupervisorError::Closed);
        }
        let lease = self
            .leases
            .try_acquire()
            .ok_or(SupervisorError::RendererUnavailable)?;
        // close may win between the first observation and admission
        if self.closed.load(Ordering::Acquire) {
            return Err(SupervisorError::Closed);
        }
        let (reply, response) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let command = RenderCommand {
            correlation: correlation.to_owned(),
            input: input.to_vec(),
            actor_deadline,
            cancelled: Arc::clone(&cancelled),
            reply,
            _lease: lease,
        };
        // try_send preserves the no-waiter guarantee even if actor state is inconsistent
        if self.renders.try_send(command).is_err() {
            return Err(if self.closed.load(Ordering::Acquire) {
                SupervisorError::Closed
            } else {
                SupervisorError::RendererUnavailable
            });
        }
        let mut cancel_on_drop = CancelOnDrop::new(cancelled);
        let remaining = actor_deadline.saturating_duration_since(Instant::now());
        // only a spawn_blocking caller waits; actor cleanup outlives this receiver
        match response.recv_timeout(remaining) {
            Ok(result) => {
                cancel_on_drop.disarm();
                result
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err(SupervisorError::Timeout(TimeoutPhase::RequestRead))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // a shutdown drain may close the reply immediately after caller wakeup
                if self.closed.load(Ordering::Acquire) {
                    Err(SupervisorError::Closed)
                } else {
                    Err(SupervisorError::WorkerStopped("renderer actor"))
                }
            }
        }
    }

    /// Close admission, prioritize the terminal control lane, and verify actor retirement.
    pub(super) async fn close(&self) -> Result<(), SupervisorError> {
        let mut task_slot = self.task.lock().await;
        let Some(mut task) = task_slot.take() else {
            return Ok(());
        };
        self.closed.store(true, Ordering::Release);
        let (reply, response) = oneshot::channel();
        // close never waits behind or consumes one of the eight render credits
        if self.closes.try_send(CloseCommand { reply }).is_err() {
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
    mut renders: async_mpsc::Receiver<RenderCommand>,
    mut closes: async_mpsc::Receiver<CloseCommand>,
    closed: Arc<AtomicBool>,
) -> Result<(), SupervisorError> {
    let mut state = ActorState::ready(process);
    // one actor loop owns FIFO render order, replacement, and terminal control
    loop {
        let event = next_actor_event(&mut renders, &mut closes, state.retry_at).await;
        match event {
            ActorEvent::Close(command) => {
                return close_actor(&mut state, &mut renders, command).await;
            }
            ActorEvent::Render(Some(command)) => {
                handle_render(command, &mut state, &closed).await;
            }
            ActorEvent::Render(None) => {
                return close_actor(&mut state, &mut renders, None).await;
            }
            ActorEvent::Restart => restart(&launch, &mut state, &closed).await,
        }
    }
}

enum ActorEvent {
    Close(Option<CloseCommand>),
    Render(Option<RenderCommand>),
    Restart,
}

/// Select close before queued renders and preserve the replacement clock.
async fn next_actor_event(
    renders: &mut async_mpsc::Receiver<RenderCommand>,
    closes: &mut async_mpsc::Receiver<CloseCommand>,
    retry_at: Option<Instant>,
) -> ActorEvent {
    let mut retry = retry_at.map(|deadline| Box::pin(tokio::time::sleep_until(deadline)));
    futures_util::future::poll_fn(|context| {
        // polling control first gives close priority whenever both lanes are ready
        if let Poll::Ready(close) = closes.poll_recv(context) {
            return Poll::Ready(ActorEvent::Close(close));
        }
        // a due replacement cannot be starved by a sustained render queue
        if retry
            .as_mut()
            .is_some_and(|sleep| sleep.as_mut().poll(context).is_ready())
        {
            return Poll::Ready(ActorEvent::Restart);
        }
        // renders remain FIFO behind close and any due replacement
        if let Poll::Ready(render) = renders.poll_recv(context) {
            return Poll::Ready(ActorEvent::Render(render));
        }
        Poll::Pending
    })
    .await
}

/// Settle one render without ever cancelling an exchange after child start.
async fn handle_render(command: RenderCommand, state: &mut ActorState, closed: &AtomicBool) {
    let rejection = command.preflight(closed.load(Ordering::Acquire), Instant::now());
    // skipped work releases its carried lease without touching child custody
    if let Some(error) = rejection {
        command.finish(Err(error));
        return;
    }
    let result = render_one(
        state,
        &command.correlation,
        &command.input,
        command.actor_deadline,
    )
    .await;
    command.finish(result);
}

/// Fence future sends, reject every queued render, and certify process retirement.
async fn close_actor(
    state: &mut ActorState,
    renders: &mut async_mpsc::Receiver<RenderCommand>,
    command: Option<CloseCommand>,
) -> Result<(), SupervisorError> {
    reject_queued_renders(renders).await;
    let result = retire_current(state, true).await;
    // explicit close acknowledges only the same verified retirement result
    if let Some(CloseCommand { reply }) = command {
        let _ = reply.send(result.clone());
    }
    result
}

/// Fence future sends and await every pre-fence permit before completing the drain.
async fn reject_queued_renders(renders: &mut async_mpsc::Receiver<RenderCommand>) {
    // receiver closure prevents a send race from landing after this drain
    renders.close();
    // recv reaches none only after buffered messages and pre-close permits settle
    while let Some(render) = renders.recv().await {
        render.finish(Err(SupervisorError::Closed));
    }
}

/// Render once and fully resolve failed-process custody before releasing admission.
async fn render_one(
    state: &mut ActorState,
    correlation: &str,
    input: &[u8],
    actor_deadline: Instant,
) -> Result<RenderReply, SupervisorError> {
    // held and backoff states never start a process from a request
    let Some(process) = state.process.as_mut() else {
        return Err(SupervisorError::RendererUnavailable);
    };
    let original = match process.render(correlation, input, actor_deadline).await {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Build one current-thread timer runtime for bounded actor unit futures.
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    /// Build one leased command and retain its synchronous result receiver.
    fn command(
        leases: &Arc<RendererLeases>,
        correlation: &str,
        deadline: Instant,
    ) -> (
        RenderCommand,
        mpsc::Receiver<Result<RenderReply, SupervisorError>>,
    ) {
        let lease = leases.try_acquire().expect("renderer lease");
        let (reply, response) = mpsc::sync_channel(1);
        (
            RenderCommand {
                correlation: correlation.to_owned(),
                input: br#"{}"#.to_vec(),
                actor_deadline: deadline,
                cancelled: Arc::new(AtomicBool::new(false)),
                reply,
                _lease: lease,
            },
            response,
        )
    }

    /// Prove eight commands fit before polling, retain FIFO, and refuse the ninth.
    #[test]
    fn bounds_total_leases_and_physical_queue() {
        let leases = Arc::new(RendererLeases::default());
        let (send, mut receive) = async_mpsc::channel(RENDER_CAPACITY);
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut responses = Vec::new();
        // enqueue every physical slot before the actor polls
        for index in 0..RENDER_CAPACITY {
            let correlation = format!("item-{index}");
            let (command, response) = command(&leases, &correlation, deadline);
            assert!(send.try_send(command).is_ok());
            responses.push(response);
        }
        assert!(leases.try_acquire().is_none());
        assert_eq!(leases.outstanding.load(Ordering::Acquire), RENDER_CAPACITY);
        assert_eq!(
            leases.outstanding_max.load(Ordering::Acquire),
            RENDER_CAPACITY
        );
        assert_eq!(receive.len(), RENDER_CAPACITY);
        // dequeue and settle in the exact source order
        for (index, response) in responses.into_iter().enumerate() {
            let command = receive.try_recv().expect("queued render");
            assert_eq!(command.correlation, format!("item-{index}"));
            assert_eq!(receive.len(), RENDER_CAPACITY - index - 1);
            command.finish(Ok(RenderReply::RenderFailed));
            assert_eq!(response.recv().unwrap(), Ok(RenderReply::RenderFailed));
        }
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove one absolute deadline is not reset when a queued command is inspected.
    #[test]
    fn rejects_expired_and_cancelled_work_before_start() {
        let leases = Arc::new(RendererLeases::default());
        let admitted_at = Instant::now();
        let deadline = admitted_at + Duration::from_millis(70);
        let (expired, _) = command(&leases, "expired", deadline);
        assert_eq!(
            expired.preflight(false, deadline),
            Some(SupervisorError::Timeout(TimeoutPhase::RequestRead))
        );
        drop(expired);
        let (cancelled, _) = command(&leases, "cancelled", deadline);
        cancelled.cancelled.store(true, Ordering::Release);
        assert_eq!(
            cancelled.preflight(false, admitted_at),
            Some(SupervisorError::Timeout(TimeoutPhase::RequestRead))
        );
        drop(cancelled);
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove the close fence beats expiry and prevents a raced child start.
    #[test]
    fn close_fence_rejects_raced_work_and_releases_lease() {
        let leases = Arc::new(RendererLeases::default());
        let (send, mut receive) = async_mpsc::channel(RENDER_CAPACITY);
        receive.close();
        let (render, response) = command(
            &leases,
            "raced-close",
            Instant::now() + Duration::from_secs(1),
        );
        drop(send.try_send(render).expect_err("closed render receiver"));
        assert_eq!(response.recv().unwrap_err(), mpsc::RecvError);
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove priority close is independent of a full render queue and drains all leases.
    #[test]
    fn priority_close_fences_and_drains_a_full_render_queue() {
        let leases = Arc::new(RendererLeases::default());
        let (send, mut receive) = async_mpsc::channel(RENDER_CAPACITY);
        let (close_send, mut close_receive) = async_mpsc::channel(CLOSE_CAPACITY);
        let mut responses = Vec::new();
        // hold all render slots without consuming the independent control slot
        for index in 0..RENDER_CAPACITY {
            let (render, response) = command(
                &leases,
                &format!("close-{index}"),
                Instant::now() + Duration::from_secs(1),
            );
            assert!(send.try_send(render).is_ok());
            responses.push(response);
        }
        let (reply, _acknowledgement) = oneshot::channel();
        assert!(close_send.try_send(CloseCommand { reply }).is_ok());
        let _close = close_receive.try_recv().expect("priority close");
        assert_eq!(receive.len(), RENDER_CAPACITY);
        runtime().block_on(reject_queued_renders(&mut receive));
        assert_eq!(receive.len(), 0);
        // every queued caller observes the terminal fence
        for response in responses {
            assert_eq!(response.recv().unwrap(), Err(SupervisorError::Closed));
        }
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
        let (late, _) = command(&leases, "late", Instant::now() + Duration::from_secs(1));
        drop(send.try_send(late).expect_err("fenced render queue"));
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove actor polling selects close before a due restart and ready render.
    #[test]
    fn actor_event_poll_is_control_first() {
        let leases = Arc::new(RendererLeases::default());
        let (render_send, mut render_receive) = async_mpsc::channel(RENDER_CAPACITY);
        let (close_send, mut close_receive) = async_mpsc::channel(CLOSE_CAPACITY);
        let (render, _response) =
            command(&leases, "queued", Instant::now() + Duration::from_secs(1));
        assert!(render_send.try_send(render).is_ok());
        let (reply, _acknowledgement) = oneshot::channel();
        assert!(close_send.try_send(CloseCommand { reply }).is_ok());
        let runtime = runtime();
        let event = runtime.block_on(next_actor_event(
            &mut render_receive,
            &mut close_receive,
            Some(Instant::now() - Duration::from_millis(20)),
        ));
        assert!(matches!(event, ActorEvent::Close(Some(_))));
        runtime.block_on(reject_queued_renders(&mut render_receive));
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove close awaits a pre-fence permit, rejects its value, and releases its lease.
    #[test]
    fn close_drain_waits_for_a_preclose_permit() {
        let runtime = runtime();
        runtime.block_on(async {
            let leases = Arc::new(RendererLeases::default());
            let (send, mut receive) = async_mpsc::channel(RENDER_CAPACITY);
            let permit = send.clone().try_reserve_owned().expect("pre-close permit");
            let (render, response) = command(
                &leases,
                "held-permit",
                Instant::now() + Duration::from_secs(1),
            );
            let delayed_send = async move {
                tokio::task::yield_now().await;
                let _sender = permit.send(render);
            };
            futures_util::future::join(reject_queued_renders(&mut receive), delayed_send).await;
            assert_eq!(response.recv().unwrap(), Err(SupervisorError::Closed));
            assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
        });
    }

    /// Prove a due replacement cannot be starved by a ready render queue.
    #[test]
    fn actor_event_poll_prefers_due_restart_before_render() {
        let leases = Arc::new(RendererLeases::default());
        let (render_send, mut render_receive) = async_mpsc::channel(RENDER_CAPACITY);
        let (_close_send, mut close_receive) = async_mpsc::channel(CLOSE_CAPACITY);
        let (render, _response) = command(
            &leases,
            "queued-for-restart",
            Instant::now() + Duration::from_secs(1),
        );
        assert!(render_send.try_send(render).is_ok());
        let runtime = runtime();
        let event = runtime.block_on(next_actor_event(
            &mut render_receive,
            &mut close_receive,
            Some(Instant::now() - Duration::from_millis(20)),
        ));
        assert!(matches!(event, ActorEvent::Restart));
        runtime.block_on(reject_queued_renders(&mut render_receive));
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove caller cancellation suppresses a late result after custody settles.
    #[test]
    fn cancelled_caller_cannot_receive_a_false_success() {
        let leases = Arc::new(RendererLeases::default());
        let (render, response) = command(
            &leases,
            "cancelled-result",
            Instant::now() + Duration::from_secs(1),
        );
        render.cancelled.store(true, Ordering::Release);
        render.finish(Ok(RenderReply::RenderFailed));
        assert_eq!(response.recv().unwrap_err(), mpsc::RecvError);
        assert_eq!(leases.outstanding.load(Ordering::Acquire), 0);
    }

    /// Prove only an unresolved synchronous caller marks actor-visible cancellation.
    #[test]
    fn caller_guard_marks_drop_but_not_completed_reply() {
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let _guard = CancelOnDrop::new(Arc::clone(&cancelled));
        }
        assert!(cancelled.load(Ordering::Acquire));
        cancelled.store(false, Ordering::Release);
        {
            let mut guard = CancelOnDrop::new(Arc::clone(&cancelled));
            guard.disarm();
        }
        assert!(!cancelled.load(Ordering::Acquire));
    }
}
