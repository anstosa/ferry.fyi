"""One isolated exact-byte compiled-default fingerprint, never installed attestation."""

from __future__ import annotations

import array
import ctypes
import fcntl
import hashlib
import json
import mmap
import os
import resource
import secrets
import selectors
import signal
import socket
import stat
import struct
import subprocess
import sys
import threading
import time
from collections.abc import Callable
from contextlib import ExitStack
from pathlib import Path, PurePosixPath

import a0_fixture_projection_review as projection_review
import a0_ram_fixture_private as private
import a0_ram_fixture_provision as stage

HERE = Path(__file__).resolve().parent
OUT_MAX = 2_097_152
ERR_MAX = 65_536
ARTICLE_MAX = 65_536
CONTROL_MAX = 16_384
TARGET_ARGV = ["/usr/bin/containerd", "config", "default"]
TARGET_ENV = {"PATH": "/usr/bin:/bin", "PWD": "/"}
TARGET_COUNT = 3
# Only fixed defensive syscall classes are prohibited in the independent readonly root.
DENIED = (
    41,
    42,
    43,
    44,
    45,
    46,
    47,
    48,
    49,
    50,
    51,
    52,
    53,
    54,
    55,
    57,
    58,
    101,
    103,
    133,
    155,
    159,
    161,
    163,
    164,
    165,
    166,
    167,
    168,
    169,
    170,
    171,
    172,
    173,
    175,
    176,
    179,
    227,
    246,
    248,
    249,
    250,
    259,
    272,
    288,
    298,
    299,
    300,
    301,
    303,
    304,
    305,
    307,
    308,
    310,
    311,
    312,
    313,
    320,
    321,
    322,
    323,
    425,
    426,
    427,
    428,
    429,
    430,
    431,
    432,
    433,
    438,
    442,
)
STAGE_SECONDS = 35
ATTEMPT = stage.MANIFEST.parent / "a0-independent-fingerprint-attempt-v1.json"
PYTHON_REAL = "/home/linuxbrew/.linuxbrew/Cellar/python@3.14/3.14.7/bin/python3.14"
RUNTIME_MODEL = "compiled-default-a0-runtime-closure-v1/runtime-model-v1.json"
RUNTIME_MODEL_SHA = "3a0c354296e91ddcf21700724c3049aecb66dc74b36f74768480e7d290af97eb"
SUPPORT_PINS = {
    "a0_ram_fixture_private.py": "799276369cc33b907d9879e237d8a5ff2f4333de337c52da86650652d2e0e576",
    "a0_ram_fixture_provision.py": "ec597378ef067956edce94e1284db48d1877e78f2eda41d35d76ad6d3a39ae2e",
    "a0_fixture_projection_review.py": "1096f92dc7494ff9efde496f73c9c85918dc7c7224a4fa7e54cd69837fd3ab49",
    "a0_clean_fixture_source_check.py": "a38e1867970d0945876cd6d3273f0fc7ae164ea4d86548876e9e2d6915d0aec0",
    "a0_clean_fixture_proposal.py": "78f2408d39c63a6c41aedaf48f42f7503e7575bd0ee0497a65709315816663d2",
    "a0_clean_fixture_expat_revision.py": "bc7b147cb1a6ff7bae555811b0b1da932255cbaa1a7606cf742f396a88ad95e4",
    "a0_package_layout_evidence.py": "10db25375c487f28afae8be9fcf89220122054580917540ad2054701e265cf9a",
}


# validate the exact fixed reviewed repository input without following its leaf
def fixed_bytes(path: Path, expected: str, ceiling: int) -> bytes:
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
    try:
        before = os.fstat(fd)
        # require a finite regular file and exact digest/bookend
        if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= ceiling:
            raise ValueError("fixed reviewed input differs")
        raw = os.read(fd, ceiling + 1)
        if (
            len(raw) != before.st_size
            or hashlib.sha256(raw).hexdigest() != expected
            or stage.identity(os.fstat(fd)) != stage.identity(before)
        ):
            raise ValueError("fixed reviewed input digest differs")
        return raw
    finally:
        os.close(fd)


# bind all actual support definitions and the frozen runtime model
def verify_support() -> dict:
    result = {}
    # retain the exact reviewed local helper versions
    for name, digest in SUPPORT_PINS.items():
        fixed_bytes(HERE / name, digest, 262144)
        result[name] = digest
    # freeze the actual reused projection and process validators
    for name, digest in projection_review.SOURCES:
        fixed_bytes(stage.MANIFEST.parent / name, digest, 65536)
        result[name] = digest
    fixed_bytes(stage.MANIFEST.parent / RUNTIME_MODEL, RUNTIME_MODEL_SHA, 65536)
    result[RUNTIME_MODEL] = RUNTIME_MODEL_SHA
    return result


# digest the actual held ordinary tool descriptor rather than a reopened pathname
def verify_tool_fd(fd: int, expected: str, before: os.stat_result) -> None:
    # ordinary executable images are bounded and read without changing their offset
    if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= 32 * 1024**2:
        raise ValueError("tool extent differs")
    digest = hashlib.sha256()
    offset = 0
    # hash the exact held inode with bounded positional reads
    while offset < before.st_size:
        block = os.pread(fd, min(262144, before.st_size - offset), offset)
        if not block:
            raise ValueError("tool body ended early")
        digest.update(block)
        offset += len(block)
    if (
        os.pread(fd, 1, before.st_size)
        or digest.hexdigest() != expected
        or stage.identity(os.fstat(fd)) != stage.identity(before)
    ):
        raise ValueError("tool digest differs")


