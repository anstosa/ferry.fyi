"""Private-lifetime RAM fixture supervisor; no target launch path."""

from __future__ import annotations

import array
import ctypes
import fcntl
import hashlib
import json
import os
import resource
import selectors
import signal
import socket
import stat
import subprocess
import sys
import threading
import time
from contextlib import ExitStack
from pathlib import Path

import a0_ram_fixture_provision as staging

BWRAP = "/usr/bin/bwrap"
PYTHON = "/home/linuxbrew/.linuxbrew/bin/python3"
HERE = Path(__file__).resolve().parent
MESSAGE_MAX = 16_384
OUTPUT_MAX = 4_096
SOURCE_COUNT = 55
READY = b"fixture-private-ready-v1"
BWRAP_SHA = "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6"
PYTHON_SHA = "7cccdab206ab53247507ca31284ad65d81eb78283c04bf65d6f84fffa291d660"
TOOL_FILES = (
    "a0_ram_fixture_private.py",
    "a0_ram_fixture_provision.py",
    "a0_clean_fixture_source_check.py",
    "a0_clean_fixture_proposal.py",
    "a0_clean_fixture_expat_revision.py",
    "a0_package_layout_evidence.py",
)
RECEIPT_FILES = (
    "a0-clean-fixture-proposal-v1.json",
    "a0-clean-fixture-proposal-v2-held.json",
    "a0-clean-fixture-revised-joint-source-check-v1.json",
    "a0-clean-fixture-libexpat-investigation-v1.json",
    "a0-clean-fixture-read-only-source-check-v2.json",
    "a0-clean-fixture-read-only-unread-candidates-v1.json",
)
MIN_ENV = {"PATH": "/usr/bin:/bin", "LANG": "C", "LC_ALL": "C"}


# suppress normal core dumps in this process without changing host policy
def disable_dumps() -> None:
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    # reject a process that cannot disable its ordinary dumpability
    if staging.LIBC.prctl(4, 0, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "disable process dumps failed")


# identify one held source across the read-only bind without pretending uid mappings match
def projection(info: os.stat_result) -> list[int]:
    return [
        info.st_dev,
        info.st_ino,
        info.st_mode,
        info.st_nlink,
        info.st_size,
        info.st_mtime_ns,
        info.st_ctime_ns,
    ]


# constrain the ordinary tool identities before any held source transfer
def verify_tools() -> None:
    # the system sandbox binary must remain root-owned and non-writable
    info = os.stat(BWRAP, follow_symlinks=False)
    if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_mode & 0o022:
        raise ValueError("sandbox tool identity differs")
    # hash both already selected ordinary interpreter/sandbox images
    for path, expected in ((BWRAP, BWRAP_SHA), (PYTHON, PYTHON_SHA)):
        if hashlib.sha256(Path(path).read_bytes()).hexdigest() != expected:
            raise ValueError("fixture tool digest differs")


