#![allow(dead_code)]

#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod protocol;
mod supervisor;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use protocol::{ProtocolError, SSR_RENDERER_MAX_FRAME_BYTES};
use supervisor::{
    ProvisionalFixtureRendererSupervisor, ProvisionalRendererLaunch, RenderReply, SupervisorError,
    TimeoutPhase, reject_unproven_production_launch,
    restart::{ProvisionalRestartingRenderer, RendererAvailability, SharedProvisionalRenderer},
};

const NODE: &str = "/home/ubuntu/n/bin/node";
const TEST_BUILD_IDENTITY: &str = "p8-test-build";
static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

const NODE_FIXTURE: &str = r#"
"use strict";

const MAX_FRAME_BYTES = 8 * 1024 * 1024;
const mode = process.argv[2];
const buildIdentity = process.argv[3];
const operationManifestVersion = process.argv[4];
let buffered = Buffer.alloc(0);

// record only the dedicated restart fixture generations
if (mode === "restart-crash-once") {
  require("node:fs").appendFileSync("restart-launches", "launch\n");
}

// record only the dedicated shared lifecycle fixture generations
if (mode === "shared-render-hold" || mode === "shared-startup-hold") {
  require("node:fs").appendFileSync("shared-launches", "launch\n");
}

// identify the fixture object rather than assuming node never reuses the fd number
function hasSentinel() {
  const fs = require("node:fs");
  const expected = fs.statSync(process.argv[6], { bigint: true });
  try {
    const actual = fs.fstatSync(Number(process.argv[5]), { bigint: true });
    return actual.dev === expected.dev && actual.ino === expected.ino;
  } catch (error) {
    // only a closed descriptor counts as absent
    if (error.code === "EBADF") {
      return false;
    }
    throw error;
  }
}

// use the same observation in the unsupervised positive control
if (mode === "descriptor-control") {
  process.exit(hasSentinel() ? 0 : 3);
}

// inspect before servicing any requests
const inheritedSentinel = mode === "descriptor" && hasSentinel();

// return a measured V8 heap ceiling instead of echoing launch arguments
function resultHtml() {
  switch (mode) {
    case "environment":
      return Object.keys(process.env).sort().join(",");
    case "descriptor":
      return String(inheritedSentinel);
    case "heap-limit":
      return String(require("node:v8").getHeapStatistics().heap_size_limit);
    default:
      return "<html>fixture</html>";
  }
}

// encode one strict big-endian JSON frame
function frame(value) {
  const body = Buffer.from(JSON.stringify(value), "utf8");
  const header = Buffer.alloc(4);
  header.writeUInt32BE(body.length, 0);
  return Buffer.concat([header, body]);
}

// keep stdout protocol-only
function write(value) {
  process.stdout.write(frame(value));
}

const ready = {
  artifactVersion: mode === "bad-ready" ? 2 : 1,
  buildIdentity:
    mode === "bad-build-ready" ? `${buildIdentity}-wrong` : buildIdentity,
  kind: "ready",
  operationManifestVersion:
    mode === "bad-manifest-ready"
      ? `p2-${"0".repeat(64)}`
      : operationManifestVersion,
  protocolVersion: 1,
};

// install planned-shutdown observation before readiness is published
if (mode === "shutdown-eof" || mode === "shutdown-eof-stubborn") {
  process.stdin.on("end", () => {
    const fs = require("node:fs");
    fs.appendFileSync(`${mode}-canary`, "eof\n");
    // only the stubborn fixture survives its observed EOF
    if (mode === "shutdown-eof-stubborn") {
      setInterval(() => {}, 1000);
      return;
    }
    process.exit(0);
  });
}

// write one atomic sub-PIPE_BUF burst so startup overflow is scheduling-independent
if (mode === "overflow-startup") {
  const frames = [frame(ready)];
  for (let index = 0; index < 4; index += 1) {
    frames.push(frame({
      correlationId: `unsolicited-${index}`,
      kind: "result",
      protocolVersion: 1,
      result: { html: "overflow", mode: "snapshot" },
    }));
  }
  process.stdout.write(Buffer.concat(frames));
} else if (mode === "shared-startup-hold") {
  const fs = require("node:fs");
  fs.writeFileSync("shared-startup-entered", "entered\n", { flag: "wx" });
  const startupWait = setInterval(() => {
    // publish readiness only after the test acknowledges exact startup custody
    if (!fs.existsSync("shared-startup-release")) {
      return;
    }
    clearInterval(startupWait);
    process.stderr.write("fixture diagnostic\n");
    write(ready);
  }, 1);
} else if (mode !== "hang-startup") {
  process.stderr.write("fixture diagnostic\n");
  write(ready);
}

