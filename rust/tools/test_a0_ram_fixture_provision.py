"""Synthetic-only checks for RAM-resident A0 fixture helpers."""

from __future__ import annotations

import array
import ctypes
import hashlib
import json
import mmap
import os
import secrets
import selectors
import socket
import stat
import subprocess
import tempfile
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest import mock

import a0_ram_fixture_private as private
import a0_ram_fixture_provision as fixture

PAGE = os.sysconf("SC_PAGE_SIZE")
PAYLOAD = b"inert fixture bytes; never executable"
ONE_SOURCE_HANDSHAKE = r"""
import array, fcntl, json, os, socket, stat, sys
import a0_ram_fixture_private as private
pre_ready_regulars = []
# snapshot ordinary regular descriptors before declaring the helper ready
for name in os.listdir('/proc/self/fd'):
    try:
        info = os.fstat(int(name))
    except OSError:
        continue
    if stat.S_ISREG(info.st_mode):
        pre_ready_regulars.append(private.projection(info))
control = socket.socket(fileno=0)
control.sendall(private.READY)
capacity = socket.CMSG_SPACE(array.array('i', [0]).itemsize)
raw, ancillary, flags, _ = control.recvmsg(
    private.MESSAGE_MAX + 1, capacity, socket.MSG_CMSG_CLOEXEC)
received = []
# accept exactly one ordinary SCM_RIGHTS record for the synthetic source
for level, kind, value in ancillary:
    if level != socket.SOL_SOCKET or kind != socket.SCM_RIGHTS:
        raise ValueError('unexpected control record')
    numbers = array.array('i')
    numbers.frombytes(value[:len(value) - len(value) % numbers.itemsize])
    received.extend(numbers)
if flags & (socket.MSG_TRUNC | socket.MSG_CTRUNC) or len(received) != 1:
    raise ValueError('synthetic custody transfer differs')
source_fd = received[0]
source_info = os.fstat(source_fd)
message = json.loads(raw)
"""


# report the current process's locked-memory count in bytes
def locked_bytes() -> int:
    for line in Path("/proc/self/status").read_text().splitlines():
        # retain the kernel's one canonical VmLck field
        if line.startswith("VmLck:"):
            amount, unit = line.split()[1:]
            if unit != "kB":
                raise AssertionError("unexpected VmLck unit")
            return int(amount) * 1024
    raise AssertionError("VmLck is unavailable")


# find the permissions of one writable mapped byte
def mapping_permissions(mapping: mmap.mmap) -> str:
    address = ctypes.addressof(ctypes.c_char.from_buffer(mapping))
    for line in Path("/proc/self/maps").read_text().splitlines():
        bounds, permissions, *_ = line.split(maxsplit=2)
        start, end = (int(value, 16) for value in bounds.split("-"))
        # return the permissions for the exact live mapping address
        if start <= address < end:
            return permissions
    raise AssertionError("mapping is absent from process map")


# describe one inert regular file in the fixture graph
def layout(path: str = "/fixture/payload", size: int = len(PAYLOAD)) -> dict:
    return {
        "path": path,
        "source_candidate": "/synthetic/source",
        "sha256": hashlib.sha256(PAYLOAD).hexdigest(),
        "max_bytes": size,
        "exact_bytes": size,
        "kind": "independent-regular-file",
    }


# create one ordinary non-executable file relative to a private tmpfs root
def create_file(root: Path, path: str, payload: bytes = PAYLOAD) -> Path:
    target = root / path.removeprefix("/")
    target.parent.mkdir(parents=True, exist_ok=True)
    # model the provisioner's private directory permissions
    current = target.parent
    while current != root:
        current.chmod(0o700)
        current = current.parent
    target.write_bytes(payload)
    target.chmod(0o600)
    return target


