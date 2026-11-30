"""Synthetic-only checks for the isolated A0 fingerprint target sandbox."""

from __future__ import annotations

import fcntl
import hashlib
import os
import secrets
import select
import socket
import stat
import subprocess
import tempfile
import time
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest import mock

import a0_fixture_fingerprint as fingerprint
import a0_ram_fixture_private as private

POLICY_SOURCE = r"""
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static int fail(const char *message) {
    dprintf(STDERR_FILENO, "%s: %s\n", message, strerror(errno));
    return 1;
}

int main(int argc, char **argv) {
    // require the exact production target argument shape
    if (argc != 3 || strcmp(argv[1], "config") != 0 || strcmp(argv[2], "default") != 0) {
        errno = EINVAL;
        return fail("argv differs");
    }
    // require the fixed unprivileged target identity
    if (getuid() != 1000 || getgid() != 1000) {
        errno = EINVAL;
        return fail("target identity differs");
    }
    char working[2];
    // require the target to start at the sparse root
    if (getcwd(working, sizeof(working)) == NULL || strcmp(working, "/") != 0) {
        return fail("working directory differs");
    }
    char hostname[64] = {0};
    // require the isolated uts name and a bounded terminator
    if (gethostname(hostname, sizeof(hostname)) != 0 || hostname[sizeof(hostname) - 1] != '\0' || strcmp(hostname, "ferry-a0-fixture") != 0) {
        return fail("hostname differs");
    }
    int environment_count = 0;
    int path_count = 0;
    int pwd_count = 0;
    extern char **environ;
    // enumerate the complete cleared target environment
    for (char **entry = environ; *entry != NULL; ++entry) {
        ++environment_count;
        // count only the fixed target path
        if (strcmp(*entry, "PATH=/usr/bin:/bin") == 0) {
            ++path_count;
        }
        // count only the root working-directory value supplied by bwrap
        if (strcmp(*entry, "PWD=/") == 0) {
            ++pwd_count;
        }
    }
    // reject every ambient or duplicated environment entry
    if (environment_count != 2 || path_count != 1 || pwd_count != 1) {
        errno = EINVAL;
        return fail("environment differs");
    }
    errno = 0;
    int socket_fd = socket(AF_UNIX, SOCK_STREAM, 0);
    // require socket creation to fail before any connection can exist
    if (socket_fd != -1 || errno != EPERM) {
        // close only an unexpectedly created inert socket
        if (socket_fd >= 0) {
            close(socket_fd);
        }
        return fail("socket policy differs");
    }
    errno = 0;
    int marker_fd = open("/retained-marker", O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    // require the held root to reject every attempted write
    if (marker_fd != -1 || (errno != EROFS && errno != EACCES && errno != EPERM)) {
        // close only an unexpectedly writable marker
        if (marker_fd >= 0) {
            close(marker_fd);
        }
        return fail("readonly root differs");
    }
    errno = 0;
    long child = syscall(SYS_fork);
    // require the exact independent-child syscall to be denied
    if (child != -1 || errno != EPERM) {
        // end only an unexpected synthetic child
        if (child == 0) {
            _exit(97);
        }
        // reap only an unexpected synthetic child
        if (child > 0) {
            waitpid((pid_t)child, NULL, 0);
        }
        return fail("fork policy differs");
    }
    struct rlimit limit;
    // bound and obtain the complete descriptor range for this target
    if (getrlimit(RLIMIT_NOFILE, &limit) != 0 || limit.rlim_cur > 1048576) {
        return fail("descriptor limit differs");
    }
    // require no auxiliary descriptor to reach the inert target
    for (int fd = 3; fd < (int)limit.rlim_cur; ++fd) {
        errno = 0;
        // fail on any descriptor beyond the three standard streams
        if (fcntl(fd, F_GETFD) != -1 || errno != EBADF) {
            errno = EBUSY;
            return fail("inherited descriptor differs");
        }
    }
    static const char output[] = "scope-ok\n";
    // publish only one bounded inert result
    if (write(STDOUT_FILENO, output, sizeof(output) - 1) != (ssize_t)(sizeof(output) - 1)) {
        return fail("stdout write differs");
    }
    return 0;
}
"""