// close only the fixture read side while keeping the child alive
if (mode === "close-stdin") {
  process.stdin.destroy();
  setInterval(() => {}, 1000);
}

// accept arbitrary pipe chunks and any number of complete requests
if (mode !== "close-stdin") {
 process.stdin.on("data", (chunk) => {
  buffered = Buffer.concat([buffered, chunk]);
  // consume every complete request already buffered
  while (buffered.length >= 4) {
    const length = buffered.readUInt32BE(0);
    // refuse allocation or parsing beyond the protocol ceiling
    if (length === 0 || length > MAX_FRAME_BYTES) {
      process.exit(2);
    }
    // retain an incomplete request for the next data event
    if (buffered.length < length + 4) {
      return;
    }
    const request = JSON.parse(buffered.subarray(4, length + 4).toString("utf8"));
    buffered = buffered.subarray(length + 4);
    // retain exact shared request admission evidence outside protocol pipes
    if (mode === "shared-render-hold" || mode === "shared-startup-hold") {
      require("node:fs").appendFileSync(
        "shared-requests",
        `${request.correlationId}\n`,
      );
    }
    // hold one accepted request without blocking the child event loop
    if (mode === "shared-render-hold") {
      const fs = require("node:fs");
      fs.writeFileSync("shared-render-entered", request.correlationId + "\n", {
        flag: "wx",
      });
      const renderWait = setInterval(() => {
        // return the one accepted frame only after test-controlled release
        if (!fs.existsSync("shared-render-release")) {
          return;
        }
        clearInterval(renderWait);
        write({
          correlationId: request.correlationId,
          kind: "result",
          protocolVersion: 1,
          result: { html: resultHtml(), mode: "snapshot" },
        });
      }, 1);
      return;
    }
    // keep restart evidence outside the protocol pipes
    if (mode === "restart-crash-once") {
      const fs = require("node:fs");
      fs.appendFileSync("restart-requests", `${request.correlationId}\n`);
      // terminate only the first generation after it observes one request
      if (!fs.existsSync("restart-crashed")) {
        fs.writeFileSync("restart-crashed", "crashed\n", { flag: "wx" });
        process.exit(43);
      }
      // return one sanitized nonfatal renderer failure on demand
      if (request.correlationId === "restart:render-failed") {
        write({
          code: "RENDER_FAILED",
          correlationId: request.correlationId,
          kind: "error",
          message: "SSR render failed",
          protocolVersion: 1,
        });
        continue;
      }
    }
    // hold the pipe open to exercise the request deadline
    if (mode === "hang-request") {
      continue;
    }
    const correlationId =
      mode === "bad-correlation" ? "wrong-correlation" : request.correlationId;
    const response = {
      correlationId,
      kind: "result",
      protocolVersion: 1,
      result: { html: resultHtml(), mode: "snapshot" },
    };
    // one request may produce only one response frame under the stdout credit
    if (mode === "overflow-request") {
      process.stdout.write(Buffer.concat([frame(response), frame(response)]));
    } else {
      write(response);
    }
  }
 });
}
"#;

struct FixtureDirectory {
    path: PathBuf,
}

impl FixtureDirectory {
    /// Creates one private disposable Node fixture under tmpfs.
    fn create() -> Self {
        let sequence = FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(format!(
            "/dev/shm/ferry-p8-ssr-supervisor-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create fixture directory");
        fs::write(path.join("renderer-fixture.cjs"), NODE_FIXTURE).expect("write renderer fixture");
        Self { path }
    }

    /// Returns the exact fixture script path.
    fn script(&self) -> PathBuf {
        self.path.join("renderer-fixture.cjs")
    }
}

impl Drop for FixtureDirectory {
    /// Removes only the uniquely owned tmpfs fixture directory.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.path).expect("remove fixture directory");
    }
}

/// Builds one explicit env-cleared Node fixture launch.
fn fixture_launch(
    fixture: &FixtureDirectory,
    mode: &str,
    startup_timeout: Duration,
    request_timeout: Duration,
) -> ProvisionalRendererLaunch {
    fixture_launch_with_heap(fixture, mode, 32, startup_timeout, request_timeout)
}

/// Builds the same renderer launch with a caller-selected old-space ceiling.
fn fixture_launch_with_heap(
    fixture: &FixtureDirectory,
    mode: &str,
    old_space_limit_mib: u16,
    startup_timeout: Duration,
    request_timeout: Duration,
) -> ProvisionalRendererLaunch {
    ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            fixture.script().into_os_string(),
            OsString::from(mode),
            OsString::from(TEST_BUILD_IDENTITY),
            OsString::from(supervisor::EXPECTED_OPERATION_MANIFEST_VERSION),
        ],
        TEST_BUILD_IDENTITY.to_owned(),
        fixture.path.clone(),
        old_space_limit_mib,
        startup_timeout,
        request_timeout,
    )
}