# construct the isolated helper before supplying any canonical source descriptor
def sandbox_command(helper: list[str], page: int) -> list[str]:
    # reserve the smaller independent mounts inside the approved aggregate envelope
    size = ((staging.PEAK_LIMIT - 8 * 1024**2) // page) * page
    command = [
        BWRAP,
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--size",
        str(size),
        "--perms",
        "0700",
        "--tmpfs",
        "/dev/shm",
    ]
    # hide ordinary service sockets, host integration and the user's home data
    for path in ("/run", "/tmp", "/mnt", "/home/ubuntu"):
        command.extend(["--size", str(1024**2), "--tmpfs", path])
    command.extend(["--proc", "/proc"])
    # expose only the fixed helper files and metadata receipts from the masked home
    for name in TOOL_FILES:
        path = str(HERE / name)
        command.extend(["--ro-bind", path, path])
    for name in RECEIPT_FILES:
        path = str(staging.MANIFEST.parent / name)
        command.extend(["--ro-bind", path, path])
    # restore only deterministic ordinary environment values
    for key, value in MIN_ENV.items():
        command.extend(["--setenv", key, value])
    return command + ["--chdir", str(HERE), *helper]


# terminate only the exact owned outer process group on a controlled failure
def retire_failed_child(child: subprocess.Popen) -> None:
    # a completed outer child must still be reaped
    if child.poll() is None:
        try:
            # the controller created this new session/group at Popen
            if os.getpgid(child.pid) != child.pid:
                raise ValueError("owned sandbox group differs")
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    child.wait(timeout=3)


# run one owned sandbox using a lifetime socket and finite result channels
def run_child(
    command: list[str], fds: list[int], message: bytes, timeout: float = 25
) -> dict:
    # do not transfer an unbounded or duplicated descriptor inventory
    if (
        len(message) > MESSAGE_MAX
        or not 0 < len(fds) <= SOURCE_COUNT
        or len(set(fds)) != len(fds)
    ):
        raise ValueError("custody metadata exceeds ceiling")
    control, endpoint = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    deadline = time.monotonic() + timeout
    child = None
    try:
        # only the lifetime socket reaches the sandbox before readiness
        child = subprocess.Popen(
            command,
            stdin=endpoint,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            close_fds=True,
            start_new_session=True,
            env=MIN_ENV,
        )
        endpoint.close()
        control.settimeout(max(0.01, deadline - time.monotonic()))
        # wait for the actual helper, not the outer process startup
        if control.recv(len(READY) + 1) != READY or staging.interruption_requested:
            raise ValueError("private fixture readiness differs")
        # send original read-only held FDs only after the helper's readiness
        rights = array.array("i", fds)
        if control.sendmsg(
            [message], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, rights)]
        ) != len(message):
            raise ValueError("custody transfer incomplete")
        output = bytearray()
        errors = bytearray()
        with selectors.DefaultSelector() as selector:
            # retain the lifetime socket and drain only two finite result channels
            for pipe, label in ((child.stdout, "output"), (child.stderr, "error")):
                os.set_blocking(pipe.fileno(), False)
                selector.register(pipe, selectors.EVENT_READ, label)
            # observe only this owned sandbox and both exact streams
            while selector.get_map():
                remaining = deadline - time.monotonic()
                # enforce the single bounded lifetime
                if remaining <= 0 or staging.interruption_requested:
                    raise TimeoutError("private fixture deadline")
                for key, _ in selector.select(min(remaining, 0.1)):
                    pipe = key.fileobj
                    destination = output if key.data == "output" else errors
                    chunk = os.read(pipe.fileno(), OUTPUT_MAX + 1 - len(destination))
                    # require EOF and reject oversized output immediately
                    if not chunk:
                        selector.unregister(pipe)
                        pipe.close()
                    else:
                        destination.extend(chunk)
                        # reject unexpected raw output without retaining it
                        if len(destination) > OUTPUT_MAX:
                            raise ValueError("private fixture output exceeds ceiling")
        status = child.wait(timeout=max(0.01, deadline - time.monotonic()))
        # success requires actual terminal state plus both EOFs
        if status or errors:
            raise ValueError("private fixture child failed")
        result = json.loads(output)
        # reject non-object output
        if type(result) is not dict:
            raise ValueError("private fixture result differs")
        return result
    except BaseException:
        # close lifetime before terminating the outer group; helper watcher exits on EOF
        control.close()
        if child is not None:
            retire_failed_child(child)
        raise
    finally:
        endpoint.close()
        control.close()
        # close all remaining controller-owned result channels
        if child is not None:
            child.stdout.close()
            child.stderr.close()


# receive exactly the parent's fixed metadata and held descriptors
def receive_sources(control: socket.socket, owner: ExitStack) -> tuple[dict, list[int]]:
    limit = socket.CMSG_SPACE(SOURCE_COUNT * array.array("i").itemsize)
    raw, ancillary, flags, _ = control.recvmsg(
        MESSAGE_MAX + 1, limit, socket.MSG_CMSG_CLOEXEC
    )
    received = []
    # register every received descriptor for exact cleanup before interpreting the packet
    for level, kind, value in ancillary:
        # reject every unsupported control message
        if level != socket.SOL_SOCKET or kind != socket.SCM_RIGHTS:
            raise ValueError("unexpected custody control message")
        numbers = array.array("i")
        numbers.frombytes(value[: len(value) - len(value) % numbers.itemsize])
        for fd in numbers:
            owner.callback(os.close, fd)
            received.append(fd)
    # require the complete finite ancillary and metadata frame
    if (
        flags & (socket.MSG_TRUNC | socket.MSG_CTRUNC)
        or len(raw) > MESSAGE_MAX
        or len(received) != SOURCE_COUNT
    ):
        raise ValueError("custody message truncated or incomplete")
    message = json.loads(raw)
    if type(message) is not dict:
        raise ValueError("custody metadata differs")
    return message, received


