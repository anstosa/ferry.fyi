//! Linux descriptor and process-group custody for one owned renderer child.
#![deny(warnings, unsafe_op_in_unsafe_fn)]

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
compile_error!("the local renderer runtime requires Linux x86_64 or aarch64");

use std::{
    io,
    mem::MaybeUninit,
    os::unix::process::CommandExt,
    process::{ExitStatus, Stdio},
};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

pub struct RendererChild {
    child: Child,
    pid: libc::pid_t,
    reaping: bool,
}

pub struct RendererPipes {
    pub input: ChildStdin,
    pub output: ChildStdout,
    pub stderr: ChildStderr,
}

impl RendererChild {
    /// Spawn a child that could only exec as a private session with three inherited streams.
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // safety: the post-fork closure uses only scalar syscalls and errno
        unsafe { command.as_std_mut().pre_exec(prepare_renderer_exec) };
        let child = command.spawn()?;
        let pid = child
            .id()
            .and_then(|id| libc::pid_t::try_from(id).ok())
            .filter(|pid| *pid > 1)
            .ok_or_else(|| io::Error::other("invalid renderer child identity"))?;
        Ok(Self {
            child,
            pid,
            reaping: false,
        })
    }

    /// Transfer the direct child's pipes once to the bounded protocol owner.
    pub fn take_pipes(&mut self) -> io::Result<RendererPipes> {
        let missing = || io::Error::other("missing owned renderer pipe");
        Ok(RendererPipes {
            input: self.child.stdin.take().ok_or_else(missing)?,
            output: self.child.stdout.take().ok_or_else(missing)?,
            stderr: self.child.stderr.take().ok_or_else(missing)?,
        })
    }

    /// Observe EOF exit without reaping or losing the exact area a group signal may target.
    pub fn leader_exited(&self) -> io::Result<bool> {
        self.require_held_identity()?;
        let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
        // safety: the output points to writeable siginfo_t memory and WNOWAIT keeps the leader held
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.pid as libc::id_t,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        // safety: zero-initialized storage contains either no event or an exited child event
        Ok(unsafe { info.assume_init().si_pid() } == self.pid)
    }

    /// Allow graceful termination only for the exact still-owned session group.
    pub fn terminate(&mut self) -> io::Result<()> {
        self.signal_group(libc::SIGTERM)
    }

    /// Kill the group before handing the sole leader wait to Tokio.
    pub async fn kill_and_reap(&mut self) -> io::Result<ExitStatus> {
        // no attempt may signal a numeric PID after a reaping wait has started
        if !self.reaping {
            self.signal_group(libc::SIGKILL)?;
            self.reaping = true;
        }
        self.child.wait().await
    }

    /// Preserve the kernel-reserved leader ID until its process group is retired.
    fn require_held_identity(&self) -> io::Result<()> {
        if self.reaping {
            return Err(io::Error::other("renderer leader is already reaping"));
        }
        // safety: the child handle grants wait custody and the ID cannot be reused before reap
        let (session, group) = unsafe { (libc::getsid(self.pid), libc::getpgid(self.pid)) };
        if session != self.pid || group != self.pid {
            return Err(io::Error::other("renderer is not the owned session leader"));
        }
        Ok(())
    }

    /// Send a signal to an exact session while the direct leader still pins its numeric ID.
    fn signal_group(&self, signal: libc::c_int) -> io::Result<()> {
        self.require_held_identity()?;
        // safety: group identity was verified while the unreaped session leader remains held
        if unsafe { libc::kill(-self.pid, signal) } == -1 {
            let error = io::Error::last_os_error();
            // a group with no remaining signalable member is already quiescent
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for RendererChild {
    /// Ensure a canceled owner cannot detach a live renderer session.
    fn drop(&mut self) {
        if !self.reaping {
            let _ = self.signal_group(libc::SIGKILL);
        }
        // Tokio retains direct-child reaping after the owned child handle is dropped
    }
}

/// Mark inherited descriptors close-on-exec without closing Rust's exec error pipe.
fn prepare_renderer_exec() -> io::Result<()> {
    // safety: setsid affects only the forked child
    if unsafe { libc::setsid() } == -1 {
        return Err(io::Error::last_os_error());
    }
    // safety: close_range only changes the forked child's private descriptor table
    let result = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC as libc::c_uint,
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
        time::Duration,
    };
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, BufReader},
        time::{sleep, timeout},
    };

    /// Keep a completed leader held until the private session is retired.
    #[test]
    fn observes_exit_without_reaping() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut command = Command::new("/bin/sh");
                command.args(["-c", "exit 0"]);
                let mut child = RendererChild::spawn(&mut command).unwrap();
                timeout(Duration::from_secs(1), async {
                    while !child.leader_exited().unwrap() {
                        sleep(Duration::from_millis(5)).await;
                    }
                })
                .await
                .unwrap();
                assert!(child.kill_and_reap().await.unwrap().success());
                assert!(child.leader_exited().is_err());
            });
    }

    /// Verify a real descendant dies and releases inherited pipes before closure.
    #[test]
    fn retires_the_exact_session_group() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut command = Command::new("/bin/sh");
                command.args(["-c", r#"sleep 30 & printf '%s\n' "$!"; wait"#]);
                let mut child = RendererChild::spawn(&mut command).unwrap();
                let RendererPipes {
                    output,
                    input: _,
                    mut stderr,
                } = child.take_pipes().unwrap();
                let mut stdout = BufReader::new(output);
                let mut line = String::new();
                timeout(Duration::from_secs(1), stdout.read_line(&mut line))
                    .await
                    .unwrap()
                    .unwrap();
                let descendant: libc::pid_t = line.trim().parse().unwrap();
                // safety: inspect only the PID emitted by the still-held fixture shell
                assert_eq!(unsafe { libc::getpgid(descendant) }, child.pid);
                // safety: pidfd_open returns a new handle to the exact observed descendant
                let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, descendant, 0) };
                assert!(fd >= 0);
                // safety: the successful syscall returned a unique owned descriptor
                let fd = unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) };
                child.kill_and_reap().await.unwrap();
                let mut exited = libc::pollfd {
                    fd: fd.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // safety: poll borrows exactly one initialized descriptor record
                assert_eq!(unsafe { libc::poll(&mut exited, 1, 1_000) }, 1);
                assert_ne!(exited.revents & libc::POLLIN, 0);
                let mut bytes = Vec::new();
                assert_eq!(
                    timeout(Duration::from_secs(1), stdout.read_to_end(&mut bytes))
                        .await
                        .unwrap()
                        .unwrap(),
                    0
                );
                assert_eq!(
                    timeout(Duration::from_secs(1), stderr.read_to_end(&mut bytes))
                        .await
                        .unwrap()
                        .unwrap(),
                    0
                );
            });
    }
}