/// Returns a small syntactically complete render input object.
fn fixture_render_input() -> &'static [u8] {
    br#"{"renderedAt":1,"requestUrl":"https://ferry.fyi/404","seoBaseUrl":"https://ferry.fyi","seoHost":"ferry.fyi","seoPathname":"/404","snapshot":{},"template":"<html></html>"}"#
}

/// Reads the exact newline-delimited evidence emitted by the restart fixture.
fn fixture_evidence(fixture: &FixtureDirectory, name: &str) -> Vec<String> {
    let path = fixture.path.join(name);
    // an absent file means the child has not emitted this evidence yet
    if !path.exists() {
        return Vec::new();
    }
    fs::read_to_string(path)
        .expect("read fixture evidence")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Waits only for one exact private fixture canary within a real deadline.
fn wait_for_fixture_canary(fixture: &FixtureDirectory, name: &str) {
    let path = fixture.path.join(name);
    let deadline = Instant::now() + Duration::from_secs(2);
    // bounded polling synchronizes only with the owned tmpfs fixture
    loop {
        if path.exists() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "fixture canary did not appear: {name}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

// prove one accepted request owns the lane without queuing work or reopening after close
#[test]
fn shared_renderer_rejects_competing_work_and_sticks_busy_shutdown() {
    let fixture = FixtureDirectory::create();
    let renderer = Arc::new(SharedProvisionalRenderer::new(fixture_launch(
        &fixture,
        "shared-render-hold",
        Duration::from_secs(2),
        Duration::from_secs(3),
    )));
    assert_eq!(renderer.try_availability(), Ok(RendererAvailability::Cold));
    assert_eq!(renderer.poll_startup(), Ok(RendererAvailability::Ready));
    assert_eq!(fixture_evidence(&fixture, "shared-launches"), ["launch"]);

    let accepted_result = std::thread::scope(|scope| {
        let accepted_renderer = Arc::clone(&renderer);
        // keep the accepted exchange on a real competing caller
        let accepted = scope
            .spawn(move || accepted_renderer.render("shared:accepted", fixture_render_input()));
        wait_for_fixture_canary(&fixture, "shared-render-entered");
        assert_eq!(
            fixture_evidence(&fixture, "shared-requests"),
            ["shared:accepted"]
        );

        assert_eq!(
            renderer.try_availability(),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            renderer.render("shared:competing", fixture_render_input()),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            renderer.poll_startup(),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            renderer.shutdown(),
            Err(SupervisorError::RendererUnavailable)
        );

        assert_eq!(
            renderer.try_availability(),
            Ok(RendererAvailability::Closed)
        );
        assert_eq!(
            renderer.render("shared:after-close", fixture_render_input()),
            Err(SupervisorError::Closed)
        );
        assert_eq!(renderer.poll_startup(), Ok(RendererAvailability::Closed));
        assert_eq!(fixture_evidence(&fixture, "shared-launches"), ["launch"]);
        assert_eq!(
            fixture_evidence(&fixture, "shared-requests"),
            ["shared:accepted"]
        );

        fs::write(fixture.path.join("shared-render-release"), b"release\n")
            .expect("release accepted shared render");
        accepted.join().expect("join accepted shared render")
    });

    assert_eq!(
        accepted_result,
        Ok(RenderReply::ResultJson(
            br#"{"html":"<html>fixture</html>","mode":"snapshot"}"#.to_vec()
        ))
    );
    renderer
        .shutdown()
        .expect("retire shared renderer after accepted render");
    assert_eq!(
        renderer.try_availability(),
        Ok(RendererAvailability::Closed)
    );
    assert_eq!(fixture_evidence(&fixture, "shared-launches"), ["launch"]);
    assert_eq!(
        fixture_evidence(&fixture, "shared-requests"),
        ["shared:accepted"]
    );
}

// prove a close racing startup suppresses ready publication and retains exact cleanup custody
#[test]
fn shared_renderer_close_wins_against_in_flight_startup() {
    let fixture = FixtureDirectory::create();
    let renderer = Arc::new(SharedProvisionalRenderer::new(fixture_launch(
        &fixture,
        "shared-startup-hold",
        Duration::from_secs(3),
        Duration::from_secs(2),
    )));

    let startup_result = std::thread::scope(|scope| {
        let startup_renderer = Arc::clone(&renderer);
        // hold the only startup lane until the close gate is proven sticky
        let startup = scope.spawn(move || startup_renderer.poll_startup());
        wait_for_fixture_canary(&fixture, "shared-startup-entered");
        assert_eq!(fixture_evidence(&fixture, "shared-launches"), ["launch"]);

        assert_eq!(
            renderer.try_availability(),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            renderer.poll_startup(),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            renderer.render("shared:during-startup", fixture_render_input()),
            Err(SupervisorError::RendererUnavailable)
        );
        assert_eq!(
            renderer.shutdown(),
            Err(SupervisorError::RendererUnavailable)
        );

        assert_eq!(
            renderer.try_availability(),
            Ok(RendererAvailability::Closed)
        );
        assert_eq!(
            renderer.render("shared:after-startup-close", fixture_render_input()),
            Err(SupervisorError::Closed)
        );
        assert_eq!(renderer.poll_startup(), Ok(RendererAvailability::Closed));
        assert!(fixture_evidence(&fixture, "shared-requests").is_empty());

        fs::write(fixture.path.join("shared-startup-release"), b"release\n")
            .expect("release shared startup handshake");
        startup.join().expect("join shared startup")
    });

    assert_eq!(startup_result, Ok(RendererAvailability::Closed));
    assert!(fixture_evidence(&fixture, "shared-requests").is_empty());
    renderer
        .shutdown()
        .expect("retire shared renderer after startup race");
    assert_eq!(
        renderer.try_availability(),
        Ok(RendererAvailability::Closed)
    );
    assert_eq!(fixture_evidence(&fixture, "shared-launches"), ["launch"]);
}

// prove fatal retirement is explicit, bounded, non-replaying, and permanently closable
#[test]
fn restarting_renderer_requires_poll_and_never_replays_a_failed_request() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "restart-crash-once",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut renderer = ProvisionalRestartingRenderer::new(launch);

    assert_eq!(renderer.availability(), RendererAvailability::Cold);
    assert_eq!(
        renderer.render("restart:cold", fixture_render_input()),
        Err(SupervisorError::RendererUnavailable)
    );
    assert!(fixture_evidence(&fixture, "restart-launches").is_empty());

    assert_eq!(
        renderer.poll_startup().expect("start first generation"),
        RendererAvailability::Ready
    );
    assert_eq!(fixture_evidence(&fixture, "restart-launches"), ["launch"]);
    assert_eq!(
        renderer.render("restart:invalid", br#"{"unterminated":true"#),
        Err(SupervisorError::InvalidRenderInput)
    );
    assert_eq!(renderer.availability(), RendererAvailability::Ready);
    assert!(fixture_evidence(&fixture, "restart-requests").is_empty());

    renderer
        .render("restart:crash", fixture_render_input())
        .expect_err("first generation must exit during its request");
    // preserve the exact retry deadline exposed by fatal retirement
    let retry_at = match renderer.availability() {
        RendererAvailability::Backoff { retry_at } => retry_at,
        availability => panic!("fatal request did not enter backoff: {availability:?}"),
    };
    assert_eq!(
        fixture_evidence(&fixture, "restart-requests"),
        ["restart:crash"]
    );
    assert_eq!(
        renderer.render("restart:no-replay", fixture_render_input()),
        Err(SupervisorError::RendererUnavailable)
    );
    assert_eq!(fixture_evidence(&fixture, "restart-launches"), ["launch"]);
    assert_eq!(
        fixture_evidence(&fixture, "restart-requests"),
        ["restart:crash"]
    );

    std::thread::sleep(retry_at.saturating_duration_since(Instant::now()));
    assert_eq!(
        renderer.render("restart:expired-but-unpolled", fixture_render_input()),
        Err(SupervisorError::RendererUnavailable)
    );
    assert_eq!(fixture_evidence(&fixture, "restart-launches"), ["launch"]);
    assert_eq!(
        renderer.poll_startup().expect("start second generation"),
        RendererAvailability::Ready
    );
    assert_eq!(
        fixture_evidence(&fixture, "restart-launches"),
        ["launch", "launch"]
    );
    assert_eq!(
        fixture_evidence(&fixture, "restart-requests"),
        ["restart:crash"]
    );

    assert_eq!(
        renderer
            .render("restart:render-failed", fixture_render_input())
            .expect("receive sanitized renderer failure"),
        RenderReply::RenderFailed
    );
    assert_eq!(renderer.availability(), RendererAvailability::Ready);
    assert_eq!(
        renderer
            .render("restart:healthy", fixture_render_input())
            .expect("render on second generation"),
        RenderReply::ResultJson(br#"{"html":"<html>fixture</html>","mode":"snapshot"}"#.to_vec())
    );

    renderer.shutdown().expect("shutdown restarting renderer");
    assert_eq!(renderer.availability(), RendererAvailability::Closed);
    assert_eq!(
        renderer.render("restart:closed", fixture_render_input()),
        Err(SupervisorError::Closed)
    );
    assert_eq!(
        renderer.poll_startup().expect("closed state is stable"),
        RendererAvailability::Closed
    );
    assert_eq!(
        fixture_evidence(&fixture, "restart-launches"),
        ["launch", "launch"]
    );
}

// prove production stays closed without spawning or probing a target
#[test]
fn production_gate_is_closed() {
    assert_eq!(
        reject_unproven_production_launch(),
        Err(SupervisorError::ProductionBoundaryUnavailable)
    );
}

// prove the fixture child exchanges one strict correlated frame and is reaped
#[test]
fn exchanges_fixture_render_and_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "render",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    let reply = supervisor
        .render("fixture:render-1", fixture_render_input())
        .expect("render fixture response");
    match reply {
        RenderReply::ResultJson(result) => {
            assert_eq!(
                result,
                br#"{"html":"<html>fixture</html>","mode":"snapshot"}"#
            );
        }
        RenderReply::RenderFailed => panic!("unexpected renderer failure"),
    }
    supervisor.shutdown().expect("shutdown fixture renderer");
    assert!(supervisor.is_reaped());
}

// prove planned shutdown closes stdin before accepting a clean direct-child exit
#[test]
fn planned_shutdown_observes_child_eof_and_reaps_cleanly() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "shutdown-eof",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn EOF fixture renderer");

    let status = supervisor
        .shutdown()
        .expect("gracefully shutdown EOF fixture")
        .expect("planned shutdown returns exact child status");
    assert!(
        status.success(),
        "planned child exit was not clean: {status:?}"
    );
    assert!(supervisor.is_reaped());
    assert_eq!(fixture_evidence(&fixture, "shutdown-eof-canary"), ["eof"]);
    assert_eq!(
        supervisor.render("shutdown:closed", fixture_render_input()),
        Err(SupervisorError::Closed)
    );
}

// prove a post-EOF hold is killed and reaped without reopening admission
#[test]
fn stubborn_planned_shutdown_escalates_to_exact_sigkill() {
    use std::os::unix::process::ExitStatusExt;

    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "shutdown-eof-stubborn",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor = ProvisionalFixtureRendererSupervisor::spawn(launch)
        .expect("spawn stubborn EOF fixture renderer");
    let started = Instant::now();

    let status = supervisor
        .shutdown()
        .expect("escalate stubborn EOF fixture")
        .expect("stubborn shutdown returns exact child status");
    assert_eq!(status.signal(), Some(9));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stubborn shutdown exceeded its generous test ceiling"
    );
    assert!(supervisor.is_reaped());
    assert_eq!(
        fixture_evidence(&fixture, "shutdown-eof-stubborn-canary"),
        ["eof"]
    );
    assert_eq!(
        supervisor.render("shutdown:stubborn-closed", fixture_render_input()),
        Err(SupervisorError::Closed)
    );
}

// prove only the unsupervised exec can see the inheritable sentinel
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn child_does_not_inherit_an_ambient_descriptor() {
    use std::ffi::c_int;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::process::Command;

    unsafe extern "C" {
        // duplicate a borrowed fd with the requested linux descriptor flags
        fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    }

    const F_DUPFD: c_int = 0;
    const F_GETFD: c_int = 1;
    let fixture = FixtureDirectory::create();
    let sentinel_path = fixture.path.join("inherited-sentinel");
    let sentinel = fs::File::create_new(&sentinel_path).expect("create sentinel");
    // safety: fcntl borrows the open fd and F_DUPFD returns a fresh inheritable fd
    let raw = unsafe { fcntl(sentinel.as_raw_fd(), F_DUPFD, 100) };
    assert!(
        raw >= 100,
        "duplicate sentinel: {}",
        std::io::Error::last_os_error()
    );
    // safety: the successful duplicate is now owned only by this test
    let inherited = unsafe { OwnedFd::from_raw_fd(raw) };
    let fd_argument = inherited.as_raw_fd().to_string();
    let build_identity = TEST_BUILD_IDENTITY;
    let manifest = supervisor::EXPECTED_OPERATION_MANIFEST_VERSION;

    let control = Command::new(NODE)
        .arg("--max-old-space-size=32")
        .arg(fixture.script())
        .args(["descriptor-control", build_identity, manifest, &fd_argument])
        .arg(&sentinel_path)
        .current_dir(&fixture.path)
        .env_clear()
        .output()
        .expect("spawn positive control");
    assert!(
        control.status.success(),
        "positive control did not observe the sentinel: {control:?}"
    );

    let launch = ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            fixture.script().into_os_string(),
            "descriptor".into(),
            build_identity.into(),
            manifest.into(),
            fd_argument.into(),
            sentinel_path.into_os_string(),
        ],
        build_identity.to_owned(),
        fixture.path.clone(),
        32,
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn with ambient sentinel");
    let response = supervisor
        .render("fixture:descriptors", fixture_render_input())
        .expect("exchange framed requests without the sentinel");
    supervisor.shutdown().expect("shutdown fixture renderer");
    assert!(supervisor.is_reaped());
    assert_eq!(
        response,
        RenderReply::ResultJson(br#"{"html":"false","mode":"snapshot"}"#.to_vec())
    );
    // safety: F_GETFD only looks up flags on the still-owned parent descriptor
    assert_eq!(unsafe { fcntl(inherited.as_raw_fd(), F_GETFD) }, 0);
}

// prove a valid launch record still receives the exact exec error from the child
#[test]
fn child_reports_exec_failure() {
    const EACCES: i32 = 13;
    let fixture = FixtureDirectory::create();
    let launch = ProvisionalRendererLaunch::new(
        fixture.script(),
        vec![fixture.script().into_os_string()],
        TEST_BUILD_IDENTITY.to_owned(),
        fixture.path.clone(),
        32,
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let result = ProvisionalFixtureRendererSupervisor::spawn(launch);
    assert!(matches!(
        result,
        Err(SupervisorError::Io { operation: "spawn renderer", reason })
            if reason == std::io::Error::from_raw_os_error(EACCES).to_string()
    ));
}

/// Measures the managed heap advertised by the actual fixture Node process.
fn measure_fixture_heap_limit(old_space_limit_mib: u16) -> u64 {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch_with_heap(
        &fixture,
        "heap-limit",
        old_space_limit_mib,
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn heap fixture");
    let response = supervisor
        .render("fixture:heap-limit", fixture_render_input())
        .expect("read measured heap ceiling");
    supervisor.shutdown().expect("shutdown heap fixture");
    // refuse other replies before interpreting the fixture's decimal measurement
    let RenderReply::ResultJson(value) = response else {
        panic!("heap fixture did not return a result");
    };
    std::str::from_utf8(&value)
        .expect("utf8 heap result")
        .strip_prefix(r#"{"html":""#)
        .and_then(|tail| tail.strip_suffix(r#"","mode":"snapshot"}"#))
        .expect("fixture result shape")
        .parse()
        .expect("decimal heap ceiling")
}

// prove both old and young space are bounded in the actual child vm
#[test]
fn child_managed_heap_ceiling_is_measured() {
    const MIB: u64 = 1 << 20;
    let lower = measure_fixture_heap_limit(32);
    let upper = measure_fixture_heap_limit(96);
    println!("measured V8 managed heap ceilings: {lower} and {upper} bytes");
    assert!((32 * MIB..=56 * MIB).contains(&lower));
    assert!((96 * MIB..=120 * MIB).contains(&upper));
    assert_eq!(upper - lower, 64 * MIB);
}

// refuse a flag in the entry slot before node can parse caller-controlled options
#[test]
fn child_cannot_override_heap_from_launch_arguments() {
    let fixture = FixtureDirectory::create();
    let launch = ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            "--max-semi-space-size=64".into(),
            fixture.script().into_os_string(),
            "heap-limit".into(),
            TEST_BUILD_IDENTITY.into(),
            supervisor::EXPECTED_OPERATION_MANIFEST_VERSION.into(),
        ],
        TEST_BUILD_IDENTITY.to_owned(),
        fixture.path.clone(),
        32,
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    assert!(matches!(
        ProvisionalFixtureRendererSupervisor::spawn(launch),
        Err(SupervisorError::InvalidLaunch(
            "renderer script must be absolute"
        ))
    ));
}

// prove startup timeout kills and reaps the exact unready direct child
#[test]
fn startup_deadline_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "hang-startup",
        Duration::from_millis(100),
        Duration::from_secs(1),
    );
    let error = match ProvisionalFixtureRendererSupervisor::spawn(launch) {
        Err(error) => error,
        Ok(mut supervisor) => {
            supervisor.shutdown().expect("shutdown unexpected renderer");
            panic!("startup must time out");
        }
    };
    assert_eq!(error, SupervisorError::Timeout(TimeoutPhase::Startup));
}

// prove a wrong artifact/version readiness frame is rejected before admission
#[test]
fn startup_version_mismatch_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "bad-ready",
        Duration::from_secs(2),
        Duration::from_secs(1),
    );
    let error = match ProvisionalFixtureRendererSupervisor::spawn(launch) {
        Err(error) => error,
        Ok(mut supervisor) => {
            supervisor.shutdown().expect("shutdown unexpected renderer");
            panic!("bad readiness must fail");
        }
    };
    assert_eq!(error, SupervisorError::RendererProtocol);
}

// prove a wrong release/build identity is rejected before admission
#[test]
fn startup_build_identity_mismatch_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "bad-build-ready",
        Duration::from_secs(2),
        Duration::from_secs(1),
    );
    let error = match ProvisionalFixtureRendererSupervisor::spawn(launch) {
        Err(error) => error,
        Ok(mut supervisor) => {
            supervisor.shutdown().expect("shutdown unexpected renderer");
            panic!("bad build readiness must fail");
        }
    };
    assert_eq!(error, SupervisorError::RendererProtocol);
}

