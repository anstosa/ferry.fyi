#![allow(dead_code)]
#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod protocol;
mod supervisor;

use std::ffi::{OsString, c_int};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use supervisor::{
    ProvisionalFixtureRendererSupervisor, ProvisionalRendererLaunch, RenderReply, SupervisorError,
};

const NODE: &str = "/home/ubuntu/n/bin/node";
const TEST_BUILD_IDENTITY: &str = "p8-group-test-build";
const SIGKILL: c_int = 9;
const WNOHANG: c_int = 1;
static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    // address only the current disposable pid namespace
    fn getpid() -> c_int;
    // signal the exact reported escaped descendant
    fn kill(pid: c_int, signal: c_int) -> c_int;
    // reap the exact descendant adopted by this pid1 test process
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
}

const NODE_FIXTURE: &str = r#"
"use strict";

const fs = require("node:fs");
const { spawn } = require("node:child_process");
const MAX_FRAME_BYTES = 8 * 1024 * 1024;
const mode = process.argv[2];

// keep a known descendant alive while retaining renderer pipes
if (mode === "descendant") {
  const markerRoot = process.argv[3];
  process.on("SIGTERM", () => {
    fs.appendFileSync(markerRoot + "/descendant-events", "term\n");
  });
  process.send({ kind: "descendant-ready", pid: process.pid });
  setInterval(() => {}, 1000);
  return;
}

const buildIdentity = process.argv[3];
const operationManifestVersion = process.argv[4];
const markerRoot = process.argv[5];
let buffered = Buffer.alloc(0);
let descendantPid;

// encode one strict big-endian json frame
function frame(value) {
  const body = Buffer.from(JSON.stringify(value), "utf8");
  const header = Buffer.alloc(4);
  header.writeUInt32BE(body.length, 0);
  return Buffer.concat([header, body]);
}

// keep renderer stdout protocol-only
function write(value) {
  process.stdout.write(frame(value));
}

const descendant = spawn(
  process.execPath,
  [__filename, "descendant", markerRoot],
  {
    detached: mode === "detached",
    env: process.env,
    stdio: ["ignore", "inherit", "inherit", "ipc"],
  },
);

// announce readiness only after the descendant installs its term handler
descendant.on("message", (message) => {
  // refuse unexpected ipc before renderer admission
  if (message.kind !== "descendant-ready") {
    throw new Error("unexpected descendant readiness");
  }
  descendantPid = message.pid;
  write({
    artifactVersion: 1,
    buildIdentity,
    kind: "ready",
    operationManifestVersion,
    protocolVersion: 1,
  });
});

// record graceful stdin close before exiting the leader
process.stdin.on("end", () => {
  fs.appendFileSync(markerRoot + "/leader-events", "eof\n");
  process.exit(0);
});

// return the exact descendant identity through the framed protocol
process.stdin.on("data", (chunk) => {
  buffered = Buffer.concat([buffered, chunk]);
  // consume every complete request already buffered
  while (buffered.length >= 4) {
    const length = buffered.readUInt32BE(0);
    // refuse invalid frames before allocation or parsing
    if (length === 0 || length > MAX_FRAME_BYTES) {
      process.exit(2);
    }
    // retain an incomplete request for the next event
    if (buffered.length < length + 4) {
      return;
    }
    const request = JSON.parse(buffered.subarray(4, length + 4).toString("utf8"));
    buffered = buffered.subarray(length + 4);
    write({
      correlationId: request.correlationId,
      kind: "result",
      protocolVersion: 1,
      result: { html: String(descendantPid), mode: "snapshot" },
    });
  }
});
"#;

struct FixtureDirectory {
    path: PathBuf,
}

impl FixtureDirectory {
    /// Creates one uniquely owned process-tree fixture under tmpfs.
    fn create() -> Self {
        let sequence = FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir();
        assert!(root.starts_with("/dev/shm"), "fixture root must be tmpfs");
        let path = root.join(format!("ferry-p8-ssr-group-{}-{sequence}", pid()));
        fs::create_dir(&path).expect("create group fixture directory");
        fs::write(path.join("renderer-group-fixture.cjs"), NODE_FIXTURE)
            .expect("write group fixture");
        Self { path }
    }

