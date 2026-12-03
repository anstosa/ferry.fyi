//! Own the released renderer's framed pipes and its bounded retirement.

use super::renderer_wire::{RendererFrameDecoder, parse_ready, parse_reply};
use ferry_application::ssr::{
    protocol::{
        SSR_RENDERER_PROTOCOL_VERSION, encode_frame, maximum_render_input_bytes,
        validate_correlation_id,
    },
    supervisor::{RenderReply, SupervisorError, TimeoutPhase},
};
use ferry_runtime_kernel::RendererChild;
use std::{
    io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStderr, ChildStdin, ChildStdout, Command},
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep, timeout, timeout_at},
};

const STARTUP: Duration = Duration::from_secs(3);
const REQUEST: Duration = Duration::from_secs(5);
const RETIREMENT: Duration = Duration::from_millis(750);
const EOF_GRACE: Duration = Duration::from_millis(150);
const TERM_GRACE: Duration = Duration::from_millis(100);

pub(super) struct Process {
    child: RendererChild,
    input: Option<ChildStdin>,
    received: mpsc::Receiver<Vec<u8>>,
    stdout: JoinHandle<io::Result<()>>,
    stderr: JoinHandle<io::Result<()>>,
    credit: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

impl Process {
    /// Start only the validated release wrapper and require its exact readiness frame.
    pub(super) async fn start(
        node: &Path,
        wrapper: &Path,
        renderer: &Path,
        cwd: &Path,
        build: &str,
    ) -> Result<Self, SupervisorError> {
        use ferry_application::contract::generated_backend_operations::BACKEND_OPERATIONS_MANIFEST_VERSION;
        // do not resolve launch authority through a request or inherited PATH
        if [node, wrapper, renderer, cwd]
            .iter()
            .any(|path| !path.is_absolute())
        {
            return Err(SupervisorError::InvalidLaunch(
                "renderer paths must be absolute",
            ));
        }
        let mut command = Command::new(node);
        command
            .args(["--max-old-space-size=192", "--max-semi-space-size=8", "--"])
            .arg(wrapper)
            .arg(renderer)
            .args([build, BACKEND_OPERATIONS_MANIFEST_VERSION])
            .current_dir(cwd)
            .env_clear()
            .env("LANG", "C.UTF-8")
            .env("NODE_ENV", "production")
            .env("TZ", "UTC");
        let mut child =
            RendererChild::spawn(&mut command).map_err(|_| SupervisorError::RendererUnavailable)?;
        let pipes = child
            .take_pipes()
            .map_err(|_| SupervisorError::RendererUnavailable)?;
        let credit = Arc::new(AtomicBool::new(true));
        let failed = Arc::new(AtomicBool::new(false));
        let (send, received) = mpsc::channel(1);
        let stdout = tokio::spawn(drain_stdout(
            pipes.output,
            send,
            Arc::clone(&credit),
            Arc::clone(&failed),
        ));
        let stderr = tokio::spawn(drain_stderr(pipes.stderr));
        let mut process = Self {
            child,
            input: Some(pipes.input),
            received,
            stdout,
            stderr,
            credit,
            failed,
        };
        let result = process
            .receive(Instant::now() + STARTUP, TimeoutPhase::Startup)
            .await
            .and_then(|frame| {
                parse_ready(&frame, build).map_err(|_| SupervisorError::RendererProtocol)
            });
        // a failed or unexpected handshake cannot leave a replacement child alive
        if let Err(error) = result {
            process.retire(false).await?;
            return Err(error);
        }
        Ok(process)
    }

    /// Allow only one outstanding source request and its correlated reply.
    pub(super) async fn render(
        &mut self,
        correlation: &str,
        input: &[u8],
        actor_deadline: Instant,
    ) -> Result<RenderReply, SupervisorError> {
        let started_at = Instant::now();
        let deadline = request_deadline(started_at, actor_deadline, REQUEST);
        let frame = request_frame(correlation, input)?;
        // framing consumes the same absolute actor lifetime without touching child pipes
        if Instant::now() >= deadline {
            self.failed.store(true, Ordering::Release);
            return Err(SupervisorError::Timeout(TimeoutPhase::RequestWrite));
        }
        // refuse progress once an unsolicited frame or prior failed operation poisoned custody
        if self.failed.load(Ordering::Acquire) || self.credit.swap(true, Ordering::AcqRel) {
            return Err(SupervisorError::RendererProtocol);
        }
        let Some(pipe) = self.input.as_mut() else {
            return Err(SupervisorError::Closed);
        };
        let result = match timeout_at(deadline, pipe.write_all(&frame)).await {
            Ok(Ok(())) => self
                .receive(deadline, TimeoutPhase::RequestRead)
                .await
                .and_then(|frame| {
                    parse_reply(&frame, correlation).map_err(|_| SupervisorError::RendererProtocol)
                }),
            Ok(Err(_)) => Err(SupervisorError::ChildExited),
            Err(_) => Err(SupervisorError::Timeout(TimeoutPhase::RequestWrite)),
        };
        // partial writes or canceled responses must never carry over to another request
        if result.is_err() {
            self.failed.store(true, Ordering::Release);
        }
        result
    }

    /// Wait for one admitted frame without allowing protocol logs or missing bytes.
    async fn receive(
        &mut self,
        deadline: Instant,
        phase: TimeoutPhase,
    ) -> Result<Vec<u8>, SupervisorError> {
        let frame = timeout_at(deadline, self.received.recv())
            .await
            .map_err(|_| SupervisorError::Timeout(phase))?;
        if self.failed.load(Ordering::Acquire) {
            return Err(SupervisorError::RendererProtocol);
        }
        frame.ok_or(SupervisorError::ChildExited)
    }