# traverse the ordinary development tool's fixed final path without symlink components
def walk_interpreter() -> tuple[int, list[tuple[int, ...]]]:
    parts = PurePosixPath(PYTHON_REAL).parts[1:]
    parent = os.open("/", stage.DIR_FLAGS)
    chain = []
    try:
        # preserve each exact ancestor identity in the trusted current-user context
        for part in parts[:-1]:
            info = os.fstat(parent)
            if info.st_uid not in {0, os.getuid()} or info.st_mode & 0o002:
                raise ValueError("interpreter ancestry differs")
            chain.append(
                (info.st_dev, info.st_ino, info.st_mode, info.st_uid, info.st_gid)
            )
            child = os.open(part, stage.DIR_FLAGS, dir_fd=parent)
            os.close(parent)
            parent = child
        info = os.fstat(parent)
        if info.st_uid not in {0, os.getuid()} or info.st_mode & 0o002:
            raise ValueError("interpreter parent differs")
        chain.append((info.st_dev, info.st_ino, info.st_mode, info.st_uid, info.st_gid))
        return os.open(
            parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent
        ), chain
    finally:
        os.close(parent)


# pin the ordinary final interpreter inode and the actually running parent image
def hold_interpreter(
    owner: ExitStack,
) -> tuple[int, os.stat_result, list[tuple[int, ...]]]:
    # the resolved ordinary development tool is distinct from every candidate source
    if os.path.realpath(private.PYTHON) != PYTHON_REAL:
        raise ValueError("interpreter selector differs")
    fd, chain = walk_interpreter()
    owner.callback(os.close, fd)
    before = os.fstat(fd)
    if (
        not stat.S_ISREG(before.st_mode)
        or before.st_uid != os.getuid()
        or before.st_mode & 0o222
    ):
        raise ValueError("interpreter inode differs")
    # require the actual running interpreter inode, not merely a selector string
    running = os.stat("/proc/self/exe")
    if (running.st_dev, running.st_ino) != (before.st_dev, before.st_ino):
        raise ValueError("parent interpreter differs")
    verify_tool_fd(fd, private.PYTHON_SHA, before)
    return fd, before, chain


# verify the held ordinary interpreter and exact final ancestry at closing
def interpreter_bookend(
    fd: int, before: os.stat_result, chain: list[tuple[int, ...]]
) -> None:
    closing, current_chain = walk_interpreter()
    try:
        if (
            stage.identity(os.fstat(closing)) != stage.identity(before)
            or current_chain != chain
            or os.path.realpath(private.PYTHON) != PYTHON_REAL
        ):
            raise ValueError("interpreter bookend differs")
        verify_tool_fd(fd, private.PYTHON_SHA, before)
    finally:
        os.close(closing)


# hold the exact root-owned ordinary sandbox executable
def hold_bwrap(owner: ExitStack, root: int) -> tuple[int, os.stat_result]:
    row = {
        "path": private.BWRAP,
        "max_bytes": 32 * 1024**2,
        "exact_bytes": None,
        "expected_sha256": private.BWRAP_SHA,
    }
    source = stage.hold_source(
        root, row, os.stat(private.BWRAP, follow_symlinks=False).st_size
    )
    owner.callback(os.close, source.parent)
    owner.callback(os.close, source.fd)
    verify_tool_fd(source.fd, private.BWRAP_SHA, source.before)
    return source.fd, source.before


# construct the local defensive classic-BPF filter for the fixed native ABI
def policy_bytes() -> bytes:
    load, equal, mask, ret = 0x20, 0x15, 0x45, 0x06
    kill, deny, allow, no_sys = 0x80000000, 0x00050001, 0x7FFF0000, 0x00050026
    rows = [
        (load, 0, 0, 4),
        (equal, 1, 0, 0xC000003E),
        (ret, 0, 0, kill),
        (load, 0, 0, 0),
        (mask, 0, 1, 0x40000000),
        (ret, 0, 0, kill),
        # allow thread creation only; no independent child process
        (equal, 0, 4, 56),
        (load, 0, 0, 16),
        (mask, 0, 1, 0x10000),
        (ret, 0, 0, allow),
        (ret, 0, 0, deny),
        # opaque clone3 arguments cannot prove thread-only creation
        (equal, 0, 1, 435),
        (ret, 0, 0, no_sys),
    ]
    # reject sockets and ambient mutation classes before returning ordinary allow
    for number in DENIED:
        rows.extend(((equal, 0, 1, number), (ret, 0, 0, deny)))
    rows.append((ret, 0, 0, allow))
    return b"".join(struct.pack("<HBBI", *row) for row in rows)


# create a sealed temporary policy descriptor containing no source bytes
def policy_fd(owner: ExitStack) -> int:
    fd = os.memfd_create("ferry-a0-policy", os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING)
    owner.callback(os.close, fd)
    raw = policy_bytes()
    # require complete policy publication before passing the descriptor
    if os.write(fd, raw) != len(raw):
        raise ValueError("policy write incomplete")
    os.lseek(fd, 0, os.SEEK_SET)
    fcntl.fcntl(
        fd,
        fcntl.F_ADD_SEALS,
        fcntl.F_SEAL_WRITE
        | fcntl.F_SEAL_SHRINK
        | fcntl.F_SEAL_GROW
        | fcntl.F_SEAL_SEAL,
    )
    return fd


# launch only into the held sparse readonly root, with no host mounts or service sockets
def target_command(root_fd: int, filter_fd: int, argv: list[str]) -> list[str]:
    return [
        private.BWRAP,
        "--unshare-user",
        "--uid",
        "1000",
        "--gid",
        "1000",
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--unshare-uts",
        "--hostname",
        "ferry-a0-fixture",
        "--die-with-parent",
        "--new-session",
        "--as-pid-1",
        "--clearenv",
        "--cap-drop",
        "ALL",
        "--ro-bind-fd",
        str(root_fd),
        "/",
        "--chdir",
        "/",
        "--setenv",
        "PATH",
        TARGET_ENV["PATH"],
        "--seccomp",
        str(filter_fd),
        *argv,
    ]


# canonicalize pure bounded metadata
def canonical(value: object) -> bytes:
    return json.dumps(
        value,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=False,
        allow_nan=False,
    ).encode()