    /// Returns the absolute fixture script path.
    fn script(&self) -> PathBuf {
        self.path.join("renderer-group-fixture.cjs")
    }

    /// Reads one exact lifecycle marker when it exists.
    fn events(&self, name: &str) -> String {
        fs::read_to_string(self.path.join(name)).unwrap_or_default()
    }
}

impl Drop for FixtureDirectory {
    /// Removes only this test's uniquely owned tmpfs fixture.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.path).expect("remove group fixture directory");
    }
}

/// Returns the current namespace-local process identity.
fn pid() -> c_int {
    // safety: getpid has no arguments or memory effects
    unsafe { getpid() }
}

/// Refuses signals unless this is one serial exact test in a disposable pid1.
fn require_private_pid1(test_name: &str) {
    let arguments: Vec<_> = std::env::args_os()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        pid(),
        1,
        "run this exact test under a fresh unshare --pid --fork namespace"
    );
    assert!(
        arguments.iter().any(|argument| argument == "--exact")
            && arguments.iter().any(|argument| argument == test_name)
            && arguments
                .iter()
                .any(|argument| argument == "--test-threads=1"),
        "run only this exact process-tree test on one harness thread"
    );
}

/// Builds one explicit group-supervision fixture launch.
fn fixture_launch(fixture: &FixtureDirectory, mode: &str) -> ProvisionalRendererLaunch {
    ProvisionalRendererLaunch::new(
        PathBuf::from(NODE),
        vec![
            fixture.script().into_os_string(),
            OsString::from(mode),
            OsString::from(TEST_BUILD_IDENTITY),
            OsString::from(supervisor::EXPECTED_OPERATION_MANIFEST_VERSION),
            fixture.path.clone().into_os_string(),
        ],
        TEST_BUILD_IDENTITY.to_owned(),
        fixture.path.clone(),
        32,
        Duration::from_secs(2),
        Duration::from_secs(2),
    )
}

/// Returns a small complete render input for descendant identity exchange.
fn fixture_render_input() -> &'static [u8] {
    br#"{"renderedAt":1,"requestUrl":"https://ferry.fyi/404","seoBaseUrl":"https://ferry.fyi","seoHost":"ferry.fyi","seoPathname":"/404","snapshot":{},"template":"<html></html>"}"#
}