# build one tiny two-root fixture candidate from inert bytes only
def candidate(expected_sha256: str) -> tuple[dict, dict[str, int]]:
    source = "/synthetic/source"
    parent = layout("/bin/inert")
    target = layout("/lib/inert")
    parent["sha256"] = expected_sha256
    target["sha256"] = expected_sha256
    return (
        {
            "historical_source_candidates": [
                {
                    "path": source,
                    "expected_sha256": expected_sha256,
                    "max_bytes": len(PAYLOAD),
                    "exact_bytes": len(PAYLOAD),
                    "role": "synthetic-test-only",
                }
            ],
            "parent_layout": [parent],
            "parent_directories": ["/bin"],
            "parent_negative_selectors": ["/bin/absent"],
            "target_layout": [target],
            "target_directories": ["/lib"],
        },
        {source: len(PAYLOAD)},
    )


# return a held synthetic source descriptor without opening a canonical path
def held_source(path: Path, row: dict, size: int) -> fixture.Source:
    # bind the inert source through its private tmpfs parent and leaf descriptors
    parent = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    fd = os.open(path.name, os.O_RDONLY | os.O_NOFOLLOW, dir_fd=parent)
    before = os.fstat(fd)
    # require the mocked plan and inert test file to agree
    if row["path"] != "/synthetic/source" or before.st_size != size:
        os.close(fd)
        os.close(parent)
        raise AssertionError("synthetic source differs")
    return fixture.Source(
        row["path"], parent, path.name, fd, before, row["expected_sha256"]
    )


# verify only tiny inert test bodies without moving any held descriptor offset
def verify_inert_hashes(items: list[tuple[int, int, str]]) -> int:
    # keep the deliberately synthetic verifier exact on length and digest
    for descriptor, size, expected in items:
        body = os.pread(descriptor, size + 1, 0)
        if len(body) != size or hashlib.sha256(body).hexdigest() != expected:
            raise ValueError("synthetic fixture digest differs")
    return PAGE