# construct the noninstalled scope identity without embedding host paths
def launch_identity() -> dict:
    value = {
        "scope": "independent-exact-byte-fixture",
        "argv": TARGET_ARGV,
        "cwd": "/",
        "environment": TARGET_ENV,
        "uid": 1000,
        "gid": 1000,
        "namespace_supplementary_groups_preflight": [65534] * 7 + [1000],
        "actual_target_groups_independently_attested": False,
        "isolated_hostname": "ferry-a0-fixture",
        "stdin": "empty-devnull",
        "readonly_sparse_root": True,
        "host_mounts": False,
        "network_ipc_pid_uts_namespaces": True,
        "socket_syscalls_denied": True,
        "nonthread_children_denied": True,
        "capabilities_dropped": True,
        "policy_sha256": hashlib.sha256(policy_bytes()).hexdigest(),
    }
    return {"facts": value, "sha256": hashlib.sha256(canonical(value)).hexdigest()}


# drain one exact owned subprocess without retaining unbounded channels
def bounded_exchange(
    child: subprocess.Popen,
    *,
    input_data: bytes | None,
    stdout_cap: int,
    stderr_cap: int,
    seconds: float,
    before_retire: Callable[[], None] | None = None,
) -> tuple[bytes, bytes, int]:
    started = time.monotonic()
    output, errors = bytearray(), bytearray()
    written = 0
    try:
        with selectors.DefaultSelector() as selector:
            # register only the two owned capture streams and optional metadata input
            for pipe, label in ((child.stdout, "stdout"), (child.stderr, "stderr")):
                os.set_blocking(pipe.fileno(), False)
                selector.register(pipe, selectors.EVENT_READ, label)
            if input_data is not None:
                os.set_blocking(child.stdin.fileno(), False)
                selector.register(child.stdin, selectors.EVENT_WRITE, "input")
            # require actual EOF on every channel within the one deadline
            while selector.get_map():
                remaining = seconds - (time.monotonic() - started)
                if remaining <= 0 or stage.interruption_requested:
                    raise TimeoutError("fingerprint child deadline")
                for key, _ in selector.select(min(remaining, 0.1)):
                    pipe = key.fileobj
                    if key.data == "input":
                        written += os.write(
                            pipe.fileno(), memoryview(input_data)[written:]
                        )
                        if written == len(input_data):
                            selector.unregister(pipe)
                            pipe.close()
                        continue
                    destination, limit = (
                        (output, stdout_cap)
                        if key.data == "stdout"
                        else (errors, stderr_cap)
                    )
                    chunk = os.read(pipe.fileno(), limit + 1 - len(destination))
                    if not chunk:
                        selector.unregister(pipe)
                        pipe.close()
                    else:
                        destination.extend(chunk)
                        # fail closed at the exact finite output boundary
                        if len(destination) > limit:
                            raise ValueError("fingerprint output exceeds ceiling")
        status = child.wait(timeout=max(0.01, seconds - (time.monotonic() - started)))
        # require complete transfer of any finite caller metadata
        if input_data is not None and written != len(input_data):
            raise ValueError("fingerprint metadata transfer incomplete")
        return bytes(output), bytes(errors), status
    except BaseException:
        # close an outer lifetime channel before terminating its exact owned group
        if before_retire is not None:
            before_retire()
        private.retire_failed_child(child)
        raise
    finally:
        for pipe in (child.stdin, child.stdout, child.stderr):
            if pipe is not None:
                pipe.close()


# isolate Python startup from ambient import or site hooks
def helper(mode: str) -> list[str]:
    bootstrap = (
        "import sys,runpy;sys.path.insert(0,"
        + repr(str(HERE))
        + ");runpy.run_path("
        + repr(str(Path(__file__).resolve()))
        + ",run_name='__main__')"
    )
    return [PYTHON_REAL, "-I", "-S", "-B", "-c", bootstrap, mode]


# arm a private helper's parent-death boundary before any body-bearing work
def require_parent(pid: int) -> None:
    private.disable_dumps()
    # pin the actual in-namespace parent on both sides of the process-local setting
    if (
        type(pid) is not int
        or os.getppid() != pid
        or stage.LIBC.prctl(1, signal.SIGKILL, 0, 0, 0) != 0
        or os.getppid() != pid
    ):
        raise ValueError("fingerprint helper owner differs")


# read the exact already owned sandbox start identity, never a host process census
def owned_start_ticks(pid: int) -> int:
    with open(f"/proc/{pid}/stat", "rb") as stream:
        raw = stream.read(4097)
    # bind the expected direct child and parse the numeric start-time field
    if len(raw) > 4096 or not raw.startswith(f"{pid} (".encode()) or b") " not in raw:
        raise ValueError("owned sandbox identity differs")
    fields = raw.rsplit(b") ", 1)[1].split()
    ticks = int(fields[19])
    if ticks <= 0:
        raise ValueError("owned sandbox identity differs")
    return ticks


# verify the exact private target bytes in the fully locked capture process before launch
def verify_capture_target(root_fd: int) -> None:
    candidate, sizes, _rows = target_inputs()
    verify_sparse_shape(
        root_fd, candidate["target_layout"], candidate["target_directories"]
    )
    # read only the three already staged regular inodes from the independent root
    for row in candidate["target_layout"]:
        parts = stage.relative_parts(row["path"])
        parent = stage.fixture_directory(root_fd, parts[:-1])
        try:
            fd = os.open(
                parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent
            )
            try:
                before = os.fstat(fd)
                size = sizes[row["source_candidate"]]
                digest = hashlib.sha256()
                offset = 0
                # the process is already all-memory-locked; no raw bytes escape
                while offset < size:
                    body = os.pread(fd, min(stage.BUFFER_BYTES, size - offset), offset)
                    if not body:
                        raise ValueError("target copy ended early")
                    digest.update(body)
                    offset += len(body)
                if (
                    before.st_size != size
                    or os.pread(fd, 1, size)
                    or digest.hexdigest() != row["sha256"]
                    or stage.identity(os.fstat(fd)) != stage.identity(before)
                ):
                    raise ValueError("target capture pin differs")
            finally:
                os.close(fd)
        finally:
            os.close(parent)


# bind the single operation marker without treating it as actual authority
def verify_attempt(expected: str) -> None:
    with ATTEMPT.open("rb") as stream:
        raw = stream.read(4097)
    if len(raw) > 4096 or hashlib.sha256(raw).hexdigest() != expected:
        raise ValueError("fingerprint attempt marker differs")
    value = json.loads(raw)
    if value != {
        "schema": "ferry-p2-a0-independent-fixture-attempt-v1",
        "status": "attempt-consumed",
        "candidate_manifest_sha256": stage.CANDIDATE_SHA256,
        "controller_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        "launch_contract_sha256": launch_identity()["sha256"],
        "support_sha256": verify_support(),
        "authority": False,
    }:
        raise ValueError("fingerprint attempt scope differs")