# abort the body-owning namespace if the supervisor lifetime disappears
def watch_lifetime(
    control: socket.socket, armed: threading.Event, completed: threading.Event
) -> None:
    armed.set()
    try:
        control.recv(1)
    finally:
        # any subsequent frame or EOF is terminal until all body pages are retired
        if not completed.is_set():
            os._exit(71)


# open the actual guest tmpfs without any alias traversal
def hold_shm(owner: ExitStack) -> int:
    root = os.open("/", staging.DIR_FLAGS)
    owner.callback(os.close, root)
    dev = os.open("dev", staging.DIR_FLAGS, dir_fd=root)
    owner.callback(os.close, dev)
    shm = os.open("shm", staging.DIR_FLAGS, dir_fd=dev)
    owner.callback(os.close, shm)
    staging.require_tmpfs(shm)
    return shm


# create the exact isolated Python bootstrap for a fixed helper mode
def python_helper(mode: str) -> list[str]:
    # disable all environment and site startup hooks
    bootstrap = (
        "import sys,runpy;sys.path.insert(0,"
        + repr(str(HERE))
        + ");runpy.run_path("
        + repr(str(Path(__file__).resolve()))
        + ",run_name='__main__')"
    )
    return [PYTHON, "-I", "-S", "-B", "-c", bootstrap, mode]


# observe the worker's own kernel-accounted locked byte count
def locked_memory_bytes() -> int:
    with open("/proc/self/status", "rb") as stream:
        raw = stream.read(65537)
    # require one bounded exact kernel VmLck value
    rows = [line.split() for line in raw.splitlines() if line.startswith(b"VmLck:")]
    if len(raw) > 65536 or len(rows) != 1 or len(rows[0]) != 3 or rows[0][2] != b"kB":
        raise ValueError("worker lock accounting differs")
    value = int(rows[0][1]) * 1024
    limit, _ = resource.getrlimit(resource.RLIMIT_MEMLOCK)
    # do not accept a zero or over-budget lock count
    if not 0 < value <= staging.OVERHEAD or (
        limit != resource.RLIM_INFINITY and value > limit
    ):
        raise ValueError("worker lock accounting exceeds reserve")
    return value


# hash every byte only in a small process whose entire current/future memory is locked
def hash_worker() -> dict:
    disable_dumps()
    raw = sys.stdin.buffer.read(MESSAGE_MAX + 1)
    # require a finite exact parent and descriptor request
    if len(raw) > MESSAGE_MAX:
        raise ValueError("hash request exceeds ceiling")
    request = json.loads(raw)
    if type(request) is not dict or set(request) != {"parent_pid", "items"}:
        raise ValueError("hash request differs")
    parent_pid = request["parent_pid"]
    # terminate this worker on parent death; check both sides before any body read
    if (
        type(parent_pid) is not int
        or os.getppid() != parent_pid
        or staging.LIBC.prctl(1, signal.SIGKILL, 0, 0, 0) != 0
        or os.getppid() != parent_pid
    ):
        raise ValueError("hash owner differs")
    items = request["items"]
    # bound the aggregate exact held source and destination inventory
    if type(items) is not list or not 0 < len(items) <= 117:
        raise ValueError("hash inventory differs")
    staging.LIBC.mlockall.argtypes = [ctypes.c_int]
    staging.LIBC.mlockall.restype = ctypes.c_int
    # no raw file bytes enter Python/OpenSSL heap or stack until every page is locked
    if staging.LIBC.mlockall(1 | 2) != 0:
        raise OSError(ctypes.get_errno(), "all-memory hash lock failed")
    locked_high = locked_memory_bytes()
    seen = set()
    matched = 0
    # hash exact held inodes with positional reads and stable bookends
    for fd, length, expected in items:
        if (
            type(fd) is not int
            or fd < 3
            or fd in seen
            or type(length) is not int
            or not 0 < length <= staging.PEAK_LIMIT
            or type(expected) is not str
            or len(expected) != 64
        ):
            raise ValueError("hash item differs")
        seen.add(fd)
        before = os.fstat(fd)
        # require a regular file with the exact declared extent
        if (
            not stat.S_ISREG(before.st_mode)
            or before.st_size != length
            or fcntl.fcntl(fd, fcntl.F_GETFL) & os.O_ACCMODE != os.O_RDONLY
        ):
            raise ValueError("hash extent or access mode differs")
        digest = hashlib.sha256()
        offset = 0
        # all body bytes and digest context/stack are inside the locked process
        while offset < length:
            body = os.pread(fd, min(staging.BUFFER_BYTES, length - offset), offset)
            # reject short input without exposing any bytes
            if not body:
                raise ValueError("hash input ended early")
            digest.update(body)
            offset += len(body)
        # require exact EOF, content pin and stable held metadata
        if (
            os.pread(fd, 1, length)
            or digest.hexdigest() != expected
            or staging.identity(os.fstat(fd)) != staging.identity(before)
        ):
            raise ValueError("held digest differs")
        matched += 1
        locked_high = max(locked_high, locked_memory_bytes())
    return {
        "matched": matched,
        "all_memory_locked": True,
        "locked_bytes_high": locked_high,
    }