// prove a wrong operation manifest identity is rejected before admission
#[test]
fn startup_operation_manifest_mismatch_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "bad-manifest-ready",
        Duration::from_secs(2),
        Duration::from_secs(1),
    );
    let error = match ProvisionalFixtureRendererSupervisor::spawn(launch) {
        Err(error) => error,
        Ok(mut supervisor) => {
            supervisor.shutdown().expect("shutdown unexpected renderer");
            panic!("bad operation manifest readiness must fail");
        }
    };
    assert_eq!(error, SupervisorError::RendererProtocol);
}

// prove invalid expected build identity is rejected before child spawn
#[test]
fn invalid_expected_build_identity_is_local() {
    let fixture = FixtureDirectory::create();
    let launch = ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![fixture.script().into_os_string(), OsString::from("render")],
        "bad identity".to_owned(),
        fixture.path.clone(),
        32,
        Duration::from_secs(2),
        Duration::from_secs(1),
    );
    let error = match ProvisionalFixtureRendererSupervisor::spawn(launch) {
        Err(error) => error,
        Ok(mut supervisor) => {
            supervisor.shutdown().expect("shutdown unexpected renderer");
            panic!("invalid expected build identity must fail locally");
        }
    };
    assert_eq!(
        error,
        SupervisorError::InvalidLaunch("renderer build identity is invalid")
    );
}