# run the target only from the fully locked capture worker in the private tree
def capture_worker() -> dict:
    raw = sys.stdin.buffer.read(CONTROL_MAX + 1)
    # use only the fixed held root and owner metadata
    if len(raw) > CONTROL_MAX:
        raise ValueError("capture request exceeds ceiling")
    request = json.loads(raw)
    if type(request) is not dict or set(request) != {
        "parent_pid",
        "root_fd",
        "root_identity",
        "attempt_sha256",
    }:
        raise ValueError("capture request differs")
    require_parent(request["parent_pid"])
    verify_attempt(request["attempt_sha256"])
    root_fd = request["root_fd"]
    info = os.fstat(root_fd)
    # prove the exact staged root is private tmpfs and directory identity matches
    if (
        not stat.S_ISDIR(info.st_mode)
        or private.projection(info) != request["root_identity"]
    ):
        raise ValueError("target root identity differs")
    stage.require_tmpfs(root_fd)
    # capture helper may only run inside the private readonly outer root
    if (
        not os.statvfs("/").f_flag & os.ST_RDONLY
        or os.fstat(root_fd).st_dev != os.stat("/dev/shm").st_dev
    ):
        raise ValueError("capture helper is outside its private root")
    stage.LIBC.mlockall.argtypes = [ctypes.c_int]
    stage.LIBC.mlockall.restype = ctypes.c_int
    # keep all capture/parser memory and future allocations resident before target launch
    if stage.LIBC.mlockall(1 | 2) != 0:
        raise OSError(ctypes.get_errno(), "capture worker memory lock failed")
    locked_before = private.locked_memory_bytes()
    verify_capture_target(root_fd)
    launch = launch_identity()
    with ExitStack() as owner:
        filt = policy_fd(owner)
        # the sandbox owns only the held root and sealed filter; no other input FD
        started = time.monotonic_ns()
        child = subprocess.Popen(
            target_command(root_fd, filt, TARGET_ARGV),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            pass_fds=(root_fd, filt),
            close_fds=True,
            start_new_session=True,
            env=private.MIN_ENV,
        )
        owner.callback(private.retire_failed_child, child)
        # hold the exact owned outer sandbox process identity until terminal receipt
        pidfd = os.pidfd_open(child.pid, 0)
        owner.callback(os.close, pidfd)
        pgid = os.getpgid(child.pid)
        start_ticks = owned_start_ticks(child.pid)
        # require the fresh isolated process group created by Popen
        if pgid != child.pid:
            private.retire_failed_child(child)
            raise ValueError("fingerprint sandbox group differs")
        stdout, stderr, status = bounded_exchange(
            child, input_data=None, stdout_cap=OUT_MAX, stderr_cap=ERR_MAX, seconds=9
        )
        terminal = time.monotonic_ns()
        # preserve only bounded stream sizes/digests, never raw bytes
        streams = {
            "stdout": {
                "size_bytes": len(stdout),
                "sha256": hashlib.sha256(stdout).hexdigest(),
            },
            "stderr": {
                "size_bytes": len(stderr),
                "sha256": hashlib.sha256(stderr).hexdigest(),
            },
            "raw_retained": False,
        }
        if status or stderr:
            return {
                "status": "held-target-terminal",
                "target_exit_status": status,
                "streams": streams,
                "target_invocation_attempted": True,
                "target_execution_proven": False,
                "authority": False,
                "a0_ready": False,
            }
        _wire, projector, checker = projection_review.validators()
        value = projector.project_defaults(stdout)
        if type(value) is not dict:
            return {
                "status": "held-projection-rejected",
                "target_exit_status": status,
                "streams": streams,
                "target_invocation_attempted": True,
                "target_execution_proven": False,
                "authority": False,
                "a0_ready": False,
            }
        normalized = checker._projection(value)
        locked_high = max(locked_before, private.locked_memory_bytes())
        completed = time.monotonic_ns()
        # refuse target capture and projection beyond the original 10s bound
        if completed - started > 10_000_000_000:
            raise ValueError("fingerprint capture deadline exceeded")
        result = {
            "status": "isolated-compiled-defaults-projection-observed",
            "launch": launch,
            "owned_sandbox": {
                "pid": child.pid,
                "pgid": pgid,
                "start_time_ticks": start_ticks,
                "pidfd_closed_after_capture": True,
                "direct_owned_sandbox": True,
                "target_direct_child_identity_attested": False,
                "started_monotonic_ns": started,
                "terminal_monotonic_ns": terminal,
                "completed_monotonic_ns": completed,
                "exit_status": 0,
                "dual_eof": True,
                "sandbox_reaped": True,
            },
            "streams": streams,
            "compiled_projection": normalized,
            "capture_worker_locked_bytes": locked_high,
            "target_invocation_attempted": True,
            "target_execution_proven": True,
            "authority": False,
            "a0_ready": False,
        }
        # refuse oversized projection before printing metadata
        if len(canonical(result)) > ARTICLE_MAX:
            raise ValueError("fingerprint projection exceeds retention ceiling")
        return result


# obtain the three ordered target rows and exact historical source candidates
def target_inputs() -> tuple[dict, dict[str, int], list[dict]]:
    candidate, sizes = stage.load_candidate()
    target = candidate["target_layout"]
    wanted = {row["source_candidate"]: row["sha256"] for row in target}
    rows = [
        row
        for row in candidate["historical_source_candidates"]
        if row["path"] in wanted
    ]
    # require exactly the original three-object model and no other installed sources
    if (
        len(target) != TARGET_COUNT
        or len(rows) != TARGET_COUNT
        or {row["path"]: row["expected_sha256"] for row in rows} != wanted
    ):
        raise ValueError("target source model differs")
    return candidate, sizes, rows


