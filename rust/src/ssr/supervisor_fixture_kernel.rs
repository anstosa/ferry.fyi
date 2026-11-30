//! Linux syscall leaf linked explicitly by standalone renderer fixture runners.
//!
//! The test runner is the sole waiter for the direct child. It never signals
//! a group after reaping the leader, and separately waits known adopted PIDs.
//! Pipe closure does not prove containment of descendants that leave the group.

#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

use std::ffi::{c_int, c_long, c_uint};
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

const EOF_GRACE: Duration = Duration::from_millis(100);
const TERM_GRACE: Duration = Duration::from_millis(100);
const SIGTERM: c_int = 15;
const SIGKILL: c_int = 9;

unsafe extern "C" {
    // configure and inspect the owned fixture session
    fn setsid() -> c_int;
    fn getsid(pid: c_int) -> c_int;
    fn getpgid(pid: c_int) -> c_int;
    // deliver a signal only to the verified fixture group
    fn kill(pid: c_int, signal: c_int) -> c_int;
    // invoke the linux syscall using the native abi
    fn syscall(number: c_long, ...) -> c_long;
}

/// Provides group signaling authority only to the standalone PID1 runner.
pub struct GroupRetirement {
    sent_kill: bool,
}

impl GroupRetirement {
    /// Issues the fixture capability only to the dedicated namespace owner.
    pub fn for_test_pid1() -> Option<Self> {
        // no group launch or signaling in an ordinary test process
        if std::process::id() != 1 {
            return None;
        }
        Some(Self { sent_kill: false })
    }

    /// Creates a new session and group before the fixture execs.
    pub fn configure(&self, command: &mut Command) {
        // safety: the post-fork child only calls async-signal-safe setsid and reads errno
        unsafe { command.pre_exec(start_session) };
    }

    /// Escalates from stdin EOF to TERM and KILL before the caller's first reaping wait.
    pub fn escalate(&mut self, child: &Child, deadline: Instant) -> io::Result<()> {
        // retries after a successful kill can only poll the exact child
        if !self.sent_kill {
            allow_grace(EOF_GRACE, deadline);
            signal_held_group(child, SIGTERM, deadline)?;
            allow_grace(TERM_GRACE, deadline);
            signal_held_group(child, SIGKILL, deadline)?;
            self.sent_kill = true;
        }
        Ok(())
    }
}

/// Installs child-local descriptor closure without disrupting the exec error pipe.
pub fn configure_descriptor_closure(command: &mut Command) {
    // safety: the post-fork child only issues a syscall and captures its errno
    unsafe { command.pre_exec(mark_non_stdio_close_on_exec) };
}

/// Marks all descriptors above stderr close-on-exec in the forked child.
fn mark_non_stdio_close_on_exec() -> io::Result<()> {
    // use the kernel abi without requiring a newer glibc wrapper symbol
    const SYS_CLOSE_RANGE: c_long = 436;
    const CLOSE_RANGE_CLOEXEC: c_uint = 1 << 2;
    const FIRST_NON_STDIO: c_uint = 3;
    // safety: these scalar arguments match close_range and the forked fd table is private
    let result = unsafe {
        syscall(
            SYS_CLOSE_RANGE,
            FIRST_NON_STDIO,
            c_uint::MAX,
            CLOSE_RANGE_CLOEXEC,
        )
    };
    // return kernel errors so unsupported or denied closure never reaches exec
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Makes the forked renderer a session leader or fails before exec.
fn start_session() -> io::Result<()> {
    // safety: no arguments and only affects the calling child
    if unsafe { setsid() } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Gives the fixture a bounded window to handle EOF or TERM.
fn allow_grace(grace: Duration, deadline: Instant) {
    thread::sleep(grace.min(deadline.saturating_duration_since(Instant::now())));
}

/// Signals a newly created session only while its exact leader is still held.
fn signal_held_group(child: &Child, signal: c_int, deadline: Instant) -> io::Result<()> {
    // exhaustion does not permit another signal attempt in this cleanup call
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "renderer group retirement deadline elapsed",
        ));
    }
    let pid = c_int::try_from(child.id())
        .ok()
        .filter(|&pid| pid > 1)
        .ok_or_else(|| io::Error::other("invalid renderer group leader"))?;
    // safety: only inspect the owned child before any wait can release its PID
    let (pgid, sid) = unsafe { (getpgid(pid), getsid(pid)) };
    // the forked child must still own the private session and group created at launch
    if pgid != pid || sid != pid {
        return Err(io::Error::other(
            "renderer group lacks its held session leader",
        ));
    }
    // safety: the sole waiter has not reaped the verified direct session leader
    if unsafe { kill(-pid, signal) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