/// Reads the exact reported descendant pid from a strict result envelope.
fn descendant_pid(reply: RenderReply) -> c_int {
    let RenderReply::ResultJson(value) = reply else {
        panic!("descendant fixture did not return a result");
    };
    let descendant = std::str::from_utf8(&value)
        .expect("utf8 descendant result")
        .strip_prefix(r#"{"html":""#)
        .and_then(|tail| tail.strip_suffix(r#"","mode":"snapshot"}"#))
        .expect("descendant result shape")
        .parse()
        .expect("decimal descendant pid");
    assert!(
        descendant > 1,
        "descendant pid must be positive and non-pid1"
    );
    descendant
}

/// Inspects one exact adopted descendant without blocking.
fn inspect_exact(descendant: c_int) -> (c_int, c_int) {
    let mut status = 0;
    // safety: status points to initialized writable storage and pid is fixture-reported
    let waited = unsafe { waitpid(descendant, &mut status, WNOHANG) };
    (waited, status)
}

/// Bounded-polls one exact adopted descendant until it becomes waitable.
fn wait_exact_bounded(descendant: c_int) -> c_int {
    const EINTR: i32 = 4;
    let deadline = Instant::now() + Duration::from_millis(500);
    // poll only this known pid so another adopted child cannot satisfy the test
    loop {
        let (waited, status) = inspect_exact(descendant);
        // an exact result proves the namespace owner reaped the reported pid
        if waited == descendant {
            return status;
        }
        // retry only an interrupted syscall
        if waited == -1 && std::io::Error::last_os_error().raw_os_error() != Some(EINTR) {
            panic!("wait exact descendant: {}", std::io::Error::last_os_error());
        }
        assert!(
            Instant::now() < deadline,
            "exact descendant was not waitable within budget"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

/// Kills only the exact escaped fixture descendant.
fn kill_exact(descendant: c_int) {
    // safety: the pid came from this pid1 fixture and cannot address a host process
    let result = unsafe { kill(descendant, SIGKILL) };
    assert_eq!(
        result,
        0,
        "kill escaped descendant: {}",
        std::io::Error::last_os_error()
    );
}

/// Extracts a terminating signal from one Linux wait status.
fn wait_signal(status: c_int) -> c_int {
    status & 0x7f
}

// prove the hazardous entrypoint refuses ordinary host namespaces before validation or spawn
#[test]
fn rejects_group_supervision_outside_private_pid1() {
    assert_ne!(pid(), 1, "ordinary rejection test must not run as pid1");
    let launch = ProvisionalRendererLaunch::new(
        PathBuf::from("/missing-renderer-image"),
        Vec::new(),
        String::new(),
        PathBuf::new(),
        0,
        Duration::ZERO,
        Duration::ZERO,
    );
    assert!(matches!(
        ProvisionalFixtureRendererSupervisor::spawn_pid1_group(launch),
        Err(SupervisorError::InvalidLaunch(
            "renderer group fixture requires a standalone PID1 runner"
        ))
    ));
}

// prove eof, term escalation, exact leader wait, descendant reap, and pipe completion
#[test]
fn retires_same_group_descendant_within_shutdown() {
    require_private_pid1("retires_same_group_descendant_within_shutdown");
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(&fixture, "same-group");
    let mut supervisor = ProvisionalFixtureRendererSupervisor::spawn_pid1_group(launch)
        .expect("spawn group fixture");
    let descendant = descendant_pid(
        supervisor
            .render("fixture:group-member", fixture_render_input())
            .expect("receive same-group descendant pid"),
    );

    let shutdown_started = Instant::now();
    let status = supervisor
        .shutdown()
        .expect("retire same-group fixture")
        .expect("leader wait status");
    assert!(shutdown_started.elapsed() <= Duration::from_millis(1500));
    assert!(status.success(), "leader must exit cleanly on stdin eof");
    assert!(supervisor.is_reaped());
    assert_eq!(fixture.events("leader-events"), "eof\n");
    assert_eq!(fixture.events("descendant-events"), "term\n");

    let descendant_status = wait_exact_bounded(descendant);
    assert_eq!(wait_signal(descendant_status), SIGKILL);
}

// prove an escaped descendant fails closed until its exact pid is retired
#[test]
fn detached_descendant_is_not_mistaken_for_group_retirement() {
    require_private_pid1("detached_descendant_is_not_mistaken_for_group_retirement");
    let fixture = FixtureDirectory::create();
    let launch = fixture_launch(&fixture, "detached");
    let mut supervisor = ProvisionalFixtureRendererSupervisor::spawn_pid1_group(launch)
        .expect("spawn group fixture");
    let descendant = descendant_pid(
        supervisor
            .render("fixture:detached-member", fixture_render_input())
            .expect("receive detached descendant pid"),
    );

    let shutdown_started = Instant::now();
    let shutdown = supervisor.shutdown();
    assert!(shutdown_started.elapsed() <= Duration::from_millis(1500));
    assert!(matches!(shutdown, Err(SupervisorError::CleanupFailed(_))));
    assert!(supervisor.is_reaped());
    assert_eq!(
        supervisor.render("fixture:closed", fixture_render_input()),
        Err(SupervisorError::Closed)
    );
    assert_eq!(fixture.events("leader-events"), "eof\n");
    assert_eq!(fixture.events("descendant-events"), "");
    let (waited, _) = inspect_exact(descendant);
    assert_eq!(waited, 0, "escaped descendant must still be running");

    kill_exact(descendant);
    let descendant_status = wait_exact_bounded(descendant);
    assert_eq!(wait_signal(descendant_status), SIGKILL);
    assert_eq!(
        supervisor
            .shutdown()
            .expect("finish pipe cleanup after exact reap"),
        None
    );
}