# obtain exactly the held original target descriptors via the existing lifetime channel
def receive_target(control: socket.socket, owner: ExitStack) -> tuple[dict, list[int]]:
    raw, ancillary, flags, _ = control.recvmsg(
        CONTROL_MAX + 1,
        socket.CMSG_SPACE(TARGET_COUNT * array.array("i").itemsize),
        socket.MSG_CMSG_CLOEXEC,
    )
    fds = []
    for level, kind, value in ancillary:
        if level != socket.SOL_SOCKET or kind != socket.SCM_RIGHTS:
            raise ValueError("unexpected target custody control")
        numbers = array.array("i")
        numbers.frombytes(value[: len(value) - len(value) % numbers.itemsize])
        for fd in numbers:
            owner.callback(os.close, fd)
            fds.append(fd)
    # reject any extra/truncated input before consuming a body
    if (
        flags & (socket.MSG_TRUNC | socket.MSG_CTRUNC)
        or len(raw) > CONTROL_MAX
        or len(fds) != TARGET_COUNT
    ):
        raise ValueError("target custody message differs")
    value = json.loads(raw)
    if type(value) is not dict:
        raise ValueError("target custody metadata differs")
    return value, fds


# run the already reviewed fully locked digest worker through the bound final interpreter
def verify_held_hashes(items: list[tuple[int, int, str]]) -> int:
    raw = json.dumps(
        {"parent_pid": os.getpid(), "items": items}, separators=(",", ":")
    ).encode()
    fds = [fd for fd, _, _ in items]
    if len(raw) > CONTROL_MAX or len(set(fds)) != len(items):
        raise ValueError("target hash inventory differs")
    child = subprocess.Popen(
        helper("--hash-private"),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        close_fds=True,
        pass_fds=tuple(fds),
        env=private.MIN_ENV,
    )
    result = private.bounded_hash_exchange(child, raw)
    if (
        set(result) != {"matched", "all_memory_locked", "locked_bytes_high"}
        or type(result["matched"]) is not int
        or result["matched"] != len(items)
        or result["all_memory_locked"] is not True
        or type(result["locked_bytes_high"]) is not int
        or not 0 < result["locked_bytes_high"] <= stage.OVERHEAD
    ):
        raise ValueError("target locked hash result differs")
    return result["locked_bytes_high"]


# hash the independent target tree through the reviewed all-memory-locked worker
def verify_tree(
    sources: list[stage.Source],
    destinations: list[stage.Destination],
    sizes: dict[str, int],
) -> int:
    by_path = {item.path: item.digest for item in sources}
    items = [(item.fd, item.before.st_size, item.digest) for item in sources]
    # open only each exact owned destination as readonly for hashing
    with ExitStack() as reads:
        for destination in destinations:
            fd = os.open(
                destination.name,
                os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC,
                dir_fd=destination.parent,
            )
            reads.callback(os.close, fd)
            if stage.identity(os.fstat(fd)) != stage.identity(os.fstat(destination.fd)):
                raise ValueError("target hash inode differs")
            items.append((fd, sizes[destination.source], by_path[destination.source]))
        return verify_held_hashes(items)


# verify the entire sparse staging tree after executable permission changes
def verify_sparse_shape(root_fd: int, rows: list[dict], directories: list[str]) -> None:
    files = {row["path"] for row in rows}
    all_entries = files | set(directories)
    if len(files) != TARGET_COUNT or len(all_entries) != len(files) + len(directories):
        raise ValueError("target shape differs")
    device = os.fstat(root_fd).st_dev
    seen = set()
    # inspect only every exact directory inside the held new independent root
    for path in ["/", *directories]:
        fd = stage.fixture_directory(
            root_fd, () if path == "/" else stage.relative_parts(path)
        )
        try:
            expected = {
                PurePosixPath(item).name
                for item in all_entries
                if str(PurePosixPath(item).parent) == path
            }
            meta = os.fstat(fd)
            if (
                set(os.listdir(fd)) != expected
                or meta.st_dev != device
                or meta.st_uid != os.getuid()
                or stat.S_IMODE(meta.st_mode) != 0o700
            ):
                raise ValueError("target directory differs")
            for name in expected:
                full = f"{path.rstrip('/')}/{name}"
                info = os.stat(name, dir_fd=fd, follow_symlinks=False)
                if info.st_dev != device or info.st_uid != os.getuid():
                    raise ValueError("target child identity differs")
                if full in files:
                    mode = (
                        0o500
                        if full
                        in {"/usr/bin/containerd", "/lib64/ld-linux-x86-64.so.2"}
                        else 0o400
                    )
                    inode = (info.st_dev, info.st_ino)
                    if (
                        not stat.S_ISREG(info.st_mode)
                        or stat.S_IMODE(info.st_mode) != mode
                        or info.st_nlink != 1
                        or inode in seen
                    ):
                        raise ValueError("target file shape differs")
                    seen.add(inode)
                elif not stat.S_ISDIR(info.st_mode):
                    raise ValueError("target child is not a directory")
        finally:
            os.close(fd)
    if len(seen) != TARGET_COUNT:
        raise ValueError("target shape incomplete")


# hold readonly shared file pages resident without retaining a writable mapping
class ReadOnlyMapping:
    # use the native readonly mmap so executable files never retain writable mappings
    def __init__(self, fd: int, size: int):
        stage.LIBC.mmap.argtypes = [
            ctypes.c_void_p,
            ctypes.c_size_t,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_long,
        ]
        stage.LIBC.mmap.restype = ctypes.c_void_p
        stage.LIBC.munmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
        stage.LIBC.munmap.restype = ctypes.c_int
        stage.LIBC.madvise.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int]
        stage.LIBC.madvise.restype = ctypes.c_int
        address = stage.LIBC.mmap(None, size, mmap.PROT_READ, mmap.MAP_SHARED, fd, 0)
        if address == ctypes.c_void_p(-1).value:
            raise OSError(ctypes.get_errno(), "readonly target mmap failed")
        self.address = address
        self.size = size
        try:
            # lock every file page before any bytes enter the newly created inode
            if (
                stage.LIBC.madvise(address, size, mmap.MADV_DONTDUMP) != 0
                or stage.LIBC.mlock(address, size) != 0
            ):
                raise OSError(ctypes.get_errno(), "readonly target lock failed")
        except BaseException:
            self.close()
            raise

    # report the exact mapped extent for the existing transfer helper
    def __len__(self) -> int:
        return self.size

    # unmap only after exact owned unlink by the cleanup owner
    def close(self) -> None:
        if stage.LIBC.munmap(self.address, self.size) != 0:
            raise OSError(ctypes.get_errno(), "readonly target unmap failed")