LIFECYCLE_SOURCE = r"""
#include <errno.h>
#include <fcntl.h>
#include <time.h>
#include <unistd.h>

int main(int argc, char **argv) {
    // require the exact production target argument count
    if (argc != 3) {
        return 2;
    }
    errno = 0;
    int marker_fd = open("/retained-marker", O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    // require readiness to follow a failed readonly-root mutation
    if (marker_fd != -1 || (errno != EROFS && errno != EACCES && errno != EPERM)) {
        // close only an unexpectedly writable marker
        if (marker_fd >= 0) {
            close(marker_fd);
        }
        return 3;
    }
    static const char ready[] = "ready\n";
    // make the timeout test wait for actual target readiness
    if (write(STDOUT_FILENO, ready, sizeof(ready) - 1) != (ssize_t)(sizeof(ready) - 1)) {
        return 4;
    }
    struct timespec delay = {.tv_sec = 30, .tv_nsec = 0};
    nanosleep(&delay, NULL);
    return 5;
}
"""


# build the private outer helper that waits for nested target readiness
def lifetime_helper_source(token: str) -> str:
    return f"""
import os
import select
import signal
import socket
import subprocess
import tempfile
import threading
from contextlib import ExitStack
from pathlib import Path

import a0_fixture_fingerprint as fingerprint
import a0_ram_fixture_private as private

source = {LIFECYCLE_SOURCE!r}
control = socket.socket(fileno=0)
private.disable_dumps()
with tempfile.TemporaryDirectory(dir='/dev/shm') as temporary:
    temporary_root = Path(temporary)
    result = subprocess.run(
        ['/usr/bin/cc', '-static', '-Os', '-s', '-x', 'c', '-o',
         temporary_root / 'lifecycle-inert', '-'],
        input=source.encode(), capture_output=True, check=False,
        cwd=temporary_root,
        env={{**private.MIN_ENV, 'TMPDIR': str(temporary_root)}})
    # reject any compiler output or failed inert build
    if result.returncode or result.stdout or result.stderr:
        raise ValueError('private inert compilation failed')
    root = temporary_root / 'root'
    target = root / 'usr/bin/containerd'
    target.parent.mkdir(parents=True, mode=0o755)
    target.write_bytes((temporary_root / 'lifecycle-inert').read_bytes())
    target.chmod(0o500)
    marker = Path('/dev/shm') / {token!r}
    with ExitStack() as owner:
        root_fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        owner.callback(os.close, root_fd)
        filter_fd = fingerprint.policy_fd(owner)
        child = subprocess.Popen(
            fingerprint.target_command(
                root_fd, filter_fd, fingerprint.TARGET_ARGV),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            close_fds=True,
            pass_fds=(root_fd, filter_fd),
            start_new_session=True,
            env=private.MIN_ENV)
        try:
            readable, _, _ = select.select([child.stdout], [], [], 5)
            # publish outer readiness only after the nested target is ready
            if readable != [child.stdout] or child.stdout.readline() != b'ready\\n':
                raise ValueError('nested synthetic readiness differs')
            marker.write_bytes(b'inert private lifetime marker')
            armed = threading.Event()
            completed = threading.Event()
            watcher = threading.Thread(
                target=private.watch_lifetime,
                args=(control, armed, completed),
                daemon=True)
            watcher.start()
            # arm the ordinary eof watcher before signaling the controller
            if not armed.wait(1):
                raise ValueError('private lifetime watcher did not arm')
            control.sendall(private.READY)
            signal.pause()
        finally:
            # retire only the exact nested target after a helper-side failure
            if child.poll() is None:
                private.retire_failed_child(child)
"""


# construct the existing private outer bwrap around the synthetic helper
def outer_lifetime_command(token: str) -> list[str]:
    helper = [
        private.PYTHON,
        "-S",
        "-B",
        "-c",
        lifetime_helper_source(token),
    ]
    command = private.sandbox_command(helper, os.sysconf("SC_PAGE_SIZE"))
    binds = []
    # expose only the two additional modules needed to build the target command
    for path in (
        fingerprint.HERE / "a0_fixture_fingerprint.py",
        fingerprint.HERE / "a0_fixture_projection_review.py",
    ):
        binds.extend(["--ro-bind", str(path), str(path)])
    index = command.index("--chdir")
    return command[:index] + binds + command[index:]


# report this test process's exact kernel-accounted locked bytes
def locked_bytes() -> int:
    for line in Path("/proc/self/status").read_text().splitlines():
        # accept only the kernel's canonical locked-memory unit
        if line.startswith("VmLck:"):
            amount, unit = line.split()[1:]
            # reject an unfamiliar kernel accounting unit
            if unit != "kB":
                raise AssertionError("unexpected VmLck unit")
            return int(amount) * 1024
    raise AssertionError("VmLck is unavailable")