# exchange finite metadata with the exact hash worker and enforce bounded streams
def bounded_hash_exchange(child: subprocess.Popen, raw: bytes) -> dict:
    deadline = time.monotonic() + 10
    written = 0
    out = bytearray()
    err = bytearray()
    try:
        with selectors.DefaultSelector() as selector:
            # own the three exact process pipes
            for pipe, event, label in (
                (child.stdin, selectors.EVENT_WRITE, "input"),
                (child.stdout, selectors.EVENT_READ, "output"),
                (child.stderr, selectors.EVENT_READ, "error"),
            ):
                os.set_blocking(pipe.fileno(), False)
                selector.register(pipe, event, label)
            # finish every bounded metadata pipe before accepting a child result
            while selector.get_map():
                remaining = deadline - time.monotonic()
                # stop on the exact worker deadline or a staging cancellation
                if remaining <= 0 or staging.interruption_requested:
                    raise TimeoutError("locked hash worker deadline")
                for key, _ in selector.select(min(remaining, 0.1)):
                    pipe = key.fileobj
                    # send only the finite descriptor metadata
                    if key.data == "input":
                        written += os.write(pipe.fileno(), memoryview(raw)[written:])
                        # close input so the exact helper can validate EOF
                        if written == len(raw):
                            selector.unregister(pipe)
                            pipe.close()
                        continue
                    destination = out if key.data == "output" else err
                    chunk = os.read(pipe.fileno(), OUTPUT_MAX + 1 - len(destination))
                    # require EOF on both channels
                    if not chunk:
                        selector.unregister(pipe)
                        pipe.close()
                    else:
                        destination.extend(chunk)
                        # reject unexpected raw content at the fixed ceiling
                        if len(destination) > OUTPUT_MAX:
                            raise ValueError(
                                "locked hash worker output exceeds ceiling"
                            )
        status = child.wait(timeout=max(0.01, deadline - time.monotonic()))
        # require terminal worker and exact metadata input
        if status or err or written != len(raw):
            raise ValueError("locked hash worker failed")
        result = json.loads(out)
        if type(result) is not dict:
            raise ValueError("locked hash worker result differs")
        return result
    except BaseException:
        # retire this exact child before outer locked pages are released
        if child.poll() is None:
            child.kill()
        child.wait(timeout=2)
        raise
    finally:
        # close every exact process channel
        for pipe in (child.stdin, child.stdout, child.stderr):
            pipe.close()


# invoke one small owned hash process; never hash a candidate body in the staging heap
def verify_held_hashes(items: list[tuple[int, int, str]]) -> int:
    raw = json.dumps(
        {"parent_pid": os.getpid(), "items": items}, separators=(",", ":")
    ).encode()
    fds = [fd for fd, _, _ in items]
    # bound the metadata request, not the fixed held raw files
    if len(raw) > MESSAGE_MAX or len(set(fds)) != len(items):
        raise ValueError("hash request exceeds ceiling")
    child = subprocess.Popen(
        python_helper("--hash-held"),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        close_fds=True,
        pass_fds=tuple(fds),
        env=MIN_ENV,
    )
    result = bounded_hash_exchange(child, raw)
    # accept only the exact worker result and bounded lock accounting
    if (
        set(result) != {"matched", "all_memory_locked", "locked_bytes_high"}
        or type(result["matched"]) is not int
        or result["matched"] != len(items)
        or result["all_memory_locked"] is not True
        or type(result["locked_bytes_high"]) is not int
        or not 0 < result["locked_bytes_high"] <= staging.OVERHEAD
    ):
        raise ValueError("locked hash worker result differs")
    return result["locked_bytes_high"]