class RamFixtureProvisionTests(unittest.TestCase):
    """Prove exact copies, locked memory, and fail-closed fixture topology."""

    # check the page arithmetic used for the lock budget
    def test_page_rounding_is_exact(self) -> None:
        self.assertEqual(fixture.round_pages(1, PAGE), PAGE)
        self.assertEqual(fixture.round_pages(PAGE, PAGE), PAGE)
        self.assertEqual(fixture.round_pages(PAGE + 1, PAGE), 2 * PAGE)
        for size, page in ((0, PAGE), (-1, PAGE), (1, 0), (True, PAGE), (1, True)):
            with self.subTest(size=size, page=page), self.assertRaises(ValueError):
                fixture.round_pages(size, page)

    # count each destination copy and the one fixed locked transfer buffer
    def test_required_lock_bytes_counts_duplicate_sources(self) -> None:
        rows = [layout("/one", 1), layout("/two", 1), layout("/three", PAGE + 1)]
        sizes = {"/synthetic/source": PAGE + 1}
        expected = 2 * fixture.round_pages(PAGE + 1, PAGE)
        expected += fixture.round_pages(PAGE + 1, PAGE)
        expected += fixture.round_pages(fixture.BUFFER_BYTES, PAGE)
        self.assertEqual(fixture.required_lock_bytes(rows, sizes, PAGE), expected)
        with self.assertRaises((KeyError, ValueError)):
            fixture.required_lock_bytes(rows, {}, PAGE)
        with self.assertRaises(ValueError):
            fixture.required_lock_bytes(rows, {"/synthetic/source": True}, PAGE)

    # lock anonymous pages into RAM and never map them executable
    def test_locked_anonymous_mapping_is_resident_and_nonexecutable(self) -> None:
        before = locked_bytes()
        mapping = fixture.locked_mapping(None, PAGE)
        try:
            mapping[: len(PAYLOAD)] = PAYLOAD
            self.assertEqual(mapping[: len(PAYLOAD)], PAYLOAD)
            self.assertNotIn("x", mapping_permissions(mapping))
            self.assertGreaterEqual(locked_bytes(), before + PAGE)
        finally:
            mapping.close()
        self.assertLessEqual(locked_bytes(), before)

    # lock a private tmpfs-backed file mapping and release it on close
    def test_locked_file_mapping_is_resident_and_nonexecutable(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            path = Path(temporary) / "fixture"
            fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
            try:
                os.ftruncate(fd, PAGE)
                before = locked_bytes()
                mapping = fixture.locked_mapping(fd, PAGE)
                try:
                    mapping[: len(PAYLOAD)] = PAYLOAD
                    self.assertNotIn("x", mapping_permissions(mapping))
                    self.assertGreaterEqual(locked_bytes(), before + PAGE)
                finally:
                    mapping.close()
                self.assertLessEqual(locked_bytes(), before)
            finally:
                os.close(fd)
            self.assertEqual(path.read_bytes()[: len(PAYLOAD)], PAYLOAD)
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)

    # stream one exact source into independent held destinations without execution
    def test_copy_to_held_fills_every_destination(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            root = Path(temporary)
            source = create_file(root, "/source", PAYLOAD)
            source_fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            destinations = []
            # create two independent tmpfs inodes with prelocked shared mappings
            for ordinal in range(2):
                path = root / f"destination-{ordinal}"
                fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
                os.ftruncate(fd, len(PAYLOAD))
                info = os.fstat(fd)
                destination = fixture.Destination(
                    -1,
                    path.name,
                    fd,
                    (info.st_dev, info.st_ino),
                    "/synthetic/source",
                )
                destination.memory = fixture.locked_mapping(fd, len(PAYLOAD))
                destinations.append(destination)
            buffer = fixture.locked_mapping(None, fixture.BUFFER_BYTES)
            try:
                with mock.patch("os.execve", side_effect=AssertionError("execution")):
                    fixture.copy_to_held(source_fd, len(PAYLOAD), destinations, buffer)
                for destination in destinations:
                    self.assertEqual(destination.memory[:], PAYLOAD)
                    self.assertNotIn("x", mapping_permissions(destination.memory))
            finally:
                os.close(source_fd)
                buffer.close()
                # release each test-owned mapping and held destination descriptor
                for destination in destinations:
                    destination.memory.close()
                    os.close(destination.fd)

    # reject early EOF and unaccounted trailing bytes during the held transfer
    def test_copy_to_held_rejects_every_size_mismatch(self) -> None:
        cases = ((PAYLOAD[:-1], len(PAYLOAD)), (PAYLOAD + b"x", len(PAYLOAD)))
        for ordinal, (content, expected_size) in enumerate(cases):
            with (
                self.subTest(ordinal=ordinal),
                tempfile.TemporaryDirectory(dir="/dev/shm") as temporary,
            ):
                root = Path(temporary)
                source = create_file(root, "/source", content)
                source_fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
                path = root / "destination"
                fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
                os.ftruncate(fd, expected_size)
                info = os.fstat(fd)
                destination = fixture.Destination(
                    -1,
                    path.name,
                    fd,
                    (info.st_dev, info.st_ino),
                    "/synthetic/source",
                    fixture.locked_mapping(fd, expected_size),
                )
                buffer = fixture.locked_mapping(None, fixture.BUFFER_BYTES)
                try:
                    with self.assertRaises(ValueError):
                        fixture.copy_to_held(
                            source_fd, expected_size, [destination], buffer
                        )
                finally:
                    os.close(source_fd)
                    destination.memory.close()
                    os.close(destination.fd)
                    buffer.close()

    # accept exactly the declared ordinary file/directory/absence graph
    def test_verify_shape_accepts_exact_nonexecuting_graph(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            root = Path(temporary)
            create_file(root, "/fixture/payload")
            root_fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                fixture.verify_shape(
                    [layout()], ["/fixture"], ["/fixture/absent"], root_fd
                )
            finally:
                os.close(root_fd)

    # reject extra files, symlinks, hardlinks, and executable fixture entries
    def test_verify_shape_rejects_unsafe_or_extra_graph(self) -> None:
        mutators = (
            lambda root, target: (root / "unexpected").write_bytes(b"extra"),
            lambda _root, target: (target.unlink(), target.symlink_to("elsewhere")),
            lambda root, target: os.link(target, root / "fixture/hardlink"),
            lambda _root, target: target.chmod(0o700),
        )
        for ordinal, mutate in enumerate(mutators):
            with (
                self.subTest(ordinal=ordinal),
                tempfile.TemporaryDirectory(dir="/dev/shm") as temporary,
            ):
                root = Path(temporary)
                target = create_file(root, "/fixture/payload")
                mutate(root, target)
                root_fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
                try:
                    with self.assertRaises(ValueError):
                        fixture.verify_shape(
                            [layout()], ["/fixture"], ["/fixture/absent"], root_fd
                        )
                finally:
                    os.close(root_fd)

    # exercise staging with one caller-owned inert descriptor and retire all bytes
    def test_stage_owned_retires_complete_synthetic_fixture(self) -> None:
        token = "a" * 32
        fixture_path = Path("/dev/shm") / f"ferry-a0-inert-{token}"
        self.assertFalse(os.path.lexists(fixture_path))
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source_path = create_file(Path(temporary), "/source", PAYLOAD)
            plan, sizes = candidate(hashlib.sha256(PAYLOAD).hexdigest())
            source = held_source(
                source_path, plan["historical_source_candidates"][0], len(PAYLOAD)
            )
            shm = os.open("/dev/shm", fixture.DIR_FLAGS)
            try:
                # stage real locked copies while replacing only admission and random naming
                with (
                    mock.patch.object(fixture, "require_available_memory"),
                    mock.patch.object(fixture.secrets, "token_hex", return_value=token),
                    mock.patch.object(
                        fixture.os, "execve", side_effect=AssertionError("execution")
                    ),
                    mock.patch.object(fixture, "interruption_requested", False),
                ):
                    receipt = fixture.stage_owned(
                        plan, sizes, shm, [source], verify_inert_hashes
                    )
                self.assertEqual(source_path.read_bytes(), PAYLOAD)
            finally:
                os.close(source.fd)
                os.close(source.parent)
                os.close(shm)
        self.assertFalse(os.path.lexists(fixture_path))
        self.assertEqual(receipt["status"], "staged-tree-verified-and-retired")
        self.assertEqual(receipt["verified_source_count"], 1)
        self.assertEqual(receipt["verified_parent_files"], 1)
        self.assertEqual(receipt["verified_target_files"], 1)
        self.assertEqual(receipt["retained_runtime_bytes"], 0)
        self.assertEqual(receipt["digest_worker_locked_bytes"], PAGE)
        self.assertTrue(receipt["fixture_retired"])
        self.assertFalse(receipt["private_namespace_lifetime_verified"])
        self.assertFalse(receipt["target_executed"])
        self.assertFalse(receipt["authority"])
        self.assertFalse(receipt["a0_ready"])

    # prove a wrong held-source pin removes every partially created fixture entry
    def test_stage_owned_wrong_hash_fails_and_retires_synthetic_fixture(self) -> None:
        token = "b" * 32
        fixture_path = Path("/dev/shm") / f"ferry-a0-inert-{token}"
        self.assertFalse(os.path.lexists(fixture_path))
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source_path = create_file(Path(temporary), "/source", PAYLOAD)
            plan, sizes = candidate("0" * 64)
            source = held_source(
                source_path, plan["historical_source_candidates"][0], len(PAYLOAD)
            )
            shm = os.open("/dev/shm", fixture.DIR_FLAGS)
            try:
                # retain real orchestration and cleanup while using inert held bytes
                with (
                    mock.patch.object(fixture, "require_available_memory"),
                    mock.patch.object(fixture.secrets, "token_hex", return_value=token),
                    mock.patch.object(
                        fixture.os, "execve", side_effect=AssertionError("execution")
                    ),
                    mock.patch.object(fixture, "interruption_requested", False),
                    self.assertRaises(ValueError),
                ):
                    fixture.stage_owned(plan, sizes, shm, [source], verify_inert_hashes)
                self.assertEqual(source_path.read_bytes(), PAYLOAD)
            finally:
                os.close(source.fd)
                os.close(source.parent)
                os.close(shm)
        self.assertFalse(os.path.lexists(fixture_path))

    # receive the complete synthetic descriptor inventory and close every received copy
    def test_receive_sources_accepts_exact_inventory_and_owner_closes_it(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            original = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            sent = [os.dup(original) for _ in range(private.SOURCE_COUNT)]
            sender, receiver = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
            received = []
            try:
                message = b'{"synthetic":true}'
                rights = array.array("i", sent)
                self.assertEqual(
                    sender.sendmsg(
                        [message], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, rights)]
                    ),
                    len(message),
                )
                with ExitStack() as owner:
                    metadata, received = private.receive_sources(receiver, owner)
                    self.assertEqual(metadata, {"synthetic": True})
                    self.assertEqual(len(received), private.SOURCE_COUNT)
                    # compare identities without reading any synthetic source body
                    for descriptor in received:
                        self.assertEqual(
                            private.projection(os.fstat(descriptor)),
                            private.projection(os.fstat(original)),
                        )
                # prove ExitStack closed every received duplicate after validation
                for descriptor in received:
                    with self.assertRaises(OSError):
                        os.fstat(descriptor)
            finally:
                sender.close()
                receiver.close()
                # close only the sender-side duplicates and original descriptor
                for descriptor in sent:
                    os.close(descriptor)
                os.close(original)

    # reject a custody packet missing even one synthetic source descriptor
    def test_receive_sources_rejects_short_inventory(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            original = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            sent = [os.dup(original) for _ in range(private.SOURCE_COUNT - 1)]
            sender, receiver = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
            try:
                rights = array.array("i", sent)
                sender.sendmsg(
                    [b"{}"], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, rights)]
                )
                with ExitStack() as owner, self.assertRaises(ValueError):
                    private.receive_sources(receiver, owner)
            finally:
                sender.close()
                receiver.close()
                # close the independent sender inventory after the rejection
                for descriptor in sent:
                    os.close(descriptor)
                os.close(original)

    # hash one tiny inert held descriptor inside the real all-memory-locked worker
    def test_verify_held_hashes_accepts_pin_and_rejects_wrong_digest(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            descriptor = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            try:
                digest = hashlib.sha256(PAYLOAD).hexdigest()
                locked_high = private.verify_held_hashes(
                    [(descriptor, len(PAYLOAD), digest)]
                )
                self.assertGreater(locked_high, 0)
                self.assertLessEqual(locked_high, fixture.OVERHEAD)
                self.assertEqual(os.lseek(descriptor, 0, os.SEEK_CUR), 0)
                with self.assertRaises(ValueError):
                    private.verify_held_hashes([(descriptor, len(PAYLOAD), "0" * 64)])
            finally:
                os.close(descriptor)

    # transfer one inert held descriptor into a bounded, masked private sandbox
    def test_private_sandbox_receives_inert_fd_and_masks_host_paths(self) -> None:
        token = "ferry-a0-private-integration-" + secrets.token_hex(12)
        outer_marker = Path("/dev/shm") / token
        outer_tmp_marker = Path("/tmp") / token
        self.assertFalse(os.path.lexists(outer_marker))
        self.assertFalse(os.path.lexists(outer_tmp_marker))
        helper = (
            ONE_SOURCE_HANDSHAKE
            + r"""
paths = ['/run', '/tmp', '/mnt', '/home/ubuntu']
mask_devices = all(
    os.stat(path).st_dev != message['outer_devices'][path] for path in paths)
mask_limits = all(
    os.statvfs(path).f_blocks * os.statvfs(path).f_frsize <= 1024 ** 2
    for path in paths)
hidden_outer_marker = not os.path.lexists(message['tmp_marker'])
root = '/dev/shm/' + sys.argv[1]
os.mkdir(root, 0o700)
with open(root + '/marker', 'xb') as stream:
    stream.write(b'inert private marker')
tmp_root = '/tmp/' + sys.argv[1]
os.mkdir(tmp_root, 0o700)
with open(tmp_root + '/marker', 'xb') as stream:
    stream.write(b'inert private temporary marker')
shm = os.open('/dev/shm', os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
try:
    private_device = os.fstat(shm).st_dev
    total = os.fstatvfs(shm).f_blocks * os.fstatvfs(shm).f_frsize
finally:
    os.close(shm)
result = {'projection_match': private.projection(source_info) == message['projection'],
                  'readonly': fcntl.fcntl(source_fd, fcntl.F_GETFL) & os.O_ACCMODE == os.O_RDONLY,
                  'source_absent_before_ready': private.projection(source_info) not in pre_ready_regulars,
                  'private_device': private_device != message['outer_device'],
                  'bounded_tmpfs': total <= message['limit'],
                  'masked_devices': mask_devices,
                  'bounded_masks': mask_limits,
                  'outer_marker_hidden': hidden_outer_marker,
                  'minimal_environment': os.environ == {
                      **private.MIN_ENV, 'PWD': str(private.HERE)}}
os.close(source_fd)
control.close()
print(json.dumps(result))
"""
        )
        outer_tmp_marker.write_bytes(b"outer temporary sentinel")
        self.addCleanup(outer_tmp_marker.unlink, missing_ok=True)
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            try:
                info = os.fstat(fd)
                message = json.dumps(
                    {
                        "projection": private.projection(info),
                        "outer_device": os.stat("/dev/shm").st_dev,
                        "outer_devices": {
                            path: os.stat(path).st_dev
                            for path in ("/run", "/tmp", "/mnt", "/home/ubuntu")
                        },
                        "tmp_marker": str(outer_tmp_marker),
                        "limit": fixture.PEAK_LIMIT,
                    },
                    separators=(",", ":"),
                ).encode()
                command = private.sandbox_command(
                    [private.PYTHON, "-S", "-B", "-c", helper, token], PAGE
                )
                result = private.run_child(command, [fd], message, timeout=5)
            finally:
                os.close(fd)
                self.assertEqual(
                    outer_tmp_marker.read_bytes(), b"outer temporary sentinel"
                )
                outer_tmp_marker.unlink()
        self.assertEqual(
            result,
            {
                "projection_match": True,
                "readonly": True,
                "source_absent_before_ready": True,
                "private_device": True,
                "bounded_tmpfs": True,
                "masked_devices": True,
                "bounded_masks": True,
                "outer_marker_hidden": True,
                "minimal_environment": True,
            },
        )
        self.assertFalse(os.path.lexists(outer_marker))
        self.assertFalse(os.path.lexists(outer_tmp_marker))

    # reject nonzero and non-object private child results without retaining paths
    def test_private_child_rejects_nonzero_and_wrong_result(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            try:
                actions = (
                    "os.close(source_fd); control.close(); raise SystemExit(3)",
                    "os.close(source_fd); control.close(); print('[]')",
                )
                # exercise both terminal-status and result-shape failures
                for action in actions:
                    helper = ONE_SOURCE_HANDSHAKE + "\n" + action
                    with self.subTest(action=action), self.assertRaises(ValueError):
                        command = private.sandbox_command(
                            [private.PYTHON, "-S", "-B", "-c", helper], PAGE
                        )
                        private.run_child(command, [fd], b"{}", timeout=5)
            finally:
                os.close(fd)

    # kill a timed-out private child and prove its private path is never retained
    def test_private_child_timeout_reaps_owner_and_private_marker(self) -> None:
        token = "ferry-a0-private-timeout-" + secrets.token_hex(12)
        outer_marker = Path("/dev/shm") / token
        self.assertFalse(os.path.lexists(outer_marker))
        helper = (
            ONE_SOURCE_HANDSHAKE
            + """
import signal
root = '/dev/shm/' + sys.argv[1]
os.mkdir(root, 0o700)
with open(root + '/marker', 'xb') as stream:
    stream.write(b'inert timeout marker')
os.close(source_fd)
signal.pause()
"""
        )
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            try:
                command = private.sandbox_command(
                    [private.PYTHON, "-S", "-B", "-c", helper, token], PAGE
                )
                with self.assertRaises(TimeoutError):
                    private.run_child(command, [fd], b"{}", timeout=1)
            finally:
                os.close(fd)
        self.assertFalse(os.path.lexists(outer_marker))

    # close the controller lifetime only after the ordinary watcher reports armed
    def test_controlled_supervisor_close_triggers_lifetime_watcher(self) -> None:
        helper = (
            ONE_SOURCE_HANDSHAKE
            + """
import signal, threading
os.close(source_fd)
armed = threading.Event()
completed = threading.Event()
watcher = threading.Thread(
    target=private.watch_lifetime,
    args=(control, armed, completed),
    daemon=True)
watcher.start()
if not armed.wait(1):
    raise ValueError('synthetic watcher did not arm')
print('watcher-armed', flush=True)
signal.pause()
"""
        )
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            source = create_file(Path(temporary), "/source", PAYLOAD)
            fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW)
            control, endpoint = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
            process = None
            selector = selectors.DefaultSelector()
            try:
                command = private.sandbox_command(
                    [private.PYTHON, "-S", "-B", "-c", helper], PAGE
                )
                process = subprocess.Popen(
                    command,
                    stdin=endpoint,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    close_fds=True,
                    start_new_session=True,
                    env=private.MIN_ENV,
                )
                endpoint.close()
                control.settimeout(5)
                self.assertEqual(control.recv(len(private.READY) + 1), private.READY)
                rights = array.array("i", [fd])
                self.assertEqual(
                    control.sendmsg(
                        [b"{}"], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, rights)]
                    ),
                    2,
                )
                self.assertIsNotNone(process.stdout)
                selector.register(process.stdout, selectors.EVENT_READ)
                # close only after the helper confirms its watcher is active
                self.assertEqual(len(selector.select(timeout=5)), 1)
                self.assertEqual(process.stdout.readline(), b"watcher-armed\n")
                self.assertIsNone(process.poll())
                control.close()
                self.assertEqual(process.wait(timeout=5), 71)
                self.assertEqual(process.stdout.read(), b"")
                self.assertEqual(process.stderr.read(), b"")
            finally:
                selector.close()
                endpoint.close()
                control.close()
                # retire only this exact process group if an assertion interrupted the test
                if process is not None and process.poll() is None:
                    private.retire_failed_child(process)
                if process is not None:
                    process.stdout.close()
                    process.stderr.close()
                os.close(fd)

    # prove an owned sandbox death retires its private tmpfs namespace only
    def test_private_tmpfs_marker_dies_with_exact_owned_sandbox(self) -> None:
        token = "ferry-a0-owner-death-" + secrets.token_hex(16)
        parent_marker = Path("/dev/shm") / token / "marker"
        self.assertFalse(os.path.lexists(parent_marker))
        helper = """
import signal
import sys
from pathlib import Path
root = Path('/dev/shm') / sys.argv[1]
root.mkdir(mode=0o700)
(root / 'marker').write_bytes(b'inert private tmpfs marker')
print('ready', flush=True)
signal.pause()
"""
        command = [
            "/usr/bin/bwrap",
            "--unshare-pid",
            "--unshare-net",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--tmpfs",
            "/dev/shm",
            "--proc",
            "/proc",
            "/home/linuxbrew/.linuxbrew/bin/python3",
            "-B",
            "-c",
            helper,
            token,
        ]
        process = None
        selector = selectors.DefaultSelector()
        try:
            process = subprocess.Popen(
                command,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                close_fds=True,
            )
            self.assertIsNotNone(process.stdout)
            self.assertIsNotNone(process.stderr)
            selector.register(process.stdout, selectors.EVENT_READ)
            # require bounded readiness from the exact owned sandbox
            events = selector.select(timeout=5)
            self.assertEqual(len(events), 1)
            self.assertEqual(process.stdout.readline(), b"ready\n")
            self.assertIsNone(process.poll())
            self.assertFalse(os.path.lexists(parent_marker))
            # terminate only the exact bwrap owner and wait for its terminal state
            process.terminate()
            status = process.wait(timeout=5)
            self.assertNotEqual(status, 0)
            self.assertEqual(process.stdout.read(), b"")
            stderr = process.stderr.read()
            self.assertLessEqual(len(stderr), 4096)
            self.assertFalse(os.path.lexists(parent_marker))
        finally:
            selector.close()
            # guarantee no test-owned process survives any assertion or timeout
            if process is not None and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=2)
            # close only this test's two owned transport streams
            if process is not None:
                if process.stdout is not None:
                    process.stdout.close()
                if process.stderr is not None:
                    process.stderr.close()
        self.assertFalse(os.path.lexists(parent_marker))


# run only deterministic synthetic fixture tests
if __name__ == "__main__":
    unittest.main()