# find the permissions covering one exact native mapping address
def mapping_permissions(address: int) -> str:
    for line in Path("/proc/self/maps").read_text().splitlines():
        bounds, permissions, *_ = line.split(maxsplit=2)
        start, end = (int(value, 16) for value in bounds.split("-"))
        # return only the live extent that contains the mapping
        if start <= address < end:
            return permissions
    raise AssertionError("readonly mapping is absent")


# compile one tiny inert static executable entirely in the test-owned tmpfs
def compile_static(root: Path, name: str, source: str) -> Path:
    output = root / name
    environment = {**private.MIN_ENV, "TMPDIR": str(root)}
    result = subprocess.run(
        ["/usr/bin/cc", "-static", "-Os", "-s", "-x", "c", "-o", output, "-"],
        input=source.encode(),
        capture_output=True,
        check=False,
        cwd=root,
        env=environment,
    )
    # fail rather than silently replacing the required static fixture
    if result.returncode or result.stdout or len(result.stderr) > 4096:
        raise AssertionError(
            f"static inert fixture compilation failed: {result.stderr[:4096]!r}"
        )
    info = output.stat()
    # require the compiler result to be one ordinary executable test file
    if not stat.S_ISREG(info.st_mode) or not info.st_size:
        raise AssertionError("static inert fixture differs")
    return output


# create only the sparse path needed by the fixed synthetic target argv
def create_target_path(root: Path) -> Path:
    target = root / "usr/bin/containerd"
    target.parent.mkdir(parents=True, mode=0o755)
    return target


# require the synthetic root to contain no support tree beyond the target path
def assert_sparse_root(test: unittest.TestCase, root: Path) -> None:
    # enumerate every synthetic node beneath the private root
    entries = {path.relative_to(root).as_posix() for path in root.rglob("*")}
    test.assertEqual(entries, {"usr", "usr/bin", "usr/bin/containerd"})


# open the test-owned root and sealed seccomp policy for one launch
def target_fds(owner: ExitStack, root: Path) -> tuple[int, int]:
    root_fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    owner.callback(os.close, root_fd)
    filter_fd = fingerprint.policy_fd(owner)
    return root_fd, filter_fd


# launch only the inert binary through the production target command
def launch_target(root_fd: int, filter_fd: int) -> subprocess.Popen:
    return subprocess.Popen(
        fingerprint.target_command(root_fd, filter_fd, fingerprint.TARGET_ARGV),
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        close_fds=True,
        pass_fds=(root_fd, filter_fd),
        start_new_session=True,
        env=private.MIN_ENV,
    )


# write every synthetic byte without retaining a partial executable
def write_all(fd: int, body: bytes) -> None:
    offset = 0
    # finish only after every inert compiler byte reaches the tmpfs inode
    while offset < len(body):
        written = os.pwrite(fd, body[offset:], offset)
        # reject a stalled synthetic transfer
        if written <= 0:
            raise AssertionError("synthetic executable write stalled")
        offset += written