# close auxiliary readonly descriptors only if destination ownership was not transferred
def close_if_untransferred(destination: stage.Destination, fd: int) -> None:
    if destination.fd != fd:
        os.close(fd)


# construct the independent three-object target only inside the private memory backing
def stage_target(
    candidate: dict,
    sizes: dict[str, int],
    shm: int,
    sources: list[stage.Source],
    attempt_sha: str,
) -> dict:
    rows = candidate["target_layout"]
    locked = stage.required_lock_bytes(rows, sizes, os.sysconf("SC_PAGE_SIZE"))
    limit, _ = resource.getrlimit(resource.RLIMIT_MEMLOCK)
    # keep all exact staging pages and the reusable buffer locked under the approved bound
    if locked + stage.OVERHEAD > stage.PEAK_LIMIT or (
        limit != resource.RLIM_INFINITY and locked > limit
    ):
        raise ValueError("target lock envelope unavailable")
    if os.fstatvfs(shm).f_bavail * os.fstatvfs(shm).f_frsize < locked + stage.OVERHEAD:
        raise ValueError("target private backing insufficient")
    stage.require_available_memory()
    with ExitStack() as owner:
        scratch = stage.locked_mapping(None, stage.BUFFER_BYTES)
        owner.callback(scratch.close)
        root_fd = stage.create_directory(
            owner, shm, "ferry-a0-target-" + secrets.token_hex(16)
        )
        stage.require_tmpfs(root_fd)
        nodes = {"/": root_fd}
        for path in candidate["target_directories"]:
            relative = PurePosixPath(path)
            nodes[path] = stage.create_directory(
                owner, nodes[str(relative.parent)], relative.name
            )
        destinations = []
        readonly_fds = []
        # lock all file pages before any source body is read
        for row in rows:
            path = PurePosixPath(row["path"])
            parent = nodes[str(path.parent)]
            fd = os.open(
                path.name,
                os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_RDWR | os.O_CLOEXEC,
                0o600,
                dir_fd=parent,
            )
            info = os.fstat(fd)
            dest = stage.Destination(
                parent,
                path.name,
                fd,
                (info.st_dev, info.st_ino),
                row["source_candidate"],
            )
            owner.callback(stage.retire_destination, dest)
            destinations.append(dest)
            if (
                not stat.S_ISREG(info.st_mode)
                or info.st_dev != os.fstat(shm).st_dev
                or info.st_nlink != 1
                or info.st_uid != os.getuid()
            ):
                raise ValueError("target destination identity differs")
            os.ftruncate(fd, sizes[dest.source])
            read_fd = os.open(
                path.name, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent
            )
            # keep the exact same readonly inode mapped throughout the whole operation
            if stage.identity(os.fstat(read_fd)) != stage.identity(os.fstat(fd)):
                os.close(read_fd)
                raise ValueError("readonly target descriptor differs")
            readonly_fds.append(read_fd)
            owner.callback(close_if_untransferred, dest, read_fd)
            dest.memory = ReadOnlyMapping(read_fd, sizes[dest.source])
        # copy only the three exact source objects into their prelocked independent files
        for source in sources:
            stage.copy_to_held(
                source.fd,
                source.before.st_size,
                [item for item in destinations if item.source == source.path],
                scratch,
            )
        stage.verify_shape(rows, candidate["target_directories"], [], root_fd)
        hash_lock_before = verify_tree(sources, destinations, sizes)
        bookends = {}
        # authorize execute only on the exact main/interpreter copies, not the libc body
        for destination, row, read_fd in zip(
            destinations, rows, readonly_fds, strict=True
        ):
            mode = (
                0o500
                if row["path"] in {"/usr/bin/containerd", "/lib64/ld-linux-x86-64.so.2"}
                else 0o400
            )
            os.fchmod(destination.fd, mode)
            # all mapped pages remain readonly and locked; close the writable file description
            os.close(destination.fd)
            destination.fd = read_fd
            bookends[row["path"]] = stage.identity(os.fstat(read_fd))
        verify_sparse_shape(root_fd, rows, candidate["target_directories"])
        request = canonical(
            {
                "parent_pid": os.getpid(),
                "root_fd": root_fd,
                "root_identity": private.projection(os.fstat(root_fd)),
                "attempt_sha256": attempt_sha,
            }
        )
        # capture only in a dedicated fully locked worker, with exact owned root descriptor
        child = subprocess.Popen(
            helper("--capture-private"),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            close_fds=True,
            pass_fds=(root_fd,),
            start_new_session=True,
            env=private.MIN_ENV,
        )
        stdout, stderr, status = bounded_exchange(
            child,
            input_data=request,
            stdout_cap=ARTICLE_MAX,
            stderr_cap=4096,
            seconds=12,
        )
        if status or stderr:
            raise ValueError("fingerprint capture worker failed")
        result = json.loads(stdout)
        if (
            type(result) is not dict
            or result.get("authority") is not False
            or result.get("a0_ready") is not False
        ):
            raise ValueError("fingerprint capture result differs")
        hash_lock_after = verify_tree(sources, destinations, sizes)
        verify_sparse_shape(root_fd, rows, candidate["target_directories"])
        # demand stable exact copied inode and source bookends across the real capture
        for destination, row in zip(destinations, rows, strict=True):
            after = stage.identity(os.fstat(destination.fd))
            if after != bookends[row["path"]] or after != stage.identity(
                os.stat(
                    destination.name, dir_fd=destination.parent, follow_symlinks=False
                )
            ):
                raise ValueError("target copy changed during fingerprint")
        for source in sources:
            if stage.identity(os.fstat(source.fd)) != stage.identity(source.before):
                raise ValueError("held source changed during fingerprint")
        # bind the independently created exact objects and matching same-run inode bookends
        object_evidence = [
            {
                "fixture_path": row["path"],
                "sha256": row["sha256"],
                "size_bytes": sizes[row["source_candidate"]],
                "opening_identity_sha256": hashlib.sha256(
                    canonical(bookends[row["path"]])
                ).hexdigest(),
                "closing_identity_sha256": hashlib.sha256(
                    canonical(stage.identity(os.fstat(destination.fd)))
                ).hexdigest(),
            }
            for destination, row in zip(destinations, rows, strict=True)
        ]
    result.update(
        {
            "target_copies_verified": TARGET_COUNT,
            "target_objects": object_evidence,
            "target_copies_retired": True,
            "retained_runtime_bytes": 0,
            "locked_target_and_buffer_bytes": locked,
            "digest_worker_locked_high_bytes": max(hash_lock_before, hash_lock_after),
        }
    )
    return result