# stage only the parent's exact held descriptors, never installed paths
def stage_child(control: socket.socket) -> dict:
    disable_dumps()
    signal.signal(signal.SIGTERM, staging.interrupted)
    signal.signal(signal.SIGINT, staging.interrupted)
    candidate, sizes = staging.load_candidate()
    rows = candidate["historical_source_candidates"]
    own_namespace = os.stat("/proc/self/ns/mnt").st_ino
    # reject an ordinary direct invocation or writable host root
    if not os.statvfs("/").f_flag & os.ST_RDONLY or len(rows) != SOURCE_COUNT:
        raise ValueError("private mount namespace not established")
    completed = threading.Event()
    with ExitStack() as owner:
        shm = hold_shm(owner)
        space = os.fstatvfs(shm)
        # require size-bounded private backing before readiness
        if space.f_blocks * space.f_frsize > staging.PEAK_LIMIT:
            raise ValueError("private tmpfs not established")
        control.sendall(READY)
        message, fds = receive_sources(control, owner)
        # bind the entire parent custody message and distinct namespace/backing
        if (
            set(message)
            != {"candidate", "parent_namespace", "parent_shm_device", "sources"}
            or message["candidate"] != staging.CANDIDATE_SHA256
            or own_namespace == message["parent_namespace"]
            or os.fstat(shm).st_dev == message["parent_shm_device"]
            or len(message["sources"]) != SOURCE_COUNT
        ):
            raise ValueError("custody message differs")
        armed = threading.Event()
        # start the exact lifetime watcher before any runtime body can enter a mapping
        watcher = threading.Thread(
            target=watch_lifetime, args=(control, armed, completed), daemon=True
        )
        watcher.start()
        if not armed.wait(1):
            raise ValueError("lifetime watcher not armed")
        sources = []
        # validate the supplied held descriptors; parent retains original ownership proof
        for index, row in enumerate(rows):
            fd = fds[index]
            info = os.fstat(fd)
            # namespace UID/GID translations do not substitute for parent root ownership
            if (
                not stat.S_ISREG(info.st_mode)
                or projection(info) != message["sources"][index]
                or info.st_size != sizes[row["path"]]
                or fcntl.fcntl(fd, fcntl.F_GETFL) & os.O_ACCMODE != os.O_RDONLY
            ):
                raise ValueError("held source identity differs")
            sources.append(
                staging.Source(row["path"], -1, "", fd, info, row["expected_sha256"])
            )
        result = staging.stage_owned(candidate, sizes, shm, sources, verify_held_hashes)
    completed.set()
    result["child_mount_namespace"] = own_namespace
    return result