class FixtureFingerprintTests(unittest.TestCase):
    """Prove target isolation and owned-process retirement with inert bytes."""

    # exercise the real command and policy without any canonical target body
    def test_target_command_enforces_defensive_scope(self) -> None:
        token = "ferry-a0-fingerprint-policy"
        parent_marker = Path("/dev/shm") / token
        self.assertFalse(os.path.lexists(parent_marker))
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            root = Path(temporary) / "root"
            root.mkdir(mode=0o700)
            binary = compile_static(Path(temporary), "policy-inert", POLICY_SOURCE)
            target = create_target_path(root)
            target.write_bytes(binary.read_bytes())
            target.chmod(0o500)
            assert_sparse_root(self, root)
            with ExitStack() as owner:
                root_fd, filter_fd = target_fds(owner, root)
                child = launch_target(root_fd, filter_fd)
                stdout, stderr, status = fingerprint.bounded_exchange(
                    child,
                    input_data=None,
                    stdout_cap=64,
                    stderr_cap=4096,
                    seconds=5,
                )
            self.assertEqual((stdout, stderr, status), (b"scope-ok\n", b"", 0))
            self.assertFalse((root / "retained-marker").exists())
        self.assertFalse(os.path.lexists(parent_marker))

    # execute a locked readonly mapping only after its writer is closed
    def test_readonly_mapping_remains_locked_and_executable_after_writer_close(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            temporary_root = Path(temporary)
            root = temporary_root / "root"
            root.mkdir(mode=0o700)
            binary = compile_static(temporary_root, "mapping-inert", POLICY_SOURCE)
            body = binary.read_bytes()
            target = create_target_path(root)
            writer = os.open(
                target,
                os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC,
                0o600,
            )
            os.ftruncate(writer, len(body))
            reader = os.open(target, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
            assert_sparse_root(self, root)
            before = locked_bytes()
            mapping = None
            try:
                mapping = fingerprint.ReadOnlyMapping(reader, len(body))
                write_all(writer, body)
                os.fchmod(writer, 0o500)
                closed_writer = writer
                os.close(writer)
                writer = -1
                with self.assertRaises(OSError):
                    os.fstat(closed_writer)
                self.assertGreater(locked_bytes(), before)
                permissions = mapping_permissions(mapping.address)
                self.assertNotIn("w", permissions)
                self.assertNotIn("x", permissions)
                with ExitStack() as owner:
                    root_fd, filter_fd = target_fds(owner, root)
                    child = launch_target(root_fd, filter_fd)
                    stdout, stderr, status = fingerprint.bounded_exchange(
                        child,
                        input_data=None,
                        stdout_cap=64,
                        stderr_cap=4096,
                        seconds=5,
                    )
                self.assertEqual((stdout, stderr, status), (b"scope-ok\n", b"", 0))
                self.assertFalse((root / "retained-marker").exists())
            finally:
                # close only a writer that failed before the intended handoff
                if writer >= 0:
                    os.close(writer)
                # release only a mapping whose construction succeeded
                if mapping is not None:
                    mapping.close()
                os.close(reader)

    # time out only after target readiness and require terminal process plus dual eof
    def test_ready_target_timeout_retires_nested_namespace_and_streams(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            root = Path(temporary) / "root"
            root.mkdir(mode=0o700)
            binary = compile_static(
                Path(temporary), "lifecycle-inert", LIFECYCLE_SOURCE
            )
            target = create_target_path(root)
            target.write_bytes(binary.read_bytes())
            target.chmod(0o500)
            assert_sparse_root(self, root)
            with ExitStack() as owner:
                root_fd, filter_fd = target_fds(owner, root)
                child = launch_target(root_fd, filter_fd)
                try:
                    self.assertIsNotNone(child.stdout)
                    self.assertIsNotNone(child.stderr)
                    readable, _, _ = select.select([child.stdout], [], [], 5)
                    self.assertEqual(readable, [child.stdout])
                    self.assertEqual(child.stdout.readline(), b"ready\n")
                    self.assertIsNone(child.poll())
                    stdout_copy = os.dup(child.stdout.fileno())
                    stderr_copy = os.dup(child.stderr.fileno())
                    try:
                        with self.assertRaises(TimeoutError):
                            fingerprint.bounded_exchange(
                                child,
                                input_data=None,
                                stdout_cap=64,
                                stderr_cap=4096,
                                seconds=0.25,
                            )
                        self.assertIsNotNone(child.poll())
                        readable, _, _ = select.select(
                            [stdout_copy, stderr_copy], [], [], 2
                        )
                        self.assertCountEqual(readable, [stdout_copy, stderr_copy])
                        self.assertEqual(os.read(stdout_copy, 1), b"")
                        self.assertEqual(os.read(stderr_copy, 1), b"")
                    finally:
                        os.close(stdout_copy)
                        os.close(stderr_copy)
                finally:
                    # retire only the exact test-owned sandbox after an early assertion
                    if child.poll() is None:
                        private.retire_failed_child(child)
                    # close only streams left open before bounded exchange took ownership
                    for pipe in (child.stdout, child.stderr):
                        # tolerate streams already closed by bounded exchange
                        if pipe is not None:
                            pipe.close()
            self.assertFalse((root / "retained-marker").exists())

    # close one ordinary lifetime socket only after nested synthetic readiness
    def test_controller_close_retires_ready_nested_target_and_outer_namespace(
        self,
    ) -> None:
        token = "ferry-a0-lifetime-" + secrets.token_hex(16)
        parent_marker = Path("/dev/shm") / token
        self.assertFalse(os.path.lexists(parent_marker))
        control, endpoint = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        process = None
        stdout_copy = None
        stderr_copy = None
        try:
            process = subprocess.Popen(
                outer_lifetime_command(token),
                stdin=endpoint,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                close_fds=True,
                start_new_session=True,
                env=private.MIN_ENV,
            )
            endpoint.close()
            control.settimeout(8)
            self.assertEqual(control.recv(len(private.READY) + 1), private.READY)
            self.assertIsNone(process.poll())
            self.assertFalse(os.path.lexists(parent_marker))
            stdout_copy = os.dup(process.stdout.fileno())
            stderr_copy = os.dup(process.stderr.fileno())
            started = time.monotonic()
            control.close()
            self.assertEqual(process.wait(timeout=1), 71)
            remaining = max(0, 1.5 - (time.monotonic() - started))
            readable, _, _ = select.select(
                [stdout_copy, stderr_copy], [], [], remaining
            )
            self.assertCountEqual(readable, [stdout_copy, stderr_copy])
            self.assertEqual(os.read(stdout_copy, 1), b"")
            self.assertEqual(os.read(stderr_copy, 1), b"")
            self.assertLess(time.monotonic() - started, 2)
            self.assertFalse(os.path.lexists(parent_marker))
        finally:
            endpoint.close()
            control.close()
            # retire only the exact outer helper after an interrupted assertion
            if process is not None and process.poll() is None:
                private.retire_failed_child(process)
            # close only the two test-owned result streams
            if process is not None:
                process.stdout.close()
                process.stderr.close()
            # close only duplicated result descriptors created after readiness
            for descriptor in (stdout_copy, stderr_copy):
                # tolerate an assertion before descriptor duplication
                if descriptor is not None:
                    os.close(descriptor)
        self.assertFalse(os.path.lexists(parent_marker))

    # consume only a mocked private attempt marker and reject its replay
    def test_consume_attempt_is_one_shot_at_mocked_private_path(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            marker = Path(temporary) / "synthetic-attempt.json"
            with mock.patch.object(fingerprint, "ATTEMPT", marker):
                digest = fingerprint.consume_attempt()
                raw = marker.read_bytes()
                self.assertEqual(digest, hashlib.sha256(raw).hexdigest())
                self.assertEqual(stat.S_IMODE(marker.stat().st_mode), 0o600)
                fingerprint.verify_attempt(digest)
                with self.assertRaises(FileExistsError):
                    fingerprint.consume_attempt()
                self.assertEqual(marker.read_bytes(), raw)

    # construct held-tool bind metadata with only mocked private descriptors
    def test_outer_command_binds_synthetic_held_tool_descriptors(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            root = Path(temporary)
            interpreter = root / "synthetic-python"
            sandbox = root / "synthetic-bwrap"
            attempt = root / "synthetic-attempt.json"
            interpreter.write_bytes(b"inert interpreter metadata")
            sandbox.write_bytes(b"inert sandbox metadata")
            attempt.write_bytes(b"inert attempt metadata")
            interpreter_fd = os.open(interpreter, os.O_RDONLY | os.O_NOFOLLOW)
            sandbox_fd = os.open(sandbox, os.O_RDONLY | os.O_NOFOLLOW)
            try:
                with mock.patch.object(fingerprint, "ATTEMPT", attempt):
                    command = fingerprint.outer_command(
                        os.sysconf("SC_PAGE_SIZE"), interpreter_fd, sandbox_fd
                    )
                # inspect every fixed-width command window without executing it
                windows = [command[index : index + 3] for index in range(len(command))]
                self.assertIn(
                    ["--ro-bind-fd", str(interpreter_fd), fingerprint.PYTHON_REAL],
                    windows,
                )
                self.assertIn(["--ro-bind-fd", str(sandbox_fd), private.BWRAP], windows)
                self.assertIn(["--ro-bind", str(attempt), str(attempt)], windows)
                self.assertEqual(
                    fcntl.fcntl(interpreter_fd, fcntl.F_GETFL) & os.O_ACCMODE,
                    os.O_RDONLY,
                )
                self.assertEqual(
                    fcntl.fcntl(sandbox_fd, fcntl.F_GETFL) & os.O_ACCMODE,
                    os.O_RDONLY,
                )
            finally:
                os.close(interpreter_fd)
                os.close(sandbox_fd)


# run only synthetic target-scope tests
if __name__ == "__main__":
    unittest.main()