    /// Close stdin, retire the held group, and confirm pipe workers exit before reuse.
    pub(super) async fn retire(mut self, graceful: bool) -> Result<(), SupervisorError> {
        let deadline = Instant::now() + RETIREMENT;
        self.input.take();
        // give the worker a bounded chance to consume EOF before group escalation
        if graceful && !self.wait_leader(EOF_GRACE).await {
            self.child.terminate().map_err(|_| cleanup_failure())?;
            self.wait_leader(TERM_GRACE).await;
        }
        timeout_at(deadline, self.child.kill_and_reap())
            .await
            .map_err(|_| cleanup_failure())?
            .map_err(|_| cleanup_failure())?;
        let drained = timeout_at(deadline, async {
            futures_util::future::join(&mut self.stdout, &mut self.stderr).await
        })
        .await;
        // do not certify retirement unless both continuously drained streams closed
        if !matches!(drained, Ok((Ok(Ok(())), Ok(Ok(()))))) {
            self.stdout.abort();
            self.stderr.abort();
            return Err(cleanup_failure());
        }
        Ok(())
    }

    /// Observe the held direct child without consuming its PID before group retirement.
    async fn wait_leader(&self, grace: Duration) -> bool {
        timeout(grace, async {
            // failed observations leave the group for guarded signal escalation
            while matches!(self.child.leader_exited(), Ok(false)) {
                sleep(Duration::from_millis(5)).await;
            }
            matches!(self.child.leader_exited(), Ok(true))
        })
        .await
        .unwrap_or(false)
    }
}

impl Drop for Process {
    /// Do not leave pipe tasks detached if ownership is canceled during retirement.
    fn drop(&mut self) {
        self.stdout.abort();
        self.stderr.abort();
    }
}

/// Bound one write/read exchange by both its actor lifetime and child budget.
fn request_deadline(started_at: Instant, actor_deadline: Instant, budget: Duration) -> Instant {
    let child_deadline = started_at.checked_add(budget).unwrap_or(actor_deadline);
    actor_deadline.min(child_deadline)
}

/// Emit only bounded validated request framing and immutable correlation text.
fn request_frame(correlation: &str, input: &[u8]) -> Result<Vec<u8>, SupervisorError> {
    validate_correlation_id(correlation).map_err(SupervisorError::Protocol)?;
    if input.is_empty() || input.len() > maximum_render_input_bytes(correlation.len()) {
        return Err(SupervisorError::InvalidRenderInput);
    }
    // correlation is restricted to the existing ASCII transport grammar
    let mut frame = Vec::with_capacity(input.len() + correlation.len() + 72);
    frame.extend_from_slice(br#"{"correlationId":""#);
    frame.extend_from_slice(correlation.as_bytes());
    frame.extend_from_slice(br#"","input":"#);
    frame.extend_from_slice(input);
    frame.extend_from_slice(br#","kind":"render","protocolVersion":"#);
    frame.extend_from_slice(SSR_RENDERER_PROTOCOL_VERSION.to_string().as_bytes());
    frame.push(b'}');
    encode_frame(&frame).map_err(SupervisorError::Protocol)
}

/// Read protocol stdout continuously without allowing a second queued frame.
async fn drain_stdout(
    mut pipe: ChildStdout,
    send: mpsc::Sender<Vec<u8>>,
    credit: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
) -> io::Result<()> {
    let mut decoder = RendererFrameDecoder::new();
    let mut buffer = [0; 8192];
    // after a protocol failure drain without retaining any further child output
    loop {
        let count = pipe.read(&mut buffer).await?;
        if count == 0 {
            if decoder.finish().is_err() {
                failed.store(true, Ordering::Release);
            }
            return Ok(());
        }
        if failed.load(Ordering::Acquire) {
            continue;
        }
        match decoder.push(&buffer[..count]) {
            Ok(frames) => {
                for frame in frames {
                    if !credit.swap(false, Ordering::AcqRel) || send.try_send(frame).is_err() {
                        failed.store(true, Ordering::Release);
                        break;
                    }
                }
            }
            Err(_) => failed.store(true, Ordering::Release),
        }
    }
}

/// Drain arbitrary stderr without retaining or logging payload text.
async fn drain_stderr(mut pipe: ChildStderr) -> io::Result<()> {
    let mut buffer = [0; 4096];
    let mut reported = false;
    // emit at most one payload-free signal even if stderr continues producing bytes
    while pipe.read(&mut buffer).await? != 0 {
        if !reported {
            eprintln!("renderer stderr output suppressed");
            reported = true;
        }
    }
    Ok(())
}

/// Never include process command lines, pipe contents or filesystem paths in diagnostics.
fn cleanup_failure() -> SupervisorError {
    SupervisorError::CleanupFailed(String::from("renderer or pipe retirement unconfirmed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prefer the actor's remaining lifetime when it is shorter than five seconds.
    #[test]
    fn request_deadline_never_outlives_actor_deadline() {
        let started_at = Instant::now();
        let actor_deadline = started_at + Duration::from_millis(70);
        assert_eq!(
            request_deadline(started_at, actor_deadline, Duration::from_millis(50)),
            started_at + Duration::from_millis(50)
        );
        assert_eq!(
            request_deadline(started_at, actor_deadline, Duration::from_millis(150)),
            actor_deadline
        );
    }

    /// Preserve an already-expired actor deadline instead of opening a child window.
    #[test]
    fn request_deadline_preserves_expired_actor_time() {
        let started_at = Instant::now();
        let actor_deadline = started_at - Duration::from_millis(1);
        assert_eq!(
            request_deadline(started_at, actor_deadline, Duration::from_millis(50)),
            actor_deadline
        );
    }
}