# hold canonical host sources in the original namespace before any private staging
def provision_private() -> dict:
    disable_dumps()
    signal.signal(signal.SIGTERM, staging.interrupted)
    signal.signal(signal.SIGINT, staging.interrupted)
    # the reviewed ordinary-running WSL2 paging model is not a bare-metal or crash guarantee
    if "microsoft-standard-WSL2" not in os.uname().release:
        raise ValueError("reviewed WSL2 context differs")
    verify_tools()
    candidate, sizes = staging.load_candidate()
    page = os.sysconf("SC_PAGE_SIZE")
    rows = candidate["parent_layout"] + candidate["target_layout"]
    locked = staging.required_lock_bytes(rows, sizes, page)
    limit, _ = resource.getrlimit(resource.RLIMIT_MEMLOCK)
    # reject insufficient measured memory before any source body acquisition
    if locked + staging.OVERHEAD > staging.PEAK_LIMIT or (
        limit != resource.RLIM_INFINITY and locked > limit
    ):
        raise ValueError("locked memory envelope unavailable")
    staging.require_available_memory()
    with ExitStack() as owner:
        shm = hold_shm(owner)
        space = os.fstatvfs(shm)
        # preserve the previously approved temporary headroom requirement
        if space.f_bavail * space.f_frsize < staging.PEAK_LIMIT:
            raise ValueError("insufficient guest tmpfs headroom")
        root = os.open("/", staging.DIR_FLAGS)
        owner.callback(os.close, root)
        sources = []
        # preserve every original no-follow, root-owned canonical descriptor and parent
        for row in candidate["historical_source_candidates"]:
            source = staging.hold_source(root, row, sizes[row["path"]])
            owner.callback(os.close, source.parent)
            owner.callback(os.close, source.fd)
            sources.append(source)
        fds = [source.fd for source in sources]
        message = {
            "candidate": staging.CANDIDATE_SHA256,
            "parent_namespace": os.stat("/proc/self/ns/mnt").st_ino,
            "parent_shm_device": os.fstat(shm).st_dev,
            "sources": [projection(source.before) for source in sources],
        }
        command = sandbox_command(python_helper("--stage-private"), page)
        result = run_child(
            command, fds, json.dumps(message, separators=(",", ":")).encode()
        )
        # no child authority, source path or storage claim is accepted from the helper
        expected = {
            "schema": "ferry-p2-a0-ram-only-fixture-provision-test-v1",
            "status": "staged-tree-verified-and-retired",
            "verified_source_count": 55,
            "verified_parent_files": 59,
            "verified_target_files": 3,
            "negative_selectors_absent": 278,
            "locked_destination_and_buffer_bytes": locked,
            "retained_runtime_bytes": 0,
            "fixture_retired": True,
            "guest_pages_locked_before_copy": True,
            "digest_worker_all_memory_locked": True,
            "guest_tmpfs_verified": True,
            "windows_hypervisor_paging_not_attested": True,
            "peak_envelope_bytes": staging.PEAK_LIMIT,
            "private_namespace_lifetime_verified": False,
            "source_body_authenticity_independently_signed": False,
            "installed_host_attestation": False,
            "whole_host_docker_containerd_cap": 640 * 1024**3,
            "authority": False,
            "target_executed": False,
            "a0_ready": False,
            "whole_host_cap_verified": False,
        }
        # require all expected values and the observed distinct child namespace
        if (
            set(result)
            != set(expected) | {"child_mount_namespace", "digest_worker_locked_bytes"}
            or type(result.get("digest_worker_locked_bytes")) is not int
            or not 0 < result["digest_worker_locked_bytes"] <= staging.OVERHEAD
            or any(
                type(result.get(key)) is not type(value) or result.get(key) != value
                for key, value in expected.items()
            )
            or type(result.get("child_mount_namespace")) is not int
            or result["child_mount_namespace"] == message["parent_namespace"]
        ):
            raise ValueError("private stage result differs")
        # recheck the original parent-owned source descriptors and canonical paths after child retirement
        for source in sources:
            staging.source_bookend(root, source)
    # the reaped PID namespace has no remaining live member or pinned mount handle here
    result.pop("child_mount_namespace")
    result.update(
        {
            "status": "temporary-fixture-verified-and-retired",
            "private_namespace_lifetime_verified": True,
            "candidate_manifest_sha256": staging.CANDIDATE_SHA256,
            "source_check_sha256": staging.RECEIPT_SHA256,
            "parent_canonical_source_bookends_verified": True,
            "normal_running_wsl2_guest_no_swap": True,
            "absolute_host_paging_hibernation_restart_crash_attested": False,
        }
    )
    return result


# select only the reviewed supervisor or its exact private helper
def main() -> None:
    if sys.argv[1:] == ["--stage-private"]:
        # keep the control endpoint alive through body retirement and result emission
        with socket.socket(fileno=0) as control:
            print(json.dumps(stage_child(control), sort_keys=True, indent=2))
    elif sys.argv[1:] == ["--hash-held"]:
        print(json.dumps(hash_worker(), sort_keys=True, indent=2))
    elif not sys.argv[1:]:
        print(json.dumps(provision_private(), sort_keys=True, indent=2))
    else:
        raise ValueError("unsupported invocation")


# no target execution mode exists
if __name__ == "__main__":
    main()