// prove stdout cannot queue more than the single in-flight frame allowance
#[test]
fn startup_stdout_overflow_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "overflow-startup",
        Duration::from_secs(2),
        Duration::from_secs(1),
    );
    let error = match ProvisionalFixtureRendererSupervisor::spawn(launch) {
        Err(error) => error,
        Ok(mut supervisor) => {
            supervisor.shutdown().expect("shutdown unexpected renderer");
            panic!("stdout overflow must fail");
        }
    };
    assert_eq!(error, SupervisorError::StdoutOverflow);
}

// prove one request credit cannot admit a same-write two-frame response burst
#[test]
fn request_stdout_overflow_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "overflow-request",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    let error = supervisor
        .render("fixture:overflow-1", fixture_render_input())
        .expect_err("response burst must overflow");
    assert_eq!(error, SupervisorError::StdoutOverflow);
    assert!(supervisor.is_reaped());
}

// prove request timeout kills and reaps before returning the deadline failure
#[test]
fn request_deadline_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "hang-request",
        Duration::from_secs(2),
        Duration::from_millis(100),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    let error = supervisor
        .render("fixture:timeout-1", fixture_render_input())
        .expect_err("request must time out");
    assert_eq!(error, SupervisorError::Timeout(TimeoutPhase::RequestRead));
    assert!(supervisor.is_reaped());
}