# body-owning helper is ready before receiving original canonical source descriptors
def stage_child(control: socket.socket) -> dict:
    private.disable_dumps()
    signal.signal(signal.SIGTERM, stage.interrupted)
    signal.signal(signal.SIGINT, stage.interrupted)
    verify_support()
    candidate, sizes, rows = target_inputs()
    own_namespace = os.stat("/proc/self/ns/mnt").st_ino
    if not os.statvfs("/").f_flag & os.ST_RDONLY:
        raise ValueError("private outer root is not readonly")
    completed = threading.Event()
    with ExitStack() as owner:
        shm = private.hold_shm(owner)
        space = os.fstatvfs(shm)
        if space.f_blocks * space.f_frsize > stage.PEAK_LIMIT:
            raise ValueError("private outer backing exceeds envelope")
        control.sendall(private.READY)
        message, fds = receive_target(control, owner)
        if (
            set(message)
            != {
                "candidate",
                "parent_namespace",
                "parent_shm_device",
                "sources",
                "attempt_sha256",
            }
            or message["candidate"] != stage.CANDIDATE_SHA256
            or own_namespace == message["parent_namespace"]
            or os.fstat(shm).st_dev == message["parent_shm_device"]
            or len(message["sources"]) != TARGET_COUNT
        ):
            raise ValueError("private target custody differs")
        armed = threading.Event()
        watcher = threading.Thread(
            target=private.watch_lifetime, args=(control, armed, completed), daemon=True
        )
        watcher.start()
        if not armed.wait(1):
            raise ValueError("target lifetime watcher not armed")
        sources = []
        for index, row in enumerate(rows):
            fd = fds[index]
            info = os.fstat(fd)
            if (
                not stat.S_ISREG(info.st_mode)
                or private.projection(info) != message["sources"][index]
                or info.st_size != sizes[row["path"]]
                or fcntl.fcntl(fd, fcntl.F_GETFL) & os.O_ACCMODE != os.O_RDONLY
            ):
                raise ValueError("held target source identity differs")
            sources.append(
                stage.Source(row["path"], -1, "", fd, info, row["expected_sha256"])
            )
        verify_attempt(message["attempt_sha256"])
        result = stage_target(candidate, sizes, shm, sources, message["attempt_sha256"])
    completed.set()
    result["child_mount_namespace"] = own_namespace
    return result


# bind only the additional exact reviewed code and frozen validator files
def outer_command(page: int, interpreter_fd: int, bwrap_fd: int) -> list[str]:
    command = private.sandbox_command(helper("--stage-private"), page)
    binds = []
    for path in (
        HERE / "a0_fixture_fingerprint.py",
        HERE / "a0_fixture_projection_review.py",
        ATTEMPT,
        stage.MANIFEST.parent / RUNTIME_MODEL,
        *(stage.MANIFEST.parent / name for name, _ in projection_review.SOURCES),
    ):
        binds.extend(["--ro-bind", str(path), str(path)])
    binds.extend(
        [
            "--ro-bind-fd",
            str(interpreter_fd),
            PYTHON_REAL,
            "--ro-bind-fd",
            str(bwrap_fd),
            private.BWRAP,
        ]
    )
    index = command.index("--chdir")
    return command[:index] + binds + command[index:]


# observe one bounded private owner with lifetime socket and article-sized metadata
def run_outer(
    command: list[str],
    fds: list[int],
    message: bytes,
    interpreter_fd: int,
    bwrap_fd: int,
) -> dict:
    if len(message) > CONTROL_MAX or len(fds) != TARGET_COUNT:
        raise ValueError("outer target custody scope differs")
    control, endpoint = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    child = None
    try:
        child = subprocess.Popen(
            command,
            stdin=endpoint,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            close_fds=True,
            pass_fds=(interpreter_fd, bwrap_fd),
            start_new_session=True,
            env=private.MIN_ENV,
        )
        endpoint.close()
        control.settimeout(5)
        if control.recv(len(private.READY) + 1) != private.READY:
            raise ValueError("outer target readiness differs")
        rights = array.array("i", fds)
        if control.sendmsg(
            [message], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, rights)]
        ) != len(message):
            raise ValueError("outer target custody transfer incomplete")
        stdout, stderr, status = bounded_exchange(
            child,
            input_data=None,
            stdout_cap=ARTICLE_MAX,
            stderr_cap=4096,
            seconds=STAGE_SECONDS,
            before_retire=control.close,
        )
        if status or stderr:
            raise ValueError("outer target sandbox failed")
        result = json.loads(stdout)
        if type(result) is not dict:
            raise ValueError("outer target result differs")
        return result
    except BaseException:
        control.close()
        if child is not None:
            private.retire_failed_child(child)
        raise
    finally:
        endpoint.close()
        control.close()
        if child is not None:
            child.stdout.close()
            child.stderr.close()