// prove a response for another request is rejected and the child is reaped
#[test]
fn correlation_mismatch_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "bad-correlation",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    let error = supervisor
        .render("fixture:correlation-1", fixture_render_input())
        .expect_err("correlation mismatch must fail");
    assert_eq!(error, SupervisorError::CorrelationMismatch);
    assert!(supervisor.is_reaped());
}

// prove env_clear admits only the three fixed non-secret fixture variables
#[test]
fn child_environment_is_fixed_and_cleared() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "environment",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    let reply = supervisor
        .render("fixture:environment-1", fixture_render_input())
        .expect("read fixture environment");
    assert_eq!(
        reply,
        RenderReply::ResultJson(br#"{"html":"LANG,NODE_ENV,TZ","mode":"snapshot"}"#.to_vec())
    );
    supervisor.shutdown().expect("shutdown fixture renderer");
    assert!(supervisor.is_reaped());
}

// prove a broken stdin write triggers bounded cleanup of the exact child
#[test]
fn write_failure_reaps_direct_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "close-stdin",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    std::thread::sleep(Duration::from_millis(50));
    let mut input = Vec::with_capacity(1024 * 1024 + 32);
    input.extend_from_slice(br#"{"padding":""#);
    input.extend(std::iter::repeat_n(b'x', 1024 * 1024));
    input.extend_from_slice(br#""}"#);
    let error = supervisor
        .render("fixture:write-failure-1", &input)
        .expect_err("closed child stdin must fail");
    assert!(
        matches!(
            error,
            SupervisorError::Io {
                operation: "write renderer frame",
                ..
            } | SupervisorError::WorkerStopped("renderer writer")
                | SupervisorError::Timeout(TimeoutPhase::RequestWrite)
        ),
        "unexpected write failure: {error:?}"
    );
    assert!(supervisor.is_reaped());
}

// prove an envelope that cannot fit is rejected before request allocation/write
#[test]
fn oversized_input_is_local_and_does_not_poison_child() {
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(
        &fixture,
        "render",
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let mut supervisor =
        ProvisionalFixtureRendererSupervisor::spawn(launch).expect("spawn fixture renderer");
    let oversized = vec![b' '; SSR_RENDERER_MAX_FRAME_BYTES + 1];
    assert_eq!(
        supervisor.render("fixture:oversized-1", &oversized),
        Err(SupervisorError::Protocol(ProtocolError::FrameTooLarge))
    );
    assert!(!supervisor.is_reaped());
    assert!(matches!(
        supervisor
            .render("fixture:after-oversized-1", fixture_render_input())
            .expect("render after local rejection"),
        RenderReply::ResultJson(_)
    ));
    supervisor.shutdown().expect("shutdown fixture renderer");
    assert!(supervisor.is_reaped());
}

/// Resolves the repository root used by the exact source renderer fixture.
fn repository_root() -> PathBuf {
    std::env::current_dir().expect("resolve repository root")
}

/// Builds the real pure-document Node renderer launch without ambient env.
fn actual_renderer_launch(root: &Path) -> ProvisionalRendererLaunch {
    ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            root.join("scripts/register-esbuild.js").into_os_string(),
            OsString::from("ssr/renderer/testProcessEntry.ts"),
            root.join("server/ssr/renderer/testRendererArtifact.ts")
                .into_os_string(),
            OsString::from(TEST_BUILD_IDENTITY),
            OsString::from(supervisor::EXPECTED_OPERATION_MANIFEST_VERSION),
        ],
        TEST_BUILD_IDENTITY.to_owned(),
        root.join("server"),
        64,
        Duration::from_secs(10),
        Duration::from_secs(10),
    )
}

/// Returns the complete canonical input used by the real pure renderer test.
fn actual_render_input() -> &'static [u8] {
    br#"{"renderedAt":1775000000000,"requestUrl":"https://ferry.fyi/404","seoBaseUrl":"https://ferry.fyi","seoHost":"ferry.fyi","seoPathname":"/404","snapshot":{"canonicalHost":"ferry.fyi","canonicalPath":"/404","hostProfile":"ferry.fyi","indexability":"noindex","metadata":{"canonicalPath":"/404","description":"The requested Ferry FYI page could not be found.","robots":"noindex,follow","title":"Page Not Found - Ferry FYI"},"normalizedUrl":{"path":"/404","query":{}},"renderedAt":"2026-07-28T12:00:00.000Z","routeId":"unknown-public-path","routeParams":{},"sources":{},"version":6},"template":"<!doctype html><html><head></head><body><div id=\"root\">fallback</div></body></html>"}"#
}

// prove the supervisor drives the actual validated React/document renderer
#[test]
fn renders_actual_pure_document_path() {
    let root = repository_root();
    let mut supervisor = ProvisionalFixtureRendererSupervisor::spawn(actual_renderer_launch(&root))
        .expect("spawn actual renderer");
    let reply = supervisor
        .render("actual:document-1", actual_render_input())
        .expect("render actual document");
    match reply {
        RenderReply::ResultJson(result) => {
            let result = String::from_utf8(result).expect("utf8 result JSON");
            assert!(result.contains("Rendered /404"));
            assert!(result.contains("ferry-fyi-public-ssr-snapshot"));
            assert!(result.contains(r#""mode":"snapshot""#));
        }
        RenderReply::RenderFailed => panic!("actual renderer returned failure"),
    }
    let status = supervisor
        .shutdown()
        .expect("shutdown actual renderer")
        .expect("actual renderer returns exact child status");
    assert!(
        status.success(),
        "actual renderer exit was not clean: {status:?}"
    );
    assert!(supervisor.is_reaped());
}