# record the separately approved one-shot local scope before any launch
def consume_attempt() -> str:
    value = {
        "schema": "ferry-p2-a0-independent-fixture-attempt-v1",
        "status": "attempt-consumed",
        "candidate_manifest_sha256": stage.CANDIDATE_SHA256,
        "controller_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        "launch_contract_sha256": launch_identity()["sha256"],
        "support_sha256": verify_support(),
        "authority": False,
    }
    raw = canonical(value)
    # no replacement or replay of an earlier operation marker
    fd = os.open(
        ATTEMPT,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC,
        0o600,
    )
    try:
        if os.write(fd, raw) != len(raw):
            raise ValueError("fingerprint attempt marker incomplete")
        os.fsync(fd)
    finally:
        os.close(fd)
    parent = os.open(ATTEMPT.parent, stage.DIR_FLAGS)
    try:
        os.fsync(parent)
    finally:
        os.close(parent)
    return hashlib.sha256(raw).hexdigest()


# run one exact-byte fixture fingerprint, never the installed target path
def fingerprint() -> dict:
    private.disable_dumps()
    signal.signal(signal.SIGINT, stage.interrupted)
    signal.signal(signal.SIGTERM, stage.interrupted)
    private.verify_tools()
    support = verify_support()
    if (
        "microsoft-standard-WSL2" not in os.uname().release
        or os.uname().machine != "x86_64"
    ):
        raise ValueError("reviewed WSL2 context differs")
    _candidate, sizes, rows = target_inputs()
    stage.require_available_memory()
    with ExitStack() as owner:
        interpreter_fd, interpreter_before, interpreter_chain = hold_interpreter(owner)
        shm = private.hold_shm(owner)
        root = os.open("/", stage.DIR_FLAGS)
        owner.callback(os.close, root)
        bwrap_fd, bwrap_before = hold_bwrap(owner, root)
        sources = []
        # keep original canonical no-follow source trust in the real parent namespace
        for row in rows:
            source = stage.hold_source(root, row, sizes[row["path"]])
            owner.callback(os.close, source.parent)
            owner.callback(os.close, source.fd)
            sources.append(source)
        parent_namespace = os.stat("/proc/self/ns/mnt").st_ino
        attempt_sha = consume_attempt()
        message = canonical(
            {
                "candidate": stage.CANDIDATE_SHA256,
                "parent_namespace": parent_namespace,
                "parent_shm_device": os.fstat(shm).st_dev,
                "sources": [private.projection(source.before) for source in sources],
                "attempt_sha256": attempt_sha,
            }
        )
        result = run_outer(
            outer_command(os.sysconf("SC_PAGE_SIZE"), interpreter_fd, bwrap_fd),
            [source.fd for source in sources],
            message,
            interpreter_fd,
            bwrap_fd,
        )
        if (
            type(result.get("child_mount_namespace")) is not int
            or result["child_mount_namespace"] == parent_namespace
            or result.get("target_copies_retired") is not True
            or result.get("retained_runtime_bytes") != 0
            or result.get("authority") is not False
            or result.get("a0_ready") is not False
        ):
            raise ValueError("outer target retirement result differs")
        # require fresh canonical source bookends after the exact target sandbox has retired
        for source in sources:
            stage.source_bookend(root, source)
        interpreter_bookend(interpreter_fd, interpreter_before, interpreter_chain)
        if stage.identity(
            os.stat(private.BWRAP, follow_symlinks=False)
        ) != stage.identity(bwrap_before):
            raise ValueError("sandbox tool path changed")
        verify_tool_fd(bwrap_fd, private.BWRAP_SHA, bwrap_before)
        verify_support()
        source_bookends = [
            {
                "sha256": source.digest,
                "size_bytes": source.before.st_size,
                "identity_sha256": hashlib.sha256(
                    canonical(stage.identity(source.before))
                ).hexdigest(),
            }
            for source in sources
        ]
    result.pop("child_mount_namespace")
    result.update(
        {
            "schema": "ferry-p2-a0-independent-exact-byte-fingerprint-observation-v1",
            "candidate_manifest_sha256": stage.CANDIDATE_SHA256,
            "attempt_marker_sha256": attempt_sha,
            "controller_sha256": hashlib.sha256(
                Path(__file__).read_bytes()
            ).hexdigest(),
            "tool_sha256": {"bwrap": private.BWRAP_SHA, "python": private.PYTHON_SHA},
            "support_sha256": support,
            "interpreter_identity_sha256": hashlib.sha256(
                canonical(stage.identity(interpreter_before))
            ).hexdigest(),
            "interpreter_bookend_verified": True,
            "interpreter_ancestry_sha256": hashlib.sha256(
                canonical(interpreter_chain)
            ).hexdigest(),
            "sandbox_tool_identity_sha256": hashlib.sha256(
                canonical(stage.identity(bwrap_before))
            ).hexdigest(),
            "sandbox_tool_bookend_verified": True,
            "kernel_release": os.uname().release,
            "architecture": os.uname().machine,
            "source_bookends": source_bookends,
            "fresh_parent_canonical_bookends_verified": True,
            "installed_host_attestation": False,
            "signed_source_authenticity_verified": False,
            "installed_revision": False,
            "whole_host_cap_verified": False,
            "compiled_defaults_equivalence_review_pending": True,
            "compiled_defaults_equivalent": False,
            "private_namespace_retired": True,
            "absolute_host_paging_hibernation_restart_crash_attested": False,
            "authority": False,
            "a0_ready": False,
        }
    )
    if len(canonical(result)) > ARTICLE_MAX:
        raise ValueError("final independent fingerprint receipt exceeds ceiling")
    return result


# emit only canonical bounded metadata; raw streams never reach this channel
def emit_result(value: dict) -> None:
    raw = canonical(value)
    if len(raw) + 1 > ARTICLE_MAX:
        raise ValueError("fingerprint receipt exceeds output ceiling")
    sys.stdout.buffer.write(raw + b"\n")


# expose only the fixed reviewed local modes
def main() -> None:
    if sys.argv[1:] == ["--capture-private"]:
        emit_result(capture_worker())
    elif sys.argv[1:] == ["--stage-private"]:
        with socket.socket(fileno=0) as control:
            emit_result(stage_child(control))
    elif sys.argv[1:] == ["--hash-private"]:
        emit_result(private.hash_worker())
    elif not sys.argv[1:]:
        emit_result(fingerprint())
    else:
        raise ValueError("unsupported fingerprint invocation")


if __name__ == "__main__":
    main()
